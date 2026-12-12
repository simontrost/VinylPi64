use crate::{model::normalize, net};
use anyhow::{Result, bail};
use regex::Regex;
use serde_json::{Value, json};
use std::{sync::LazyLock, time::Duration};
use tokio::time::Instant;

static TIME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[(\d{1,4}):(\d{2})(?:[.:](\d{1,3}))?\]").unwrap());
static OFFSET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)^\s*\[offset:\s*([+-]?\d+)\s*\]").unwrap());

fn parse_lrc(lrc: &str) -> Vec<(i64, String)> {
    let offset = OFFSET
        .captures(lrc)
        .and_then(|c| c[1].parse::<i64>().ok())
        .unwrap_or(0);
    let mut lines = Vec::new();
    for line in lrc.lines() {
        let mut rest = line.trim().trim_start_matches('\u{feff}');
        let mut times = Vec::new();
        while let Some(c) = TIME.captures(rest) {
            let end = c.get(0).unwrap().end();
            let minutes = c[1].parse::<i64>().unwrap_or(0);
            let seconds = c[2].parse::<i64>().unwrap_or(60);
            let fraction = c.get(3).map_or(0, |f| {
                f.as_str().parse::<i64>().unwrap_or(0) * 10_i64.pow(3 - f.len() as u32)
            });
            if seconds < 60 {
                times.push(
                    ((minutes * 60 + seconds) * 1000 + fraction)
                        .saturating_add(offset)
                        .max(0),
                );
            }
            rest = rest[end..].trim_start();
        }
        for time in times {
            lines.push((time, rest.trim().to_owned()));
        }
    }
    lines.sort_by_key(|(time, _)| *time);
    // Duplicate timestamps can represent two vocalists or a translation.
    let mut merged: Vec<(i64, String)> = Vec::new();
    for (time, text) in lines {
        if let Some((previous, content)) = merged.last_mut()
            && *previous == time
        {
            if !text.is_empty() && *content != text {
                if !content.is_empty() {
                    content.push('\n');
                }
                content.push_str(&text);
            }
        } else {
            merged.push((time, text));
        }
    }
    merged
}

