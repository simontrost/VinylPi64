use crate::model::{canonical_title, normalize};
use serde_json::Value;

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
pub(super) fn folded_key(value: &str) -> String {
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
pub(super) fn strip_mastering(value: &str) -> &str {
    static MASTERING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\s*(?:\s[-–—]\s*|[\(\[])\s*(?:\d{4}\s+)?(?:digital\s+)?remaster(?:ed)?(?:\s+(?:in\s+)?\d{4})?\s*[\)\]]?\s*$").unwrap()
    });
    let mut value = value.trim();
    while let Some(m) = MASTERING.find(value) {
        let base = value[..m.start()].trim();
        if base.is_empty() {
            break;
        }
        value = base;
    }
    value
}

/// Normalize aliases for multipart vinyl works without dropping part numbers.
pub(super) fn track_match_key(title: &str) -> String {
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

pub(super) fn featured(key: &str) -> (&str, Option<&str>) {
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

pub(super) fn number_tokens(key: &str) -> Vec<&str> {
    key.split_whitespace()
        .filter(|word| word.chars().any(|c| c.is_numeric()))
        .collect()
}

pub(super) fn version_words(key: &str) -> Vec<&str> {
    key.split_whitespace()
        .filter(|word| {
            matches!(
                *word,
                "live"
                    | "unplugged"
                    | "concert"
                    | "remix"
                    | "mix"
                    | "edit"
                    | "demo"
                    | "acoustic"
                    | "instrumental"
                    | "radio"
                    | "mono"
                    | "stereo"
                    | "version"
                    | "reprise"
                    | "remake"
                    | "karaoke"
                    | "extended"
            )
        })
        .collect()
}

pub(super) fn compact(key: &str) -> String {
    key.chars().filter(|c| !c.is_whitespace()).collect()
}

pub(super) fn equivalent(a: &str, b: &str) -> bool {
    !a.is_empty()
        && !b.is_empty()
        && number_tokens(a) == number_tokens(b)
        && (a == b || (a.chars().count().min(b.chars().count()) >= 5 && compact(a) == compact(b)))
}

/// Bounded, Unicode-character Levenshtein similarity. Expensive comparisons
/// are performed only for plausible artist/album/sequence candidates.
pub(super) fn relative_similarity(a: &str, b: &str, minimum: f64, min_length: usize) -> f64 {
    if equivalent(a, b) {
        return 1.;
    }
    if number_tokens(a) != number_tokens(b)
        || !version_words(a).is_empty()
        || !version_words(b).is_empty()
    {
        return 0.;
    }
    let a = a.chars().collect::<Vec<_>>();
    let b = b.chars().collect::<Vec<_>>();
    let longer = a.len().max(b.len());
    if a.len().min(b.len()) < min_length || longer > 160 {
        return 0.;
    }
    let maximum = ((1. - minimum) * longer as f64 + 1e-9).floor() as usize;
    if maximum == 0 || a.len().abs_diff(b.len()) > maximum {
        return 0.;
    }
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
        if row_min > maximum {
            return 0.;
        }
        std::mem::swap(&mut previous, &mut current);
    }
    if previous[b.len()] > maximum {
        return 0.;
    }
    1. - previous[b.len()] as f64 / longer as f64
}

pub(super) fn title_similarity(a: &str, b: &str, minimum: f64) -> f64 {
    let (a, a_credit) = featured(a);
    let (b, b_credit) = featured(b);
    if let (Some(a), Some(b)) = (a_credit, b_credit)
        && !equivalent(a, b)
    {
        return 0.;
    }
    // Do not merge distinct versions merely because their compact spelling matches.
    if version_words(a) != version_words(b) {
        return 0.;
    }
    relative_similarity(a, b, minimum, 10)
}

/// Parse artist credits before folding punctuation away. Keep this separate
/// from track/album normalization: an x, comma or ampersand in a title is
/// not evidence of a collaboration. Whole-name equality remains preferred
/// because some band names themselves contain these separators.
pub(super) fn artist_credit_parts(value: &str) -> Option<Vec<String>> {
    static SEPARATOR: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\s*[\(\[]\s*(?:feat(?:uring)?\.?|ft\.?)\s+|\s*(?:[,;&×]\s*)+(?:(?:and|with)\s+)?|\s+(?:and|x|with|feat(?:uring)?\.?|ft\.?|[+/])\s+").unwrap()
    });
    let normalized = normalize(value);
    let mut parts = SEPARATOR
        .split(&normalized)
        .map(folded_key)
        .collect::<Vec<_>>();
    // Never infer missing or empty artist credits. Bound the work on unusually
    // long/malformed metadata; normal whole-name matching is still available.
    if !(2..=16).contains(&parts.len()) || parts.iter().any(String::is_empty) {
        return None;
    }
    parts.sort_by_cached_key(|part| compact(part));
    Some(parts)
}

pub(super) fn artist_similarity(wanted: &str, other: &str) -> f64 {
    let wanted_key = folded_key(wanted);
    let other_key = folded_key(other);
    if equivalent(&wanted_key, &other_key) {
        return 1.;
    }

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
    if equivalent(a, b) {
        return 0.98;
    }
    if wanted_parts.is_some() || other_parts.is_some() {
        return 0.;
    }
    relative_similarity(a, b, 0.90, 8)
}

/// Retain the existing anniversary aliases for compatibility, but preserve
/// other numbers and explicit version names. Prefer the actual album spelling.
pub(super) fn album_match_key(album: &str) -> String {
    let clean = crate::model::canonical_album_name(album);
    let key = folded_key(strip_mastering(&clean));
    let mut words = key.split_whitespace().collect::<Vec<_>>();
    while words
        .last()
        .is_some_and(|w| matches!(*w, "edition" | "anniversary"))
    {
        words.pop();
    }
    if words.len() >= 3
        && words.last().is_some_and(|w| {
            matches!(
                *w,
                "50" | "50th" | "40th" | "40" | "30th" | "30" | "25th" | "25"
            )
        })
    {
        words.pop();
    }
    words.join(" ")
}

pub(super) fn album_similarity(wanted: &str, other: &str) -> f64 {
    relative_similarity(wanted, &album_match_key(other), 0.90, 10)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Performance {
    Live,
    Unplugged,
}

pub(super) fn performance_suffix(title: &str) -> Option<(&str, Performance)> {
    static SUFFIX: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\s*(?:\(\s*(?:live|unplugged|in\s+concert)\s*\)|\[\s*(?:live|unplugged|in\s+concert)\s*\]|\s+[-–—]\s+(?:live|unplugged|in\s+concert))\s*$").unwrap()
    });
    let suffix = SUFFIX.find(title)?;
    let base = title[..suffix.start()].trim();
    let performance = if folded_key(suffix.as_str()) == "unplugged" {
        Performance::Unplugged
    } else {
        Performance::Live
    };
    (!base.is_empty()).then_some((base, performance))
}

