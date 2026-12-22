use crate::api::models::{
    AlbumDetailsDto, AppError, ArtistDetailsDto, LyricsProviderSettingDto, LyricsResultDto,
    PlaylistDetailsDto, SearchResultsDto, SimpleAlbumDto, SimpleArtistDto, SimplePlaylistDto,
    SimpleTrackDto, StationCategoryDto, StationItemDto, TrackArtistDto, TrackDetailsDto,
    format_cover,
};
use crate::app::AppContext;
use crate::lyrics::{
    LyricsQuery, ParsedLine, ProviderId, fetch_from_provider, has_word_sync, lrc, timeline,
    to_lines_dto,
};
use crate::storage::cache::HttpCache;
use crate::util::flac::extract_native_flac;
use foldhash::HashMapExt;
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::Mutex;

const MAX_CONCURRENT_DOWNLOADS: usize = 3;
static BULK_DOWNLOAD_QUEUE: OnceLock<Mutex<()>> = OnceLock::new();
static TRACK_DOWNLOAD_LOCKS: OnceLock<Mutex<foldhash::HashMap<String, Arc<Mutex<()>>>>> =
    OnceLock::new();

fn track_download_locks() -> &'static Mutex<foldhash::HashMap<String, Arc<Mutex<()>>>> {
    TRACK_DOWNLOAD_LOCKS.get_or_init(|| Mutex::new(foldhash::HashMap::new()))
}

/// Stream a download response to `part_path` without buffering the whole
/// track in RAM (FLAC tracks are tens of MB).
async fn stream_response_to_file(
    mut response: reqwest::Response,
    part_path: &std::path::Path,
) -> Result<(), AppError> {
    use tokio::io::AsyncWriteExt;
    if let Some(parent) = part_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| AppError::Unknown(e.to_string()))?;
    }
    let mut file = tokio::fs::File::create(part_path)
        .await
        .map_err(|e| AppError::Unknown(e.to_string()))?;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| AppError::Unknown(e.to_string()))?
    {
        file.write_all(&chunk)
            .await
            .map_err(|e| AppError::Unknown(e.to_string()))?;
    }
    file.flush()
        .await
        .map_err(|e| AppError::Unknown(e.to_string()))?;
    Ok(())
}

async fn get_liked_snapshot(
    ctx: &AppContext,
) -> (foldhash::HashSet<String>, foldhash::HashSet<String>) {
    ctx.audio.state.read().await.liked.snapshot()
}

macro_rules! map_results {
    ($opt:expr, $f:expr) => {
        $opt.map(|l| l.results.into_iter().map($f).collect())
            .unwrap_or_default()
    };
}

pub async fn search(ctx: &AppContext, query: String) -> Option<SearchResultsDto> {
    let (liked, disliked) = get_liked_snapshot(ctx).await;
    let results = ctx
        .core
        .api
        .search(&query)
        .await
        // Collapsed to `None` below, but a network/auth failure must not look
        // like "nothing found" in the log.
        .inspect_err(|e| tracing::warn!(error = ?e, "search_failed"))
        .ok()?;

    Some(SearchResultsDto {
        tracks: map_results!(results.tracks, |t| {
            SimpleTrackDto::from_yandex_owned(t, &liked, &disliked)
        }),
        albums: map_results!(results.albums, SimpleAlbumDto::from_yandex),
        artists: map_results!(results.artists, SimpleArtistDto::from_yandex),
        playlists: map_results!(results.playlists, SimplePlaylistDto::from_yandex),
    })
}

pub async fn set_download_path(ctx: &AppContext, path: String) -> Result<(), AppError> {
    ctx.core.db.lock().await.save_download_path(&path).await?;
    Ok(())
}

pub async fn get_download_path(ctx: &AppContext) -> Result<Option<String>, AppError> {
    ctx.core.db.lock().await.load_download_path().await
}

enum DownloadDestination {
    Cache,
    Files {
        directory: std::path::PathBuf,
        prefix: String,
    },
}

#[derive(Clone)]
enum DownloadBatchTarget {
    Cache,
    Files {
        directory: std::path::PathBuf,
        width: usize,
    },
}

impl DownloadBatchTarget {
    fn destination(&self, index: usize) -> DownloadDestination {
        match self {
            Self::Cache => DownloadDestination::Cache,
            Self::Files { directory, width } => DownloadDestination::Files {
                directory: directory.clone(),
                prefix: format!("{:0width$} - ", index + 1, width = width),
            },
        }
    }
}

async fn get_download_directory(ctx: &AppContext) -> Result<std::path::PathBuf, AppError> {
    ctx.core
        .db
        .lock()
        .await
        .load_download_path()
        .await
        .ok()
        .flatten()
        .map(std::path::PathBuf::from)
        .or_else(|| {
            directories::UserDirs::new().and_then(|u| u.download_dir().map(|p| p.to_path_buf()))
        })
        .ok_or_else(|| AppError::Unknown("Could not find download directory".into()))
}

fn sanitize_path_component(value: &str, fallback: &str) -> String {
    crate::storage::cache::safe_filename_component(value, fallback)
}

async fn starts_with_flac_magic(path: &std::path::Path) -> Result<bool, AppError> {
    use tokio::io::AsyncReadExt;
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| AppError::Unknown(e.to_string()))?;
    let mut magic = [0u8; 4];
    let mut filled = 0;
    while filled < magic.len() {
        let n = file
            .read(&mut magic[filled..])
            .await
            .map_err(|e| AppError::Unknown(e.to_string()))?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled == magic.len() && &magic == b"fLaC")
}