fn payload(record: &Value) -> Option<Value> {
    if record["instrumental"] == true {
        return Some(json!({"ok":true,"source":"lrclib","instrumental":true,"lyrics":""}));
    }
    let lines = parse_lrc(record["syncedLyrics"].as_str().unwrap_or(""));
    let plain = record["plainLyrics"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            lines
                .iter()
                .map(|(_, text)| text.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        });
    if plain.trim().is_empty() {
        return None;
    }
    let synced = if lines.iter().any(|(_, text)| !text.is_empty()) {
        lines
            .iter()
            .map(|(time, text)| json!({"time_ms":time,"text":text}))
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    Some(json!({"ok":true,"source":"lrclib","lyrics":plain,"synced_lines":synced}))
}

fn match_score(
    record: &Value,
    artist: &str,
    title: &str,
    album: &str,
    duration_ms: Option<i64>,
) -> Option<(bool, bool, i64)> {
    if normalize(record["artistName"].as_str()?) != normalize(artist)
        || normalize(record["trackName"].as_str()?) != normalize(title)
    {
        return None;
    }
    let difference = if let Some(duration) = duration_ms {
        let candidate = record["duration"].as_f64()? * 1000.;
        let difference = (candidate - duration as f64).abs();
        if difference > 2000. {
            return None;
        }
        difference.round() as i64
    } else {
        0
    };
    Some((
        !album.is_empty()
            && normalize(record["albumName"].as_str().unwrap_or("")) == normalize(album),
        record["syncedLyrics"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty()),
        -difference,
    ))
}

fn best_match(
    records: &[Value],
    artist: &str,
    title: &str,
    album: &str,
    duration_ms: Option<i64>,
) -> Option<Value> {
    records
        .iter()
        .filter_map(|record| {
            let score = match_score(record, artist, title, album, duration_ms)?;
            Some((score, payload(record)?))
        })
        .max_by_key(|(score, _)| *score)
        .map(|(_, value)| value)
}

fn has_timing(value: &Value) -> bool {
    value["synced_lines"]
        .as_array()
        .is_some_and(|lines| !lines.is_empty())
}

pub(super) struct Lrclib {
    next_request: Instant,
}

impl Lrclib {
    pub(super) fn new() -> Self {
        Self {
            next_request: Instant::now(),
        }
    }

    pub(super) async fn lookup(
        &mut self,
        client: &reqwest::Client,
        artist: &str,
        title: &str,
        album: &str,
        duration_ms: Option<i64>,
    ) -> Result<Option<Value>> {
        // A broad search may omit the exact recording from the first page.
        // Query its full signature first, keeping the same duration guard.
        let mut exact = None;
        if let Some(ms) = duration_ms.filter(|_| !album.trim().is_empty()) {
            let request = client.get("https://lrclib.net/api/get").query(&[
                ("artist_name", artist),
                ("track_name", title),
                ("album_name", album),
                ("duration", &((ms + 500) / 1000).to_string()),
            ]);
            if let Ok(Some(record)) = self.request(request).await {
                exact = best_match(&[record], artist, title, album, duration_ms);
                if exact
                    .as_ref()
                    .is_some_and(|v| v["instrumental"] == true || has_timing(v))
                {
                    return Ok(exact);
                }
            }
        }

        let request = client
            .get("https://lrclib.net/api/search")
            .query(&[("artist_name", artist), ("track_name", title)]);
        let records = match self.request(request).await {
            Ok(Some(value)) => value,
            Ok(None) => return Ok(exact),
            Err(_) if exact.is_some() => return Ok(exact),
            Err(error) => return Err(error),
        };
        let Some(records) = records.as_array() else {
            bail!("Invalid LRCLIB search response")
        };
        let found = best_match(records, artist, title, album, duration_ms);
        Ok(if found.as_ref().is_some_and(has_timing) {
            found
        } else {
            exact.or(found)
        })
    }

    async fn request(&mut self, request: reqwest::RequestBuilder) -> Result<Option<Value>> {
        if self.next_request > Instant::now() + Duration::from_secs(1) {
            return Ok(None);
        }
        tokio::time::sleep_until(self.next_request).await;
        let response = request.timeout(Duration::from_secs(6)).send().await;
        self.next_request = Instant::now() + Duration::from_millis(300);
        let response = response?;
        if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let retry = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(60);
            self.next_request = Instant::now() + Duration::from_secs(retry.clamp(1, 86_400));
            bail!("LRCLIB rate limited");
        }
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(serde_json::from_slice(
            &net::bytes(response, 4 * 1024 * 1024).await?,
        )?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_handles_offsets_repeated_timestamps_and_instrumental_gaps() {
        let lines = parse_lrc(
            "[ar:Test]\n[00:03.5][00:01.25] line\n[00:02.001]\n[00:03.50] second\n[offset:-250]\n[00:99.1] invalid",
        );
        assert_eq!(
            lines,
            vec![
                (1000, "line".into()),
                (1751, "".into()),
                (3250, "line\nsecond".into())
            ]
        );
    }

    #[test]
    fn rejects_wrong_versions_and_prefers_matching_album() {
        let records = vec![
            json!({"artistName":"Artist","trackName":"Song","albumName":"Live","duration":130,"plainLyrics":"wrong"}),
            json!({"artistName":"Artist","trackName":"Song","albumName":"Album","duration":100,"syncedLyrics":"[00:01.00] right"}),
            json!({"artistName":"Artist","trackName":"Song","albumName":"Other","duration":100,"plainLyrics":"other"}),
        ];
        let result = best_match(&records, "Artist", "Song", "Album", Some(100_000)).unwrap();
        assert_eq!(result["lyrics"], "right");
        assert_eq!(result["synced_lines"][0]["time_ms"], 1000);
        assert!(best_match(&records, "Artist", "Song", "Album", Some(200_000)).is_none());
        assert!(best_match(&records, "Someone else", "Song", "Album", None).is_none());
    }

    #[test]
    fn exact_recording_can_be_absent_from_broad_search() {
        let album = "The Dark Side Of The Moon";
        let lookup = |seconds: f64| {
            let record = json!({"artistName":"Pink Floyd", "trackName":"Time", "albumName":album,
                "duration":seconds, "syncedLyrics":"[02:18.17] test"});
            best_match(&[record], "Pink Floyd", "Time", album, Some(403000))
        };
        for seconds in [392., 408., 414., 426.] {
            assert!(lookup(seconds).is_none());
        }
        assert!(has_timing(&lookup(401.9983669).unwrap()));
    }

    #[test]
    fn plain_and_instrumental_records() {
        assert_eq!(
            payload(&json!({"plainLyrics":"plain"})).unwrap()["synced_lines"],
            json!([])
        );
        assert_eq!(
            payload(&json!({"instrumental":true})).unwrap()["instrumental"],
            true
        );
        assert!(payload(&json!({"syncedLyrics":"[ar:Test]"})).is_none());
    }
}
