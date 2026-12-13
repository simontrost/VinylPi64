use super::error::ApiError;
use axum::{
    extract::Request,
    http::{Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

pub(super) async fn security(request: Request, next: Next) -> Response {
    let headers = request.headers();
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let name = host.split(':').next().unwrap_or("");
    let configured = std::env::var("VINYLPI_ALLOWED_HOSTS").unwrap_or_default();
    let host_allowed = name == "localhost"
        || name.ends_with(".local")
        || (!name.contains('.') && !name.is_empty())
        || name
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_private() || ip.is_loopback() || ip.is_link_local())
        || configured.split(',').any(|s| s.trim() == host);
    if !host_allowed {
        return ApiError(
            StatusCode::FORBIDDEN,
            "Untrusted Host header; configure VINYLPI_ALLOWED_HOSTS for a reverse proxy".into(),
        )
        .into_response();
    };
    if request.method() != Method::GET && request.method() != Method::HEAD {
        let origin_ok = headers
            .get(header::ORIGIN)
            .and_then(|h| h.to_str().ok())
            .is_none_or(|o| {
                url::Url::parse(o)
                    .is_ok_and(|u| u[url::Position::BeforeHost..url::Position::AfterPort] == *host)
            });
        if !origin_ok
            || headers
                .get("sec-fetch-site")
                .is_some_and(|v| v == "cross-site")
        {
            return ApiError(StatusCode::FORBIDDEN, "Cross-origin mutation denied".into())
                .into_response();
        };
        let upload = ["/api/font", "/api/fallback-image"].contains(&request.uri().path());
        let content = headers
            .get(header::CONTENT_TYPE)
            .and_then(|h| h.to_str().ok())
            .unwrap_or("");
        let gif = request.uri().path().starts_with("/api/live-covers/")
            && request.uri().path().ends_with("/upload")
            && content == "image/gif";
        let allowed = gif
            || content.is_empty()
            || content.starts_with("application/json")
            || upload && content.starts_with("multipart/form-data");
        if !allowed {
            return ApiError(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Expected application/json".into(),
            )
            .into_response();
        };
    }
    let fresh_settings = matches!(request.uri().path(), "/settings.html" | "/api/config");
    let mut response = next.run(request).await;
    if fresh_settings {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-store"),
        );
    }
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    response.headers_mut().insert(
        header::X_FRAME_OPTIONS,
        header::HeaderValue::from_static("SAMEORIGIN"),
    );
    response
}
