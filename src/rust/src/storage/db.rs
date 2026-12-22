use crate::error::AppError;
use crate::model::TrackArtistDto;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;
use std::path::PathBuf;

/// All DB failures surface as `AppError::DbError` via the
/// `From<rusqlite::Error>` impl, so callers using `?` into `AppError`
/// keep the correct category (previously a boxed error mapped to ApiError).
type DbResult<T> = Result<T, AppError>;

/// Default TTL for cached images: 7 days in seconds
pub(crate) const DEFAULT_CACHE_TTL_SECS: i64 = 7 * 24 * 60 * 60;

/// Synchronous SQLite on an async runtime. Every method takes `&mut self`, so
/// callers already serialize on one `tokio::sync::Mutex`. Full-table scans and
/// bulk transactions are wrapped in `block_in_place` so they do not hold a
/// worker thread hostage; single-row statements are short enough to run inline.
pub struct AppDatabase {
    conn: Connection,
}

#[cfg(unix)]
fn restrict_db_permissions(db_path: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut paths = vec![db_path.to_path_buf()];
    for suffix in ["-wal", "-shm"] {
        let mut p = db_path.as_os_str().to_os_string();
        p.push(suffix);
        paths.push(PathBuf::from(p));
    }
    for p in paths {
        if p.exists() {
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct TrackMetadata {
    pub id: String,
    pub title: String,
    pub version: Option<String>,
    pub artists: Vec<TrackArtistDto>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub cover_url: Option<String>,
    pub duration_ms: u64,
}

const CREATE_APP_SETTINGS: &str = "CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY,
    value TEXT
)";

const CREATE_LIKED_TRACKS: &str = "CREATE TABLE IF NOT EXISTS liked_tracks (
    track_id TEXT PRIMARY KEY
)";

const CREATE_CACHE_METADATA: &str = "CREATE TABLE IF NOT EXISTS cache_metadata (
    url TEXT PRIMARY KEY,
    file_path TEXT NOT NULL,
    size INTEGER NOT NULL,
    last_access_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL DEFAULT 0,
    etag TEXT
)";

const CREATE_TRACK_METADATA: &str = "CREATE TABLE IF NOT EXISTS track_metadata (
    track_id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    version TEXT,
    album TEXT,
    album_id TEXT,
    cover_url TEXT,
    duration_ms INTEGER NOT NULL
)";

const CREATE_TRACK_ARTISTS: &str = "CREATE TABLE IF NOT EXISTS track_metadata_artists (
    track_id TEXT NOT NULL,
    artist_id TEXT NOT NULL,
    name TEXT NOT NULL,
    position INTEGER NOT NULL,
    PRIMARY KEY (track_id, position),
    FOREIGN KEY (track_id) REFERENCES track_metadata(track_id) ON DELETE CASCADE
)";

/// Indexes the queries above actually use: `prune_cache` orders by
/// `last_access_at`, `prune_expired` filters on `expires_at`.
const CREATE_INDEXES: &[&str] = &[
    "CREATE INDEX IF NOT EXISTS idx_cache_last_access ON cache_metadata(last_access_at)",
    "CREATE INDEX IF NOT EXISTS idx_cache_expires_at ON cache_metadata(expires_at)",
];

/// Indexes from earlier schema versions that no query can use, dropped so
/// existing databases stop paying for them on every write:
/// - `idx_track_artists_id` is the prefix of the `(track_id, position)`
///   primary key;
/// - nothing filters on artist name or title in SQL (both searches run in
///   memory over a snapshot).
const DROP_INDEXES: &[&str] = &[
    "DROP INDEX IF EXISTS idx_track_artists_id",
    "DROP INDEX IF EXISTS idx_track_artists_name",
    "DROP INDEX IF EXISTS idx_metadata_search_title",
];

/// A cached HTTP response. `expired` means the TTL ran out and the file must
/// be re-fetched.
pub struct CachedFile {
    pub path: String,
    pub expired: bool,
}

