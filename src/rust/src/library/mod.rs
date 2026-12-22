//! Library domain logic shared by the bridge adapters and background workers.
//!
//! Everything here works with typed `AppError` results and the neutral models
//! from `crate::model`; the `api/library` module only exposes thin methods.

pub mod liked_stream;
pub mod likes;
pub mod playlists;
pub mod tracks;

pub use liked_stream::run_liked_tracks_stream;
pub use likes::{
    DISLIKED_TRACKS_KEY, get_disliked_tracks, is_track_disliked, is_track_liked, toggle_dislike,
    toggle_like,
};
pub use playlists::{
    add_liked_album, add_liked_artist, add_track_to_playlist, create_playlist, delete_playlist,
    get_liked_albums, get_liked_artists, get_playlists, get_playlists_containing_track,
    move_track_in_playlist, remove_liked_album, remove_liked_artist, remove_track_from_playlist,
    rename_playlist, set_playlist_visibility, upload_user_track,
};
pub use tracks::{build_track_dtos, build_track_dtos_from_server_tracks, track_dto_matches_query};
