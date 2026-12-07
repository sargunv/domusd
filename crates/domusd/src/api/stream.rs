//! Public live audio streams for LAN speakers, which cannot authenticate; an unguessable
//! per-session token in the path is the only key.

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::header;
use axum::response::IntoResponse;

use super::error::{ApiError, ApiResult};
use crate::runtime::KernelRuntime;

/// `GET /stream/{token}.mp3`: the live Spotify MP3 stream of the current session.
pub async fn serve_spotify_stream(
    State(rt): State<KernelRuntime>,
    Path(name): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let stream = name
        .strip_suffix(".mp3")
        .and_then(|token| rt.dispatcher.spotify().subscribe(token))
        .ok_or_else(|| ApiError::not_found("stream not found"))?;
    Ok((
        [
            (header::CONTENT_TYPE, "audio/mpeg"),
            (header::CACHE_CONTROL, "no-cache, no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        Body::from_stream(stream),
    ))
}