/// Places `source` at `dest` without buffering the file in memory. `move_source`
/// renames when both are on the same volume (temp download next to dest);
/// otherwise copies.
async fn place_download_file(
    source: &std::path::Path,
    dest: &std::path::Path,
    move_source: bool,
) -> Result<(), AppError> {
    if move_source {
        if tokio::fs::try_exists(dest).await.unwrap_or(false) {
            tokio::fs::remove_file(dest)
                .await
                .map_err(|e| AppError::Unknown(e.to_string()))?;
        }
        if tokio::fs::rename(source, dest).await.is_ok() {
            return Ok(());
        }
    }
    tokio::fs::copy(source, dest)
        .await
        .map(|_| ())
        .map_err(|e| AppError::Unknown(e.to_string()))
}

/// Finalizes a downloaded/selected file into `dest`, extracting Native FLAC
/// from an MP4 container when needed. Keeps everything as paths so multi-tens-
/// of-MB tracks never sit in a Vec.
async fn finalize_download_file(
    track_id: &str,
    source: &std::path::Path,
    dest: &std::path::Path,
    ext: &str,
    move_source: bool,
) -> Result<(), AppError> {
    let needs_extraction = ext == "flac" && !starts_with_flac_magic(source).await?;
    if needs_extraction {
        let temp_path = dest.with_extension("m4a_tmp");
        let input_path = source.to_string_lossy().into_owned();
        let output_path = temp_path.to_string_lossy().into_owned();
        let extraction_result =
            tokio::task::spawn_blocking(move || extract_native_flac(&input_path, &output_path))
                .await
                .map_err(|e| AppError::Unknown(e.to_string()))?;

        match extraction_result {
            Ok(()) => {
                if let Err(e) = place_download_file(&temp_path, dest, true).await {
                    let _ = tokio::fs::remove_file(&temp_path).await;
                    return Err(e);
                }
            }
            Err(e) => {
                tracing::error!(track_id = %track_id, error = %e, "extract_native_flac_failed");
                let _ = tokio::fs::remove_file(&temp_path).await;
                place_download_file(source, dest, move_source).await?;
            }
        }
    } else {
        place_download_file(source, dest, move_source).await?;
    }
    Ok(())
}

/// Minimal DTO for a download whose catalog row is gone but whose local
/// FckCensor spoof file exists: naming/tagging below only needs
/// title/artists/duration/cover, all taken from the manual spoof itself.
fn local_fallback_dto(
    track_id: &str,
    liked: &foldhash::HashSet<String>,
    disliked: &foldhash::HashSet<String>,
) -> SimpleTrackDto {
    let local = crate::spoof::local_spoof("track", track_id).unwrap_or_default();
    let base = crate::spoof::base_id(track_id);
    SimpleTrackDto {
        id: track_id.to_string(),
        title: local.title.clone().unwrap_or_else(|| track_id.to_string()),
        version: None,
        artists: local
            .artists
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|a| TrackArtistDto {
                id: a.id,
                name: a.name,
            })
            .collect(),
        album: None,
        album_id: None,
        duration_ms: local.duration_ms.unwrap_or(0) as u32,
        cover_url: crate::spoof::patched_cover(track_id, "orig"),
        is_liked: liked.contains(&base),
        is_disliked: disliked.contains(&base),
        is_spoofed: true,
    }
}

/// Extension for a destination file downloaded from a local spoof: the
/// file's own extension when it is a known audio one, otherwise mapped
/// from its codec guess.
fn local_download_ext(path: &std::path::Path) -> String {
    let raw_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match raw_ext.as_str() {
        "flac" | "mp3" | "m4a" | "ogg" | "wav" => raw_ext,
        _ => match crate::spoof::codec_for_path(path).as_str() {
            "flac" => "flac".to_string(),
            "aac" => "m4a".to_string(),
            "ogg" => "ogg".to_string(),
            _ => "mp3".to_string(),
        },
    }
}

