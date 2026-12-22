//! FckCensor port: automatic censorship-bypass substitutions.
//!
//! Format-compatible with Hazzz895/FckCensorData `list_v2.json`: per-source
//! field patches for tracks/albums/artists, audio replacement storages
//! (external files hosted in that repo) and artist insertions, plus the
//! user's own manual spoofs (the plugin's IndexedDB stores).
//!
//! Application happens at the DTO conversion choke points in
//! `api::models` (one place covers search/library/playback/queue), at the
//! stream-url resolution in `http::streaming` (playback + prefetch +
//! download), and at album/artist detail assembly in `api::content`
//! (spoofed album volumes restore deleted tracks; artist insertions add
//! releases the catalog no longer lists under that artist).

use crate::api::models::{
    AlbumDetailsDto, COVER_SIZE_MEDIUM, SimpleAlbumDto, SimpleArtistDto, SimpleTrackDto,
    TrackArtistDto, TrackDetailsDto, format_cover_ref,
};
use crate::app::AppContext;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;
use yandex_music::model::track::CleanId;

/// Remote replacement list (FckCensorData `list_v2.json`, branch `main`).
pub const REMOTE_LIST_URL: &str =
    "https://raw.githubusercontent.com/Hazzz895/FckCensorData/refs/heads/main/list_v2.json";

const SETTING_LOCAL: &str = "fck_local_spoofs";
const SETTING_REMOTE_JSON: &str = "fck_remote_list_json";
const SETTING_ENABLED: &str = "fck_enabled";
const SETTING_LITE: &str = "fck_lite_mode";

// ---------- raw remote format ----------

