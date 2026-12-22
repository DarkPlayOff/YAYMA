//! Track downloads: catalog streaming, FLAC extraction, metadata tagging,
//! offline cache placement and file-destination batches.
//!
//! Moved out of the bridge layer: `api/content` only forwards method calls
//! into this module.

use crate::app::AppContext;
use crate::error::AppError;
use crate::model::{SimpleTrackDto, TrackArtistDto};
use crate::storage::cache::HttpCache;
use crate::util::flac::extract_native_flac;
use foldhash::HashMapExt;
use std::sync::{Arc, OnceLock};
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
        tokio::fs::create_dir_all(parent).await?;
    }
    let mut file = tokio::fs::File::create(part_path).await?;
    while let Some(chunk) = response.chunk().await? {
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    Ok(())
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
        .ok_or_else(|| AppError::IoError("Could not find download directory".into()))
}

fn sanitize_path_component(value: &str, fallback: &str) -> String {
    crate::storage::cache::safe_filename_component(value, fallback)
}

async fn starts_with_flac_magic(path: &std::path::Path) -> Result<bool, AppError> {
    use tokio::io::AsyncReadExt;
    let mut file = tokio::fs::File::open(path).await?;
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
            tokio::fs::remove_file(dest).await?;
        }
        if tokio::fs::rename(source, dest).await.is_ok() {
            return Ok(());
        }
    }
    tokio::fs::copy(source, dest).await?;
    Ok(())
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
            tokio::fs::copy(p, &part_path).await?;
        }
        None => {
            let url =
                url.ok_or_else(|| AppError::ApiError("missing catalog download url".to_string()))?;
            let response =
                crate::http::send_with_retry(|| api.client_for_url(url).get(url)).await?;
            stream_response_to_file(response, &part_path).await?;
        }
    }
    tokio::fs::rename(&part_path, dest_path).await?;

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
    let (liked, disliked) = ctx.audio.state.read().await.liked.snapshot();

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
            let orig_cover_url = crate::model::cover_ref(&track, "orig");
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
            .ok_or_else(|| AppError::ApiError("missing catalog download url".to_string()))?;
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
                ctx.send_event(crate::model::AppEvent::TrackDownloadStarted {
                    track_id: track_id.clone(),
                });
                let result =
                    download_track_to_destination(&ctx, track_id.clone(), destination).await;
                match &result {
                    Ok(_) => {
                        ctx.send_event(crate::model::AppEvent::TrackDownloadFinished { track_id })
                    }
                    Err(error) => ctx.send_event(crate::model::AppEvent::TrackDownloadFailed {
                        track_id,
                        error: error.to_string(),
                    }),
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
    ctx.core.track_cache.delete_track(&track_id).await?;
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
