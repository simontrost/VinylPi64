use super::{App, error::ApiResult};
use axum::{
    extract::{Request, State},
    response::{
        Html, IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
};
use futures_util::StreamExt;
use serde_json::json;
use std::{sync::Arc, time::Duration};
use tokio_stream::wrappers::WatchStream;

pub(super) async fn page(State(app): State<Arc<App>>, request: Request) -> ApiResult {
    let p = request
        .uri()
        .path()
        .trim_start_matches('/')
        .trim_end_matches(".html");
    if p == "library" {
        let query = request.uri().query().unwrap_or_default();
        let target = format!("/recent.html?view=explore&{query}");
        return Ok(axum::response::Redirect::temporary(&target).into_response());
    }
    let name = if p.is_empty() || p == "index" {
        "dashboard"
    } else {
        p
    };
    let template = app
        .templates
        .get_template(&format!("pages/{name}.html"))
        .map_err(anyhow::Error::from)?;
    let html = template
        .render(minijinja::context!(
            active_page => name,
            current_year => chrono::Datelike::year(&chrono::Local::now()),
            version_info => json!({"display":format!("v{}",env!("CARGO_PKG_VERSION"))}),
        ))
        .map_err(anyhow::Error::from)?;
    Ok(Html(html).into_response())
}
pub(super) async fn events(State(app): State<Arc<App>>) -> Response {
    let cancel = app.cancel.clone();
    let engine = app.engine.clone();
    let stream = WatchStream::new(engine.status.subscribe())
        .take_until(cancel.cancelled_owned())
        .map(move |v| {
            Ok::<_, std::convert::Infallible>(
                Event::default()
                    .event("status")
                    .data(super::playback::status_snapshot(v, &engine).to_string())
                    .retry(Duration::from_secs(2)),
            )
        });
    Sse::new(stream)
        .keep_alive(KeepAlive::default().interval(Duration::from_secs(15)))
        .into_response()
}