impl AppDatabase {
    pub async fn init(base_path: Option<PathBuf>) -> DbResult<Self> {
        // Sync SQLite I/O (open + schema creation) must not stall the executor.
        tokio::task::block_in_place(|| {
            let db_path = if let Some(path) = base_path {
                std::fs::create_dir_all(&path).ok();
                path.join("yamusic_v2.db")
            } else if let Some(proj_dirs) =
                directories::ProjectDirs::from("com", "yamusic", "yamusic")
            {
                let data_dir = proj_dirs.data_dir();
                std::fs::create_dir_all(data_dir).ok();
                data_dir.join("yamusic_v2.db")
            } else {
                PathBuf::from("yamusic_v2.db")
            };

            let conn = Connection::open(&db_path)?;

            // Performance optimizations (same as the pre-toasty backend).
            conn.pragma_update(None, "journal_mode", "WAL")?;
            conn.pragma_update(None, "synchronous", "NORMAL")?;
            conn.pragma_update(None, "cache_size", -30000)?; // ~30MB cache
            conn.pragma_update(None, "temp_store", "MEMORY")?;
            conn.pragma_update(None, "foreign_keys", "ON")?;

            for m in [
                CREATE_APP_SETTINGS,
                CREATE_LIKED_TRACKS,
                CREATE_CACHE_METADATA,
                CREATE_TRACK_METADATA,
                CREATE_TRACK_ARTISTS,
            ] {
                conn.execute(m, [])?;
            }
            for idx in CREATE_INDEXES {
                conn.execute(idx, [])?;
            }
            for idx in DROP_INDEXES {
                conn.execute(idx, [])?;
            }
            #[cfg(unix)]
            restrict_db_permissions(&db_path)?;

            Ok(Self { conn })
        })
    }

    pub async fn save_auth_token(&mut self, token: &str, user_id: u64) -> DbResult<()> {
        // Same JSON shape the toasty backend wrote: ["token", uid].
        self.save_setting("auth_token", &(token.to_string(), user_id))
            .await
    }

    pub async fn load_auth_token(&mut self) -> DbResult<Option<(String, u64)>> {
        let raw = self.load_app_setting("auth_token").await?;
        match raw {
            None => Ok(None),
            Some(v) => {
                // Toasty-era format: JSON array.
                if let Ok(parsed) = serde_json::from_str::<(String, u64)>(&v) {
                    return Ok(Some(parsed));
                }
                // Pre-toasty format: "token:uid".
                if let Some((tok, uid)) = v.rsplit_once(':')
                    && let Ok(uid) = uid.parse::<u64>()
                {
                    return Ok(Some((tok.to_string(), uid)));
                }
                tracing::warn!("unrecognized_auth_token_format_dropped");
                Ok(None)
            }
        }
    }

    pub async fn delete_auth_token(&mut self) -> DbResult<()> {
        self.conn
            .execute("DELETE FROM app_settings WHERE key = 'auth_token'", [])?;
        Ok(())
    }

    pub async fn delete_setting(&mut self, key: &str) -> DbResult<()> {
        self.conn
            .execute("DELETE FROM app_settings WHERE key = ?1", params![key])?;
        Ok(())
    }

    pub async fn update_cache_metadata(
        &mut self,
        url: &str,
        file_path: &str,
        size: u64,
        etag: Option<&str>,
    ) -> DbResult<()> {
        let now = chrono::Utc::now().timestamp();
        let expires_at = now + DEFAULT_CACHE_TTL_SECS;
        self.conn.execute(
            "INSERT INTO cache_metadata (url, file_path, size, last_access_at, created_at, expires_at, etag)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(url) DO UPDATE SET
             file_path = excluded.file_path,
             last_access_at = excluded.last_access_at,
             size = excluded.size,
             etag = excluded.etag,
             expires_at = excluded.expires_at",
            params![url, file_path, size as i64, now, now, expires_at, etag],
        )?;
        Ok(())
    }