/// Writes a track into the offline cache: deduplicates parallel downloads
/// of the same track and never exposes a partially written file (write to
/// `.part`, then atomically rename). A local spoof file is copied;
/// catalog audio is streamed. Returns the destination path.
async fn write_download_cache(
    ctx: &AppContext,
    track_id: &str,
    dest_path: &std::path::Path,
    local_path: Option<&std::path::Path>,
    url: Option<&str>,
    cover_url: Option<String>,
) -> Result<String, AppError> {
    let api = &ctx.core.api;
    let guard = {
        let mut locks = track_download_locks().lock().await;
        locks
            .entry(track_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    };
    let _permit = guard.lock().await;

    // Another task may have finished while we waited for the lock.
    if dest_path.exists()
        && let Ok(meta) = tokio::fs::metadata(dest_path).await
        && meta.len() > 0
    {
        return Ok(dest_path.to_string_lossy().into_owned());
    }

    let part_path = dest_path.with_extension(format!(
        "{}.part",
        dest_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("bin")
    ));
    match local_path {
        Some(p) => {
            tokio::fs::copy(p, &part_path)
                .await
                .map_err(|e| AppError::Unknown(e.to_string()))?;
        }
        None => {
            let url =
                url.ok_or_else(|| AppError::Unknown("missing catalog download url".to_string()))?;
            let response =
                crate::http::send_with_retry(|| api.client_for_url(url).get(url)).await?;
            stream_response_to_file(response, &part_path).await?;
        }
    }
    tokio::fs::rename(&part_path, dest_path)
        .await
        .map_err(|e| AppError::Unknown(e.to_string()))?;

    if let Some(mut cover_url) = cover_url {
        if cover_url.starts_with("//") {
            cover_url.insert_str(0, "https:");
        }
        if let Ok(http_path) = ctx.core.http_cache.get_file(&cover_url).await {
            let _ = ctx
                .core
                .track_cache
                .save_cover(&cover_url, &http_path)
                .await;
        }
    }
    Ok(dest_path.to_string_lossy().into_owned())
}

async fn download_track_to_destination(
    ctx: &AppContext,
    track_id: String,
    destination: DownloadDestination,
) -> Result<String, AppError> {
    let api = &ctx.core.api;
    let (liked, disliked) = get_liked_snapshot(ctx).await;

    // Manual FckCensor audio spoof: the picked local file *is* the audio,
    // so a catalog failure must not block the download, and the file's own
    // extension (not the catalog codec) names the destination.
    let local_path = crate::spoof::local_audio_path(&track_id);

    let fetched = api.fetch_tracks(vec![track_id.clone()]).await;
    let track = match fetched {
        Ok(tracks) => tracks.into_iter().next(),
        Err(e) if local_path.is_none() => return Err(e.into()),
        Err(_) => None,
    };

    // Downloaded files are kept forever, so embed the highest-quality cover
    // available rather than whatever fixed preset display DTOs use. A
    // spoofed cover wins over the censored original at the same quality;
    // the DTO's album-inherited spoofed cover is the last fallback.
    let dto = match track {
        Some(track) => {
            let orig_cover_url = crate::api::models::cover_ref(&track, "orig");
            let patched_cover = crate::spoof::patched_cover(&track_id, "orig");
            let mut dto = SimpleTrackDto::from_yandex_owned(track, &liked, &disliked);
            let inherited_cover = dto.cover_url.take();
            dto.cover_url = patched_cover.or(orig_cover_url).or(inherited_cover);
            dto
        }
        None => {
            if local_path.is_none() {
                return Err(AppError::NotFound(format!("Track {}", track_id)));
            }
            local_fallback_dto(&track_id, &liked, &disliked)
        }
    };

    let (url, ext): (Option<String>, String) = match &local_path {
        Some(p) => (None, local_download_ext(p)),
        None => {
            let (url, codec) = api.fetch_track_url_for_download(track_id.clone()).await?;
            let ext = if codec.contains("flac") {
                "flac"
            } else if codec.contains("aac") {
                "m4a"
            } else {
                "mp3"
            }
            .to_string();
            (Some(url), ext)
        }
    };

    let to_cache = matches!(&destination, DownloadDestination::Cache);
    let dest_path = match destination {
        DownloadDestination::Cache => {
            let mut dir = ctx.core.track_cache.get_cache_dir().to_path_buf();
            let safe_id = sanitize_path_component(&track_id, "invalid");
            dir.push(format!("{}.{}", safe_id, ext));
            dir
        }
        DownloadDestination::Files { directory, prefix } => {
            let artist_name = dto
                .artists
                .first()
                .map(|a| a.name.as_str())
                .unwrap_or("Unknown Artist");
            let safe_base_name = sanitize_path_component(
                &format!("{} - {}", artist_name, dto.title),
                "Unknown Track",
            );

            let mut dir = directory;
            dir.push(format!("{}{}.{}", prefix, safe_base_name, ext));
            dir
        }
    };

    if to_cache {
        return write_download_cache(
            ctx,
            &track_id,
            &dest_path,
            local_path.as_deref(),
            url.as_deref(),
            dto.cover_url.clone(),
        )
        .await;
    }

    let (source_path, move_source) = if let Some(p) = &local_path {
        // Manual FckCensor audio spoof: the picked local file *is* the audio.
        (p.clone(), false)
    } else {
        // File downloads: stream to tmp and finalize from the path.
        let tmp_path = dest_path.with_extension("download_tmp");
        let url = url
            .as_deref()
            .ok_or_else(|| AppError::Unknown("missing catalog download url".to_string()))?;
        let response = crate::http::send_with_retry(|| api.client_for_url(url).get(url)).await?;
        if let Err(e) = stream_response_to_file(response, &tmp_path).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(e);
        }
        (tmp_path, true)
    };

    let finalize_result =
        finalize_download_file(&track_id, &source_path, &dest_path, &ext, move_source).await;
    if move_source {
        let _ = tokio::fs::remove_file(&source_path).await;
    }
    finalize_result?;

    let cache = ctx.core.http_cache.clone();
    // A tag failure must not fail the download, but the file lands without
    // metadata, so the user should be able to find out why from the log.
    if let Err(e) = embed_metadata(&dest_path, dto, cache).await {
        tracing::warn!(path = %dest_path.display(), error = ?e, "embed_metadata_failed");
    }
    Ok(dest_path.to_string_lossy().into_owned())
}

async fn download_tracks_with_target(
    ctx: &AppContext,
    track_ids: Vec<String>,
    target: DownloadBatchTarget,
) -> Vec<(usize, Result<String, AppError>)> {
    use futures::stream::{self, StreamExt};

    stream::iter(track_ids.into_iter().enumerate())
        .map(|(index, track_id)| {
            let ctx = ctx.clone();
            let destination = target.destination(index);
            async move {
                ctx.send_event(crate::api::simple::AppEvent::TrackDownloadStarted(
                    track_id.clone(),
                ));
                let result =
                    download_track_to_destination(&ctx, track_id.clone(), destination).await;
                match &result {
                    Ok(_) => ctx.send_event(crate::api::simple::AppEvent::TrackDownloadFinished(
                        track_id,
                    )),
                    Err(error) => {
                        ctx.send_event(crate::api::simple::AppEvent::TrackDownloadFailed(
                            track_id,
                            error.to_string(),
                        ))
                    }
                }
                (index, result)
            }
        })
        .buffer_unordered(MAX_CONCURRENT_DOWNLOADS)
        .collect()
        .await
}

