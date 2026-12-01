use super::App;
use super::error::ApiError;
use super::error::ApiResult;
use super::error::{blocking, ok};
use axum::extract::Query;
use axum::extract::State;
use axum::http::StatusCode;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;

pub(super) async fn logs(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let after = q
        .get("after")
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0)
        .max(0);
    let limit = q
        .get("limit")
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(150)
        .clamp(1, 300);
    let search = q.get("search").cloned().unwrap_or_default();
    let level = q.get("level").map(String::as_str).unwrap_or("issues");
    let levels = match level {
        "issues" => "'WARNING','ERROR'",
        "errors" => "'ERROR'",
        "warnings" => "'WARNING'",
        "info" => "'INFO'",
        "debug" => "'DEBUG'",
        "trace" => "'TRACE'",
        "all" => "'WARNING','ERROR','INFO','DEBUG','TRACE'",
        _ => {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                "Invalid log level".into(),
            ));
        }
    };
    let history = q.get("history").is_some_and(|v| v == "1");
    let db = app.db.clone();
    let entries=blocking(move || db.query(&format!("SELECT id,timestamp,level,logger AS source,message FROM runtime_logs WHERE id>? AND (? OR id>COALESCE((SELECT CAST(value AS INTEGER) FROM meta WHERE key='logs_cleared'),0)) AND level IN({levels}) AND message LIKE ? ORDER BY id {} LIMIT ?",if after==0{"DESC"}else{"ASC"}),rusqlite::params![after,history,format!("%{search}%"),limit])).await?;
    let entries = if after == 0 {
        entries.into_iter().rev().collect::<Vec<_>>()
    } else {
        entries
    };
    ok(json!({"ok":true,"entries":entries}))
}

pub(super) async fn logs_summary(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let since = q
        .get("since")
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    let db = app.db.clone();
    let v=blocking(move || db.query("SELECT (SELECT COALESCE(MAX(id),0) FROM runtime_logs) latest_id,COALESCE(SUM(level='WARNING'),0) warnings,COALESCE(SUM(level='ERROR'),0) errors FROM runtime_logs WHERE id>MAX(?,COALESCE((SELECT CAST(value AS INTEGER) FROM meta WHERE key='logs_cleared'),0))",[since])).await?;
    let mut v = v[0].clone();
    v["ok"] = json!(true);
    v["unread"] = json!(v["warnings"].as_i64().unwrap_or(0) + v["errors"].as_i64().unwrap_or(0));
    ok(v)
}

pub(super) async fn logs_clear(State(app): State<Arc<App>>) -> ApiResult {
    let db = app.db.clone();
    let cutoff = blocking(move || {
        db.with(|c| {
            let tx = c.transaction()?;
            let id: i64 =
                tx.query_row("SELECT COALESCE(MAX(id),0) FROM runtime_logs", [], |r| {
                    r.get(0)
                })?;
            tx.execute(
                "INSERT OR REPLACE INTO meta(key,value) VALUES('logs_cleared',?)",
                [id.to_string()],
            )?;
            tx.commit()?;
            Ok(id)
        })
    })
    .await?;
    ok(json!({"ok":true,"cleared_through":cutoff}))
}