fn value_id(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct FckMeta {
    #[serde(rename = "replaceArtistsInAlbumVolumes", default)]
    pub replace_artists_in_album_volumes: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ArtistRef {
    #[serde(default)]
    pub id: Option<serde_json::Value>,
    #[serde(default)]
    pub name: Option<String>,
}

impl ArtistRef {
    pub fn id_string(&self) -> String {
        self.id.as_ref().map(value_id).unwrap_or_default()
    }
    pub fn to_dto(&self) -> TrackArtistDto {
        TrackArtistDto {
            id: self.id_string(),
            name: self.name.clone().unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct VolumeRef {
    pub id: serde_json::Value,
}

/// One field patch for a track/album/artist. Every field is optional: only
/// present fields replace the catalog values (plugin `Object.assign`
/// semantics).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct EntityPatch {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub artists: Option<Vec<ArtistRef>>,
    #[serde(rename = "coverUri", default)]
    pub cover_uri: Option<String>,
    #[serde(rename = "ogImage", default)]
    pub og_image: Option<String>,
    #[serde(default)]
    pub cover: Option<CoverRef>,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(rename = "releaseDate", default)]
    pub release_date: Option<String>,
    #[serde(rename = "durationMs", default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub volumes: Option<Vec<Vec<VolumeRef>>>,
    #[serde(rename = "__fckCensor", default)]
    pub meta: Option<FckMeta>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct CoverRef {
    #[serde(default)]
    pub uri: Option<String>,
}

impl EntityPatch {
    fn cover_source(&self) -> Option<&str> {
        self.cover_uri
            .as_deref()
            .or(self.og_image.as_deref())
            .or(self.cover.as_ref().and_then(|c| c.uri.as_deref()))
    }
    fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.name.is_none()
            && self.artists.is_none()
            && self.cover_source().is_none()
            && self.year.is_none()
            && self.duration_ms.is_none()
            && self.version.is_none()
            && self.volumes.is_none()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Insertion {
    #[serde(rename = "releaseId")]
    pub release_id: serde_json::Value,
    #[serde(default)]
    pub index: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Insertions {
    #[serde(default)]
    pub tracks: Vec<Insertion>,
    #[serde(default)]
    pub albums: Vec<Insertion>,
}

// Object variants first: untagged tries in order, and a bare `Value`
// would happily swallow an object.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum StorageIdRef {
    Obj {
        id: serde_json::Value,
        #[serde(rename = "durationMs", default)]
        duration_ms: Option<u64>,
    },
    Bare(serde_json::Value),
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum StorageTrackVal {
    Obj {
        url: serde_json::Value,
        #[serde(rename = "durationMs", default)]
        duration_ms: Option<u64>,
    },
    Bare(serde_json::Value),
}

#[derive(Debug, Deserialize, Default)]
struct StorageRaw {
    #[serde(rename = "urlTemplate", default)]
    url_template: Option<String>,
    #[serde(rename = "trackIds", default)]
    track_ids: Option<Vec<StorageIdRef>>,
    #[serde(default)]
    tracks: Option<HashMap<String, StorageTrackVal>>,
}

#[derive(Debug, Deserialize, Default)]
struct RemoteSourceRaw {
    #[serde(default)]
    tracks: Option<HashMap<String, EntityPatch>>,
    #[serde(default)]
    albums: Option<HashMap<String, EntityPatch>>,
    #[serde(default)]
    artists: Option<HashMap<String, EntityPatch>>,
    #[serde(rename = "artistsInsertions", default)]
    artists_insertions: Option<HashMap<String, Insertions>>,
    #[serde(rename = "tracksStorages", default)]
    tracks_storages: Option<Vec<StorageRaw>>,
}

#[derive(Debug, Deserialize)]
struct RemoteListRaw {
    sources: Vec<RemoteSourceRaw>,
}

/// URLs in the list are scheme-relative; the plugin `httpsify`s them.
fn httpsify(url: &str) -> String {
    if url.contains("://") {
        url.to_string()
    } else {
        format!("https://{url}")
    }
}

/// Replacement/cover URLs come from the remote list (and user-entered
/// manual URLs): only https is honored. Plain http — including LAN or
/// cloud-metadata addresses a poisoned list entry could point at — is
/// dropped instead of fetched.
fn https_only(url: &str) -> Option<String> {
    url.get(..8)
        .filter(|prefix| prefix.eq_ignore_ascii_case("https://"))
        .map(|_| url.to_string())
}

/// A cover URL from the untrusted remote list: https and one of Yandex's
/// avatar hosts, so a poisoned list cannot make devices fetch from elsewhere.
fn remote_cover(uri: &str) -> Option<String> {
    let url = https_only(&format_cover_ref(uri.trim(), COVER_SIZE_MEDIUM))?;
    crate::util::hosts::is_yandex_cover_host(&url).then_some(url)
}

/// A user-entered cover URL: any https host, fetched by the plain client
/// (never with Yandex credentials). `format_cover_ref` expands `%%`.
fn local_cover(uri: &str) -> Option<String> {
    let url = https_only(&format_cover_ref(uri.trim(), COVER_SIZE_MEDIUM))?;
    crate::util::hosts::is_public_url(&url).then_some(url)
}

fn resolve_storage_url(raw: &serde_json::Value, template: Option<&str>) -> String {
    let raw_str = value_id(raw);
    let resolved = match template {
        Some(t) if !raw_str.contains("://") => t.replace("%%", &raw_str),
        _ => raw_str,
    };
    httpsify(&resolved)
}

// ---------- merged SpoofState ----------

#[derive(Debug, Default)]
struct StorageMerged {
    /// track id -> resolved audio URL
    tracks: HashMap<String, String>,
    /// track ids served by `url_template %% trackId`
    track_ids: HashSet<String>,
    url_template: Option<String>,
}

#[derive(Debug, Default)]
pub struct RemoteMerged {
    pub tracks: HashMap<String, EntityPatch>,
    pub albums: HashMap<String, EntityPatch>,
    pub artists: HashMap<String, EntityPatch>,
    pub insertions: HashMap<String, Insertions>,
    storages: Vec<StorageMerged>,
    /// track id -> duration override carried by storage entries (the plugin
    /// merges these into the displayed track duration).
    durations: HashMap<String, u64>,
    /// track id -> owning album id, from spoof album volumes. Restored
    /// tracks fetched by id often lack `albums` entirely, so DTOs built
    /// from them have no album to inherit cover/metadata through.
    track_albums: HashMap<String, String>,
}

impl RemoteMerged {
    fn audio_url(&self, track_id: &str) -> Option<String> {
        for storage in &self.storages {
            if let Some(url) = storage.tracks.get(track_id)
                && let Some(url) = https_only(url)
                && crate::util::hosts::is_public_url(&url)
            {
                return Some(url);
            }
            if storage.track_ids.contains(track_id)
                && let Some(template) = &storage.url_template
                && let Some(url) = https_only(&httpsify(&template.replace("%%", track_id)))
                && crate::util::hosts::is_public_url(&url)
            {
                return Some(url);
            }
        }
        None
    }

    pub fn audio_count(&self) -> usize {
        let mut ids: HashSet<&str> = HashSet::new();
        for s in &self.storages {
            ids.extend(s.tracks.keys().map(String::as_str));
            ids.extend(s.track_ids.iter().map(String::as_str));
        }
        ids.len()
    }
}

fn merge_into<T>(target: &mut HashMap<String, T>, source: Option<HashMap<String, T>>) {
    if let Some(source) = source {
        for (key, value) in source {
            // First source wins, like the plugin's mergeIntoMap.
            target.entry(key).or_insert(value);
        }
    }
}

fn parse_remote_list(json: &str) -> Option<RemoteMerged> {
    let raw: RemoteListRaw = serde_json::from_str(json).ok()?;
    let mut merged = RemoteMerged::default();
    for source in &raw.sources {
        merge_into(&mut merged.tracks, source.tracks.clone());
        merge_into(&mut merged.albums, source.albums.clone());
        merge_into(&mut merged.artists, source.artists.clone());
        merge_into(&mut merged.insertions, source.artists_insertions.clone());

        let mut storages: Vec<StorageMerged> = Vec::new();
        for storage in source.tracks_storages.iter().flatten() {
            let mut m = StorageMerged {
                url_template: storage.url_template.clone(),
                ..Default::default()
            };
            if let Some(ids) = &storage.track_ids {
                for item in ids {
                    let (id, duration) = match item {
                        StorageIdRef::Bare(v) => (value_id(v), None),
                        StorageIdRef::Obj { id, duration_ms } => (value_id(id), *duration_ms),
                    };
                    if !id.is_empty() {
                        if let Some(d) = duration {
                            merged.durations.insert(id.clone(), d);
                        }
                        m.track_ids.insert(id);
                    }
                }
            }
            if let Some(tracks) = &storage.tracks {
                for (track_id, value) in tracks {
                    let (raw_url, duration) = match value {
                        StorageTrackVal::Bare(v) => (v, None),
                        StorageTrackVal::Obj { url, duration_ms } => (url, *duration_ms),
                    };
                    if let Some(d) = duration {
                        merged.durations.insert(track_id.clone(), d);
                    }
                    m.tracks.insert(
                        track_id.clone(),
                        resolve_storage_url(raw_url, m.url_template.as_deref()),
                    );
                }
            }
            storages.push(m);
        }
        // Later sources' storages are consulted first (plugin prepends each
        // source's storages in front of the accumulated list).
        storages.extend(std::mem::take(&mut merged.storages));
        merged.storages = storages;
    }
    // Reverse index for cover/metadata inheritance (see RemoteMerged).
    for (album_id, patch) in &merged.albums {
        if let Some(volumes) = &patch.volumes {
            for volume in volumes {
                for reference in volume {
                    let track_id = value_id(&reference.id);
                    if !track_id.is_empty() {
                        merged
                            .track_albums
                            .entry(track_id)
                            .or_insert_with(|| album_id.clone());
                    }
                }
            }
        }
    }
    Some(merged)
}

// ---------- local (manual) spoofs ----------

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LocalArtist {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LocalEntitySpoof {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artists: Option<Vec<LocalArtist>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_path: Option<String>,
    /// Probed duration of `audio_path` (the replacement file's real length,
    /// which can differ from the catalog track's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Album-local volume track ids (manual deleted-track restoration).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volumes: Option<Vec<Vec<String>>>,
}

impl LocalEntitySpoof {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.artists.is_none()
            && self.cover_url.is_none()
            && self.audio_url.is_none()
            && self.audio_path.is_none()
            && self.duration_ms.is_none()
            && self.volumes.is_none()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LocalSpoofs {
    #[serde(default)]
    pub tracks: HashMap<String, LocalEntitySpoof>,
    #[serde(default)]
    pub albums: HashMap<String, LocalEntitySpoof>,
    #[serde(default)]
    pub artists: HashMap<String, LocalEntitySpoof>,
    /// `"track:<id>"` / `"album:<id>"` / `"artist:<id>"`: remote layer off
    /// for this entity (plugin "exception" records).
    #[serde(default)]
    pub disabled: HashSet<String>,
}

// ---------- global SpoofState ----------

#[derive(Debug)]
struct SpoofState {
    enabled: bool,
    lite: bool,
    remote: RemoteMerged,
    local: LocalSpoofs,
}

impl Default for SpoofState {
    fn default() -> Self {
        Self {
            enabled: true,
            lite: false,
            remote: RemoteMerged::default(),
            local: LocalSpoofs::default(),
        }
    }
}

fn state() -> &'static parking_lot::RwLock<SpoofState> {
    static STATE: OnceLock<parking_lot::RwLock<SpoofState>> = OnceLock::new();
    STATE.get_or_init(|| parking_lot::RwLock::new(SpoofState::default()))
}

pub fn init_from_settings(settings: &HashMap<String, String>) {
    use crate::app::settings::parse_setting;
    let mut st = state().write();
    st.enabled = parse_setting::<bool>(settings, SETTING_ENABLED).unwrap_or(true);
    st.lite = parse_setting::<bool>(settings, SETTING_LITE).unwrap_or(false);
    st.local = parse_setting::<LocalSpoofs>(settings, SETTING_LOCAL).unwrap_or_default();
    // Prune empty local records (written by older versions or hand-edited
    // settings): an empty record must not mark a track as spoofed.
    st.local.tracks.retain(|_, v| !v.is_empty());
    st.local.albums.retain(|_, v| !v.is_empty());
    st.local.artists.retain(|_, v| !v.is_empty());
    if let Some(json) = parse_setting::<String>(settings, SETTING_REMOTE_JSON)
        && let Some(remote) = parse_remote_list(&json)
    {
        st.remote = remote;
    }
}

pub fn is_enabled() -> bool {
    state().read().enabled
}

pub fn set_enabled(enabled: bool) {
    state().write().enabled = enabled;
}

pub fn set_lite(lite: bool) {
    state().write().lite = lite;
}

/// Replaces the in-memory remote list. Returns false on malformed JSON
/// (previous list stays in effect).
fn set_remote_list_json(json: &str) -> bool {
    match parse_remote_list(json) {
        Some(remote) => {
            state().write().remote = remote;
            true
        }
        None => false,
    }
}

/// Fetches the current remote list, swaps it in and persists the raw JSON
/// so offline launches keep working.
pub async fn refresh_remote_list(ctx: &AppContext) -> bool {
    // Third-party list: plain client with system roots and NO OAuth headers.
    let request = ctx
        .core
        .api
        .third_party_client
        .get(REMOTE_LIST_URL)
        .timeout(Duration::from_secs(15));
    let text = match request.send().await {
        Ok(resp) if resp.status().is_success() => match resp.text().await {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!(error = ?e, "fck_remote_list_read_failed");
                return false;
            }
        },
        Ok(resp) => {
            tracing::warn!(status = %resp.status(), "fck_remote_list_fetch_failed");
            return false;
        }
        Err(e) => {
            tracing::warn!(error = ?e, "fck_remote_list_fetch_failed");
            return false;
        }
    };
    if !set_remote_list_json(&text) {
        tracing::warn!("fck_remote_list_parse_failed");
        return false;
    }
    let mut db = ctx.core.db.lock().await;
    if let Err(e) = db.save_setting(SETTING_REMOTE_JSON, &text).await {
        tracing::error!(error = ?e, "fck_remote_list_persist_failed");
    }
    true
}

/// Returns false when a save failed (the caller decides whether to
/// surface that; mutating setters that return `()` ignore it).
pub async fn persist_flags(ctx: &AppContext) -> bool {
    let (enabled, lite) = {
        let st = state().read();
        (st.enabled, st.lite)
    };
    let mut db = ctx.core.db.lock().await;
    let mut ok = true;
    if let Err(e) = db.save_setting(SETTING_ENABLED, &enabled).await {
        tracing::error!(error = ?e, "fck_enabled_persist_failed");
        ok = false;
    }
    if let Err(e) = db.save_setting(SETTING_LITE, &lite).await {
        tracing::error!(error = ?e, "fck_lite_persist_failed");
        ok = false;
    }
    ok
}

fn local_spoofs_snapshot() -> LocalSpoofs {
    state().read().local.clone()
}

/// Returns false when the save failed; `set_entity_spoof` /
/// `clear_entity_spoof` turn that into an error for the UI instead of
/// claiming success.
pub async fn persist_local(ctx: &AppContext) -> bool {
    let snapshot = local_spoofs_snapshot();
    let mut db = ctx.core.db.lock().await;
    if let Err(e) = db.save_setting(SETTING_LOCAL, &snapshot).await {
        tracing::error!(error = ?e, "fck_local_persist_failed");
        false
    } else {
        true
    }
}

// ---------- local CRUD ----------

pub fn base_id(id: &str) -> String {
    id.to_base_id().to_string()
}

fn disabled_key(kind: &str, id: &str) -> String {
    format!("{kind}:{}", base_id(id))
}

pub fn is_disabled(kind: &str, id: &str) -> bool {
    state()
        .read()
        .local
        .disabled
        .contains(&disabled_key(kind, id))
}

pub fn set_disabled(kind: &str, id: &str, disabled: bool) {
    let mut st = state().write();
    let key = disabled_key(kind, id);
    if disabled {
        st.local.disabled.insert(key);
    } else {
        st.local.disabled.remove(&key);
    }
}

pub fn local_spoof(kind: &str, id: &str) -> Option<LocalEntitySpoof> {
    let st = state().read();
    let base = base_id(id);
    let map = match kind {
        "album" => &st.local.albums,
        "artist" => &st.local.artists,
        _ => &st.local.tracks,
    };
    map.get(&base).cloned()
}

pub fn upsert_local(kind: &str, id: &str, spoof: LocalEntitySpoof) {
    let mut st = state().write();
    let base = base_id(id);
    let map = match kind {
        "album" => &mut st.local.albums,
        "artist" => &mut st.local.artists,
        _ => &mut st.local.tracks,
    };
    if spoof.is_empty() {
        map.remove(&base);
    } else {
        map.insert(base, spoof);
    }
}

/// Removes a local spoof; returns the removed record so the caller can
/// delete a managed audio file.
pub fn remove_local(kind: &str, id: &str) -> Option<LocalEntitySpoof> {
    let mut st = state().write();
    let base = base_id(id);
    let map = match kind {
        "album" => &mut st.local.albums,
        "artist" => &mut st.local.artists,
        _ => &mut st.local.tracks,
    };
    map.remove(&base)
}

/// Whether the remote list carries anything for this entity.
pub fn has_auto(kind: &str, id: &str) -> bool {
    let st = state().read();
    let base = base_id(id);
    match kind {
        "album" => st.remote.albums.get(&base).is_some_and(|p| !p.is_empty()),
        "artist" => {
            st.remote.artists.get(&base).is_some_and(|p| !p.is_empty())
                || st.remote.insertions.contains_key(&base)
        }
        _ => {
            st.remote.tracks.get(&base).is_some_and(|p| !p.is_empty())
                || st.remote.durations.contains_key(&base)
                || st.remote.audio_url(&base).is_some()
        }
    }
}

/// (tracks, albums, audios) counts of the remote list, for the settings
/// screen subtitle. Artist patches are not reported.
pub fn remote_stats() -> (usize, usize, usize) {
    let st = state().read();
    (
        st.remote.tracks.len(),
        st.remote.albums.len(),
        st.remote.audio_count(),
    )
}

// ---------- audio resolution ----------

/// Replacement audio URL for a track: local manual URL first, then the
/// remote storages. Local *files* are resolved via [`local_audio_path`].
/// Returns `None` when the feature is off or the entity is opted out of
/// the remote layer (local URL still wins over the opt-out).
pub fn audio_url(track_id: &str) -> Option<String> {
    let base = base_id(track_id);
    let st = state().read();
    if !st.enabled {
        return None;
    }
    if let Some(local) = st.local.tracks.get(&base)
        && let Some(url) = local.audio_url.as_deref().filter(|u| !u.trim().is_empty())
        && let Some(url) = https_only(&httpsify(url.trim()))
        && crate::util::hosts::is_public_url(&url)
    {
        return Some(url);
    }
    if st.local.disabled.contains(&format!("track:{base}")) {
        return None;
    }
    st.remote.audio_url(&base)
}

/// The cover the track patch would show, at an arbitrary size — for
/// downloads embedding the spoofed cover instead of the censored original.
pub fn patched_cover(track_id: &str, size: &str) -> Option<String> {
    let base = base_id(track_id);
    let st = state().read();
    if !st.enabled || st.lite {
        return None;
    }
    if let Some(local) = st.local.tracks.get(&base)
        && let Some(cover) = local.cover_url.as_deref().filter(|c| !c.trim().is_empty())
        && let Some(url) = https_only(&format_cover_ref(cover.trim(), size))
        && crate::util::hosts::is_public_url(&url)
    {
        return Some(url);
    }
    if st.local.disabled.contains(&format!("track:{base}")) {
        return None;
    }
    st.remote
        .tracks
        .get(&base)
        .and_then(|p| p.cover_source())
        .and_then(|u| https_only(&format_cover_ref(u, size)))
        .filter(|url| crate::util::hosts::is_yandex_cover_host(url))
}

/// Best-effort duration probe for a replacement audio file (header-based;
/// MP3 without a Xing header is estimated from bitrate × size).
pub fn probe_audio_duration_ms(path: &std::path::Path) -> Option<u64> {
    use rodio::Source as _;
    let file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let hint = path.extension().and_then(|e| e.to_str()).unwrap_or("mp3");
    let decoder = rodio::Decoder::builder()
        .with_data(file)
        .with_hint(hint)
        .with_byte_len(len)
        .with_coarse_seek(true)
        .build()
        .ok()?;
    let ms = decoder.total_duration()?.as_millis() as u64;
    (ms > 0).then_some(ms)
}

/// Managed local audio file for manual spoofs, if it still exists.
pub fn local_audio_path(track_id: &str) -> Option<PathBuf> {
    let base = base_id(track_id);
    let st = state().read();
    if !st.enabled {
        return None;
    }
    let path = st.local.tracks.get(&base)?.audio_path.as_ref()?;
    let p = PathBuf::from(path);
    let dir = crate::app::get_data_dir()?.join("spoof_audio");
    let canonical_dir = std::fs::canonicalize(dir).ok()?;
    let canonical_path = std::fs::canonicalize(p).ok()?;
    (canonical_path.is_file() && canonical_path.starts_with(&canonical_dir))
        .then_some(canonical_path)
}

/// Whether replacement audio (manual URL/file or a remote storage entry)
/// applies to this track. The queue fetcher uses it to keep
/// restored-but-unavailable tracks in the queue: metadata-only spoofs do
/// not count, because the catalog would refuse the stream for a track it
/// marks unavailable and playback would stop instead of skipping.
pub fn has_audio_replacement(track_id: &str) -> bool {
    // local_audio_path re-reads the lock; check URL first while holding it.
    audio_url(track_id).is_some() || local_audio_path(track_id).is_some()
}

pub fn codec_for_path(path: &std::path::Path) -> String {
    match path.extension().and_then(|e| e.to_str()) {
        Some(ext) => codec_for_name(ext),
        None => "mp3".to_string(),
    }
}

fn codec_for_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.contains("flac") {
        "flac".to_string()
    } else if lower.contains("aac") || lower.contains("m4a") {
        "aac".to_string()
    } else if lower.contains("ogg") || lower.contains("opus") {
        "ogg".to_string()
    } else {
        // Remote storage files are MP3 dumps (extensionless names).
        "mp3".to_string()
    }
}

/// Codec guess for a bare replacement URL (extension may be absent).
pub fn codec_for_url(url: &str) -> String {
    let tail = url.rsplit('/').next().unwrap_or(url);
    codec_for_name(tail)
}

// ---------- DTO application ----------

fn apply_patch_artists(dto_artists: &mut Vec<TrackArtistDto>, patch: &[ArtistRef]) {
    *dto_artists = patch.iter().map(ArtistRef::to_dto).collect();
}

fn apply_local_artists(dto_artists: &mut Vec<TrackArtistDto>, local: &[LocalArtist]) {
    *dto_artists = local
        .iter()
        .map(|a| TrackArtistDto {
            id: a.id.clone(),
            name: a.name.clone(),
        })
        .collect();
}

fn cover_from(uri: &str) -> Option<String> {
    let uri = uri.trim();
    if uri.is_empty() {
        None
    } else {
        remote_cover(uri)
    }
}

fn local_cover_from(uri: &str) -> Option<String> {
    let uri = uri.trim();
    if uri.is_empty() {
        None
    } else {
        local_cover(uri)
    }
}

/// Per-artist name patches from the artist layer (remote + local).
fn patch_artist_name(st: &SpoofState, artist: &mut TrackArtistDto) {
    if artist.id.is_empty() {
        return;
    }
    let base = base_id(&artist.id);
    let local_name = st.local.artists.get(&base).and_then(|a| a.title.clone());
    let remote_disabled = st.local.disabled.contains(&format!("artist:{base}"));
    let remote_name = if remote_disabled {
        None
    } else {
        st.remote
            .artists
            .get(&base)
            .and_then(|p| p.name.clone().or_else(|| p.title.clone()))
    };
    if let Some(name) = local_name.or(remote_name) {
        artist.name = name;
    }
}

/// `(source, is_remote)`: the raw cover reference and whether it came from
/// the untrusted remote list (so callers know which host check applies).
fn album_cover_source_in(st: &SpoofState, album_id: &str) -> Option<(String, bool)> {
    let base = base_id(album_id);
    if let Some(local) = st.local.albums.get(&base)
        && let Some(cover) = local
            .cover_url
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
        && local_cover_from(cover).is_some()
    {
        return Some((cover.to_string(), false));
    }
    if st.local.disabled.contains(&format!("album:{base}")) {
        return None;
    }
    let source = st.remote.albums.get(&base).and_then(|p| p.cover_source())?;
    cover_from(source).map(|_| (source.to_string(), true))
}

fn album_cover(st: &SpoofState, album_id: &str) -> Option<String> {
    let (source, remote) = album_cover_source_in(st, album_id)?;
    if remote {
        cover_from(&source)
    } else {
        local_cover_from(&source)
    }
}

/// Raw cover URI an album patch would show (unformatted, may contain `%%`).
/// Restored tracks fetched by id often carry no cover of their own and no
/// `albums` entry to inherit through — spoof-volume callers fill the gap
/// from here.
pub fn album_cover_source(album_id: &str) -> Option<String> {
    album_cover_source_in(&state().read(), album_id).map(|(source, _)| source)
}

/// [`album_cover_source`] formatted at `size` for direct DTO use.
pub fn album_cover_url(album_id: &str, size: &str) -> Option<String> {
    let st = state().read();
    let (source, remote) = album_cover_source_in(&st, album_id)?;
    let url = https_only(&format_cover_ref(&source, size))?;
    let allowed = if remote {
        crate::util::hosts::is_yandex_cover_host(&url)
    } else {
        crate::util::hosts::is_public_url(&url)
    };
    allowed.then_some(url)
}

/// Owning album for a track, from local spoof volumes first, then the
/// remote reverse index. Skips the remote index when that album is opted
/// out.
fn album_id_for_track_in(st: &SpoofState, track_base: &str) -> Option<String> {
    for (album_id, local) in &st.local.albums {
        if let Some(volumes) = &local.volumes
            && volumes.iter().flatten().any(|id| base_id(id) == track_base)
        {
            return Some(album_id.clone());
        }
    }
    let album_id = st.remote.track_albums.get(track_base)?;
    if st.local.disabled.contains(&format!("album:{album_id}")) {
        return None;
    }
    Some(album_id.clone())
}

fn apply_patch_title_artists(
    patch: &EntityPatch,
    title: &mut String,
    artists: &mut Vec<TrackArtistDto>,
) {
    if let Some(t) = &patch.title {
        *title = t.clone();
    }
    if let Some(a) = &patch.artists {
        apply_patch_artists(artists, a);
    }
}

fn apply_local_title_artists(
    local: &LocalEntitySpoof,
    title: &mut String,
    artists: &mut Vec<TrackArtistDto>,
) {
    if let Some(t) = &local.title {
        *title = t.clone();
    }
    if let Some(a) = &local.artists {
        apply_local_artists(artists, a);
    }
}

fn apply_track_patch(dto: &mut SimpleTrackDto, patch: &EntityPatch) {
    apply_patch_title_artists(patch, &mut dto.title, &mut dto.artists);
    if let Some(version) = &patch.version {
        dto.version = Some(version.clone());
    }
    if let Some(cover) = patch.cover_source().and_then(cover_from) {
        dto.cover_url = Some(cover);
    }
    if let Some(d) = patch.duration_ms {
        dto.duration_ms = d as u32;
    }
}

fn apply_local_track(dto: &mut SimpleTrackDto, local: &LocalEntitySpoof) {
    // The replacement file's own length wins over catalog/storage durations.
    if let Some(d) = local.duration_ms {
        dto.duration_ms = d as u32;
    }
    apply_local_title_artists(local, &mut dto.title, &mut dto.artists);
    if let Some(cover) = local.cover_url.as_deref().and_then(local_cover_from) {
        dto.cover_url = Some(cover);
    }
}

pub fn apply_track_dto(dto: &mut SimpleTrackDto) {
    let st = state().read();
    if !st.enabled {
        return;
    }
    let base = base_id(&dto.id);
    let disabled = st.local.disabled.contains(&format!("track:{base}"));
    let local = st.local.tracks.get(&base);
    // Replacement audio counts as a substitution even in lite mode, where
    // metadata patches are skipped but the badge still applies.
    let has_audio = local.is_some_and(|l| l.audio_url.is_some() || l.audio_path.is_some())
        || (!disabled && st.remote.audio_url(&base).is_some());
    if st.lite {
        dto.is_spoofed = has_audio;
        return;
    }

    let mut spoofed = has_audio || local.is_some();
    let mut cover_patched = false;
    if !disabled && let Some(patch) = st.remote.tracks.get(&base) {
        // Only fields apply_track_patch actually applies count toward the
        // badge: a meta-only entry (or one carrying only year/volumes)
        // changes nothing visible.
        spoofed |= patch.title.is_some()
            || patch.version.is_some()
            || patch.artists.is_some()
            || patch.cover_source().is_some()
            || patch.duration_ms.is_some();
        cover_patched = patch.cover_source().is_some();
        apply_track_patch(dto, patch);
    }
    // Storage-carried durations win over patch/catalog durations even when
    // the track has no metadata patch (restored tracks: catalog duration
    // is often absent, leaving 0:00 in lists without this).
    if !disabled && let Some(d) = st.remote.durations.get(&base) {
        dto.duration_ms = *d as u32;
    }
    if let Some(local) = local {
        cover_patched |= local.cover_url.is_some();
        apply_local_track(dto, local);
    }
    dto.is_spoofed = spoofed;
    for artist in &mut dto.artists {
        patch_artist_name(&st, artist);
    }
    // Inherit the album cover when the track itself carries no cover patch
    // (plugin spoofTrack/inheritAlbumCovers behaviour). Restored tracks
    // often arrive with no albums at all (liked-list metadata rows too), so
    // fall back to the spoof-volume reverse index for the owning album.
    if !cover_patched {
        let album_id = dto
            .album_id
            .clone()
            .or_else(|| album_id_for_track_in(&st, &base));
        if let Some(album_id) = album_id {
            if dto.album_id.is_none() {
                dto.album_id = Some(album_id.clone());
            }
            if let Some(cover) = album_cover(&st, &album_id) {
                dto.cover_url = Some(cover);
            }
        }
    }
}

pub fn apply_track_details_dto(dto: &mut TrackDetailsDto) {
    let st = state().read();
    if !st.enabled || st.lite {
        return;
    }
    let base = base_id(&dto.id);
    if !st.local.disabled.contains(&format!("track:{base}"))
        && let Some(patch) = st.remote.tracks.get(&base)
    {
        apply_patch_title_artists(patch, &mut dto.title, &mut dto.artists);
    }
    if let Some(local) = st.local.tracks.get(&base) {
        apply_local_title_artists(local, &mut dto.title, &mut dto.artists);
    }
    for artist in &mut dto.artists {
        patch_artist_name(&st, artist);
    }
}

fn apply_album_patch_to(
    patch: &EntityPatch,
    title: &mut String,
    artists: &mut Vec<TrackArtistDto>,
    year: &mut Option<i32>,
    cover_url: &mut Option<String>,
) {
    if let Some(t) = &patch.title {
        *title = t.clone();
    }
    if let Some(a) = &patch.artists {
        apply_patch_artists(artists, a);
    }
    if let Some(y) = patch.year {
        *year = Some(y);
    } else if let Some(rd) = &patch.release_date
        && rd.len() >= 4
        && let Ok(y) = rd[..4].parse::<i32>()
    {
        *year = Some(y);
    }
    if let Some(cover) = patch.cover_source().and_then(cover_from) {
        *cover_url = Some(cover);
    }
}

fn apply_local_album_to(
    local: &LocalEntitySpoof,
    title: &mut String,
    artists: &mut Vec<TrackArtistDto>,
    cover_url: &mut Option<String>,
) {
    if let Some(t) = &local.title {
        *title = t.clone();
    }
    if let Some(a) = &local.artists {
        apply_local_artists(artists, a);
    }
    if let Some(cover) = local.cover_url.as_deref().and_then(local_cover_from) {
        *cover_url = Some(cover);
    }
}

fn apply_album_fields(
    st: &SpoofState,
    base: &str,
    title: &mut String,
    artists: &mut Vec<TrackArtistDto>,
    year: &mut Option<i32>,
    cover_url: &mut Option<String>,
) {
    if !st.local.disabled.contains(&format!("album:{base}"))
        && let Some(patch) = st.remote.albums.get(base)
    {
        apply_album_patch_to(patch, title, artists, year, cover_url);
    }
    if let Some(local) = st.local.albums.get(base) {
        apply_local_album_to(local, title, artists, cover_url);
    }
    for artist in artists.iter_mut() {
        patch_artist_name(st, artist);
    }
}

pub fn apply_album_dto(dto: &mut SimpleAlbumDto) {
    let st = state().read();
    if !st.enabled || st.lite {
        return;
    }
    let base = base_id(&dto.id);
    apply_album_fields(
        &st,
        &base,
        &mut dto.title,
        &mut dto.artists,
        &mut dto.year,
        &mut dto.cover_url,
    );
}

pub fn apply_album_details_dto(dto: &mut AlbumDetailsDto) {
    let st = state().read();
    if !st.enabled || st.lite {
        return;
    }
    let base = base_id(&dto.id);
    apply_album_fields(
        &st,
        &base,
        &mut dto.title,
        &mut dto.artists,
        &mut dto.year,
        &mut dto.cover_url,
    );
}

fn apply_artist_fields(
    st: &SpoofState,
    base: &str,
    name: &mut String,
    cover_url: &mut Option<String>,
) {
    if !st.local.disabled.contains(&format!("artist:{base}"))
        && let Some(patch) = st.remote.artists.get(base)
    {
        if let Some(n) = patch.name.clone().or_else(|| patch.title.clone()) {
            *name = n;
        }
        if let Some(cover) = patch.cover_source().and_then(cover_from) {
            *cover_url = Some(cover);
        }
    }
    if let Some(local) = st.local.artists.get(base) {
        if let Some(n) = &local.title {
            *name = n.clone();
        }
        if let Some(cover) = local.cover_url.as_deref().and_then(local_cover_from) {
            *cover_url = Some(cover);
        }
    }
}

pub fn apply_artist_dto(dto: &mut SimpleArtistDto) {
    let st = state().read();
    if !st.enabled || st.lite {
        return;
    }
    let base = base_id(&dto.id);
    apply_artist_fields(&st, &base, &mut dto.name, &mut dto.cover_url);
}

pub fn apply_artist_details_dto(dto: &mut crate::api::models::ArtistDetailsDto) {
    let st = state().read();
    if !st.enabled || st.lite {
        return;
    }
    let base = base_id(&dto.id);
    apply_artist_fields(&st, &base, &mut dto.name, &mut dto.cover_url);
}

/// Spoofed album volumes as track-id lists (local manual first, then
/// remote). `None` keeps the native catalog volumes.
pub fn album_volumes(album_id: &str) -> Option<Vec<Vec<String>>> {
    let st = state().read();
    if !st.enabled || st.lite {
        return None;
    }
    let base = base_id(album_id);
    if let Some(local) = st.local.albums.get(&base)
        && let Some(volumes) = &local.volumes
    {
        return Some(volumes.clone());
    }
    if st.local.disabled.contains(&format!("album:{base}")) {
        return None;
    }
    st.remote.albums.get(&base).and_then(|p| {
        p.volumes.as_ref().map(|volumes| {
            volumes
                .iter()
                .map(|v| {
                    v.iter()
                        .map(|r| value_id(&r.id))
                        .filter(|id| !id.is_empty())
                        .collect()
                })
                .collect()
        })
    })
}

/// Album patch artists + the replace-in-volumes flag, for propagating
/// spoofed album artists onto volume tracks (plugin
/// `replaceArtistsInAlbumVolumes`).
pub fn album_volume_artists(album_id: &str) -> Option<Vec<TrackArtistDto>> {
    let st = state().read();
    if !st.enabled || st.lite {
        return None;
    }
    let base = base_id(album_id);
    if let Some(local) = st.local.albums.get(&base)
        && let Some(artists) = &local.artists
    {
        return Some(
            artists
                .iter()
                .map(|a| TrackArtistDto {
                    id: a.id.clone(),
                    name: a.name.clone(),
                })
                .collect(),
        );
    }
    if st.local.disabled.contains(&format!("album:{base}")) {
        return None;
    }
    let patch = st.remote.albums.get(&base)?;
    if patch
        .meta
        .as_ref()
        .and_then(|m| m.replace_artists_in_album_volumes)
        != Some(true)
    {
        return None;
    }
    patch
        .artists
        .as_ref()
        .map(|artists| artists.iter().map(ArtistRef::to_dto).collect())
}

/// Artist page insertions: `(tracks, albums)` of `(release_id, index)`;
/// index -1 appends at the end.
pub type InsertionList = Vec<(String, i64)>;

/// Insertion position for a recorded index: negative appends at the end,
/// anything past the current length clamps to the end. Shared by the
/// artist-page DTO and the artist queue builder so both weave insertions
/// in at the same place.
pub fn insert_pos(index: i64, len: usize) -> usize {
    if index >= 0 {
        (index as usize).min(len)
    } else {
        len
    }
}

pub fn artist_insertions(artist_id: &str) -> (InsertionList, InsertionList) {
    let st = state().read();
    if !st.enabled || st.lite {
        return (Vec::new(), Vec::new());
    }
    let base = base_id(artist_id);
    if st.local.disabled.contains(&format!("artist:{base}")) {
        return (Vec::new(), Vec::new());
    }
    let Some(ins) = st.remote.insertions.get(&base) else {
        return (Vec::new(), Vec::new());
    };
    let map = |list: &[Insertion]| {
        list.iter()
            .map(|i| (value_id(&i.release_id), i.index.unwrap_or(-1)))
            .filter(|(id, _)| !id.is_empty())
            .collect::<Vec<_>>()
    };
    (map(&ins.tracks), map(&ins.albums))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::{SimpleTrackDto, TrackArtistDto};

    /// The spoof state is a process-wide singleton; tests must not race it.
    static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Guard that restores the default state on drop, so a test's SAMPLE
    /// remote list cannot leak into other tests in the same process.
    struct TestGuard {
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    impl Drop for TestGuard {
        fn drop(&mut self) {
            *state().write() = SpoofState::default();
        }
    }

    fn lock() -> TestGuard {
        TestGuard {
            _guard: TEST_LOCK.lock().expect("test lock poisoned"),
        }
    }

    fn reset(enabled: bool, lite: bool, local: LocalSpoofs) {
        let mut st = state().write();
        st.enabled = enabled;
        st.lite = lite;
        st.local = local;
        st.remote = parse_remote_list(SAMPLE).expect("parse sample");
    }

    const SAMPLE: &str = r#"{
      "sources": [{
        "tracks": {
          "111": {"title": "Clean Title", "artists": [{"id": 7, "name": "Real Artist"}],
                  "coverUri": "avatars.yandex.net/x/%%", "durationMs": 1000},
          "222": {"title": "Storage Only"},
          "777": {"__fckCensor": {"replaceArtistsInAlbumVolumes": true}}
        },
        "albums": {
          "900": {"title": "Album X", "coverUri": "avatars.yandex.net/a/%%",
                  "volumes": [[{"id": 111}, {"id": 222}]],
                  "__fckCensor": {"replaceArtistsInAlbumVolumes": true},
                  "artists": [{"id": 7, "name": "Real Artist"}]}
        },
        "artistsInsertions": {
          "7": {"tracks": [{"releaseId": "111", "index": 0}]}
        },
        "tracksStorages": [{
          "urlTemplate": "cdn.example.com/tracks/%%",
          "trackIds": [{"id": 222, "durationMs": 42000}, 333],
          "tracks": {"444": 555, "666": {"url": "https://elsewhere.example/x.mp3", "durationMs": 64000}}
        }]
      }]
    }"#;

    fn track_dto(id: &str) -> SimpleTrackDto {
        SimpleTrackDto {
            id: id.to_string(),
            title: "Censored ***".to_string(),
            version: None,
            artists: vec![TrackArtistDto {
                id: "7".to_string(),
                name: "Wrong Name".to_string(),
            }],
            album: Some("Some Album".to_string()),
            album_id: Some("900".to_string()),
            duration_ms: 10,
            cover_url: Some("https://orig.example/c.jpg".to_string()),
            is_liked: false,
            is_disliked: false,
            is_spoofed: false,
        }
    }

    #[test]
    fn remote_patch_and_storage_resolution() {
        let merged = parse_remote_list(SAMPLE).expect("parse");
        // trackIds template with bare id appended
        assert_eq!(
            merged.audio_url("222").as_deref(),
            Some("https://cdn.example.com/tracks/222")
        );
        assert_eq!(
            merged.audio_url("333").as_deref(),
            Some("https://cdn.example.com/tracks/333")
        );
        // tracks map numeric -> template with the replacement id
        assert_eq!(
            merged.audio_url("444").as_deref(),
            Some("https://cdn.example.com/tracks/555")
        );
        // tracks map absolute URL kept as-is
        assert_eq!(
            merged.audio_url("666").as_deref(),
            Some("https://elsewhere.example/x.mp3")
        );
        assert_eq!(merged.audio_url("111"), None);
        assert_eq!(merged.durations.get("222"), Some(&42000));
        assert_eq!(merged.durations.get("666"), Some(&64000));
    }

    #[test]
    fn apply_track_patch_covers_title_artists_cover_duration() {
        let _guard = lock();
        reset(true, false, LocalSpoofs::default());

        let mut dto = track_dto("111");
        apply_track_dto(&mut dto);
        assert_eq!(dto.title, "Clean Title");
        assert_eq!(dto.artists[0].name, "Real Artist");
        assert_eq!(dto.artists[0].id, "7");
        assert_eq!(
            dto.cover_url.as_deref(),
            Some("https://avatars.yandex.net/x/600x600")
        );
        assert_eq!(dto.duration_ms, 1000);
        assert!(dto.is_spoofed);

        // Storage duration overrides track duration.
        let mut dto2 = track_dto("222");
        dto2.album_id = None;
        dto2.cover_url = None;
        apply_track_dto(&mut dto2);
        assert_eq!(dto2.title, "Storage Only");
        assert_eq!(dto2.duration_ms, 42000);
        // No albums on the fetched track: the owning album comes from the
        // spoof-volume reverse index, bringing its cover (and album_id).
        assert_eq!(dto2.album_id.as_deref(), Some("900"));
        assert_eq!(
            dto2.cover_url.as_deref(),
            Some("https://avatars.yandex.net/a/600x600")
        );

        // Storage duration applies even without any metadata patch.
        let mut dto3 = track_dto("666");
        dto3.album_id = None;
        apply_track_dto(&mut dto3);
        assert_eq!(dto3.duration_ms, 64000);
    }

    #[test]
    fn album_cover_inherited_and_local_wins_and_disabled_blocks_remote() {
        let _guard = lock();
        reset(
            true,
            false,
            LocalSpoofs {
                tracks: HashMap::from([(
                    "111".to_string(),
                    LocalEntitySpoof {
                        title: Some("Mine".to_string()),
                        duration_ms: Some(777),
                        ..Default::default()
                    },
                )]),
                disabled: HashSet::from(["track:222".to_string()]),
                ..Default::default()
            },
        );

        // Local title wins over remote; remote cover still applies
        // (field-level merge, unlike the plugin's source-level short-circuit).
        let mut dto = track_dto("111");
        apply_track_dto(&mut dto);
        assert_eq!(dto.title, "Mine");
        // The replacement file's probed length wins over catalog/storage.
        assert_eq!(dto.duration_ms, 777);
        assert!(dto.cover_url.unwrap().contains("avatars.yandex.net/x/"));

        // Disabled: remote title ignored, original kept.
        let mut dto2 = track_dto("222");
        dto2.album_id = None;
        apply_track_dto(&mut dto2);
        assert_eq!(dto2.title, "Censored ***");
        // ...and remote audio is off too.
        assert_eq!(audio_url("222"), None);
        assert_eq!(
            audio_url("333").as_deref(),
            Some("https://cdn.example.com/tracks/333")
        );

        // Album volumes + replace-artists flag + insertions parse through.
        assert_eq!(
            album_volumes("900"),
            Some(vec![vec!["111".to_string(), "222".to_string()]])
        );
        let artists = album_volume_artists("900").expect("flag on");
        assert_eq!(artists[0].name, "Real Artist");
        // Album cover source resolves for spoof-volume callers.
        assert_eq!(
            album_cover_source("900").as_deref(),
            Some("avatars.yandex.net/a/%%")
        );
        assert_eq!(
            album_cover_url("900", "600x600").as_deref(),
            Some("https://avatars.yandex.net/a/600x600")
        );
        assert_eq!(album_cover_source("404"), None);

        let (tracks, _) = artist_insertions("7");
        assert_eq!(tracks, vec![("111".to_string(), 0)]);
    }

    #[test]
    fn lite_mode_skips_metadata_but_keeps_audio() {
        let _guard = lock();
        reset(true, true, LocalSpoofs::default());

        let mut dto = track_dto("111");
        apply_track_dto(&mut dto);
        assert_eq!(dto.title, "Censored ***");
        assert!(!dto.is_spoofed);
        // ...but a track with only an audio replacement is still marked.
        let mut audio_only = track_dto("222");
        apply_track_dto(&mut audio_only);
        assert!(audio_only.is_spoofed);
        assert_eq!(
            audio_url("222").as_deref(),
            Some("https://cdn.example.com/tracks/222")
        );
        assert_eq!(album_volumes("900"), None);
    }

    #[test]
    fn has_audio_replacement_covers_only_audio() {
        let _guard = lock();
        reset(
            true,
            false,
            LocalSpoofs {
                disabled: HashSet::from(["track:222".to_string()]),
                ..Default::default()
            },
        );
        assert!(!has_audio_replacement("111")); // metadata patch only
        assert!(has_audio_replacement("333")); // storage audio only
        assert!(!has_audio_replacement("222")); // opted out of the remote layer
        assert!(!has_audio_replacement("999")); // nothing

        reset(true, true, LocalSpoofs::default());
        assert!(!has_audio_replacement("111")); // lite: metadata never counts
        assert!(has_audio_replacement("333")); // lite: audio still counts
    }

    #[test]
    fn meta_only_patch_does_not_mark_spoofed() {
        let _guard = lock();
        reset(true, false, LocalSpoofs::default());
        let mut dto = track_dto("777");
        apply_track_dto(&mut dto);
        assert!(!dto.is_spoofed);
        assert!(!has_auto("track", "777"));
    }

    #[test]
    fn http_replacement_urls_are_rejected() {
        let merged = parse_remote_list(
            r#"{"sources":[{"tracksStorages":[{"urlTemplate":"http://cdn.example.com/tracks/%%","trackIds":[555],"tracks":{"666":"http://evil.example/x.mp3","777":"https://ok.example/y.mp3"}}]}]}"#,
        )
        .expect("parse");
        assert_eq!(merged.audio_url("555"), None);
        assert_eq!(merged.audio_url("666"), None);
        assert_eq!(
            merged.audio_url("777").as_deref(),
            Some("https://ok.example/y.mp3")
        );

        // A manual http audio URL is rejected too.
        let _guard = lock();
        reset(
            true,
            false,
            LocalSpoofs {
                tracks: HashMap::from([(
                    "111".to_string(),
                    LocalEntitySpoof {
                        audio_url: Some("http://127.0.0.1/x.mp3".to_string()),
                        ..Default::default()
                    },
                )]),
                ..Default::default()
            },
        );
        assert_eq!(audio_url("111"), None);
    }

    #[test]
    fn remote_covers_must_stay_on_yandex_avatar_hosts() {
        let merged = parse_remote_list(
            r#"{"sources":[
              {"tracks":{"1":{"title":"x","coverUri":"avatars.yandex.net/a/%%"},
                          "2":{"title":"y","coverUri":"evil.example/a/%%"},
                          "3":{"title":"z","coverUri":"avatars.yandex.net@evil.example/a/%%"}}}
            ]}"#,
        )
        .expect("parse");
        let _guard = lock();
        *state().write() = SpoofState {
            enabled: true,
            lite: false,
            remote: merged,
            local: LocalSpoofs::default(),
        };
        assert_eq!(
            patched_cover("1", "600x600").as_deref(),
            Some("https://avatars.yandex.net/a/600x600")
        );
        assert_eq!(patched_cover("2", "600x600"), None);
        assert_eq!(patched_cover("3", "600x600"), None);
    }

    #[test]
    fn private_host_replacement_audio_is_rejected() {
        let merged = parse_remote_list(
            r#"{"sources":[{"tracksStorages":[{"tracks":{
              "1":"https://192.168.1.10/a.mp3",
              "2":"https://localhost/a.mp3",
              "3":"https://cdn.example.net/a.mp3"
            }}]}]}"#,
        )
        .expect("parse");
        assert_eq!(merged.audio_url("1"), None);
        assert_eq!(merged.audio_url("2"), None);
        assert_eq!(
            merged.audio_url("3").as_deref(),
            Some("https://cdn.example.net/a.mp3")
        );
    }

    #[test]
    fn probe_reads_wav_duration() {
        // 0.5 s of 16-bit mono silence at 8000 Hz, built in-memory.
        let sample_rate = 8000u32;
        let samples = sample_rate / 2;
        let data_size = samples * 2;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_size).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_size.to_le_bytes());
        bytes.resize(bytes.len() + data_size as usize, 0);

        let dir = std::env::temp_dir().join(format!("yayma-probe-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("probe.wav");
        std::fs::write(&path, &bytes).unwrap();

        let ms = probe_audio_duration_ms(&path).expect("wav duration probed");
        assert!((450..=550).contains(&ms), "got {ms} ms");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn codec_guesses() {
        assert_eq!(codec_for_url("https://cdn.example.com/tracks/222"), "mp3");
        assert_eq!(codec_for_url("https://x.example/a.flac"), "flac");
        assert_eq!(codec_for_name("song.M4A"), "aac");
    }
}
