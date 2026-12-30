//! Catalog browsing domain logic: search, track/album/artist/playlist
//! details and the wave station catalog.
//!
//! The `api::content` module only forwards bridge methods here.

use crate::app::AppContext;
use crate::error::AppError;
use crate::library::{build_track_dtos_from_server_tracks, track_dto_matches_query};
use crate::model::{
    AlbumDetailsDto, ArtistDetailsDto, PlaylistDetailsDto, SearchResultsDto, SimpleAlbumDto,
    SimpleArtistDto, SimplePlaylistDto, SimpleTrackDto, StationCategoryDto, StationItemDto,
    TrackDetailsDto, format_cover,
};
use foldhash::HashMapExt;
use futures::StreamExt;
use std::collections::HashMap;
use yandex_music::model::playlist::PlaylistTracks;

async fn liked_snapshot(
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

/// Searches tracks, albums, artists and playlists in one request.
pub async fn search(ctx: &AppContext, query: String) -> Result<SearchResultsDto, AppError> {
    let (liked, disliked) = liked_snapshot(ctx).await;
    let results = ctx
        .core
        .api
        .search(&query)
        .await
        .inspect_err(|e| tracing::warn!(error = ?e, "search_failed"))?;

    Ok(SearchResultsDto {
        tracks: map_results!(results.tracks, |t| {
            SimpleTrackDto::from_yandex_owned(t, &liked, &disliked)
        }),
        albums: map_results!(results.albums, SimpleAlbumDto::from_yandex),
        artists: map_results!(results.artists, SimpleArtistDto::from_yandex),
        playlists: map_results!(results.playlists, SimplePlaylistDto::from_yandex),
    })
}

/// Extended metadata for the track details dialog.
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
        .ok_or_else(|| AppError::NotFound(format!("Track {track_id}")))?;
    Ok(TrackDetailsDto::from_yandex(track))
}

/// Album page with the spoofed volume layout applied when the remote/manual
/// list supplies one.
pub async fn get_album_details(
    ctx: &AppContext,
    album_id: u32,
) -> Result<AlbumDetailsDto, AppError> {
    let (liked, disliked) = liked_snapshot(ctx).await;
    let album = ctx
        .core
        .api
        .fetch_album_with_tracks(album_id)
        .await
        .inspect_err(|e| tracing::warn!(error = ?e, "album_details_fetch_failed"))?;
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
                    d.album_id = Some(album_id);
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

    Ok(dto)
}

/// Artist page: one page of popular tracks plus (on the first page) albums.
pub async fn get_artist_details(
    ctx: &AppContext,
    artist_id: String,
    page: u32,
    page_size: u32,
) -> Result<ArtistDetailsDto, AppError> {
    let (liked, disliked) = liked_snapshot(ctx).await;
    let (artist_res, tracks_res, listeners_res) = tokio::join!(
        ctx.core.api.fetch_artist(artist_id.clone()),
        ctx.core
            .api
            .fetch_artist_tracks_paginated(artist_id.clone(), page, page_size),
        ctx.core
            .api
            .fetch_artist_monthly_listeners(artist_id.clone())
    );

    let mut artist = artist_res
        .inspect_err(|e| tracing::warn!(error = ?e, "artist_details_fetch_failed"))
        .map_err(AppError::from)?;
    let (tracks, pager) = tracks_res
        .inspect_err(|e| tracing::warn!(error = ?e, "artist_tracks_fetch_failed"))
        .map_err(AppError::from)?;

    let mapped_tracks = tracks
        .into_iter()
        .map(|t| SimpleTrackDto::from_yandex_owned(t, &liked, &disliked))
        .collect();

    // Albums are only needed for the first page; subsequent pages just append tracks.
    let albums = if page == 0 {
        match ctx
            .core
            .api
            .fetch_artist_albums(artist_id.clone(), 0, page_size)
            .await
        {
            Ok(albums) => albums
                .into_iter()
                .map(SimpleAlbumDto::from_yandex)
                .collect(),
            Err(e) => {
                tracing::warn!(error = ?e, "artist_albums_fetch_failed");
                Vec::new()
            }
        }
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
        insert_missing_artist_content(ctx, &artist_id, &liked, &disliked, &mut dto).await;
    }

    Ok(dto)
}

async fn insert_missing_artist_content(
    ctx: &AppContext,
    artist_id: &str,
    liked: &foldhash::HashSet<String>,
    disliked: &foldhash::HashSet<String>,
    dto: &mut ArtistDetailsDto,
) {
    let (ins_tracks, ins_albums) = crate::spoof::artist_insertions(artist_id);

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
                let d = SimpleTrackDto::from_yandex_owned(t, liked, disliked);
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
        // Fetch concurrently, then insert in recorded order below.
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

/// Playlist page: full track list in server order, optionally filtered by
/// the same lowercase matcher as the liked-tracks stream.
pub async fn get_playlist_details(
    ctx: &AppContext,
    uid: i64,
    kind: u32,
    query: Option<String>,
) -> Result<PlaylistDetailsDto, AppError> {
    let mut playlist = if uid > 0 {
        ctx.core
            .api
            .fetch_playlist_for_owner(uid as u64, kind)
            .await
    } else {
        ctx.core.api.fetch_playlist(kind).await
    }
        .inspect_err(|e| tracing::warn!(error = ?e, "playlist_details_fetch_failed"))?;
    let tracks_enum = playlist
        .tracks
        .take()
        .unwrap_or_else(|| PlaylistTracks::Full(vec![]));
    // Server order is preserved: ids are taken in payload order, DTOs are
    // built by the unified helper (DB metadata + fetch_tracks(50) top-up +
    // LikedCache snapshot — same source as liked_tracks_stream).
    let tracks_vec = crate::util::track::fetch_full_tracks(&ctx.core.api, tracks_enum).await;
    let mut mapped_tracks = build_track_dtos_from_server_tracks(ctx, tracks_vec).await;

    // Same lowercase-contains title/artists/album filter as the liked stream.
    if let Some(q) = query
        .as_ref()
        .filter(|q| !q.trim().is_empty())
        .map(|q| q.to_lowercase())
    {
        mapped_tracks.retain(|d| track_dto_matches_query(d, &q));
    }

    let mut dto = PlaylistDetailsDto::from_yandex(playlist);
    dto.tracks = mapped_tracks;
    Ok(dto)
}

/// All rotor stations grouped into UI sections ("Моя волна" first).
pub async fn fetch_wave_stations(ctx: &AppContext) -> Result<Vec<StationCategoryDto>, AppError> {
    let stations = ctx.core.api.fetch_stations().await?;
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
    Ok(cats)
}
