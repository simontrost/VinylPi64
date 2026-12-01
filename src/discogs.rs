use crate::{
    config::Config,
    db::Db,
    model::{Track, canonical_title, normalize},
    net,
};
use anyhow::{Context, Result, ensure};
use rusqlite::params;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

pub struct Discogs {
    client: reqwest::Client,
    pub db: Db,
    sync: Mutex<()>,
    rate: Mutex<tokio::time::Instant>,
}
fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").to_owned()
}
/// Discogs index tracks have an empty own position. Their nested sub-tracks
/// contain the physical positions (e.g. A1.1–A1.5 or B3.1–B3.4).
/// The parent is one playable work, so use the common position A1 / B3.
fn effective_track_position(entry: &Value) -> Option<String> {
    let own = text(entry, "position");
    if !own.trim().is_empty() {
        return Some(own);
    }
    let children = entry["sub_tracks"].as_array()?;
    let mut parents = children.iter()
        .filter_map(|child| child["position"].as_str().filter(|p| !p.trim().is_empty()))
        .map(|position| position.split_once('.').map_or(position, |(parent, _)| parent));
    let first = parents.next()?;
    // Never manufacture a single position for an index spanning different
    // physical tracks or sides (e.g. A1.1, A2.1 or A1, B1).
    if first.trim().is_empty() || !parents.all(|parent| parent == first) {
        return None;
    }
    Some(first.to_owned())
}

fn release_track_entries(release: &Value) -> Vec<&Value> {
    release["tracklist"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["type_"] != "heading")
        .collect()
}

