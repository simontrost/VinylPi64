use super::App;
use super::error::ApiResult;
use super::error::binary;
use super::error::ok;
use super::request::parse_body;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use axum::extract::Query;
use axum::extract::Request;
use axum::extract::State;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(serde::Deserialize)]
struct DeleteInput {
    entries: Vec<crate::stats_search::DeleteEntry>,
}

fn filter(q: &HashMap<String, String>) -> Result<(String, Option<i32>)> {
    let scope = q.get("scope").cloned().unwrap_or_else(|| "vinyl".into());
    ensure!(
        ["vinyl", "spotify", "combined"].contains(&scope.as_str()),
        "invalid_scope"
    );
    let year = match q.get("year").map(String::as_str) {
        None | Some("") | Some("all") => None,
        Some(s) => {
            ensure!(
                s.len() == 4 && s.chars().all(|c| c.is_ascii_digit()),
                "invalid_year"
            );
            let y = s.parse()?;
            ensure!((2000..=2100).contains(&y), "invalid_year");
            Some(y)
        }
    };
    Ok((scope, year))
}

pub(super) async fn stats(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let (scope, year) = filter(&q)?;
    let account = account_filter(&q);
    let db = app.db.clone();
    let v = tokio::task::spawn_blocking(move || {
        use chrono::{Datelike, Local};
        let mut stats = db.stats_for_account(&scope, year, account.as_deref())?;
        let today = Local::now().date_naive();
        let activity_year = year.unwrap_or_else(|| today.year());
        // Count dated plays only. Album sessions, uncounted predictions and
        // imported yearly aggregates must not create additional listening days.
        let days = db.query(
            "SELECT date(occurred_at, 'unixepoch', 'localtime') AS day, COUNT(*) AS plays
             FROM playback_events
             WHERE event_type = 'play'
               AND source IN ('vinyl', 'spotify') AND (?1 = 'combined' OR source = ?1)
               AND (source = 'vinyl' OR ?2 IS NULL OR spotify_account_id = ?2)
               AND occurred_at >= unixepoch(?3 || '-01-01', 'utc')
               AND occurred_at < unixepoch(?4 || '-01-01', 'utc')
             GROUP BY day ORDER BY day",
            rusqlite::params![scope, account, activity_year, activity_year + 1],
        )?;
        stats["activity"] = json!({"year":activity_year, "today":today.to_string(), "days":days});
        Ok::<_, anyhow::Error>(stats)
    })
    .await
    .map_err(anyhow::Error::from)??;
    ok(v)
}

pub(super) async fn stats_search(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let (scope, year) = filter(&q)?;
    let term = q.get("q").cloned().unwrap_or_default();
    let kind = q.get("type").cloned().unwrap_or_else(|| "all".into());
    let offset = q
        .get("offset")
        .map_or(Ok(0), |v| v.parse::<usize>())
        .context("Invalid offset")?;
    let limit = q
        .get("limit")
        .map_or(Ok(30), |v| v.parse::<usize>())
        .context("Invalid limit")?;
    let db = app.db.clone();
    let result = tokio::task::spawn_blocking(move || {
        crate::stats_search::search(&db, &term, &scope, year, &kind, offset, limit)
    })
    .await
    .map_err(anyhow::Error::from)??;
    ok(result)
}

pub(super) async fn stats_song_delete(State(app): State<Arc<App>>, request: Request) -> ApiResult {
    let body: DeleteInput = parse_body(request).await?;
    let entries = body.entries;
    let db = app.db.clone();
    let result = tokio::task::spawn_blocking(move || db.delete_song_history(&entries))
        .await
        .map_err(anyhow::Error::from)??;
    ok(result)
}

pub(super) async fn stats_song_edit(State(app): State<Arc<App>>, request: Request) -> ApiResult {
    let body: crate::stats_search::ReduceRequest = parse_body(request).await?;
    let edit = body;
    let db = app.db.clone();
    let result = tokio::task::spawn_blocking(move || db.reduce_song_history(&edit))
        .await
        .map_err(anyhow::Error::from)??;
    ok(result)
}