fn release_performance(title: &str) -> Option<Performance> {
    static LIVE_RELEASE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\b(?:live (?:at|in|from|on)|in concert)\b").unwrap()
    });
    let title = crate::model::canonical_album_name(title);
    let key = folded_key(&title);
    if key.split_whitespace().any(|word| word == "unplugged") {
        Some(Performance::Unplugged)
    } else if key == "live" || LIVE_RELEASE.is_match(&key) {
        Some(Performance::Live)
    } else {
        performance_suffix(&title).map(|(_, performance)| performance)
    }
}

fn performance_album_key(title: &str) -> String {
    let title = crate::model::canonical_album_name(title);
    album_match_key(performance_suffix(&title).map_or(title.as_str(), |(base, _)| base))
}

/// Legacy stored SQL keys are still useful for a second, title-oriented search.
pub(super) fn track_search_prefix(title: &str) -> String {
    normalized(title)
        .split_whitespace()
        .take(5)
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone, Copy)]
pub(super) struct MatchEvidence {
    pub(super) title: f64,
    pub(super) artist: f64,
    pub(super) album: f64,
    pub(super) sequence: bool,
    pub(super) performance_alias: bool,
    duration_conflict: bool,
    pub(super) score: f64,
}

pub(super) struct MatchContext<'a> {
    pub(super) title: &'a str,
    pub(super) artist: &'a str,
    pub(super) album: &'a str,
    pub(super) album_name: &'a str,
    pub(super) performance_title: Option<(String, Performance)>,
    pub(super) old_id: Option<i64>,
    pub(super) old_idx: Option<i64>,
    pub(super) duration_ms: Option<i64>,
}