pub async fn download_tracks(
    ctx: &AppContext,
    track_ids: Vec<String>,
    to_cache: bool,
    collection_name: Option<String>,
) -> Result<Vec<String>, AppError> {
    if track_ids.is_empty() {
        return Ok(Vec::new());
    }

    // Serialize independent bulk jobs so a second playlist download cannot
    // compete with the first one for bandwidth. Individual files remain
    // limited by MAX_CONCURRENT_DOWNLOADS inside the job.
    let _bulk_guard = BULK_DOWNLOAD_QUEUE
        .get_or_init(|| Mutex::new(()))
        .lock()
        .await;

    let target = if to_cache {
        DownloadBatchTarget::Cache
    } else {
        let mut directory = get_download_directory(ctx).await?;
        if let Some(collection_name) = collection_name {
            directory.push(sanitize_path_component(
                &collection_name,
                "Downloaded Collection",
            ));
            tokio::fs::create_dir_all(&directory).await?;
        }
        DownloadBatchTarget::Files {
            directory,
            width: track_ids.len().to_string().len(),
        }
    };

    let mut results = download_tracks_with_target(ctx, track_ids, target).await;
    results.sort_by_key(|(index, _)| *index);

    let mut paths = Vec::with_capacity(results.len());
    let mut first_error = None;
    for (_, result) in results {
        match result {
            Ok(path) => paths.push(path),
            Err(error) if first_error.is_none() => first_error = Some(error),
            Err(_) => {}
        }
    }

    first_error.map_or(Ok(paths), Err)
}

pub async fn delete_downloaded_track(ctx: &AppContext, track_id: String) -> Result<(), AppError> {
    ctx.core
        .track_cache
        .delete_track(&track_id)
        .await
        .map_err(|e| AppError::Unknown(e.to_string()))?;
    Ok(())
}

/// Deletes every given download in one call, ignoring per-track failures so a
/// single bad file cannot stop the batch. Returns how many were actually
/// deleted.
pub async fn delete_downloaded_tracks(ctx: &AppContext, track_ids: Vec<String>) -> u32 {
    let mut deleted = 0;
    for track_id in track_ids {
        if ctx.core.track_cache.delete_track(&track_id).await.is_ok() {
            deleted += 1;
        }
    }
    deleted
}

pub async fn get_downloaded_track_ids(ctx: &AppContext) -> Vec<String> {
    ctx.core.track_cache.get_all_track_ids().await
}

async fn embed_metadata(
    path: &std::path::Path,
    dto: SimpleTrackDto,
    cache: Arc<HttpCache>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use lofty::config::{ParseOptions, WriteOptions};
    use lofty::file::TaggedFileExt;
    use lofty::picture::{MimeType, Picture, PictureType};
    use lofty::probe::Probe;
    use lofty::tag::{Accessor, Tag, TagExt};

    let path_buf = path.to_path_buf();
    let title = dto.title;
    let album = dto.album;
    let artists = {
        let mut s = String::new();
        for (i, artist) in dto.artists.into_iter().enumerate() {
            if i > 0 {
                s.push_str(", ");
            }
            s.push_str(&artist.name);
        }
        s
    };

    let cover_bytes = if let Some(mut url) = dto.cover_url {
        if url.starts_with("//") {
            url.insert_str(0, "https:");
        }
        if let Ok(path) = cache.get_file(&url).await {
            tokio::fs::read(path).await.ok()
        } else {
            None
        }
    } else {
        None
    };

    tokio::task::spawn_blocking(move || {
        let mut tagged_file = Probe::open(&path_buf)?
            .options(ParseOptions::new().read_properties(false))
            .read()?;

        tagged_file.clear();
        let primary_tag_type = tagged_file.primary_tag_type();
        tagged_file.insert_tag(Tag::new(primary_tag_type));
        let tag = tagged_file
            .primary_tag_mut()
            .expect("the primary tag was just inserted");

        tag.set_title(title);
        tag.set_artist(artists);
        if let Some(album) = album {
            tag.set_album(album);
        }

        if let Some(bytes) = cover_bytes {
            tag.push_picture(
                Picture::unchecked(bytes)
                    .mime_type(MimeType::Jpeg)
                    .pic_type(PictureType::CoverFront)
                    .build(),
            );
        }

        let _ = tag.save_to_path(&path_buf, WriteOptions::default());
        Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
    })
    .await??;

    Ok(())
}

pub async fn get_track_details(
    ctx: &AppContext,
    track_id: String,
) -> Result<TrackDetailsDto, AppError> {
    let track = ctx
        .core
        .api
        .fetch_tracks(vec![track_id.clone()])
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::NotFound(format!("Track {}", track_id)))?;
    Ok(TrackDetailsDto::from_yandex(track))
}

pub async fn get_album_details(ctx: &AppContext, album_id: u32) -> Option<AlbumDetailsDto> {
    let (liked, disliked) = get_liked_snapshot(ctx).await;
    let album = ctx
        .core
        .api
        .fetch_album_with_tracks(album_id)
        .await
        // `None` reaches Dart as "not found"; log why it really failed.
        .inspect_err(|e| tracing::warn!(error = ?e, "album_details_fetch_failed"))
        .ok()?;
    let mut dto = AlbumDetailsDto::from_yandex(album, &liked, &disliked);

    // FckCensor: spoofed volumes replace the catalog track list — this is
    // how tracks deleted from the album (but still fetchable by id) return.
    // Any missing id keeps the native volumes, mirroring the plugin.
    if let Some(volumes) = crate::spoof::album_volumes(&album_id.to_string()) {
        let flat_ids: Vec<String> = volumes.iter().flatten().cloned().collect();
        if !flat_ids.is_empty()
            && let Ok(fetched) = ctx.core.api.fetch_tracks(flat_ids.clone()).await
        {
            let mut by_id: HashMap<String, SimpleTrackDto> = HashMap::new();
            for t in fetched {
                let mut d = SimpleTrackDto::from_yandex_owned(t, &liked, &disliked);
                if d.album_id.is_none() {
                    d.album_id = Some(album_id.to_string());
                }
                // Restored tracks often carry no cover of their own; the
                // album patch cover is the one the album page shows.
                if d.cover_url.is_none() {
                    d.cover_url = crate::spoof::album_cover_url(&album_id.to_string(), "600x600");
                }
                by_id.insert(crate::spoof::base_id(&d.id), d);
            }
            let mut tracks: Vec<SimpleTrackDto> = Vec::with_capacity(flat_ids.len());
            let mut complete = true;
            for volume in &volumes {
                for id in volume {
                    match by_id.get(&crate::spoof::base_id(id)) {
                        Some(d) => tracks.push(d.clone()),
                        None => {
                            complete = false;
                            break;
                        }
                    }
                }
                if !complete {
                    break;
                }
            }
            if complete {
                if let Some(artists) = crate::spoof::album_volume_artists(&album_id.to_string()) {
                    for t in &mut tracks {
                        t.artists = artists.clone();
                    }
                }
                dto.tracks = tracks;
            }
        }
    }

    Some(dto)
}

