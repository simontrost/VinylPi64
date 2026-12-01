use super::matching::normalized;
use crate::model::Track;
use serde_json::{Value, json};

pub(super) fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").to_owned()
}
/// Discogs index tracks have an empty own position. Their nested sub-tracks
/// contain the physical positions (e.g. A1.1–A1.5 or B3.1–B3.4).
/// The parent is one playable work, so use the common position A1 / B3.
pub(super) fn effective_track_position(entry: &Value) -> Option<String> {
    let own = text(entry, "position");
    if !own.trim().is_empty() {
        return Some(own);
    }
    let children = entry["sub_tracks"].as_array()?;
    let mut parents = children
        .iter()
        .filter_map(|child| child["position"].as_str().filter(|p| !p.trim().is_empty()))
        .map(|position| {
            position
                .split_once('.')
                .map_or(position, |(parent, _)| parent)
        });
    let first = parents.next()?;
    // Never manufacture a single position for an index spanning different
    // physical tracks or sides (e.g. A1.1, A2.1 or A1, B1).
    if first.trim().is_empty() || !parents.all(|parent| parent == first) {
        return None;
    }
    Some(first.to_owned())
}

pub(super) fn release_track_entries(release: &Value) -> Vec<&Value> {
    release["tracklist"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["type_"] != "heading")
        .collect()
}

/// Discogs duration is a text field (m:ss, h:mm:ss, sometimes m.ss).
/// Empty/unknown or malformed values must not become zero-second tracks.
pub(super) fn duration_seconds(raw: &str) -> Option<i64> {
    let normalized = raw.trim().replace('.', ":");
    let parts = normalized.split(':').collect::<Vec<_>>();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let mut seconds = 0i64;
    for (index, part) in parts.iter().enumerate() {
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let value = part.parse::<i64>().ok()?;
        if index > 0 && value >= 60 {
            return None;
        }
        seconds = seconds.checked_mul(60)?.checked_add(value)?;
    }
    (seconds > 0 && seconds <= 24 * 3600).then_some(seconds)
}

/// Some Discogs index tracks supply only the durations of their nested parts.
pub(super) fn entry_duration_seconds(entry: &Value) -> Option<i64> {
    if let Some(seconds) = duration_seconds(&text(entry, "duration")) {
        return Some(seconds);
    }
    let parts = entry["sub_tracks"].as_array()?;
    if parts.is_empty() {
        return None;
    }
    parts
        .iter()
        .try_fold(0i64, |sum, part| {
            sum.checked_add(duration_seconds(&text(part, "duration"))?)
        })
        .filter(|seconds| *seconds > 0 && *seconds <= 24 * 3600)
}

/// Never match a duration solely by row number. Editions can have different
/// songs/bonus tracks; only an identically ordered tracklist may supply values.
pub(super) fn aligned_durations(tracks: &[Value], release: &Value) -> Option<Vec<Option<i64>>> {
    let entries = release_track_entries(release);
    if entries.len() != tracks.len()
        || !tracks.iter().zip(&entries).all(|(row, entry)| {
            let expected = normalized(&text(entry, "title"));
            !expected.is_empty() && normalized(&text(row, "title")) == expected
        })
    {
        return None;
    }
    Some(entries.into_iter().map(entry_duration_seconds).collect())
}

pub(super) fn supplement_track_durations(
    tracks: &mut [Value],
    release: &Value,
    approximate: bool,
) -> usize {
    let Some(durations) = aligned_durations(tracks, release) else {
        return 0;
    };
    let mut added = 0;
    for (track, seconds) in tracks.iter_mut().zip(durations) {
        if track["duration_seconds"]
            .as_i64()
            .is_some_and(|seconds| seconds > 0)
        {
            continue;
        }
        if let Some(seconds) = seconds {
            track["duration_seconds"] = json!(seconds);
            if approximate {
                track["duration_approximate"] = json!(true);
            }
            added += 1;
        }
    }
    added
}

/// MusicBrainz is a secondary source, never the exact duration of a vinyl
/// pressing. Only accept an album with the same full track count and order.
/// MusicBrainz track lengths are milliseconds; Discogs stores seconds.
pub(super) fn aligned_musicbrainz_durations(
    tracks: &[Value],
    release: &Value,
) -> Option<Vec<Option<i64>>> {
    let media = release["media"].as_array()?;
    let mb_tracks = media
        .iter()
        .flat_map(|medium| medium["tracks"].as_array().into_iter().flatten())
        .collect::<Vec<_>>();
    if mb_tracks.len() != tracks.len() || tracks.is_empty() {
        return None;
    }
    if !tracks.iter().zip(&mb_tracks).all(|(local, mb)| {
        let mb_title = mb["title"]
            .as_str()
            .or_else(|| mb["recording"]["title"].as_str())
            .unwrap_or("");
        let expected = normalized(mb_title);
        !expected.is_empty() && normalized(&text(local, "title")) == expected
    }) {
        return None;
    }
    Some(
        mb_tracks
            .into_iter()
            .map(|track| {
                track["length"]
                    .as_i64()
                    .or_else(|| track["recording"]["length"].as_i64())
                    .filter(|ms| (15_000..=24 * 3_600_000).contains(ms))
                    .map(|ms| (ms + 500) / 1000)
            })
            .collect(),
    )
}

pub(super) fn supplement_musicbrainz_durations(
    tracks: &mut [Value],
    durations: &[Option<i64>],
) -> usize {
    if tracks.len() != durations.len() {
        return 0;
    }
    let mut added = 0;
    for (track, seconds) in tracks.iter_mut().zip(durations) {
        if track["duration_seconds"].as_i64().is_some_and(|v| v > 0) {
            continue;
        }
        if let Some(seconds) = seconds.filter(|v| *v > 0) {
            track["duration_seconds"] = json!(seconds);
            track["duration_approximate"] = json!(true);
            track["duration_source"] = json!("musicbrainz");
            added += 1;
        }
    }
    added
}

pub(super) fn side_for_position(position: &str) -> String {
    position
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect()
}

pub(super) fn artists(v: &Value) -> String {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["name"].as_str())
        .map(|s| {
            let s = s
                .rsplit_once(" (")
                .filter(|(_, n)| n.trim_end_matches(')').chars().all(|c| c.is_ascii_digit()))
                .map_or(s, |(s, _)| s);
            s.to_owned()
        })
        .collect::<Vec<_>>()
        .join(", ")
}
/// Return the next consecutive physical side of the same matched Discogs
/// release (A->B, B->C, C->D, ...). The B->C transition crosses records on
/// multi-disc releases but still requires a record-change prompt.
/// Nonconsecutive transitions, unmatched tracks and missing data are ignored.
pub fn side_flip_target(track: &Track) -> Option<String> {
    track.extra.get("discogs_release_id")?.as_i64()?;
    let from = track
        .extra
        .get("discogs_side")?
        .as_str()?
        .trim()
        .to_ascii_uppercase();
    let to = track
        .extra
        .get("discogs_expected_next_side")?
        .as_str()?
        .trim()
        .to_ascii_uppercase();
    if from.len() != 1 || to.len() != 1 {
        return None;
    }
    let a = from.as_bytes()[0];
    let b = to.as_bytes()[0];
    if !a.is_ascii_uppercase() || !b.is_ascii_uppercase() {
        return None;
    }
    if b == a + 1 { Some(to) } else { None }
}