/// Discogs duration is a text field (m:ss, h:mm:ss, sometimes m.ss).
/// Empty/unknown or malformed values must not become zero-second tracks.
fn duration_seconds(raw: &str) -> Option<i64> {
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
fn entry_duration_seconds(entry: &Value) -> Option<i64> {
    if let Some(seconds) = duration_seconds(&text(entry, "duration")) {
        return Some(seconds);
    }
    let parts = entry["sub_tracks"].as_array()?;
    if parts.is_empty() {
        return None;
    }
    parts.iter().try_fold(0i64, |sum, part| {
        sum.checked_add(duration_seconds(&text(part, "duration"))?)
    }).filter(|seconds| *seconds > 0 && *seconds <= 24 * 3600)
}

/// Never match a duration solely by row number. Editions can have different
/// songs/bonus tracks; only an identically ordered tracklist may supply values.
fn aligned_durations(tracks: &[Value], release: &Value) -> Option<Vec<Option<i64>>> {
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

fn supplement_track_durations(tracks: &mut [Value], release: &Value, approximate: bool) -> usize {
    let Some(durations) = aligned_durations(tracks, release) else {
        return 0;
    };
    let mut added = 0;
    for (track, seconds) in tracks.iter_mut().zip(durations) {
        if track["duration_seconds"].as_i64().is_some_and(|seconds| seconds > 0) {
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
fn aligned_musicbrainz_durations(tracks: &[Value], release: &Value) -> Option<Vec<Option<i64>>> {
    let media = release["media"].as_array()?;
    let mb_tracks = media.iter().flat_map(|medium| {
        medium["tracks"].as_array().into_iter().flatten()
    }).collect::<Vec<_>>();
    if mb_tracks.len() != tracks.len() || tracks.is_empty() {
        return None;
    }
    if !tracks.iter().zip(&mb_tracks).all(|(local, mb)| {
        let mb_title = mb["title"].as_str()
            .or_else(|| mb["recording"]["title"].as_str())
            .unwrap_or("");
        let expected = normalized(mb_title);
        !expected.is_empty() && normalized(&text(local, "title")) == expected
    }) {
        return None;
    }
    Some(mb_tracks.into_iter().map(|track| {
        track["length"].as_i64()
            .or_else(|| track["recording"]["length"].as_i64())
            .filter(|ms| (15_000..=24 * 3_600_000).contains(ms))
            .map(|ms| (ms + 500) / 1000)
    }).collect())
}

fn supplement_musicbrainz_durations(tracks: &mut [Value], durations: &[Option<i64>]) -> usize {
    if tracks.len() != durations.len() { return 0; }
    let mut added = 0;
    for (track, seconds) in tracks.iter_mut().zip(durations) {
        if track["duration_seconds"].as_i64().is_some_and(|v| v > 0) { continue; }
        if let Some(seconds) = seconds.filter(|v| *v > 0) {
            track["duration_seconds"] = json!(seconds);
            track["duration_approximate"] = json!(true);
            track["duration_source"] = json!("musicbrainz");
            added += 1;
        }
    }
    added
}

fn side_for_position(position: &str) -> String {
    position.chars().take_while(char::is_ascii_alphabetic).collect()
}

pub fn normalized(s: &str) -> String {
    normalize(&canonical_title(s))
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
/// Comparison-only normalization. Do not change the stored collection keys or
/// the global song identity: existing databases need no re-index or migration.
fn folded_key(value: &str) -> String {
    use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
    let mut out = String::new();
    for c in value.nfkd().flat_map(char::to_lowercase) {
        if is_combining_mark(c) || matches!(c, '\'' | '’' | 'ʼ' | '‘') {
            continue;
        }
        match c {
            '&' => out.push_str(" and "),
            c if c.is_alphanumeric() => out.push(c),
            _ => out.push(' '),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Ignore explicit mastering metadata, but never arbitrary dash suffixes,
/// years, live versions or mixes (canonical_title is intentionally broader).
fn strip_mastering(value: &str) -> &str {
    static MASTERING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\s*(?:\s[-–—]\s*|[\(\[])\s*(?:\d{4}\s+)?(?:digital\s+)?remaster(?:ed)?(?:\s+(?:in\s+)?\d{4})?\s*[\)\]]?\s*$").unwrap()
    });
    let mut value = value.trim();
    while let Some(m) = MASTERING.find(value) {
        let base = value[..m.start()].trim();
        if base.is_empty() { break; }
        value = base;
    }
    value
}

/// Normalize aliases for multipart vinyl works without dropping part numbers.
fn track_match_key(title: &str) -> String {
    let key = folded_key(strip_mastering(title));
    let mut in_parts = false;
    key.split_whitespace()
        .map(|token| match token {
            "pt" | "pts" | "part" | "parts" => {
                in_parts = true;
                "part"
            }
            "i" if in_parts => "1",
            "ii" if in_parts => "2",
            "iii" if in_parts => "3",
            "iv" if in_parts => "4",
            "v" if in_parts => "5",
            "vi" if in_parts => "6",
            "vii" if in_parts => "7",
            "viii" if in_parts => "8",
            "ix" if in_parts => "9",
            "x" if in_parts => "10",
            _ => token,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn featured(key: &str) -> (&str, Option<&str>) {
    for (index, _) in key.match_indices(' ') {
        let rest = &key[index + 1..];
        for marker in ["feat ", "ft ", "featuring "] {
            if let Some(credit) = rest.strip_prefix(marker)
                && !credit.is_empty()
            {
                return (&key[..index], Some(credit));
            }
        }
    }
    (key, None)
}

fn number_tokens(key: &str) -> Vec<&str> {
    key.split_whitespace()
        .filter(|word| word.chars().any(|c| c.is_numeric()))
        .collect()
}

fn version_words(key: &str) -> Vec<&str> {
    key.split_whitespace()
        .filter(|word| matches!(*word, "live" | "remix" | "mix" | "edit" | "demo" | "acoustic" | "instrumental" | "radio" | "mono" | "stereo" | "version" | "reprise" | "remake" | "karaoke" | "extended"))
        .collect()
}

fn compact(key: &str) -> String {
    key.chars().filter(|c| !c.is_whitespace()).collect()
}

fn equivalent(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && number_tokens(a) == number_tokens(b)
        && (a == b || (a.chars().count().min(b.chars().count()) >= 5 && compact(a) == compact(b)))
}

/// Bounded, Unicode-character Levenshtein similarity. Expensive comparisons
/// are performed only for plausible artist/album/sequence candidates.
fn relative_similarity(a: &str, b: &str, minimum: f64, min_length: usize) -> f64 {
    if equivalent(a, b) { return 1.; }
    if number_tokens(a) != number_tokens(b) || !version_words(a).is_empty() || !version_words(b).is_empty() {
        return 0.;
    }
    let a = a.chars().collect::<Vec<_>>();
    let b = b.chars().collect::<Vec<_>>();
    let longer = a.len().max(b.len());
    if a.len().min(b.len()) < min_length || longer > 160 { return 0.; }
    let maximum = ((1. - minimum) * longer as f64 + 1e-9).floor() as usize;
    if maximum == 0 || a.len().abs_diff(b.len()) > maximum { return 0.; }
    let mut previous = (0..=b.len()).collect::<Vec<_>>();
    let mut current = vec![0; b.len() + 1];
    for (i, left) in a.iter().enumerate() {
        current[0] = i + 1;
        let mut row_min = current[0];
        for (j, right) in b.iter().enumerate() {
            current[j + 1] = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + usize::from(left != right));
            row_min = row_min.min(current[j + 1]);
        }
        if row_min > maximum { return 0.; }
        std::mem::swap(&mut previous, &mut current);
    }
    if previous[b.len()] > maximum { return 0.; }
    1. - previous[b.len()] as f64 / longer as f64
}

fn title_similarity(a: &str, b: &str, minimum: f64) -> f64 {
    let (a, a_credit) = featured(a);
    let (b, b_credit) = featured(b);
    if let (Some(a), Some(b)) = (a_credit, b_credit)
        && !equivalent(a, b)
    {
        return 0.;
    }
    // Do not merge distinct versions merely because their compact spelling matches.
    if version_words(a) != version_words(b) { return 0.; }
    relative_similarity(a, b, minimum, 10)
}

/// Parse artist credits before folding punctuation away. Keep this separate
/// from track/album normalization: an x, comma or ampersand in a title is
/// not evidence of a collaboration. Whole-name equality remains preferred
/// because some band names themselves contain these separators.
fn artist_credit_parts(value: &str) -> Option<Vec<String>> {
    static SEPARATOR: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\s*[\(\[]\s*(?:feat(?:uring)?\.?|ft\.?)\s+|\s*(?:[,;&×]\s*)+(?:(?:and|with)\s+)?|\s+(?:and|x|with|feat(?:uring)?\.?|ft\.?|[+/])\s+").unwrap()
    });
    let normalized = normalize(value);
    let mut parts = SEPARATOR.split(&normalized).map(folded_key).collect::<Vec<_>>();
    // Never infer missing or empty artist credits. Bound the work on unusually
    // long/malformed metadata; normal whole-name matching is still available.
    if !(2..=16).contains(&parts.len()) || parts.iter().any(String::is_empty) {
        return None;
    }
    parts.sort_by_cached_key(|part| compact(part));
    Some(parts)
}

fn artist_similarity(wanted: &str, other: &str) -> f64 {
    let wanted_key = folded_key(wanted);
    let other_key = folded_key(other);
    if equivalent(&wanted_key, &other_key) { return 1.; }

    let wanted_parts = artist_credit_parts(wanted);
    let other_parts = artist_credit_parts(other);
    if let (Some(a), Some(b)) = (&wanted_parts, &other_parts) {
        // Compare complete artist lists, not individual words or overlapping
        // names. A shared collaborator must not match two different credits.
        if a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equivalent(a, b)) {
            return 0.99;
        }
        return 0.;
    }

    // Preserve the existing explicit featuring-credit handling, including
    // metadata that omits a guest. Do not treat arbitrary collaborations as
    // subsets, or let edit distance merge incompatible artist lists.
    let (a, a_credit) = featured(&wanted_key);
    let (b, b_credit) = featured(&other_key);
    if let (Some(a), Some(b)) = (a_credit, b_credit)
        && !equivalent(a, b)
    {
        return 0.;
    }
    if equivalent(a, b) { return 0.98; }
    if wanted_parts.is_some() || other_parts.is_some() { return 0.; }
    relative_similarity(a, b, 0.90, 8)
}

/// Retain the existing anniversary aliases for compatibility, but preserve
/// other numbers and explicit version names. Prefer the actual album spelling.
fn album_match_key(album: &str) -> String {
    let clean = crate::model::canonical_album_name(album);
    let key = folded_key(strip_mastering(&clean));
    let mut words = key.split_whitespace().collect::<Vec<_>>();
    while words.last().is_some_and(|w| matches!(*w, "edition" | "anniversary")) {
        words.pop();
    }
    if words.len() >= 3 && words.last().is_some_and(|w| matches!(*w, "50" | "50th" | "40th" | "40" | "30th" | "30" | "25th" | "25")) {
        words.pop();
    }
    words.join(" ")
}

fn album_similarity(wanted: &str, other: &str) -> f64 {
    relative_similarity(wanted, &album_match_key(other), 0.90, 10)
}

/// Legacy stored SQL keys are still useful for a second, title-oriented search.
fn track_search_prefix(title: &str) -> String {
    normalized(title).split_whitespace().take(5).collect::<Vec<_>>().join(" ")
}

#[derive(Clone, Copy)]
struct MatchEvidence {
    title: f64,
    artist: f64,
    album: f64,
    sequence: bool,
    score: f64,
}

struct MatchContext<'a> {
    title: &'a str,
    artist: &'a str,
    album: &'a str,
    old_id: Option<i64>,
    old_idx: Option<i64>,
    duration_ms: Option<i64>,
}

impl MatchContext<'_> {
    fn score(&self, row: &Value) -> std::result::Result<MatchEvidence, &'static str> {
        let artist = artist_similarity(self.artist, row["artist"].as_str().unwrap_or(""));
        if artist < 0.90 { return Err("artist"); }
        let album = album_similarity(self.album, row["release_title"].as_str().unwrap_or(""));
        let sequence = self.old_id.is_some() && self.old_id == row["release_id"].as_i64()
            && self.old_idx.is_some_and(|i| row["track_index"] == i || row["track_index"] == i + 1)
            && (self.album.is_empty() || album >= 0.90);
        let strong_context = artist >= 0.98 && album >= 0.90;
        let prior_context = artist >= 0.98 && sequence && self.album.is_empty();
        let minimum = if strong_context { 0.88 } else if prior_context { 0.92 } else { 1. };
        let title = title_similarity(self.title, &track_match_key(row["title"].as_str().unwrap_or("")), minimum);
        if title < minimum { return Err("title/context"); }
        // Do not allow two weak metadata fields to corroborate each other.
        if artist < 0.98 && (title != 1. || album != 1.) { return Err("artist context"); }
        let duration_adjustment = match (self.duration_ms, row["duration_seconds"].as_i64()) {
            (Some(ms), Some(seconds)) if ms > 0 && seconds > 0 => {
                let a = ms as f64 / 1000.;
                let b = seconds as f64;
                let difference = (a - b).abs();
                if difference <= 5. || difference / a.max(b) <= 0.05 { 0.015 }
                else if difference > 20. && difference / a.max(b) > 0.25 {
                    if title < 1. { return Err("duration"); }
                    -0.035
                } else { 0. }
            }
            _ => 0.,
        };
        // Missing album metadata is not evidence against a strong exact track.
        // A recent same/next-track anchor can supply limited album context.
        let album_evidence = if prior_context { 0.8 } else { album };
        let sequence_bonus = if sequence { 0.04 } else { 0. };
        let score = (0.55 * title + 0.25 * artist + 0.16 * album_evidence
            + sequence_bonus + duration_adjustment).clamp(0., 1.);
        Ok(MatchEvidence { title, artist, album, sequence, score })
    }
}

fn ambiguous_match(best: MatchEvidence, other: MatchEvidence) -> bool {
    // A genuinely exact track with at least as strong artist/album evidence
    // wins over a nearby spelling; otherwise reject near-ties across tracks
    // or pressings, since a wrong pressing corrupts subsequent predictions.
    let exact_wins = best.title == 1. && other.title < 1.
        && best.artist >= other.artist && best.album >= other.album;
    !exact_wins && best.score - other.score < 0.035
}

fn artists(v: &Value) -> String {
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
    if b == a + 1 {
        Some(to)
    } else {
        None
    }
}

impl Discogs {
    pub fn new(client: reqwest::Client, db: Db) -> Self {
        Self {
            client,
            db,
            sync: Mutex::new(()),
            rate: Mutex::new(tokio::time::Instant::now()),
        }
    }
    pub async fn get(&self, path: &str) -> Result<Value> {
        let token = std::env::var("DISCOGS_API_TOKEN").unwrap_or_default();
        ensure!(
            !token.trim().is_empty(),
            "Set DISCOGS_API_TOKEN in vinylpi.env"
        );
        let mut last = self.rate.lock().await;
        tokio::time::sleep_until(*last).await;
        *last = tokio::time::Instant::now() + Duration::from_millis(1100);
        let r = self
            .client
            .get(format!("https://api.discogs.com{path}"))
            .header("Authorization", format!("Discogs token={token}"))
            .send()
            .await?;
        ensure!(
            r.status() != 429,
            "Discogs rate limit reached; retry sync later"
        );
        Ok(serde_json::from_slice(
            &net::bytes(r, 8 * 1024 * 1024).await?,
        )?)
    }
    pub fn status(&self, cfg: &Config) -> Result<Value> {
        let mut v = self
            .db
            .query("SELECT * FROM discogs_sync_state WHERE id=1", [])?
            .into_iter()
            .next()
            .unwrap_or(json!({}));
        let token_configured = !std::env::var("DISCOGS_API_TOKEN")
            .unwrap_or_default()
            .trim()
            .is_empty();
        let releases_count = self
            .db
            .query("SELECT count(*) n FROM discogs_releases", [])?;
        let tracks_count = self.db.query("SELECT count(*) n FROM discogs_tracks", [])?;
        let sync_status = v.get("status").cloned().unwrap_or(Value::Null);
        v["ok"] = json!(true);
        v["enabled"] = json!(cfg.discogs.enabled);
        v["token_configured"] = json!(token_configured);
        // The settings UI reads `connected`; the old endpoint omitted this field.
        v["connected"] = json!(token_configured);
        v["username"] = json!(&cfg.discogs.username);
        v["syncing"] = json!(self.sync.try_lock().is_err());
        v["sync_status"] = sync_status;
        // Use the actual database counts, including imported Python collections.
        v["collection_releases"] = releases_count[0]["n"].clone();
        v["releases_count"] = releases_count[0]["n"].clone();
        v["tracks_count"] = tracks_count[0]["n"].clone();
        Ok(v)
    }
    pub async fn folders(&self, username: &str) -> Result<Value> {
        let local = self.local_folders()?;
        if !username.is_empty() {
            let cache_key = format!("discogs-folders:{username}");
            if self.db.cache(&cache_key)?.is_none() {
                let user =
                    url::form_urlencoded::byte_serialize(username.as_bytes()).collect::<String>();
                if let Ok(v) = self.get(&format!("/users/{user}/collection/folders")).await {
                    self.db.with(|c|{let tx=c.transaction()?;for f in v["folders"].as_array().into_iter().flatten(){tx.execute("INSERT OR REPLACE INTO discogs_folders(folder_id,username,name,fetched_at) VALUES(?,?,?,?)",params![f["id"].as_i64(),username,f["name"].as_str(),chrono::Utc::now().timestamp()])?;}tx.commit()?;Ok(())})?;
                    self.db.put_cache(&cache_key, &json!(true), 86400)?;
                    return Ok(json!({"ok":true,"folders":self.local_folders()?}));
                }
            }
        }
        Ok(json!({"ok":true,"folders":local}))
    }
    fn local_folders(&self) -> Result<Vec<Value>> {
        let mut folders = self.db.query(
            "SELECT 0 id,'All records' name,COUNT(*) count FROM discogs_releases",
            [],
        )?;
        folders.extend(self.db.query("SELECT r.folder_id id,COALESCE(f.name,'Folder '||r.folder_id) name,COUNT(*) count FROM discogs_releases r LEFT JOIN discogs_folders f ON r.folder_id=f.folder_id WHERE r.folder_id!=0 GROUP BY r.folder_id ORDER BY name",[])?);
        Ok(folders)
    }
    pub fn random(&self, exclude: Option<i64>, folder: Option<i64>) -> Result<Value> {
        let query = "SELECT *,release_id AS id,'https://www.discogs.com/release/'||release_id url FROM discogs_releases WHERE (? IS NULL OR folder_id=?) AND (? IS NULL OR release_id!=?) ORDER BY RANDOM() LIMIT 1";
        let mut found = self
            .db
            .query(query, params![folder, folder, exclude, exclude])?;
        if found.is_empty() && exclude.is_some() {
            found = self.db.query(
                query,
                params![folder, folder, Option::<i64>::None, Option::<i64>::None],
            )?;
        }
        if let Some(release) = found.first_mut() {
            release["collection_count"] = self.db.query(
                "SELECT COUNT(*) n FROM discogs_releases WHERE ? IS NULL OR folder_id=?",
                params![folder, folder],
            )?[0]["n"]
                .clone();
        }
        Ok(json!({"ok":true,"release":found.first()}))
    }
    /// Repair old collection imports without discarding songs, statistics or
    /// the user's current release selection. Use the *cached Discogs release*
    /// instead of guessing an A/B side from neighboring songs. Even an expired
    /// cache is adequate: it is the snapshot used when the release was imported.
    fn repair_cached_track_positions(&self, release_id: i64) -> Result<()> {
        let existing = self.db.query(
            "SELECT track_index,position FROM discogs_tracks WHERE release_id=? ORDER BY track_index",
            [release_id],
        )?;
        if existing.is_empty() || existing.iter().all(|row| row["position"].as_str().is_some_and(|p| !p.trim().is_empty())) {
            return Ok(());
        }
        let cached = self.db.query(
            "SELECT payload FROM rust_cache WHERE key=?",
            [format!("discogs-release:{release_id}")],
        )?;
        let Some(payload) = cached.first().and_then(|row| row["payload"].as_str()) else {
            // Imported legacy collections may not have a cached Discogs release.
            // A fresh collection sync will populate it, without speculative sides.
            return Ok(());
        };
        let Ok(detail) = serde_json::from_str::<Value>(payload) else {
            tracing::warn!(release_id, "Cached Discogs release is invalid; skipping automatic position repair");
            return Ok(());
        };
        let entries = release_track_entries(&detail);
        if entries.len() != existing.len() {
            tracing::warn!(release_id, stored = existing.len(), cached = entries.len(), "Discogs tracklist changed; skipping position repair until resync");
            return Ok(());
        }
        let repairs = existing.iter().zip(entries).filter_map(|(row, entry)| {
            if row["position"].as_str().is_some_and(|p| !p.trim().is_empty()) {
                return None;
            }
            Some((row["track_index"].as_i64()?, effective_track_position(entry)?))
        }).collect::<Vec<_>>();
        if repairs.is_empty() {
            return Ok(());
        }
        self.db.with(|conn| {
            let tx = conn.transaction()?;
            for (index, position) in &repairs {
                tx.execute(
                    "UPDATE discogs_tracks SET position=?,side=? WHERE release_id=? AND track_index=? AND (position IS NULL OR trim(position)='')",
                    params![position, side_for_position(position), release_id, index],
                )?;
            }
            tx.commit()?;
            Ok(())
        })?;
        tracing::info!(release_id, repaired = repairs.len(), "Repaired Discogs index-track positions from cached release");
        Ok(())
    }

    /// Restore missing durations from the exact release snapshot already stored
    /// during collection sync. This also repairs older imported databases without
    /// requiring another full Discogs synchronization.
    fn repair_cached_track_durations(&self, release_id: i64) -> Result<()> {
        let tracks = self.db.query(
            "SELECT track_index,title,duration_seconds FROM discogs_tracks WHERE release_id=? ORDER BY track_index",
            [release_id],
        )?;
        if tracks.is_empty() || !tracks.iter().any(|row| row["duration_seconds"].as_i64().is_none_or(|v| v <= 0)) {
            return Ok(());
        }
        let cached = self.db.query(
            "SELECT payload FROM rust_cache WHERE key=?",
            [format!("discogs-release:{release_id}")],
        )?;
        let Some(raw) = cached.first().and_then(|row| row["payload"].as_str()) else {
            return Ok(());
        };
        let Ok(detail) = serde_json::from_str::<Value>(raw) else {
            return Ok(());
        };
        let Some(durations) = aligned_durations(&tracks, &detail) else {
            return Ok(());
        };
        self.db.with(|conn| {
            let tx = conn.transaction()?;
            for (row, seconds) in tracks.iter().zip(durations) {
                if let Some(seconds) = seconds {
                    tx.execute(
                        "UPDATE discogs_tracks SET duration_seconds=? WHERE release_id=? AND track_index=? AND (duration_seconds IS NULL OR duration_seconds<=0)",
                        params![seconds, release_id, row["track_index"].as_i64()],
                    )?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn tracklist(&self, id: i64) -> Result<Value> {
        self.repair_cached_track_positions(id)?;
        self.repair_cached_track_durations(id)?;
        let release = self
            .db
            .query(
                "SELECT title,artist FROM discogs_releases WHERE release_id=?",
                [id],
            )?
            .into_iter()
            .next()
            .context("Release not found")?;
        let tracks=self.db.query("SELECT track_index,position,side,title,artist,duration_seconds FROM discogs_tracks WHERE release_id=? ORDER BY track_index",[id])?;
        Ok(
            json!({"ok":true,"release_id":id,"title":release["title"],"artist":release["artist"],"tracks":tracks,"track_count":tracks.len()}),
        )
    }
    /// Supplement incomplete tracklists without inventing exact pressing lengths:
    /// cached / exact Discogs release first, Discogs master second, MusicBrainz last.
    /// A missing external service must never break the locally stored tracklist.
    pub async fn tracklist_with_durations(&self, id: i64) -> Result<Value> {
        let mut result = self.tracklist(id)?;
        let needs_durations = |data: &Value| data["tracks"].as_array().is_some_and(|tracks| {
            tracks.iter().any(|track| track["duration_seconds"].as_i64().is_none_or(|v| v <= 0))
        });
        if !needs_durations(&result) { return Ok(result); }

        if !std::env::var("DISCOGS_API_TOKEN").unwrap_or_default().trim().is_empty() {
            // Both positive and negative Discogs lookups are cached for one week.
            let key = format!("discogs-track-duration-lookup:{id}");
            let supplement = if let Some(cached) = self.db.cache(&key)? {
                Some(cached)
            } else {
                match self.get(&format!("/releases/{id}")).await {
                    Ok(release) => {
                        let master_id = release["master_id"].as_i64().filter(|id| *id > 0);
                        let master = if let Some(master_id) = master_id {
                            match self.get(&format!("/masters/{master_id}")).await {
                                Ok(master) => master,
                                Err(error) => {
                                    tracing::warn!(release_id = id, master_id, %error, "Discogs master durations unavailable");
                                    Value::Null
                                }
                            }
                        } else { Value::Null };
                        let supplement = json!({"release": release, "master": master});
                        self.db.put_cache(&key, &supplement, 7 * 86400)?;
                        Some(supplement)
                    }
                    Err(error) => {
                        tracing::warn!(release_id = id, %error, "Discogs duration lookup unavailable; trying MusicBrainz");
                        None
                    }
                }
            };
            if let Some(supplement) = supplement
                && let Some(tracks) = result["tracks"].as_array_mut() {
                let exact = supplement_track_durations(tracks, &supplement["release"], false);
                if exact > 0 {
                    // Only the user's exact Discogs release is persisted as exact.
                    self.db.with(|conn| {
                        let tx = conn.transaction()?;
                        for track in tracks.iter() {
                            if let (Some(index), Some(seconds)) = (
                                track["track_index"].as_i64(), track["duration_seconds"].as_i64(),
                            ) {
                                tx.execute(
                                    "UPDATE discogs_tracks SET duration_seconds=? WHERE release_id=? AND track_index=? AND (duration_seconds IS NULL OR duration_seconds<=0)",
                                    params![seconds, id, index],
                                )?;
                            }
                        }
                        tx.commit()?;
                        Ok(())
                    })?;
                }
                supplement_track_durations(tracks, &supplement["master"], true);
            }
        }

        if needs_durations(&result) {
            match self.supplement_musicbrainz_tracklist(id, &mut result).await {
                Ok(()) => {
                    // Avoid duplicate browser requests on rebuilt binaries.
                    result["duration_lookup_attempted"] = json!(true);
                }
                Err(error) => {
                    tracing::warn!(release_id = id, %error, "MusicBrainz track durations unavailable; showing local tracklist");
                    // Leave the compatibility fallback enabled if the Pi has
                    // no internet but the dashboard browser does.
                }
            }
        }
        Ok(result)
    }

    /// Rate-limit MusicBrainz lookups and keep them out of the hot playback path.
    /// This is only called when the user expands a tracklist with missing lengths.
    async fn musicbrainz_request(&self, request: reqwest::RequestBuilder) -> Result<Value> {
        let mut last = self.rate.lock().await;
        tokio::time::sleep_until(*last).await;
        *last = tokio::time::Instant::now() + Duration::from_millis(1100);
        drop(last);
        net::json(request).await
    }

    async fn find_musicbrainz_durations(&self, release: &Value) -> Result<Option<Vec<Option<i64>>>> {
        let title = release["title"].as_str().unwrap_or("").trim();
        let artist = release["artist"].as_str().unwrap_or("").trim();
        if title.is_empty() || artist.is_empty() { return Ok(None); }
        // Quoted Lucene terms prevent unrelated artists / albums being matched.
        let clean = |s: &str| s.replace(['"', '\\'], " ");
        let query = format!("release:\"{}\" AND artist:\"{}\"", clean(title), clean(artist));
        let search = self.musicbrainz_request(
            self.client.get("https://musicbrainz.org/ws/2/release")
                .query(&[("query", query.as_str()), ("fmt", "json"), ("limit", "12")]),
        ).await?;
        let candidates = search["releases"].as_array().cloned().unwrap_or_default();
        let mut checked = 0;
        for candidate in candidates {
            let candidate_title = candidate["title"].as_str().unwrap_or("");
            if normalized(candidate_title) != normalized(title)
                || candidate["score"].as_i64().unwrap_or(0) < 90 { continue; }
            let Some(mbid) = candidate["id"].as_str() else { continue; };
            // A handful of editions are enough; never perform unbounded API calls.
            if checked >= 4 { break; }
            checked += 1;
            let detail = self.musicbrainz_request(
                self.client.get(format!("https://musicbrainz.org/ws/2/release/{mbid}"))
                    .query(&[("inc", "recordings"), ("fmt", "json")]),
            ).await?;
            if let Some(durations) = aligned_musicbrainz_durations(
                release["tracks"].as_array().map(Vec::as_slice).unwrap_or(&[]), &detail,
            ) && durations.iter().any(Option::is_some) {
                return Ok(Some(durations));
            }
        }
        Ok(None)
    }

    async fn supplement_musicbrainz_tracklist(&self, id: i64, result: &mut Value) -> Result<()> {
        let key = format!("discogs-track-duration-mb:{id}");
        let durations = if let Some(cached) = self.db.cache(&key)? {
            cached["durations"].as_array().map(|values| {
                values.iter().map(Value::as_i64).collect::<Vec<_>>()
            })
        } else {
            let found = self.find_musicbrainz_durations(result).await?;
            // Short negative cache; valid approximate lengths are reusable for a month.
            self.db.put_cache(&key, &json!({"durations": found}),
                if found.is_some() { 30 * 86400 } else { 86400 })?;
            found
        };
        if let (Some(tracks), Some(durations)) = (result["tracks"].as_array_mut(), durations) {
            supplement_musicbrainz_durations(tracks, &durations);
        }
        Ok(())
    }

    pub async fn sync(self: Arc<Self>, cfg: Config, cancel: CancellationToken) -> Result<bool> {
        let Ok(_guard) = self.sync.try_lock() else {
            return Ok(false);
        };
        self.db.with(|c|{c.execute("UPDATE discogs_sync_state SET status='syncing',last_error=NULL,message='Loading collection' WHERE id=1",[])?;Ok(())})?;
        let result = tokio::select! {_ = cancel.cancelled()=>Err(anyhow::anyhow!("Discogs sync interrupted; existing data retained")),r=self.sync_inner(&cfg)=>r};
        if let Err(e) = result {
            self.db.with(|c|{c.execute("UPDATE discogs_sync_state SET status='error',last_error=?,message='Previous collection retained' WHERE id=1",[e.to_string()])?;Ok(())})?;
            return Err(e);
        };
        Ok(true)
    }
    async fn sync_inner(&self, cfg: &Config) -> Result<()> {
        let identity = self.get("/oauth/identity").await?;
        let username = identity["username"]
            .as_str()
            .context("Discogs username missing")?;
        let encoded = url::form_urlencoded::byte_serialize(username.as_bytes()).collect::<String>();
        let mut releases = vec![];
        let mut page = 1;
        loop {
            let v = self
                .get(&format!(
                    "/users/{encoded}/collection/folders/0/releases?per_page=100&page={page}"
                ))
                .await?;
            let entries = v["releases"]
                .as_array()
                .context("Discogs collection missing releases")?;
            for r in entries {
                if cfg.discogs.vinyl_only
                    && !r["basic_information"]["formats"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|f| f["name"] == "Vinyl")
                {
                    continue;
                };
                releases.push(r.clone());
            }
            ensure!(releases.len() <= 20000, "Collection exceeds safe sync size");
            let pages = v["pagination"]["pages"]
                .as_u64()
                .context("Discogs pagination missing")?;
            if page >= pages {
                break;
            };
            page += 1;
            ensure!(page <= 500, "Too many Discogs pages");
        }
        // Stage the entire replacement in memory; no deletion or partial collection
        // becomes visible if a page or release request fails.
        let mut details = Vec::with_capacity(releases.len());
        let mut bytes = releases.iter().map(|v| v.to_string().len()).sum::<usize>();
        for (i, r) in releases.iter().enumerate() {
            let id = r["id"].as_i64().context("Release missing id")?;
            let cache_key = format!("discogs-release:{id}");
            let detail = if let Some(cached) = self.db.cache(&cache_key)? {
                cached
            } else {
                let v = self.get(&format!("/releases/{id}")).await?;
                self.db.put_cache(&cache_key, &v, 30 * 86400)?;
                v
            };
            bytes += detail.to_string().len();
            ensure!(
                bytes <= 32 * 1024 * 1024,
                "Collection exceeds the 32 MiB staging limit; previous collection retained"
            );
            details.push(detail);
            self.db.with(|c| {
                c.execute(
                    "UPDATE discogs_sync_state SET message=? WHERE id=1",
                    [format!("Loaded {} / {} releases", i + 1, releases.len())],
                )?;
                Ok(())
            })?;
        }
        self.db.with(|c|{let tx=c.transaction()?;tx.execute("DELETE FROM discogs_tracks",[])?;tx.execute("DELETE FROM discogs_releases",[])?;let mut total=0;
            for (summary,detail) in releases.iter().zip(&details){let basic=&summary["basic_information"];let id=summary["id"].as_i64().context("Release id")?;let artist=artists(&detail["artists"]);let title=text(detail,"title");let cover=detail["images"][0]["uri"].as_str().or(basic["cover_image"].as_str());let format=basic["formats"].as_array().into_iter().flatten().filter_map(|f|f["name"].as_str()).collect::<Vec<_>>().join(", ");
                tx.execute("INSERT INTO discogs_releases(release_id,instance_id,folder_id,title,artist,year,country,label,catalog_number,format_text,thumb_url,cover_url,date_added,details_loaded) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,1)",params![id,summary["instance_id"].as_i64(),summary["folder_id"].as_i64(),title,artist,detail["year"].as_i64(),detail["country"].as_str(),detail["labels"][0]["name"].as_str(),detail["labels"][0]["catno"].as_str(),format,basic["thumb"].as_str(),cover,summary["date_added"].as_str()])?;
                let mut index=0;
                for t in release_track_entries(detail) {
                    index += 1;
                    let position = effective_track_position(t).unwrap_or_default();
                    let side = side_for_position(&position);
                    let title = text(t, "title");
                    let a = artists(&t["artists"]);
                    let a = if a.is_empty() { artist.clone() } else { a };
                    let duration = entry_duration_seconds(t);
                    tx.execute("INSERT INTO discogs_tracks(release_id,track_index,position,side,title,artist,duration_seconds,normalized_title,normalized_artist) VALUES(?,?,?,?,?,?,?,?,?)",params![id,index,position,side,title,a,duration,normalized(&title),normalized(&a)])?;
                    total += 1;
                }
            }
            tx.execute("UPDATE discogs_sync_state SET username=?,status='ready',message='Collection synchronized',last_error=NULL,releases_count=?,tracks_count=?,failed_releases=0,last_synced_at=strftime('%s','now'),updated_at=strftime('%s','now') WHERE id=1",params![username,releases.len() as i64,total])?;tx.commit()?;Ok(())})
    }
    /// Infer only the immediate next track on the same physical side, using
    /// the exact already matched release rather than a new catalog search.
    pub(crate) fn predicted_next(&self, previous: &Track) -> Result<Option<Track>> {
        let Some(id) = previous.extra.get("discogs_release_id").and_then(Value::as_i64) else { return Ok(None) };
        let Some(index) = previous.extra.get("discogs_track_index").and_then(Value::as_i64) else { return Ok(None) };
        let data = self.tracklist(id)?;
        let Some(tracks) = data["tracks"].as_array() else { return Ok(None) };
        let Some(current) = tracks.iter().find(|r| r["track_index"].as_i64() == Some(index)) else { return Ok(None) };
        let Some(next) = tracks.iter().find(|r| r["track_index"].as_i64() == Some(index + 1)) else { return Ok(None) };
        let Some(side) = current["side"].as_str().filter(|s| !s.is_empty()) else { return Ok(None) };
        if next["side"].as_str() != Some(side) { return Ok(None); }
        let Some(title) = next["title"].as_str().filter(|s| !s.trim().is_empty()) else { return Ok(None) };
        let mut track = Track {
            title: title.to_owned(),
            artist: next["artist"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or(&previous.artist).to_owned(),
            album: previous.album.clone(),
            cover_url: previous.cover_url.clone(),
            duration_ms: next["duration_seconds"].as_i64().filter(|d| *d > 0 && *d <= 1800).map(|d| d * 1000),
            ..Default::default()
        };
        if track.identity() == previous.identity() { return Ok(None); }
        for key in ["release_id", "cover_url", "year", "label", "catalog_number", "track_count", "side_track_count"] {
            let key = format!("discogs_{key}");
            if let Some(value) = previous.extra.get(&key) { track.extra.insert(key, value.clone()); }
        }
        for key in ["position", "side", "track_index"] {
            track.extra.insert(format!("discogs_{key}"), next[key].clone());
        }
        if let Some(number) = previous.extra.get("discogs_side_track_number").and_then(Value::as_i64) {
            track.extra.insert("discogs_side_track_number".into(), json!(number + 1));
        }
        if let Some(following) = tracks.iter().find(|r| r["track_index"].as_i64() == Some(index + 2)) {
            for key in ["title", "artist", "position", "side"] {
                track.extra.insert(format!("discogs_expected_next_{key}"), following[key].clone());
            }
        }
        track.extra.insert("discogs_match_source".into(), json!("sequence_inferred"));
        track.extra.insert("recognition_source".into(), json!("predicted"));
        Ok(Some(track))
    }
    pub fn enrich(&self, t: &mut Track, cfg: &Config, previous: Option<&Track>) -> Result<()> {
        if !cfg.discogs.enabled {
            return Ok(());
        };
        let title = normalized(&t.title);
        let prefix = track_search_prefix(&t.title);
        let wanted_title = track_match_key(&t.title);
        let wanted_artist = t.artist.as_str();
        let wanted_album = t.album.as_deref().map(album_match_key).unwrap_or_default();
        if wanted_title.is_empty() || folded_key(wanted_artist).is_empty() { return Ok(()); }
        let previous = previous.filter(|_| cfg.discogs.sequence_matching);
        let old_id = previous.and_then(|t| t.extra.get("discogs_release_id")).and_then(Value::as_i64);
        let old_idx = previous.and_then(|t| t.extra.get("discogs_track_index")).and_then(Value::as_i64);
        let context = MatchContext {
            title: &wanted_title, artist: wanted_artist, album: &wanted_album,
            old_id, old_idx, duration_ms: t.duration_ms,
        };

        // Album/artist-first search, using the current local collection. This
        // also finds tracks whose title spelling would never match a SQL prefix.
        // Scan release metadata and distinct track-level artist credits, not
        // every full track row. Compilation artists may differ from their
        // track artists; legacy SQL keys alone lose collaboration separators.
        let releases = self.db.query("SELECT release_id,title,artist FROM discogs_releases", [])?;
        let release_ids = releases.iter().filter_map(|row| {
            let id = row["release_id"].as_i64()?;
            let artist = artist_similarity(wanted_artist, row["artist"].as_str().unwrap_or(""));
            let album = album_similarity(&wanted_album, row["title"].as_str().unwrap_or(""));
            // Include compilations via the album path; the individual track's
            // artist is checked below, not assumed from the release artist.
            (Some(id) == old_id || artist >= 0.90 || album >= 0.90).then_some(id)
        }).collect::<Vec<_>>();
        let track_artists = self.db.query("SELECT DISTINCT artist FROM discogs_tracks", [])?;
        let artist_credits = track_artists.iter().filter_map(|row| {
            let artist = row["artist"].as_str()?;
            (artist_similarity(wanted_artist, artist) >= 0.90).then_some(artist)
        }).collect::<Vec<_>>();
        // json_each avoids SQLite's bound-parameter limit for large collections.
        // No arbitrary LIMIT: it could hide a better or ambiguous candidate.
        let matches = self.db.query(
            "SELECT t.*,r.title release_title,r.artist release_artist,r.cover_url,r.year,r.label,r.catalog_number FROM discogs_tracks t JOIN discogs_releases r USING(release_id) WHERE t.release_id IN (SELECT value FROM json_each(?)) OR t.normalized_title=? OR replace(t.normalized_title,' ','')=replace(?,' ','') OR t.normalized_title LIKE ? OR t.normalized_artist=? OR t.artist IN (SELECT value FROM json_each(?))",
            params![serde_json::to_string(&release_ids)?, title, title, format!("{prefix}%"), normalized(&t.artist), serde_json::to_string(&artist_credits)?],
        )?;
        let mut rejected = std::collections::BTreeMap::<&str, usize>::new();
        let mut ranked = matches.iter().filter_map(|row| match context.score(row) {
            Ok(evidence) => Some((row, evidence)),
            Err(reason) => { *rejected.entry(reason).or_default() += 1; None }
        }).collect::<Vec<_>>();
        ranked.sort_by(|a, b| b.1.score.total_cmp(&a.1.score));
        let best = ranked.first();
        let ambiguous = best.is_some_and(|(_, evidence)| ranked.iter().skip(1).any(|(_, other)| ambiguous_match(*evidence, *other)));
        let accepted = best.is_some_and(|(_, evidence)| evidence.score >= cfg.discogs.min_match_confidence) && !ambiguous;
        if cfg.debug.logs {
            let reason = if best.is_none() { "no eligible candidate" } else if ambiguous { "ambiguous candidates" } else if !accepted { "below minimum confidence" } else { "accepted" };
            let top = ranked.iter().take(3).map(|(row, e)| format!(
                "#{}:{} {} / {} [title {:.3}, artist {:.3}, album {:.3}, sequence {}, score {:.3}]",
                row["release_id"], row["track_index"], row["release_title"], row["title"],
                e.title, e.artist, e.album, e.sequence, e.score
            )).collect::<Vec<_>>().join("; ");
            let rejected_artists = if accepted { String::new() } else {
                matches.iter().filter(|row| {
                    title_similarity(&wanted_title, &track_match_key(row["title"].as_str().unwrap_or("")), 1.) == 1.
                        && artist_similarity(wanted_artist, row["artist"].as_str().unwrap_or("")) < 0.90
                }).take(3).map(|row| format!("#{}:{} {:?} [artist {:.3}]", row["release_id"], row["track_index"], row["artist"], artist_similarity(wanted_artist, row["artist"].as_str().unwrap_or(""))))
                    .collect::<Vec<_>>().join("; ")
            };
            self.db.log("DEBUG", &format!("Discogs match for {} – {} (album {:?}): {reason}; {} contextual releases, {} matching track artist credits, {} candidate tracks, {} eligible; rejected {:?}; minimum {:.3}; top: {top}; rejected artist credits: {rejected_artists}", t.artist, t.title, t.album, release_ids.len(), artist_credits.len(), matches.len(), ranked.len(), rejected, cfg.discogs.min_match_confidence));
        }
        let chosen = best.filter(|_| accepted).map(|(row, e)| (*row, e.score, e.title < 1.));
        if let Some((v, score, was_typo)) = chosen {
            let id = v["release_id"].as_i64().context("Release id")?;
            let index = v["track_index"].as_i64().context("Track index")?;
            self.repair_cached_track_positions(id)?;
            let all = self.db.query(
                "SELECT * FROM discogs_tracks WHERE release_id=? ORDER BY track_index",
                [id],
            )?;
            let current = all.iter().find(|row| row["track_index"].as_i64() == Some(index)).context("Matched Discogs track missing")?;
            // Display and count the *collection* title, not Shazam's spelling.
            // Otherwise even exact aliases and one-off Shazam typos alternate
            // between separate song identities and restart Pixoo animations.
            if let Some(collection_title) = v["title"].as_str()
                && !collection_title.is_empty()
                && t.title != collection_title
            {
                t.extra.insert("shazam_original_title".into(), json!(t.title));
                t.title = collection_title.to_owned();
                if was_typo && cfg.debug.logs {
                    self.db.log("INFO", &format!(
                        "Discogs corrected Shazam title to collection: {} – {} (release {id})",
                        t.artist, t.title
                    ));
                }
            }
            t.album = v["release_title"].as_str().map(str::to_owned);
            if t.duration_ms.is_none() {
                t.duration_ms = v["duration_seconds"]
                    .as_i64()
                    .filter(|s| *s > 0)
                    .map(|s| s * 1000);
            }
            for (a, b) in [
                ("release_id", "release_id"),
                ("position", "position"),
                ("side", "side"),
                ("track_index", "track_index"),
                ("cover_url", "cover_url"),
                ("year", "year"),
                ("label", "label"),
                ("catalog_number", "catalog_number"),
            ] {
                let value = if matches!(b, "position" | "side" | "track_index") { &current[b] } else { &v[b] };
                t.extra.insert(format!("discogs_{a}"), value.clone());
            }
            t.extra.insert("discogs_confidence".into(), json!(score));
            t.extra
                .insert("discogs_match_source".into(), json!("collection"));
            t.extra
                .insert("discogs_track_count".into(), json!(all.len()));
            let side_tracks = all
                .iter()
                .filter(|r| r["side"] == current["side"])
                .collect::<Vec<_>>();
            t.extra
                .insert("discogs_side_track_count".into(), json!(side_tracks.len()));
            t.extra.insert(
                "discogs_side_track_number".into(),
                json!(
                    side_tracks
                        .iter()
                        .position(|r| r["track_index"] == index)
                        .map(|i| i + 1)
                ),
            );
            if let Some(next) = all.iter().find(|r| r["track_index"] == index + 1) {
                for key in ["title", "artist", "position", "side"] {
                    t.extra
                        .insert(format!("discogs_expected_next_{key}"), next[key].clone());
                }
            }
            if cfg.discogs.cover_source == "discogs" {
                t.cover_url = v["cover_url"]
                    .as_str()
                    .map(str::to_owned)
                    .or(t.cover_url.clone());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod side_flip_tests {
    use super::*;

    fn matched(from: &str, to: &str) -> Track {
        let mut track = Track::default();
        track.extra.insert("discogs_release_id".into(), json!(10));
        track.extra.insert("discogs_side".into(), json!(from));
        track
            .extra
            .insert("discogs_expected_next_side".into(), json!(to));
        track
    }

    #[test]
    fn all_consecutive_side_transitions_prompt_including_between_discs() {
        for (from, to) in [("a", "B"), ("B", "c"), ("C", "D"), ("D", "E"), ("E", "F")] {
            assert_eq!(side_flip_target(&matched(from, to)), Some(to.to_ascii_uppercase()));
        }
        for (from, to) in [("A", "C"), ("B", "D"), ("D", "A"), ("A", "A"), ("A1", "B"), ("B", "A")] {
            assert!(
                side_flip_target(&matched(from, to)).is_none(),
                "{from} -> {to}"
            );
        }
        let mut no_release = matched("A", "B");
        no_release.extra.remove("discogs_release_id");
        assert!(side_flip_target(&no_release).is_none());
    }
}

#[cfg(test)]
mod index_track_position_tests {
    use super::*;

    fn wish_you_were_here_release() -> Value {
        json!({"tracklist":[
            {"type_":"index", "title":"Shine On You Crazy Diamond (1 - 5)","position":"", "sub_tracks":[
                {"position":"A1.1","title":"Part 1"},{"position":"A1.2","title":"Part 2"},
                {"position":"A1.3","title":"Part 3"},{"position":"A1.4","title":"Part 4"},
                {"position":"A1.5","title":"Part 5"}]},
            {"type_":"track","position":"A2","title":"Welcome To The Machine"},
            {"type_":"track","position":"B1","title":"Have A Cigar"},
            {"type_":"track","position":"B2","title":"Wish You Were Here"},
            {"type_":"index","position":"","title":"Shine On You Crazy Diamond (6 - 9)","sub_tracks":[
                {"position":"B3.1","title":"Part 6"},{"position":"B3.2","title":"Part 7"},
                {"position":"B3.3","title":"Part 8"},{"position":"B3.4","title":"Part 9"}]}
        ]})
    }

    #[test]
    fn derives_physical_sides_from_nested_discogs_index_tracks() {
        let release = wish_you_were_here_release();
        let entries = release_track_entries(&release);
        let positions = entries.iter().map(|entry| effective_track_position(entry).unwrap()).collect::<Vec<_>>();
        assert_eq!(positions, ["A1", "A2", "B1", "B2", "B3"]);
        let sides = positions.iter().map(|p| side_for_position(p)).collect::<Vec<_>>();
        assert_eq!(sides, ["A", "A", "B", "B", "B"]);
        assert_eq!(effective_track_position(&json!({"position":"","type_":"index"})), None);
        assert_eq!(effective_track_position(&json!({"position":"","sub_tracks":[{"position":"A1.1"},{"position":"B2.1"}]})), None);
    }

    #[test]
    fn repairs_already_synchronized_release_from_snapshot_without_resync() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::open(&tmp.path().join("discogs.db")).unwrap();
        let release = wish_you_were_here_release();
        db.put_cache("discogs-release:9180570", &release, 86400).unwrap();
        db.with(|conn| {
            conn.execute("INSERT INTO discogs_releases(release_id,title,artist) VALUES(9180570,'Wish You Were Here','Pink Floyd')", [])?;
            for (index, entry) in release_track_entries(&release).iter().enumerate() {
                let position = text(entry, "position");
                conn.execute("INSERT INTO discogs_tracks(release_id,track_index,position,side,title,artist,normalized_title,normalized_artist) VALUES(?,?,?,?,?,?,?,?)",
                    params![9180570, index as i64+1, position, side_for_position(&position), text(entry,"title"), "Pink Floyd", normalized(&text(entry,"title")), "pink floyd"])?;
            }
            Ok(())
        }).unwrap();
        let discogs = Discogs::new(reqwest::Client::new(), db);
        let data = discogs.tracklist(9180570).unwrap();
        assert_eq!(data["track_count"], 5);
        let tracks = data["tracks"].as_array().unwrap();
        assert_eq!(tracks.iter().map(|t| t["position"].as_str().unwrap()).collect::<Vec<_>>(), ["A1", "A2", "B1", "B2", "B3"]);
        // Repair is idempotent, and matching sees the fixed physical side too.
        assert_eq!(discogs.tracklist(9180570).unwrap()["tracks"], data["tracks"]);
        let mut cfg = Config::default();
        cfg.discogs.enabled = true;
        let mut track = Track{artist:"Pink Floyd".into(),title:"Shine On You Crazy Diamond (1 - 5)".into(),album:Some("Wish You Were Here".into()), ..Default::default()};
        discogs.enrich(&mut track, &cfg, None).unwrap();
        assert_eq!(track.extra["discogs_position"], "A1");
        assert_eq!(track.extra["discogs_side"], "A");
        assert_eq!(track.extra["discogs_side_track_number"], 1);
        assert_eq!(track.extra["discogs_side_track_count"], 2);
    }
}

#[cfg(test)]
mod vinyl_matching_tests {
    use super::*;
    #[test]
    fn shazam_anniversary_and_parts_match_without_conflating_sides() {
        assert_eq!(album_match_key("Wish You Were Here 50"), album_match_key("Wish You Were Here"));
        assert_eq!(album_match_key("Wish You Were Here 50th Anniversary"), "wish you were here");
        assert_eq!(track_match_key("Shine On You Crazy Diamond (Pts. 1-5)"),
                   track_match_key("Shine On You Crazy Diamond (Parts I-V)"));
        assert_ne!(track_match_key("Shine On You Crazy Diamond (Pts. 1-5)"),
                   track_match_key("Shine On You Crazy Diamond (Parts VI-IX)"));
    }
    #[test]
    fn lookup_uses_own_collection_and_matches_reissue_aliases() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("discogs.db")).unwrap();
        let name = "Shine On You Crazy Diamond (Parts I-V)";
        db.with(|c| {
            c.execute("INSERT INTO discogs_releases(release_id,title,artist,cover_url) VALUES(123,'Wish You Were Here','Pink Floyd','https://example.com/original.jpg')", [])?;
            c.execute("INSERT INTO discogs_tracks(release_id,track_index,position,side,title,artist,normalized_title,normalized_artist) VALUES(123,1,'A1','A',?,'Pink Floyd',?,'pink floyd')",params![name,normalized(name)])?;
            Ok(())
        }).unwrap();
        let discogs = Discogs::new(reqwest::Client::new(), db);
        let mut cfg = Config::default();
        cfg.discogs.enabled = true;
        let mut track = Track {
            artist: "Pink Floyd".to_owned(),
            title: "Shine On You Crazy Diamond (Pts. 1-5)".to_owned(),
            album: Some("Wish You Were Here 50".to_owned()),
            ..Default::default()
        };
        discogs.enrich(&mut track, &cfg, None).unwrap();
        assert_eq!(track.extra["discogs_release_id"].as_i64(), Some(123));
        assert!((track.extra["discogs_confidence"].as_f64().unwrap() - 0.96).abs() < 1e-9);
        assert_eq!(track.album.as_deref(), Some("Wish You Were Here"));
    }
}

#[cfg(test)]
mod track_duration_tests {
    use super::*;

    #[test]
    fn duration_parser_handles_discogs_formats_and_index_parts() {
        assert_eq!(duration_seconds("5:36"), Some(336));
        assert_eq!(duration_seconds("1:02:03"), Some(3723));
        assert_eq!(duration_seconds("5.36"), Some(336));
        for bad in ["", "0:00", "5", "5:60", "?:??", "5:xx", "5:03 extra", "999999999:00"] {
            assert_eq!(duration_seconds(bad), None, "{bad}");
        }
        let index = json!({"title":"Suite","duration":"","sub_tracks":[
            {"title":"Part I","duration":"2:15"},
            {"title":"Part II","duration":"3:20"}
        ]});
        assert_eq!(entry_duration_seconds(&index), Some(335));
        assert_eq!(entry_duration_seconds(&json!({"sub_tracks":[
            {"duration":"2:15"},{"duration":""}
        ]})), None);
        assert_eq!(entry_duration_seconds(&json!({"duration":"8:00","sub_tracks":[
            {"duration":"2:15"},{"duration":"3:20"}
        ]})), Some(480));
    }

    #[test]
    fn master_durations_require_exact_track_order_and_are_marked_approximate() {
        let local = vec![
            json!({"track_index":1,"title":"One of These Days","duration_seconds":null}),
            json!({"track_index":2,"title":"A Pillow Of Winds","duration_seconds":null}),
            json!({"track_index":3,"title":"Echoes","duration_seconds":1380}),
        ];
        let master = json!({"tracklist":[
            {"type_":"track","position":"1","title":"One Of These Days","duration":"5:56"},
            {"type_":"track","position":"2","title":"A Pillow of Winds","duration":"5:13"},
            {"type_":"track","position":"3","title":"Echoes","duration":"23:35"}
        ]});
        let mut tracks = local.clone();
        assert_eq!(supplement_track_durations(&mut tracks, &master, true), 2);
        assert_eq!(tracks[0]["duration_seconds"], 356);
        assert_eq!(tracks[0]["duration_approximate"], true);
        assert_eq!(tracks[1]["duration_seconds"], 313);
        assert_eq!(tracks[2]["duration_seconds"], 1380); // Exact value takes priority.
        assert!(tracks[2]["duration_approximate"].is_null());

        let wrong_order = json!({"tracklist":[
            {"title":"Echoes","duration":"23:35"},
            {"title":"A Pillow of Winds","duration":"5:13"},
            {"title":"One Of These Days","duration":"5:56"}
        ]});
        let mut unchanged = local.clone();
        assert_eq!(supplement_track_durations(&mut unchanged, &wrong_order, true), 0);
        assert_eq!(unchanged, local);
        let missing_track = json!({"tracklist":[{"title":"One Of These Days","duration":"5:56"}]});
        assert_eq!(supplement_track_durations(&mut unchanged, &missing_track, true), 0);
        assert_eq!(unchanged, local);
    }

    #[test]
    fn musicbrainz_durations_are_aligned_and_never_replace_exact_pressing_data() {
        let mut local = vec![
            json!({"title":"Don't Let Me Go", "duration_seconds":null}),
            json!({"title":"Kiss It Off Me", "duration_seconds":200}),
            json!({"title":"Heavenly", "duration_seconds":null}),
        ];
        let mb = json!({"media":[{"tracks":[
            {"title":"Don't Let Me Go", "length":264_200},
            {"recording":{"title":"Kiss It Off Me", "length":254_500}},
            {"title":"Heavenly", "length":null}
        ]}]});
        let durations = aligned_musicbrainz_durations(&local, &mb).unwrap();
        assert_eq!(durations, vec![Some(264), Some(255), None]);
        assert_eq!(supplement_musicbrainz_durations(&mut local, &durations), 1);
        assert_eq!(local[0]["duration_seconds"], 264);
        assert_eq!(local[0]["duration_approximate"], true);
        assert_eq!(local[0]["duration_source"], "musicbrainz");
        assert_eq!(local[1]["duration_seconds"], 200);
        assert!(local[1]["duration_approximate"].is_null());
        assert!(local[2]["duration_seconds"].is_null());

        let wrong = json!({"media":[{"tracks":[
            {"title":"Heavenly", "length":250_000},
            {"title":"Kiss It Off Me", "length":200_000},
            {"title":"Don't Let Me Go", "length":260_000}
        ]}]});
        assert!(aligned_musicbrainz_durations(&local, &wrong).is_none());
        let bonus = json!({"media":[{"tracks":[
            {"title":"Don't Let Me Go", "length":250_000},
            {"title":"Kiss It Off Me", "length":200_000},
            {"title":"Heavenly", "length":260_000},
            {"title":"Bonus", "length":100_000}
        ]}]});
        assert!(aligned_musicbrainz_durations(&local, &bonus).is_none());
    }

    #[test]
    fn cached_exact_release_durations_repair_existing_db_without_resync() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::open(&tmp.path().join("discogs.db")).unwrap();
        db.with(|conn| {
            conn.execute("INSERT INTO discogs_releases(release_id,title,artist) VALUES(555,'Meddle','Pink Floyd')", [])?;
            for (index, title, duration) in [
                (1, "One of These Days", None),
                (2, "A Pillow of Winds", Some(300)),
            ] {
                conn.execute(
                    "INSERT INTO discogs_tracks(release_id,track_index,title,artist,duration_seconds,normalized_title,normalized_artist) VALUES(555,?,?,?,?,?,?)",
                    params![index, title, "Pink Floyd", duration, normalized(title), "pink floyd"],
                )?;
            }
            Ok(())
        }).unwrap();
        db.put_cache("discogs-release:555", &json!({"tracklist":[
            {"type_":"track","position":"A1","title":"One Of These Days","duration":"5:56"},
            {"type_":"track","position":"A2","title":"A Pillow of Winds","duration":"5:13"}
        ]}), 86400).unwrap();
        let discogs = Discogs::new(reqwest::Client::new(), db);
        let first = discogs.tracklist(555).unwrap();
        assert_eq!(first["tracks"][0]["duration_seconds"], 356);
        assert_eq!(first["tracks"][1]["duration_seconds"], 300); // Preserve original pressing data.
        assert_eq!(first, discogs.tracklist(555).unwrap());
    }
}

#[cfg(test)]
mod shazam_typo_tests {
    use super::*;

    fn collection() -> (tempfile::TempDir, Discogs, Config, Track) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("vinyl.db")).unwrap();
        db.with(|c| {
            c.execute("INSERT INTO discogs_releases(release_id,title,artist) VALUES(42,'Brothers In Arms','Dire Straits')", [])?;
            for (index, title) in [(1, "Money for Nothing"), (2, "The Man's Too Strong"), (3, "Why Worry")] {
                c.execute("INSERT INTO discogs_tracks(release_id,track_index,title,artist,normalized_title,normalized_artist) VALUES(42,?,?,? ,?,?)",
                    params![index, title, "Dire Straits", normalized(title), normalized("Dire Straits")])?;
            }
            Ok(())
        }).unwrap();
        let mut cfg = Config::default();
        cfg.discogs.enabled = true;
        let matched = Track {
            artist: "Dire Straits".into(),
            title: "The Man's Too Strong".into(),
            album: Some("Brothers In Arms".into()),
            ..Default::default()
        };
        let discogs = Discogs::new(reqwest::Client::new(), db);
        (dir, discogs, cfg, matched)
    }

    #[test]
    fn typo_is_resolved_to_same_collection_track_and_identity() {
        let (_dir, d, cfg, mut previous) = collection();
        d.enrich(&mut previous, &cfg, None).unwrap();
        assert_eq!(previous.extra["discogs_release_id"], 42);
        let mut typo = Track {
            artist: "Dire Straits".into(),
            title: "The Man's Too Stong".into(),
            ..Default::default()
        };
        d.enrich(&mut typo, &cfg, Some(&previous)).unwrap();
        assert_eq!(typo.title, "The Man's Too Strong");
        assert_eq!(typo.album.as_deref(), Some("Brothers In Arms"));
        assert_eq!(typo.identity(), previous.identity());
        assert_eq!(typo.extra["discogs_release_id"], 42);
        assert_eq!(typo.extra["shazam_original_title"], "The Man's Too Stong");
    }

    #[test]
    fn album_context_corrects_first_recognition_without_previous_song() {
        let (_dir, d, cfg, _previous) = collection();
        let mut typo = Track {
            artist: "Dire Straits".into(),
            title: "The Man's Too Stong".into(),
            album: Some("Brothers In Arms".into()),
            ..Default::default()
        };
        d.enrich(&mut typo, &cfg, None).unwrap();
        assert_eq!(typo.title, "The Man's Too Strong");
        assert_eq!(typo.extra["discogs_match_source"], "collection");
    }

    #[test]
    fn ambiguous_spelling_is_not_guessed() {
        let (_dir, d, cfg, mut previous) = collection();
        d.db.with(|c| {
            c.execute("UPDATE discogs_tracks SET title='The Man''s Too Stang',normalized_title='the man s too stang' WHERE release_id=42 AND track_index=3", [])?;
            Ok(())
        }).unwrap();
        d.enrich(&mut previous, &cfg, None).unwrap();
        let mut typo = Track {
            artist: "Dire Straits".into(),
            title: "The Man's Too Stong".into(),
            ..Default::default()
        };
        d.enrich(&mut typo, &cfg, Some(&previous)).unwrap();
        assert_eq!(typo.title, "The Man's Too Stong");
        assert!(!typo.extra.contains_key("discogs_release_id"));
    }

    #[test]
    fn unknown_or_ambiguous_songs_are_not_rewritten() {
        let (_dir, d, cfg, mut previous) = collection();
        d.enrich(&mut previous, &cfg, None).unwrap();
        let mut unrelated = Track { artist: "Dire Straits".into(), title: "New Unknown Song".into(), ..Default::default() };
        d.enrich(&mut unrelated, &cfg, Some(&previous)).unwrap();
        assert_eq!(unrelated.title, "New Unknown Song");
        assert!(!unrelated.extra.contains_key("discogs_release_id"));
        let mut another_artist = Track { artist: "Different Artist".into(), title: "The Man's Too Stong".into(), ..Default::default() };
        d.enrich(&mut another_artist, &cfg, Some(&previous)).unwrap();
        assert_eq!(another_artist.title, "The Man's Too Stong");
        let mut conflicting_album = Track { artist: "Dire Straits".into(), title: "The Man's Too Stong".into(), album: Some("Unrelated Record".into()), ..Default::default() };
        d.enrich(&mut conflicting_album, &cfg, Some(&previous)).unwrap();
        assert_eq!(conflicting_album.title, "The Man's Too Stong");
    }

    #[test]
    fn short_titles_and_numbered_parts_do_not_fuzzy_match() {
        let sim = |a: &str, b: &str| title_similarity(&track_match_key(a), &track_match_key(b), 0.88);
        assert_eq!(sim("One", "On"), 0.);
        assert_eq!(sim("Part 1", "Part 2"), 0.);
        assert!(sim("The Man's Too Stong", "The Man's Too Strong") > 0.9);
        assert_eq!(sim("Why Worry", "Why Hurry"), 0.);
    }
}

#[cfg(test)]
mod contextual_matching_tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, Discogs, Config) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("context.db")).unwrap();
        let mut cfg = Config::default();
        cfg.discogs.enabled = true;
        (dir, Discogs::new(reqwest::Client::new(), db), cfg)
    }

    fn release(d: &Discogs, id: i64, album: &str, artist: &str, tracks: &[(&str, &str, i64)]) {
        d.db.with(|c| {
            c.execute("INSERT INTO discogs_releases(release_id,title,artist) VALUES(?,?,?)", params![id,album,artist])?;
            for (index, (title, artist, duration)) in tracks.iter().enumerate() {
                let index = index as i64 + 1;
                c.execute("INSERT INTO discogs_tracks(release_id,track_index,position,side,title,artist,duration_seconds,normalized_title,normalized_artist) VALUES(?,?,?,'A',?,?,?,?,?)", params![id,index,format!("A{index}"),title,artist,duration,normalized(title),normalized(artist)])?;
            }
            Ok(())
        }).unwrap();
    }

    fn track(title: &str, artist: &str, album: Option<&str>) -> Track {
        Track { title: title.into(), artist: artist.into(), album: album.map(str::to_owned), ..Default::default() }
    }

    #[test]
    fn collaboration_credits_match_complete_artist_lists() {
        let aliases = [
            "North Star & Silver Lake", "North Star and Silver Lake",
            "North Star x Silver Lake", "North Star × Silver Lake",
            "North Star, Silver Lake", "Silver Lake with North Star",
            "North Star feat. Silver Lake", "North Star (Featuring Silver Lake)",
            "North Star / Silver Lake", "North Star + Silver Lake",
            "North Star ft. Silver Lake", "North Star; Silver Lake",
        ];
        for left in aliases {
            for right in aliases {
                assert!(artist_similarity(left, right) >= 0.98, "{left} / {right}");
            }
        }
        assert_eq!(artist_similarity("North Star & Silver Lake", "North Star & Silver Lakes"), 0.);
        assert_eq!(artist_similarity("North Star & Silver Lake", "North Star"), 0.);
        assert_eq!(artist_similarity("North Star, Silver Lake", "North Star, Silver Lake, Guest"), 0.);
        assert_eq!(artist_similarity("North Star feat. Silver Lake", "North Star feat. Other Guest"), 0.);
        assert_eq!(artist_similarity("North Star feat. Silver Lake", "North Star"), 0.98);
        assert_eq!(artist_similarity("Earth, Wind & Fire", "Earth, Wind & Fire"), 1.);
        assert_eq!(artist_similarity("Artist X", "Artist X"), 1.);
        assert_eq!(artist_similarity("North Star, Silver Lake, and Guest", "Guest × Silver Lake × North Star"), 0.99);
        assert_eq!(artist_similarity("North Star, Silver Lake, & Guest", "Guest, North Star, Silver Lake"), 0.99);
        assert_eq!(artist_similarity("Group 1 & Guest", "Group 2 & Guest"), 0.);
    }

    #[test]
    fn collaboration_matches_collection_compilation_despite_different_album() {
        let (_dir, d, cfg) = fixture();
        release(&d, 70, "Collected EPs", "North Star, Silver Lake", &[
            ("Night Train", "North Star, Silver Lake", 170),
            ("Other Song", "North Star, Silver Lake", 190),
        ]);
        release(&d, 71, "Other Record", "North Star, Silver Lakes", &[
            ("Night Train", "North Star, Silver Lakes", 170),
        ]);
        for credit in ["North Star & Silver Lake", "Silver Lake x North Star"] {
            let mut recognized = track("night train", credit, Some("Night Train - Single"));
            d.enrich(&mut recognized, &cfg, None).unwrap();
            assert_eq!(recognized.extra["discogs_release_id"], 70);
            assert_eq!(recognized.extra["discogs_track_index"], 1);
            assert!(recognized.extra["discogs_confidence"].as_f64().unwrap() >= 0.72);
        }
    }

    #[test]
    fn track_artist_credit_search_finds_aliases_on_various_artist_release() {
        let (_dir, d, cfg) = fixture();
        release(&d, 72, "Collected Works", "Various", &[
            ("Rock & Roll", "North Star, Silver Lake", 180),
        ]);
        // Neither the album nor the legacy normalized title/artist SQL keys
        // match. The distinct track-artist path must retrieve this candidate.
        let mut recognized = track("Rock and Roll", "Silver Lake x North Star", Some("Original Single"));
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert_eq!(recognized.extra["discogs_release_id"], 72);
    }

    #[test]
    fn equivalent_collaboration_credits_do_not_resolve_ambiguous_pressings() {
        let (_dir, d, cfg) = fixture();
        for id in [73, 74] {
            release(&d, id, "Collected EPs", "North Star, Silver Lake", &[
                ("Night Train", "North Star, Silver Lake", 180),
            ]);
        }
        let mut recognized = track("Night Train", "North Star & Silver Lake", Some("Original Single"));
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert!(!recognized.extra.contains_key("discogs_release_id"));
    }

    #[test]
    fn album_first_finds_two_edit_variant_without_prior_track() {
        let (_dir, d, cfg) = fixture();
        release(&d, 1, "A Fictional Record", "Example Artist", &[("Neverevercominghome", "Example Artist", 190)]);
        let mut recognized = track("Neverevacominghome", "Example Artist", Some("A Fictional Record"));
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert_eq!(recognized.extra["discogs_release_id"], 1);
        assert_eq!(recognized.title, "Neverevercominghome");
        assert_eq!(recognized.extra["shazam_original_title"], "Neverevacominghome");
        assert_eq!(recognized.duration_ms, Some(190_000));
        // Missing or conflicting album context must not permit the same fuzzy match.
        for album in [None, Some("An Unrelated Album")] {
            let mut recognized = track("Neverevacominghome", "Example Artist", album);
            d.enrich(&mut recognized, &cfg, None).unwrap();
            assert!(!recognized.extra.contains_key("discogs_release_id"));
        }
    }

    #[test]
    fn aliases_match_even_when_stored_sql_keys_differ() {
        let (_dir, d, cfg) = fixture();
        release(&d, 2, "Échos & Rêves", "Élan Ensemble", &[("Don't Stop – 2011 Remaster", "Élan Ensemble", 200)]);
        let mut recognized = track("Dont Stop", "Elan Ensemble", Some("Echos and Reves (Deluxe Edition)"));
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert_eq!(recognized.extra["discogs_release_id"], 2);
        assert_eq!(recognized.title, "Don't Stop – 2011 Remaster");
        let sim = |a: &str,b: &str| title_similarity(&track_match_key(a), &track_match_key(b), 0.88);
        assert_eq!(sim("Rock & Roll", "Rock and Roll"), 1.);
        assert_eq!(sim("Check-In / Check-Out", "Check In Check Out"), 1.);
        assert_eq!(sim("A Song feat. Guest", "A Song (Featuring Guest)"), 1.);
        assert_eq!(sim("A Song feat. Guest", "A Song (Featuring Other)"), 0.);
        assert_eq!(sim("Some Song - Live", "Some Song"), 0.);
        assert_eq!(sim("Some Song (First Remix)", "Some Song (Other Remix)"), 0.);
        assert_eq!(sim("Some Song (Part II)", "Some Song (Part III)"), 0.);
        assert_eq!(sim("Some Song (2024)", "Some Song (2025)"), 0.);
    }

    #[test]
    fn exact_title_path_finds_compilation_without_album_metadata() {
        let (_dir, d, cfg) = fixture();
        release(&d, 3, "Collected Works", "Various", &[("A Particular Song", "Example Artist", 180)]);
        let mut recognized = track("A Particular Song", "Example Artist", Some("Original Single"));
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert_eq!(recognized.extra["discogs_release_id"], 3);
    }

    #[test]
    fn near_equal_pressings_require_context_and_sequence_is_optional() {
        let (_dir, d, mut cfg) = fixture();
        for id in [4, 5] {
            release(&d, id, "Shared Album", "Example Artist", &[("First Song", "Example Artist", 180), ("Second Song", "Example Artist", 190)]);
        }
        let mut recognized = track("Second Song", "Example Artist", Some("Shared Album"));
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert!(!recognized.extra.contains_key("discogs_release_id"));
        let mut previous = track("First Song", "Example Artist", Some("Shared Album"));
        previous.extra.insert("discogs_release_id".into(), json!(5));
        previous.extra.insert("discogs_track_index".into(), json!(1));
        d.enrich(&mut recognized, &cfg, Some(&previous)).unwrap();
        assert_eq!(recognized.extra["discogs_release_id"], 5);
        cfg.discogs.sequence_matching = false;
        let mut unanchored = track("Second Song", "Example Artist", Some("Shared Album"));
        d.enrich(&mut unanchored, &cfg, Some(&previous)).unwrap();
        assert!(!unanchored.extra.contains_key("discogs_release_id"));
    }

    #[test]
    fn duration_and_confidence_can_reject_fuzzy_match() {
        let (_dir, d, mut cfg) = fixture();
        release(&d, 6, "A Fictional Record", "Example Artist", &[("Neverevercominghome", "Example Artist", 190)]);
        let mut recognized = track("Neverevacominghome", "Example Artist", Some("A Fictional Record"));
        recognized.duration_ms = Some(60_000);
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert!(!recognized.extra.contains_key("discogs_release_id"));
        recognized.duration_ms = None;
        cfg.discogs.min_match_confidence = 0.99;
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert!(!recognized.extra.contains_key("discogs_release_id"));
    }
}