pub(super) async fn stats_recent(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let scope = q
        .get("scope")
        .map(String::as_str)
        .unwrap_or("vinyl")
        .to_owned();
    let offset = q
        .get("offset")
        .map_or(Ok(0), |s| s.parse::<usize>())
        .context("Invalid offset")?;
    let limit = q
        .get("limit")
        .map_or(Ok(40), |s| s.parse::<usize>())
        .context("Invalid limit")?;
    let db = app.db.clone();
    let result = tokio::task::spawn_blocking(move || db.recent_plays(&scope, offset, limit))
        .await
        .map_err(anyhow::Error::from)??;
    ok(result)
}

pub(super) async fn stats_years(State(app): State<Arc<App>>) -> ApiResult {
    use chrono::Datelike;
    #[derive(serde::Serialize)]
    struct Years {
        years: Vec<i32>,
    }
    let years = app.db.with(|c| {
        let mut stmt = c.prepare("SELECT year FROM yearly_plays UNION SELECT year FROM yearly_albums UNION SELECT year FROM yearly_usage UNION SELECT ? ORDER BY year DESC")?;
        Ok(stmt.query_map([chrono::Local::now().year()], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?)
    })?;
    ok(Years { years })
}

pub(super) async fn stats_events(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let (scope, year) = filter(&q)?;
    #[derive(serde::Serialize)]
    struct Event {
        source: String,
        event_type: String,
        occurred_at: i64,
        artist: Option<String>,
        title: Option<String>,
        album: Option<String>,
    }
    #[derive(serde::Serialize)]
    struct History {
        events: Vec<Event>,
        legacy_year: Option<i32>,
        note: String,
    }
    let history = app.db.with(|c| {
        let mut stmt = c.prepare("SELECT source,event_type,occurred_at,artist,title,album FROM playback_events WHERE event_type!='prediction' AND (?='combined' OR source=?) AND (? IS NULL OR CAST(strftime('%Y',occurred_at,'unixepoch','localtime') AS INTEGER)=?) ORDER BY occurred_at DESC LIMIT 200")?;
        let events = stmt.query_map(rusqlite::params![scope,scope,year,year], |row| Ok(Event {
            source: row.get(0)?, event_type: row.get(1)?, occurred_at: row.get(2)?,
            artist: row.get(3)?, title: row.get(4)?, album: row.get(5)?,
        }))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let legacy_year = c.query_row(
            "SELECT CASE WHEN COUNT(DISTINCT value)=1 THEN CAST(MIN(value) AS INTEGER) END
             FROM meta WHERE key IN ('annual_seed_vinyl_v1','annual_seed_spotify_v1')
             AND (?1='combined' OR key='annual_seed_' || ?1 || '_v1')", [&scope], |row| row.get(0))?;
        let note = match legacy_year {
            Some(y) => format!("Pre-migration aggregates were assigned to {y} without individual timestamps."),
            None => "Pre-migration aggregates have no individual timestamps.".to_owned(),
        };
        Ok(History { events, legacy_year, note })
    })?;
    ok(history)
}

pub(super) async fn stats_share_card(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let (scope, year) = filter(&q)?;
    let account = account_filter(&q);
    binary(
        crate::share::render(&app, &scope, year, account.as_deref()).await?,
        "image/png",
    )
}

fn account_filter(q: &HashMap<String, String>) -> Option<String> {
    q.get("account_id").filter(|s| !s.is_empty()).cloned()
}

pub(super) async fn stats_accounts(State(app): State<Arc<App>>) -> ApiResult {
    let accounts = app.db.query("SELECT account_id,display_name,refresh_token IS NOT NULL AS connected FROM spotify_accounts ORDER BY connected_at,account_id", [])?;
    ok(json!({"accounts":accounts}))
}
