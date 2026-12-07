use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use nexus_common::NexusError;
use serde_json::json;

/// Wraps [`NexusError`] so handlers can use `?` and return JSON errors:
/// `{ "error": { "code": "unavailable", "id": "HD-2001", "message": "..." } }`.
/// `code` is the kind of error, for programs; `id` is the one people look up.
#[derive(Debug)]
pub struct ApiError(pub NexusError);

pub type ApiResult<T> = Result<T, ApiError>;

impl<E: Into<NexusError>> From<E> for ApiError {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let e = &self.0;
        let status = match e {
            NexusError::NotFound(_) => StatusCode::NOT_FOUND,
            NexusError::InvalidInput(_) | NexusError::PathRejected(_) => StatusCode::BAD_REQUEST,
            NexusError::Conflict(_) => StatusCode::CONFLICT,
            NexusError::PermissionDenied(_) => StatusCode::FORBIDDEN,
            NexusError::Unauthorized => StatusCode::UNAUTHORIZED,
            NexusError::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            NexusError::InsufficientStorage(_) => StatusCode::INSUFFICIENT_STORAGE,
            NexusError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            NexusError::PeerUnreachable(_) => StatusCode::BAD_GATEWAY,
            NexusError::Io(io) => match io.kind() {
                std::io::ErrorKind::NotFound => StatusCode::NOT_FOUND,
                std::io::ErrorKind::PermissionDenied => StatusCode::FORBIDDEN,
                std::io::ErrorKind::AlreadyExists => StatusCode::CONFLICT,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            },
            NexusError::Database(_) | NexusError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        match e {
            // Expected on some computers or for some files: not a fault in
            // HearthDrive. A picture that cannot be read or a computer without
            // ffmpeg is asked about again with every look, so it is only
            // noted; a full disk is worth a warning. Another device out of
            // reach is not logged.
            NexusError::PeerUnreachable(_) => {}
            NexusError::Unavailable(_) => tracing::info!(error = %e, id = %e.id(), "request not possible"),
            NexusError::InsufficientStorage(_) => tracing::warn!(error = %e, id = %e.id(), "request not possible"),
            _ if status.is_server_error() => tracing::error!(error = %e, id = %e.id(), "request failed"),
            _ => {}
        }
        let message = match e {
            NexusError::Io(io) if io.kind() == std::io::ErrorKind::PermissionDenied => {
                "Windows denied access to this item".to_string()
            }
            NexusError::Io(io) if io.kind() == std::io::ErrorKind::NotFound => {
                "The item no longer exists on disk".to_string()
            }
            NexusError::Io(io) if io.kind() == std::io::ErrorKind::AlreadyExists => {
                "An item with this name is already there".to_string()
            }
            other => other.to_string(),
        };
        (status, Json(json!({ "error": { "code": e.code(), "id": e.id(), "message": message } }))).into_response()
    }
}
