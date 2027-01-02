//! ChronoVM SDK error types.

use std::num::ParseIntError;

use reqwest::StatusCode;

/// ChronoVM SDK errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// HTTP transport error from the underlying reqwest client.
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    /// JSON serialization/deserialization error.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// Non-success HTTP status returned by the API.
    #[error("HTTP {status} from {url}: {body}")]
    Api {
        /// The HTTP status code.
        status: StatusCode,
        /// The request URL.
        url: String,
        /// Response body (truncated).
        body: String,
    },

    /// Missing required field in API response.
    #[error("missing field: {0}")]
    MissingField(String),

    /// Integer parsing error.
    #[error("parse error: {0}")]
    Parse(#[from] ParseIntError),

    /// Environment variable not set.
    #[error("environment variable not set: {0}")]
    Env(String),

    /// Invalid URL format.
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
}

impl Error {
    /// Construct an API error from status, URL, and body.
    pub fn api(status: StatusCode, url: String, body: String) -> Self {
        let truncated = if body.len() > 200 {
            format!("{}...", &body[..200])
        } else {
            body
        };
        Self::Api {
            status,
            url,
            body: truncated,
        }
    }
}