impl MatchContext<'_> {
    fn performance_context(
        &self,
        track_key: &str,
        release_title: &str,
        album: f64,
        adjacent: bool,
    ) -> Option<(f64, bool)> {
        let (base_title, performance) = self.performance_title.as_ref()?;
        if !equivalent(base_title, track_key) {
            return None;
        }
        let album_performance = release_performance(self.album_name);
        let release_performance = release_performance(release_title)?;
        if (*performance == Performance::Unplugged
            || album_performance == Some(Performance::Unplugged))
            && release_performance != Performance::Unplugged
        {
            return None;
        }

        if equivalent(
            &performance_album_key(self.album_name),
            &performance_album_key(release_title),
        ) {
            return Some((1., adjacent));
        }
        // A named performance album must agree. Compilations may omit the
        // original album, so accept a specific recording label or an anchor
        // from the same pressing. A generic "Live" suffix alone is too weak.
        if album_performance.is_none() && (*performance == Performance::Unplugged || adjacent) {
            return Some((album, adjacent));
        }
        None
    }

    pub(super) fn supports_selected_release(&self, row: &Value, evidence: MatchEvidence) -> bool {
        if evidence.artist < 0.98
            || evidence.duration_conflict
            || (evidence.title != 1. && !evidence.performance_alias)
        {
            return false;
        }
        let release = row["release_title"].as_str().unwrap_or_default();
        let recording = self.performance_title.as_ref().map(|(_, kind)| *kind);
        let release_kind = release_performance(release);
        if recording.is_some()
            && recording != release_kind
            && !(recording == Some(Performance::Live)
                && release_kind == Some(Performance::Unplugged)
                && evidence.album >= 0.90)
        {
            return false;
        }
        evidence.album >= 0.90
            || (self.album.is_empty() && (release_kind.is_none() || recording == release_kind))
    }

    pub(super) fn score(&self, row: &Value) -> std::result::Result<MatchEvidence, &'static str> {
        let artist = artist_similarity(self.artist, row["artist"].as_str().unwrap_or(""));
        if artist < 0.90 {
            return Err("artist");
        }
        let release_title = row["release_title"].as_str().unwrap_or("");
        let album = album_similarity(self.album, release_title);
        let adjacent = self.old_id.is_some()
            && self.old_id == row["release_id"].as_i64()
            && self
                .old_idx
                .is_some_and(|i| row["track_index"] == i || row["track_index"] == i + 1);
        let sequence = adjacent && (self.album.is_empty() || album >= 0.90);
        let strong_context = artist >= 0.98 && album >= 0.90;
        let prior_context = artist >= 0.98 && sequence && self.album.is_empty();
        let minimum = if strong_context {
            0.88
        } else if prior_context {
            0.92
        } else {
            1.
        };
        let track_key = track_match_key(row["title"].as_str().unwrap_or(""));
        let title = title_similarity(self.title, &track_key, minimum);
        let (title, album, sequence, performance_alias) = if title >= minimum {
            (title, album, sequence, false)
        } else if artist >= 0.98
            && let Some((album, sequence)) =
                self.performance_context(&track_key, release_title, album, adjacent)
        {
            (0.94, album, sequence, true)
        } else {
            return Err("title/context");
        };
        // Do not allow two weak metadata fields to corroborate each other.
        if artist < 0.98 && (title != 1. || album != 1.) {
            return Err("artist context");
        }
        let duration_adjustment = match (self.duration_ms, row["duration_seconds"].as_i64()) {
            (Some(ms), Some(seconds)) if ms > 0 && seconds > 0 => {
                let a = ms as f64 / 1000.;
                let b = seconds as f64;
                let difference = (a - b).abs();
                if difference <= 5. || difference / a.max(b) <= 0.05 {
                    0.015
                } else if difference > 20. && difference / a.max(b) > 0.25 {
                    if title < 1. {
                        return Err("duration");
                    }
                    -0.035
                } else {
                    0.
                }
            }
            _ => 0.,
        };
        // Missing album metadata is not evidence against a strong exact track.
        // A recent same/next-track anchor can supply limited album context.
        let album_evidence = if prior_context && !performance_alias {
            0.8
        } else {
            album
        };
        let sequence_bonus = if sequence { 0.04 } else { 0. };
        let score = (0.55 * title
            + 0.25 * artist
            + 0.16 * album_evidence
            + sequence_bonus
            + duration_adjustment)
            .clamp(0., 1.);
        Ok(MatchEvidence {
            title,
            artist,
            album,
            sequence,
            performance_alias,
            duration_conflict: duration_adjustment < 0.,
            score,
        })
    }
}

pub(super) fn ambiguous_match(best: MatchEvidence, other: MatchEvidence) -> bool {
    // A genuinely exact track with at least as strong artist/album evidence
    // wins over a nearby spelling; otherwise reject near-ties across tracks
    // or pressings, since a wrong pressing corrupts subsequent predictions.
    let exact_wins = best.title == 1.
        && other.title < 1.
        && best.artist >= other.artist
        && best.album >= other.album;
    !exact_wins && best.score - other.score < 0.035
}
