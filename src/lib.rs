#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]

use std::fmt;
use std::future::{ready, Ready};
use std::task::{Context, Poll};

use axum::body::Body;
use axum::http::{header, HeaderValue, Method, Request, StatusCode};
use axum::response::Response;
use futures_util::future::Either;
use tower_layer::Layer;
use tower_service::Service;

/// The largest accepted retry delay, in seconds.
pub const MAX_RETRY_AFTER_SECONDS: u32 = 86_400;

/// The largest accepted UTF-8 message length, in bytes.
pub const MAX_MESSAGE_BYTES: usize = 1_024;

/// A maintenance response configuration error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigError {
    /// The retry delay is outside the supported range.
    RetryAfterOutOfRange,
    /// The message is blank or exceeds the supported size.
    InvalidMessage,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RetryAfterOutOfRange => {
                write!(
                    formatter,
                    "retry delay must be 1–{MAX_RETRY_AFTER_SECONDS} seconds"
                )
            }
            Self::InvalidMessage => {
                write!(
                    formatter,
                    "message must be nonblank and at most {MAX_MESSAGE_BYTES} UTF-8 bytes"
                )
            }
        }
    }
}

impl std::error::Error for ConfigError {}

#[derive(Clone, Debug)]
struct MaintenanceResponse {
    retry_after: HeaderValue,
    message: String,
}

impl MaintenanceResponse {
    fn to_http(&self, method: &Method) -> Response {
        let body = if method == Method::HEAD {
            Body::empty()
        } else {
            Body::from(self.message.clone())
        };
        let mut response = Response::new(body);
        *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;

        let headers = response.headers_mut();
        headers.insert(header::RETRY_AFTER, self.retry_after.clone());
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        response
    }
}

/// A Tower layer that can replace every request in its scope with HTTP 503.
#[derive(Clone, Debug)]
pub struct MaintenanceLayer {
    response: Option<MaintenanceResponse>,
}

impl MaintenanceLayer {
    /// Forward requests and readiness to the wrapped service unchanged.
    pub const fn disabled() -> Self {
        Self { response: None }
    }

    /// Return a plain-text maintenance response with a bounded retry delay.
    ///
    /// The delay must be 1 to 86,400 seconds. The message must be nonblank
    /// and must occupy at most 1,024 UTF-8 bytes.
    pub fn enabled(
        retry_after_seconds: u32,
        message: impl Into<String>,
    ) -> Result<Self, ConfigError> {
        if !(1..=MAX_RETRY_AFTER_SECONDS).contains(&retry_after_seconds) {
            return Err(ConfigError::RetryAfterOutOfRange);
        }
        let message = message.into();
        if message.len() > MAX_MESSAGE_BYTES || message.trim().is_empty() {
            return Err(ConfigError::InvalidMessage);
        }
        Ok(Self {
            response: Some(MaintenanceResponse {
                retry_after: HeaderValue::from(retry_after_seconds),
                message,
            }),
        })
    }
}

impl<S> Layer<S> for MaintenanceLayer {
    type Service = MaintenanceService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        MaintenanceService {
            inner,
            response: self.response.clone(),
        }
    }
}

/// The Tower service constructed by [`MaintenanceLayer`].
#[derive(Clone, Debug)]
pub struct MaintenanceService<S> {
    inner: S,
    response: Option<MaintenanceResponse>,
}

impl<S, B> Service<Request<B>> for MaintenanceService<S>
where
    S: Service<Request<B>, Response = Response>,
{
    type Response = Response;
    type Error = S::Error;
    type Future = Either<Ready<Result<Self::Response, Self::Error>>, S::Future>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        match self.response {
            Some(_) => Poll::Ready(Ok(())),
            None => self.inner.poll_ready(context),
        }
    }

    fn call(&mut self, request: Request<B>) -> Self::Future {
        match &self.response {
            Some(response) => Either::Left(ready(Ok(response.to_http(request.method())))),
            None => Either::Right(self.inner.call(request)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use axum::routing::get;
    use axum::Router;
    use tower::ServiceExt;

    #[test]
    fn bounds_retry_delay_and_utf8_message() {
        assert!(matches!(
            MaintenanceLayer::enabled(0, "Maintenance"),
            Err(ConfigError::RetryAfterOutOfRange)
        ));
        assert!(matches!(
            MaintenanceLayer::enabled(MAX_RETRY_AFTER_SECONDS + 1, "Maintenance"),
            Err(ConfigError::RetryAfterOutOfRange)
        ));
        assert!(
            MaintenanceLayer::enabled(MAX_RETRY_AFTER_SECONDS, "a".repeat(MAX_MESSAGE_BYTES))
                .is_ok()
        );
        assert!(matches!(
            MaintenanceLayer::enabled(1, "  "),
            Err(ConfigError::InvalidMessage)
        ));
        assert!(matches!(
            MaintenanceLayer::enabled(1, "é".repeat(MAX_MESSAGE_BYTES)),
            Err(ConfigError::InvalidMessage)
        ));
    }

    #[tokio::test]
    async fn active_layer_returns_503_with_retry_and_no_store() {
        async fn unreachable_handler() -> &'static str {
            panic!("wrapped handler ran during maintenance");
        }

        let app = Router::new()
            .route("/", get(unreachable_handler))
            .layer(MaintenanceLayer::enabled(300, "Try again soon.").unwrap());
        for method in [Method::GET, Method::HEAD] {
            let request = Request::builder()
                .method(&method)
                .uri("/")
                .body(Body::empty())
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();

            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(response.headers()[header::RETRY_AFTER], "300");
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            let body = to_bytes(response.into_body(), MAX_MESSAGE_BYTES)
                .await
                .unwrap();
            if method == Method::HEAD {
                assert!(body.is_empty());
            } else {
                assert_eq!(body, "Try again soon.");
            }
        }
    }

    #[tokio::test]
    async fn disabled_layer_preserves_application_response() {
        let app = Router::new()
            .route("/", get(|| async { "Application response" }))
            .layer(MaintenanceLayer::disabled());
        let response = app.oneshot(Request::new(Body::empty())).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(!response.headers().contains_key(header::RETRY_AFTER));
        let body = to_bytes(response.into_body(), MAX_MESSAGE_BYTES)
            .await
            .unwrap();
        assert_eq!(body, "Application response");
    }
}