    pub async fn get_cache_metadata(&mut self, url: &str) -> DbResult<Option<CachedFile>> {
        let row: Option<(String, i64)> = self
            .conn
            .query_row(
                "SELECT file_path, expires_at FROM cache_metadata WHERE url = ?1",
                params![url],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match row {
            None => Ok(None),
            Some((path, expires_at)) => {
                let now = chrono::Utc::now().timestamp();
                let expired = now >= expires_at;
                if !expired {
                    let new_expires = now + DEFAULT_CACHE_TTL_SECS;
                    let _ = self.conn.execute(
                        "UPDATE cache_metadata SET last_access_at = ?1, expires_at = ?2 WHERE url = ?3",
                        params![now, new_expires, url],
                    );
                }
                Ok(Some(CachedFile { path, expired }))
            }
        }
    }

    pub async fn prune_expired(&mut self) -> DbResult<Vec<String>> {
        let now = chrono::Utc::now().timestamp();
        let mut stmt = self
            .conn
            .prepare("SELECT file_path FROM cache_metadata WHERE expires_at <= ?1")?;
        let paths: Vec<String> = stmt
            .query_map(params![now], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if !paths.is_empty() {
            self.conn.execute(
                "DELETE FROM cache_metadata WHERE expires_at <= ?1",
                params![now],
            )?;
        }
        Ok(paths)
    }

    pub async fn prune_cache(&mut self, max_size_bytes: i64) -> DbResult<Vec<String>> {
        // Full-table scan + deletes: keep off the async executor.
        tokio::task::block_in_place(|| {
            let current_size: i64 = self.conn.query_row(
                "SELECT COALESCE(SUM(size), 0) FROM cache_metadata",
                [],
                |r| r.get(0),
            )?;
            if current_size <= max_size_bytes {
                return Ok(vec![]);
            }

            let target_size = (max_size_bytes as f64 * 0.8) as i64;
            let mut to_delete: Vec<(String, String)> = Vec::new();
            let mut deleted_size = 0i64;

            let mut stmt = self.conn.prepare(
                "SELECT url, file_path, size FROM cache_metadata ORDER BY last_access_at ASC",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                if current_size - deleted_size <= target_size {
                    break;
                }
                let url: String = row.get(0)?;
                let path: String = row.get(1)?;
                let size: i64 = row.get(2)?;
                to_delete.push((url, path));
                deleted_size += size;
            }
            drop(rows);

            let mut paths = Vec::with_capacity(to_delete.len());
            for (url, path) in to_delete {
                match self
                    .conn
                    .execute("DELETE FROM cache_metadata WHERE url = ?1", params![url])
                {
                    Ok(1..) => paths.push(path),
                    Ok(0) => tracing::warn!(url = %url, "prune_cache_row_already_gone"),
                    Err(e) => {
                        tracing::warn!(url = %url, error = %e, "prune_cache_delete_failed")
                    }
                }
            }
            Ok(paths)
        })
    }

    pub async fn get_cache_size(&mut self) -> DbResult<i64> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(SUM(size), 0) FROM cache_metadata",
            [],
            |r| r.get(0),
        )?)
    }

    pub async fn clear_cache_metadata(&mut self) -> DbResult<()> {
        self.conn.execute("DELETE FROM cache_metadata", [])?;
        Ok(())
    }

    pub async fn save_playback_state(
        &mut self,
        track_id: &str,
        position_ms: u64,
        is_playing: bool,
    ) -> DbResult<()> {
        self.save_setting(
            "playback_state",
            &(track_id.to_string(), position_ms, is_playing),
        )
        .await
    }

    pub async fn load_playback_state(&mut self) -> DbResult<Option<(String, u64, bool)>> {
        self.load_setting("playback_state").await
    }

    pub async fn save_download_path(&mut self, path: &str) -> DbResult<()> {
        self.save_setting("download_path", &path.to_string()).await
    }

    pub async fn load_download_path(&mut self) -> DbResult<Option<String>> {
        self.load_setting("download_path").await
    }

    pub async fn save_liked_tracks(&mut self, track_ids: &[String]) -> DbResult<()> {
        // Bulk delete + N inserts: long enough to keep off the async executor.
        tokio::task::block_in_place(|| {
            let tx = self.conn.transaction()?;
            tx.execute("DELETE FROM liked_tracks", [])?;
            {
                let mut stmt =
                    tx.prepare("INSERT OR IGNORE INTO liked_tracks (track_id) VALUES (?1)")?;
                for id in track_ids {
                    stmt.execute(params![id])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub async fn load_liked_tracks(&mut self) -> DbResult<Vec<String>> {
        // Full-table scan: same reason as the bulk write above.
        tokio::task::block_in_place(|| {
            let mut stmt = self.conn.prepare("SELECT track_id FROM liked_tracks")?;
            let ids: Vec<String> = stmt
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(ids)
        })
    }

    pub async fn add_liked_track(&mut self, track_id: &str) -> DbResult<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO liked_tracks (track_id) VALUES (?1)",
            params![track_id],
        )?;
        Ok(())
    }

    pub async fn remove_liked_track(&mut self, track_id: &str) -> DbResult<()> {
        self.conn.execute(
            "DELETE FROM liked_tracks WHERE track_id = ?1",
            params![track_id],
        )?;
        Ok(())
    }

    /// Inserts or updates many tracks in one transaction.
    ///
    /// Seeded from playlist syncs, where the per-track version paid a
    /// transaction, three statement preparations and a `clone()` per track.
    /// All-or-nothing: on failure the previous rows stay and the next sync
    /// retries. These rows cache server data, so a lost batch costs nothing.
    pub async fn upsert_track_metadata(&mut self, items: &[TrackMetadata]) -> DbResult<()> {
        if items.is_empty() {
            return Ok(());
        }
        // Bulk write: keep off the async executor.
        tokio::task::block_in_place(|| {
            let tx = self.conn.transaction()?;
            {
                let mut upsert = tx.prepare(
                    "INSERT INTO track_metadata (track_id, title, version, album, album_id, cover_url, duration_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(track_id) DO UPDATE SET
                     title = excluded.title,
                     version = excluded.version,
                     album = excluded.album,
                     album_id = excluded.album_id,
                     cover_url = excluded.cover_url,
                     duration_ms = excluded.duration_ms",
                )?;
                let mut clear_artists =
                    tx.prepare("DELETE FROM track_metadata_artists WHERE track_id = ?1")?;
                let mut insert_artist = tx.prepare(
                    "INSERT INTO track_metadata_artists (track_id, artist_id, name, position)
                     VALUES (?1, ?2, ?3, ?4)",
                )?;
                for m in items {
                    upsert.execute(params![
                        m.id,
                        m.title,
                        m.version,
                        m.album,
                        m.album_id,
                        m.cover_url,
                        m.duration_ms as i64
                    ])?;
                    clear_artists.execute(params![m.id])?;
                    for (i, artist) in m.artists.iter().enumerate() {
                        insert_artist.execute(params![m.id, artist.id, artist.name, i as i64])?;
                    }
                }
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub async fn get_track_metadata(
        &mut self,
        track_ids: &[String],
    ) -> DbResult<Vec<TrackMetadata>> {
        // Chunked multi-row reads: keep off the async executor.
        tokio::task::block_in_place(|| {
            if track_ids.is_empty() {
                return Ok(vec![]);
            }

            // Chunked to stay under the SQLite variable limit (999).
            let mut by_id: HashMap<String, TrackMetadata> = HashMap::new();
            for chunk in track_ids.chunks(900) {
                let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let query = format!(
                    "SELECT track_id, title, version, album, album_id, cover_url, duration_ms
                 FROM track_metadata WHERE track_id IN ({})",
                    placeholders
                );
                let mut stmt = self.conn.prepare(&query)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(chunk), |row| {
                    Ok(TrackMetadata {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        version: row.get(2)?,
                        artists: Vec::new(),
                        album: row.get(3)?,
                        album_id: row.get(4)?,
                        cover_url: row.get(5)?,
                        duration_ms: row.get::<_, i64>(6)? as u64,
                    })
                })?;
                for t in rows {
                    let t = t?;
                    by_id.insert(t.id.clone(), t);
                }

                let artist_query = format!(
                    "SELECT track_id, artist_id, name
                 FROM track_metadata_artists
                 WHERE track_id IN ({})
                 ORDER BY track_id, position ASC",
                    placeholders
                );
                let mut artist_stmt = self.conn.prepare(&artist_query)?;
                let artist_rows =
                    artist_stmt.query_map(rusqlite::params_from_iter(chunk), |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            TrackArtistDto {
                                id: row.get(1)?,
                                name: row.get(2)?,
                            },
                        ))
                    })?;
                for res in artist_rows {
                    let (tid, artist) = res?;
                    if let Some(track) = by_id.get_mut(&tid) {
                        track.artists.push(artist);
                    }
                }
            }

            // Restore the requested order, skip unknown ids.
            let mut results = Vec::new();
            for id in track_ids {
                if let Some(t) = by_id.remove(id) {
                    results.push(t);
                }
            }
            Ok(results)
        })
    }

    pub async fn save_equalizer(&mut self, enabled: bool, bands: &[f32]) -> DbResult<()> {
        self.save_setting("equalizer", &(enabled, bands)).await
    }

    pub async fn save_effect(&mut self, id: &str, enabled: bool, params: &[f32]) -> DbResult<()> {
        self.save_setting(&format!("effect_{}", id), &(enabled, params))
            .await
    }

    pub async fn save_setting<T: serde::Serialize>(
        &mut self,
        key: &str,
        value: &T,
    ) -> DbResult<()> {
        // A failed serialization means the setting was NOT saved; reporting
        // success would silently revert it on the next launch.
        let val = serde_json::to_string(value).map_err(|e| {
            tracing::error!(key = %key, error = %e, "serialize_setting_failed");
            AppError::DbError(format!("serialize setting {key}: {e}"))
        })?;
        self.save_app_setting(key, &val).await
    }

    pub async fn load_setting<T: serde::de::DeserializeOwned>(
        &mut self,
        key: &str,
    ) -> DbResult<Option<T>> {
        let val = self.load_app_setting(key).await?;
        match val {
            Some(v) => match serde_json::from_str(&v) {
                Ok(parsed) => Ok(Some(parsed)),
                Err(e) => {
                    tracing::warn!(key = %key, error = %e, "parse_setting_failed");
                    Ok(None)
                }
            },
            None => Ok(None),
        }
    }

    pub async fn load_all_settings(&mut self) -> DbResult<HashMap<String, String>> {
        // Full-table scan at startup: keep off the async executor.
        tokio::task::block_in_place(|| {
            let mut stmt = self.conn.prepare("SELECT key, value FROM app_settings")?;
            let map: HashMap<String, String> = stmt
                .query_map([], |row| {
                    rusqlite::Result::Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter()
                .collect();
            Ok(map)
        })
    }

    pub async fn save_app_setting(&mut self, key: &str, value: &str) -> DbResult<()> {
        self.conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    async fn load_app_setting(&mut self, key: &str) -> DbResult<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, artists: &[(&str, &str)]) -> TrackMetadata {
        TrackMetadata {
            id: id.to_string(),
            title: format!("title {id}"),
            version: None,
            artists: artists
                .iter()
                .map(|(artist_id, name)| TrackArtistDto {
                    id: artist_id.to_string(),
                    name: name.to_string(),
                })
                .collect(),
            album: None,
            album_id: None,
            cover_url: None,
            duration_ms: 1000,
        }
    }

    // `block_in_place` panics on the current-thread runtime.
    #[tokio::test(flavor = "multi_thread")]
    async fn batch_upsert_replaces_artists_and_keeps_their_order() {
        let dir = std::env::temp_dir().join(format!(
            "yayma-db-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after unix epoch")
                .as_nanos()
        ));
        let mut db = AppDatabase::init(Some(dir.clone())).await.expect("init db");

        db.upsert_track_metadata(&[
            track("a", &[("1", "First"), ("2", "Second")]),
            track("b", &[("3", "Solo")]),
        ])
        .await
        .expect("first batch");

        // Re-upserting a track must replace its artists, not append to them.
        db.upsert_track_metadata(&[track("a", &[("4", "Replacement")])])
            .await
            .expect("second batch");

        let rows = db
            .get_track_metadata(&["a".to_string(), "b".to_string()])
            .await
            .expect("read back");

        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"], "requested order is preserved");
        assert_eq!(rows[0].artists.len(), 1);
        assert_eq!(rows[0].artists[0].name, "Replacement");
        assert_eq!(rows[1].artists[0].name, "Solo");

        db.upsert_track_metadata(&[track("a", &[("1", "One"), ("2", "Two")])])
            .await
            .expect("third batch");
        let rows = db
            .get_track_metadata(&["a".to_string()])
            .await
            .expect("read back");
        let names: Vec<&str> = rows[0].artists.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["One", "Two"], "artist position follows the input");

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn temp_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "yayma-db-{name}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after unix epoch")
                .as_nanos()
        ))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn prune_expired_removes_only_expired_rows() {
        let dir = temp_dir("prune-expired");
        let mut db = AppDatabase::init(Some(dir.clone())).await.expect("init db");
        let now = chrono::Utc::now().timestamp();
        db.conn
            .execute(
                "INSERT INTO cache_metadata
                 (url, file_path, size, last_access_at, created_at, expires_at)
                 VALUES ('old', '/tmp/old', 1, ?1, ?1, ?2),
                        ('fresh', '/tmp/fresh', 1, ?1, ?1, ?3)",
                params![now, now - 10, now + 1000],
            )
            .expect("seed cache metadata");

        let removed = db.prune_expired().await.expect("prune expired");
        assert_eq!(removed, vec!["/tmp/old".to_string()]);
        assert!(
            db.get_cache_metadata("old")
                .await
                .expect("query old")
                .is_none()
        );
        assert!(
            db.get_cache_metadata("fresh")
                .await
                .expect("query fresh")
                .is_some()
        );

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn db_file_permissions_are_private() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("permissions");
        let db = AppDatabase::init(Some(dir.clone())).await.expect("init db");
        let mode = std::fs::metadata(dir.join("yamusic_v2.db"))
            .expect("db metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