pub async fn get_artist_details(
    ctx: &AppContext,
    artist_id: String,
    page: u32,
    page_size: u32,
) -> Option<ArtistDetailsDto> {
    let (liked, disliked) = get_liked_snapshot(ctx).await;
    let (artist_res, tracks_res, listeners_res) = tokio::join!(
        ctx.core.api.fetch_artist(artist_id.clone()),
        ctx.core
            .api
            .fetch_artist_tracks_paginated(artist_id.clone(), page, page_size),
        ctx.core.api.fetch_artist_monthly_listeners(artist_id.clone())
    );

    let (mut artist, (tracks, pager)) = (
        artist_res
            .inspect_err(|e| tracing::warn!(error = ?e, "artist_details_fetch_failed"))
            .ok()?,
        tracks_res
            .inspect_err(|e| tracing::warn!(error = ?e, "artist_tracks_fetch_failed"))
            .ok()?,
    );

    let mapped_tracks = tracks
        .into_iter()
        .map(|t| SimpleTrackDto::from_yandex_owned(t, &liked, &disliked))
        .collect();

    // Albums are only needed for the first page; subsequent pages just append tracks.
    let albums = if page == 0 {
        ctx.core
            .api
            .fetch_artist_albums(artist_id.clone(), 0, page_size)
            .await
            .map(|albums| {
                albums
                    .into_iter()
                    .map(SimpleAlbumDto::from_yandex)
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let mut dto = ArtistDetailsDto {
        id: artist_id.clone(),
        name: artist.name.take().unwrap_or_default(),
        cover_url: format_cover(artist.cover.and_then(|mut c| c.uri.take()), "600x600"),
        tracks: mapped_tracks,
        total_tracks: pager.total,
        albums,
        likes_count: artist.likes_count,
        monthly_listeners: listeners_res.ok().flatten(),
    };
    crate::spoof::apply_artist_details_dto(&mut dto);

    // FckCensor insertions: releases the catalog no longer lists under this
    // artist (re-uploads, removed albums) woven into the first page at
    // their recorded positions.
    if page == 0 {
        let (ins_tracks, ins_albums) = crate::spoof::artist_insertions(&artist_id);
        if !ins_tracks.is_empty() {
            let present: std::collections::HashSet<String> = dto
                .tracks
                .iter()
                .map(|t| crate::spoof::base_id(&t.id))
                .collect();
            let missing: Vec<String> = ins_tracks
                .iter()
                .map(|(id, _)| id.clone())
                .filter(|id| !present.contains(&crate::spoof::base_id(id)))
                .collect();
            if !missing.is_empty()
                && let Ok(fetched) = ctx.core.api.fetch_tracks(missing).await
            {
                let mut by_id: HashMap<String, SimpleTrackDto> = HashMap::new();
                for t in fetched {
                    let d = SimpleTrackDto::from_yandex_owned(t, &liked, &disliked);
                    by_id.insert(crate::spoof::base_id(&d.id), d);
                }
                for (id, index) in &ins_tracks {
                    if let Some(d) = by_id.remove(&crate::spoof::base_id(id)) {
                        let pos = crate::spoof::insert_pos(*index, dto.tracks.len());
                        dto.tracks.insert(pos, d);
                    }
                }
            }
        }
        if !ins_albums.is_empty() {
            let present: std::collections::HashSet<String> = dto
                .albums
                .iter()
                .map(|a| crate::spoof::base_id(&a.id))
                .collect();
            // Fetch concurrently (buffer_unordered, like the metadata
            // top-up in library.rs), then insert in recorded order below.
            let targets: Vec<(usize, u32)> = ins_albums
                .iter()
                .enumerate()
                .filter_map(|(i, (id, _))| {
                    if present.contains(&crate::spoof::base_id(id)) {
                        None
                    } else {
                        id.parse::<u32>().ok().map(|album_num| (i, album_num))
                    }
                })
                .collect();
            if !targets.is_empty() {
                let api = ctx.core.api.clone();
                let fetched: Vec<(usize, Option<SimpleAlbumDto>)> = futures::stream::iter(targets)
                    .map(|(i, album_num)| {
                        let api = api.clone();
                        async move {
                            let dto = api
                                .fetch_album_with_tracks(album_num)
                                .await
                                .ok()
                                .map(SimpleAlbumDto::from_yandex);
                            (i, dto)
                        }
                    })
                    .buffer_unordered(4)
                    .collect()
                    .await;
                let mut by_idx: HashMap<usize, SimpleAlbumDto> = fetched
                    .into_iter()
                    .filter_map(|(i, dto)| dto.map(|dto| (i, dto)))
                    .collect();
                for (i, (_, index)) in ins_albums.iter().enumerate() {
                    if let Some(album_dto) = by_idx.remove(&i) {
                        let pos = crate::spoof::insert_pos(*index, dto.albums.len());
                        dto.albums.insert(pos, album_dto);
                    }
                }
            }
        }
    }

    Some(dto)
}

pub async fn get_playlist_details(
    ctx: &AppContext,
    _uid: i64,
    kind: u32,
    query: Option<String>,
) -> Option<PlaylistDetailsDto> {
    let mut playlist = ctx
        .core
        .api
        .fetch_playlist(kind)
        .await
        // `None` reaches Dart as "not found"; log why it really failed.
        .inspect_err(|e| tracing::warn!(error = ?e, "playlist_details_fetch_failed"))
        .ok()?;
    let tracks_enum = playlist
        .tracks
        .take()
        .unwrap_or_else(|| yandex_music::model::playlist::PlaylistTracks::Full(vec![]));
    // Server order is preserved: ids are taken in payload order, DTOs are
    // built by the unified helper (DB metadata + fetch_tracks(50) top-up +
    // LikedCache snapshot — same source as liked_tracks_stream).
    let tracks_vec = crate::util::track::fetch_full_tracks(&ctx.core.api, tracks_enum).await;
    let mut mapped_tracks =
        crate::api::library::build_track_dtos_from_server_tracks(ctx, tracks_vec).await;

    // Same lowercase-contains title/artists/album filter as the liked stream.
    if let Some(q) = query
        .as_ref()
        .filter(|q| !q.trim().is_empty())
        .map(|q| q.to_lowercase())
    {
        mapped_tracks.retain(|d| crate::api::library::track_dto_matches_query(d, &q));
    }

    let mut dto = PlaylistDetailsDto::from_yandex(playlist);
    dto.tracks = mapped_tracks;
    Some(dto)
}

pub async fn fetch_wave_stations(ctx: &AppContext) -> Vec<StationCategoryDto> {
    let stations = ctx.core.api.fetch_stations().await.unwrap_or_default();
    let mut grouped: foldhash::HashMap<String, Vec<StationItemDto>> = foldhash::HashMap::new();

    for rotor in stations {
        let station = rotor.station;
        let mut item_type = station.id.item_type;
        let seed = format!("{}:{}", item_type, station.id.tag);

        let cat_key = if item_type == "mix" {
            "Моя волна".to_string()
        } else {
            std::mem::take(&mut item_type)
        };

        grouped.entry(cat_key).or_default().push(StationItemDto {
            label: station.name,
            seed,
        });
    }

    let mut cats: Vec<StationCategoryDto> = grouped
        .into_iter()
        .map(|(k, mut v)| {
            let title = if k == "Моя волна" {
                k
            } else {
                let mut chars = k.chars();
                chars.next().map_or(String::new(), |f| {
                    f.to_uppercase().collect::<String>() + chars.as_str()
                })
            };
            v.sort_by(|a, b| a.label.cmp(&b.label));
            StationCategoryDto { title, items: v }
        })
        .collect();

    cats.sort_by(|a, b| match (a.title.as_str(), b.title.as_str()) {
        ("Моя волна", _) => std::cmp::Ordering::Less,
        (_, "Моя волна") => std::cmp::Ordering::Greater,
        (a_str, b_str) => a_str.cmp(b_str),
    });
    cats
}

// ---- Lyrics ----

const ENABLED_KEY: &str = "lyrics_provider_enabled";

/// Hard ceiling on a single provider's lookup, so one slow/hanging source
/// can't stall the whole fallback chain (and the "Текст отсутствует" (no lyrics) empty
/// state in the UI) indefinitely.
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(10);

/// Providers that can return word-level (karaoke) timing, derived from
/// `ProviderId::supports_word_sync` so adding a provider only ever needs to
/// update that one place.
fn word_sync_batch() -> Vec<ProviderId> {
    ProviderId::ALL
        .into_iter()
        .filter(ProviderId::supports_word_sync)
        .collect()
}

async fn resolve_enabled(ctx: &AppContext) -> HashMap<String, bool> {
    ctx.core
        .db
        .lock()
        .await
        .load_setting::<HashMap<String, bool>>(ENABLED_KEY)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn is_enabled(enabled: &HashMap<String, bool>, provider: ProviderId) -> bool {
    // Yandex Music is the primary source and can't be turned off — if every
    // alternative source is disabled (or fails), it's the guaranteed
    // fallback for lyrics.
    if provider == ProviderId::Yandex {
        return true;
    }
    enabled.get(provider.key()).copied().unwrap_or(true)
}

fn warn_provider_timeout(ctx: &AppContext, provider: ProviderId) {
    ctx.send_event(crate::api::simple::AppEvent::Notification(
        "Текст песни".to_string(),
        format!(
            "Источник «{}» не ответил вовремя, пробуем следующий",
            provider.display_name()
        ),
    ));
}

/// Outcome of one provider lookup: lines when found, or `failed` when the
/// provider could not be reached/understood (as opposed to "no lyrics").
#[flutter_rust_bridge::frb(ignore)]
#[derive(Default)]
struct ProviderFetch {
    lines: Option<Vec<ParsedLine>>,
    failed: bool,
}

/// `provider_name` of the transient-failure sentinel returned by [`get_lyrics`].
/// The Dart cache checks for it to retry after a TTL instead of pinning
/// "no lyrics"; genuine no-lyrics/instrumental results are `None`.
const LYRICS_LOOKUP_FAILED_PROVIDER: &str = "";

async fn fetch_provider(
    ctx: &AppContext,
    provider: ProviderId,
    track_id: &str,
    query: Option<&LyricsQuery>,
) -> ProviderFetch {
    if provider == ProviderId::Yandex {
        let raw = ctx
            .core
            .api
            .fetch_lyrics(
                track_id.to_string(),
                yandex_music::model::info::lyrics::LyricsFormat::LRC,
            )
            .await;
        // `Ok(None)` is a track without lyrics; an error is a failed request,
        // and the next provider gets its turn either way.
        let raw = match raw {
            Ok(Some(raw)) => raw,
            Ok(None) => return ProviderFetch::default(),
            Err(error) => {
                tracing::debug!(track_id, %error, "yandex_lyrics_failed");
                return ProviderFetch {
                    lines: None,
                    failed: true,
                };
            }
        };
        let lines = lrc::parse(&raw);
        return ProviderFetch {
            lines: (!lines.is_empty()).then_some(lines),
            failed: false,
        };
    }
    let Some(query) = query else {
        return ProviderFetch::default();
    };
    match fetch_from_provider(provider, query).await {
        Ok(lines) => ProviderFetch {
            lines,
            failed: false,
        },
        Err(()) => ProviderFetch {
            lines: None,
            failed: true,
        },
    }
}

async fn fetch_provider_timed(
    ctx: &AppContext,
    provider: ProviderId,
    track_id: &str,
    query: Option<&LyricsQuery>,
) -> (Option<(ProviderId, Vec<ParsedLine>)>, bool) {
    match tokio::time::timeout(
        PROVIDER_TIMEOUT,
        fetch_provider(ctx, provider, track_id, query),
    )
    .await
    {
        Ok(outcome) => (outcome.lines.map(|lines| (provider, lines)), outcome.failed),
        Err(_) => {
            warn_provider_timeout(ctx, provider);
            (None, true)
        }
    }
}

/// Result of racing a provider batch: `word_sync` is set as soon as a
/// word-synced result lands (the winner); `first_any` is the earliest
/// response regardless of sync quality, kept as a fallback so a caller that
/// rejects the word-sync miss doesn't need to re-query the same providers.
struct BatchResult {
    word_sync: Option<(ProviderId, Vec<ParsedLine>)>,
    first_any: Option<(ProviderId, Vec<ParsedLine>)>,
    failed: bool,
}

/// Races every provider in `batch` concurrently, returning as soon as the
/// first word-synced result lands (the rest are dropped/cancelled at that
/// point). If the whole batch drains with no word-synced result, the
/// earliest response of any kind is still returned via `first_any`.
async fn race_batch(
    ctx: &AppContext,
    track_id: &str,
    query: Option<&LyricsQuery>,
    batch: &[ProviderId],
) -> BatchResult {
    let mut pending: FuturesUnordered<_> = batch
        .iter()
        .map(|&provider| fetch_provider_timed(ctx, provider, track_id, query))
        .collect();

    let mut first_any: Option<(ProviderId, Vec<ParsedLine>)> = None;
    let mut failed = false;

    while let Some((result, provider_failed)) = pending.next().await {
        failed |= provider_failed;
        let Some((provider, lines)) = result else {
            continue;
        };
        if has_word_sync(&lines) {
            // Winner: the rest of `pending` is dropped here, cancelling
            // whatever's still in flight instead of waiting on it.
            return BatchResult {
                word_sync: Some((provider, lines)),
                first_any,
                failed,
            };
        }
        if first_any.is_none() {
            first_any = Some((provider, lines));
        }
    }

    BatchResult {
        word_sync: None,
        first_any,
        failed,
    }
}

async fn build_query(ctx: &AppContext, track_id: &str) -> (Option<LyricsQuery>, bool) {
    let fetch = ctx.core.api.fetch_tracks(vec![track_id.to_string()]);
    let tracks = match tokio::time::timeout(PROVIDER_TIMEOUT, fetch).await {
        Err(_) => {
            tracing::debug!(track_id, "lyrics_track_metadata_timeout");
            return (None, true);
        }
        Ok(Err(error)) => {
            tracing::debug!(track_id, %error, "lyrics_track_metadata_failed");
            return (None, true);
        }
        Ok(Ok(tracks)) => tracks,
    };
    let Some(track) = tracks.into_iter().next() else {
        return (None, false);
    };

    (
        Some(LyricsQuery {
            title: track.title.clone().unwrap_or_default(),
            artist: track
                .artists
                .iter()
                .filter_map(|a| a.name.clone())
                .collect::<Vec<_>>()
                .join(", "),
            duration: track.duration.map(|d| d.as_secs() as i32).unwrap_or(-1),
            album: track.albums.first().and_then(|a| a.title.clone()),
        }),
        false,
    )
}

/// Fetches lyrics for a track: races the word-sync-capable providers first
/// (currently BetterLyrics, LrcMux and LrcLib — first one to
/// actually return word timing wins, no waiting on the others). If none of
/// them has word sync, tries Yandex directly as the guaranteed primary
/// source; only if Yandex also has nothing does it fall back to whichever
/// line-sync response arrived first from that same group. Providers the user
/// disabled in settings are skipped entirely.
///
/// `None` means every provider answered "no lyrics" (or the track is
/// instrumental). A transient transport/provider failure returns an empty
/// result whose `provider_name` is [`LYRICS_LOOKUP_FAILED_PROVIDER`], so Dart
/// can retry after its TTL instead of caching "no lyrics" forever.
pub async fn get_lyrics(ctx: &AppContext, track_id: String) -> Option<LyricsResultDto> {
    let (query, query_failed) = build_query(ctx, &track_id).await;
    // `duration` is whole seconds, -1 when the API did not report it.
    let track_duration_ms = query
        .as_ref()
        .map(|q| q.duration)
        .filter(|duration| *duration >= 0)
        .map(|duration| i64::from(duration) * 1000);
    let enabled = resolve_enabled(ctx).await;

    let word_sync: Vec<ProviderId> = word_sync_batch()
        .into_iter()
        .filter(|&p| is_enabled(&enabled, p))
        .collect();

    let batch_result = race_batch(ctx, &track_id, query.as_ref(), &word_sync).await;
    if let Some((provider, lines)) = batch_result.word_sync {
        return Some(to_result(provider, lines, track_duration_ms));
    }

    let (yandex_result, yandex_failed) =
        fetch_provider_timed(ctx, ProviderId::Yandex, &track_id, query.as_ref()).await;
    if let Some((provider, lines)) = yandex_result {
        return Some(to_result(provider, lines, track_duration_ms));
    }

    if let Some((provider, lines)) = batch_result.first_any {
        return Some(to_result(provider, lines, track_duration_ms));
    }

    if query_failed || batch_result.failed || yandex_failed {
        tracing::debug!(track_id = %track_id, "lyrics_lookup_failed");
        return lyrics_lookup_failed_result();
    }
    None
}

fn lyrics_lookup_failed_result() -> Option<LyricsResultDto> {
    Some(LyricsResultDto {
        timeline: Vec::new(),
        provider_name: LYRICS_LOOKUP_FAILED_PROVIDER.to_string(),
    })
}

fn to_result(
    provider: ProviderId,
    lines: Vec<ParsedLine>,
    track_duration_ms: Option<i64>,
) -> LyricsResultDto {
    LyricsResultDto {
        timeline: timeline::build_timeline(to_lines_dto(lines), track_duration_ms),
        provider_name: provider.display_name().to_string(),
    }
}

pub async fn get_lyrics_provider_settings(ctx: &AppContext) -> Vec<LyricsProviderSettingDto> {
    let enabled = resolve_enabled(ctx).await;

    ProviderId::ALL
        .into_iter()
        // Yandex is always on and not user-toggleable, so it's not listed.
        .filter(|&p| p != ProviderId::Yandex)
        .map(|p| LyricsProviderSettingDto {
            id: p.key().to_string(),
            name: p.display_name().to_string(),
            enabled: is_enabled(&enabled, p),
        })
        .collect()
}

pub async fn set_lyrics_provider_enabled(
    ctx: &AppContext,
    id: String,
    is_enabled_flag: bool,
) -> Result<(), AppError> {
    let Some(provider) = ProviderId::from_key(&id) else {
        return Err(AppError::NotFound(format!("Unknown lyrics provider: {id}")));
    };
    if provider == ProviderId::Yandex && !is_enabled_flag {
        return Err(AppError::Unknown(
            "Источник «Яндекс Музыка» нельзя отключить".to_string(),
        ));
    }
    let mut enabled = resolve_enabled(ctx).await;
    enabled.insert(id, is_enabled_flag);
    ctx.core
        .db
        .lock()
        .await
        .save_setting(ENABLED_KEY, &enabled)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn yandex_is_always_enabled_regardless_of_settings() {
        let mut settings = HashMap::new();
        settings.insert(ProviderId::Yandex.key().to_string(), false);
        assert!(is_enabled(&settings, ProviderId::Yandex));
    }

    #[test]
    fn other_providers_default_enabled_when_unset() {
        let settings = HashMap::new();
        assert!(is_enabled(&settings, ProviderId::LrcLib));
    }

    #[test]
    fn other_providers_respect_explicit_disable() {
        let mut settings = HashMap::new();
        settings.insert(ProviderId::LrcLib.key().to_string(), false);
        assert!(!is_enabled(&settings, ProviderId::LrcLib));
    }

    #[test]
    fn word_sync_batch_only_contains_word_sync_capable_providers() {
        for provider in word_sync_batch() {
            assert!(provider.supports_word_sync());
        }
    }

    #[test]
    fn word_sync_batch_plus_yandex_cover_every_provider_exactly_once() {
        let mut seen: Vec<ProviderId> = word_sync_batch();
        seen.push(ProviderId::Yandex);

        let seen_set: HashSet<ProviderId> = seen.iter().copied().collect();
        assert_eq!(
            seen.len(),
            seen_set.len(),
            "no provider should appear twice"
        );
        assert_eq!(seen_set, ProviderId::ALL.into_iter().collect());
    }

    #[test]
    fn lyrics_failure_is_distinguishable_from_no_lyrics() {
        // Genuine no-lyrics/instrumental stays None (cached as "no lyrics").
        assert!(missing_lyrics_result(false).is_none());
        // Transient failure returns the sentinel with empty provider name so
        // Dart records a retry TTL.
        let failed = missing_lyrics_result(true).expect("failure sentinel");
        assert!(failed.provider_name.is_empty());
        assert!(failed.timeline.is_empty());
    }

    fn missing_lyrics_result(failed: bool) -> Option<LyricsResultDto> {
        if failed {
            lyrics_lookup_failed_result()
        } else {
            None
        }
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "yayma-content-{tag}-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[tokio::test]
    async fn finalize_download_file_places_files_without_buffering_whole_file() {
        let dir = temp_dir("finalize");

        // Non-fLaC content with a flac extension fails extraction and falls
        // back to the original file, still via paths (copy from local source).
        let source = dir.join("source.flac");
        let dest = dir.join("dest.flac");
        std::fs::write(&source, b"not a flac container").expect("write source");
        finalize_download_file("1", &source, &dest, "flac", false)
            .await
            .expect("fallback place");
        assert_eq!(
            std::fs::read(&dest).expect("read dest"),
            b"not a flac container"
        );

        // Remote temp download is moved/renamed into place and cleaned up.
        let tmp = dir.join("download_tmp");
        let dest2 = dir.join("track.mp3");
        std::fs::write(&tmp, b"mp3bytes").expect("write tmp");
        finalize_download_file("2", &tmp, &dest2, "mp3", true)
            .await
            .expect("move temp");
        assert_eq!(std::fs::read(&dest2).expect("read dest2"), b"mp3bytes");
        assert!(!tmp.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
