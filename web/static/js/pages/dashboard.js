const CURRENT_TRACK = {
    artist: "",
    title: "",
    album: "",
    genre: "",
    coverUrl: "",
    trackId: "",
    artistId: "",
    durationMs: null,
    source: "vinyl",
    spotifyUrl: "",
    discogsReleaseId: null,
    discogsPosition: "",
    discogsSide: "",
    discogsTrackIndex: null,
    discogsTrackCount: null,
    discogsSideTrackNumber: null,
    discogsSideTrackCount: null,
    discogsMatchSource: "",
    discogsConfidence: null,
    discogsCoverUrl: "",
    discogsYear: null,
    discogsLabel: "",
    discogsCatalogNumber: "",
    discogsExpectedNextTitle: "",
    discogsExpectedNextArtist: "",
    discogsExpectedNextPosition: "",
    discogsExpectedNextSide: "",
    sideFlipPromptActive: false,
    sideFlipFromSide: "",
    sideFlipToSide: "",
    sideFlipNextTitle: "",
    sideFlipNextPosition: "",
};

let statusInterval = null;
let recognizerInterval = null;
let currentTrackKey = "";
let lyricsAbortController = null;
let trackInfoAbortController = null;
let statusEventSource = null;
const discogsTracklistCache = new Map();
let discogsTracklistRequest = null;
let renderedDiscogsTracklist = null;

function setText(id, value) {
    const element = document.getElementById(id);
    if (element) element.textContent = value;
}

function formatDuration(durationMs) {
    const milliseconds = Number(durationMs);
    if (!Number.isFinite(milliseconds) || milliseconds <= 0) return "";

    const totalSeconds = Math.round(milliseconds / 1000);
    const minutes = Math.floor(totalSeconds / 60);
    const seconds = String(totalSeconds % 60).padStart(2, "0");
    return `${minutes}:${seconds}`;
}

function getTrackKey(track = CURRENT_TRACK) {
    const trackId = String(track.trackId || track.track_id || "").trim();
    if (trackId) return `id:${trackId}`;

    const artist = String(track.artist || "").trim().toLocaleLowerCase();
    const title = String(track.title || "").trim().toLocaleLowerCase();
    return artist || title ? `text:${artist}|${title}` : "";
}

function resetTrackDependentUI() {
    lyricsAbortController?.abort();
    lyricsAbortController = null;
    setLyricsLoading(false);

    trackInfoAbortController?.abort();
    trackInfoAbortController = null;

    const lyricsBox = document.getElementById("lyrics-box");
    if (lyricsBox) {
        lyricsBox.textContent = "";
        lyricsBox.classList.add("hidden", "collapsed");
    }

    const lyricsToggle = document.getElementById("btn-lyrics-toggle");
    if (lyricsToggle) {
        lyricsToggle.classList.add("hidden");
        setLyricsToggleState(true);
    }

    const lyricsCard = document.getElementById("lyrics-card");
    lyricsCard?.classList.remove("expanded");
    lyricsCard?.classList.add("hidden");
    closeTrackInfoDrawer();

    const infoContent = document.getElementById("track-info-content");
    if (infoContent) infoContent.textContent = "No data loaded.";
    setText("track-info-heading", "Track Info");
}

function updateCurrentTrack(status) {
    CURRENT_TRACK.artist = status.artist || "";
    CURRENT_TRACK.title = status.title || "";
    CURRENT_TRACK.album = status.album || "";
    CURRENT_TRACK.genre = status.genre || "";
    CURRENT_TRACK.coverUrl = status.cover_url || "";
    CURRENT_TRACK.trackId = status.track_id || "";
    CURRENT_TRACK.artistId = status.artist_id || "";
    CURRENT_TRACK.durationMs = status.duration_ms || null;
    CURRENT_TRACK.source = status.source || "vinyl";
    CURRENT_TRACK.spotifyUrl = status.spotify_url || "";
    CURRENT_TRACK.discogsReleaseId = status.discogs_release_id || null;
    CURRENT_TRACK.discogsPosition = status.discogs_position || "";
    CURRENT_TRACK.discogsSide = status.discogs_side || "";
    CURRENT_TRACK.discogsTrackIndex = Number.isInteger(status.discogs_track_index) ? status.discogs_track_index : null;
    CURRENT_TRACK.discogsTrackCount = status.discogs_track_count || null;
    CURRENT_TRACK.discogsSideTrackNumber = status.discogs_side_track_number || null;
    CURRENT_TRACK.discogsSideTrackCount = status.discogs_side_track_count || null;
    CURRENT_TRACK.discogsMatchSource = status.discogs_match_source || "";
    CURRENT_TRACK.discogsConfidence = status.discogs_confidence ?? null;
    CURRENT_TRACK.discogsCoverUrl = status.discogs_cover_url || "";
    CURRENT_TRACK.discogsYear = status.discogs_year || null;
    CURRENT_TRACK.discogsLabel = status.discogs_label || "";
    CURRENT_TRACK.discogsCatalogNumber = status.discogs_catalog_number || "";
    CURRENT_TRACK.discogsExpectedNextTitle = status.discogs_expected_next_title || "";
    CURRENT_TRACK.discogsExpectedNextArtist = status.discogs_expected_next_artist || "";
    CURRENT_TRACK.discogsExpectedNextPosition = status.discogs_expected_next_position || "";
    CURRENT_TRACK.discogsExpectedNextSide = status.discogs_expected_next_side || "";
    CURRENT_TRACK.sideFlipPromptActive = Boolean(status.side_flip_prompt_active);
    CURRENT_TRACK.sideFlipFromSide = status.side_flip_from_side || "";
    CURRENT_TRACK.sideFlipToSide = status.side_flip_to_side || "";
    CURRENT_TRACK.sideFlipNextTitle = status.side_flip_next_title || "";
    CURRENT_TRACK.sideFlipNextPosition = status.side_flip_next_position || "";
}

function buildDiscogsSearchUrl() {
    const artist = String(CURRENT_TRACK.artist || "").trim();
    const releaseTitle = String(CURRENT_TRACK.album || CURRENT_TRACK.title || "").trim();
    if (!artist || !releaseTitle) return "";

    const params = new URLSearchParams({
        q: `${artist} ${releaseTitle}`,
        type: "release",
        format_exact: "Vinyl",
    });
    return `https://www.discogs.com/search/?${params.toString()}`;
}

// An older saved recognition status may have been recorded before the Discogs
// index-track positions were repaired. Once the tracklist is loaded, use its
// authoritative positions for the visible dashboard (not the Pixoo output).
function reconcileDiscogsTracklist(tracks) {
    if (!Array.isArray(tracks) || CURRENT_TRACK.discogsTrackIndex === null) return;
    const currentIndex = CURRENT_TRACK.discogsTrackIndex;
    const current = tracks.find((track) => Number(track.track_index) === currentIndex);
    if (!current) return;

    const position = String(current.position || "").trim();
    const side = String(current.side || "").trim().toUpperCase();
    if (position) CURRENT_TRACK.discogsPosition = position;
    if (side) {
        CURRENT_TRACK.discogsSide = side;
        const onSide = tracks.filter((track) => String(track.side || "").trim().toUpperCase() === side);
        const sideIndex = onSide.findIndex((track) => Number(track.track_index) === currentIndex);
        if (sideIndex >= 0) {
            CURRENT_TRACK.discogsSideTrackNumber = sideIndex + 1;
            CURRENT_TRACK.discogsSideTrackCount = onSide.length;
        }
    }
    const next = tracks.find((track) => Number(track.track_index) === currentIndex + 1);
    CURRENT_TRACK.discogsExpectedNextTitle = next?.title || "";
    CURRENT_TRACK.discogsExpectedNextArtist = next?.artist || "";
    CURRENT_TRACK.discogsExpectedNextPosition = next?.position || "";
    CURRENT_TRACK.discogsExpectedNextSide = next?.side || "";
}

function renderDiscogsContext() {
    const context = document.getElementById("discogs-context");
    const addLink = document.getElementById("discogs-add-link");
    if (!context) return;

    const matched = Boolean(CURRENT_TRACK.discogsReleaseId);
    const searchUrl = matched ? "" : buildDiscogsSearchUrl();

    context.classList.toggle("hidden", !matched);
    if (addLink) {
        addLink.classList.toggle("hidden", matched || !searchUrl);
        if (searchUrl) {
            const releaseTitle = CURRENT_TRACK.album || CURRENT_TRACK.title;
            addLink.href = searchUrl;
            addLink.setAttribute(
                "aria-label",
                `Find ${CURRENT_TRACK.artist} – ${releaseTitle} on Discogs and add the correct vinyl release`,
            );
        }
    }

    if (!matched) {
        resetDiscogsTracklist();
        return;
    }

    const savedTracklist = discogsTracklistCache.get(String(CURRENT_TRACK.discogsReleaseId));
    if (savedTracklist) reconcileDiscogsTracklist(savedTracklist.tracks);
    syncDiscogsTracklist();

    const confidence = Number(CURRENT_TRACK.discogsConfidence);
    const confidenceLabel = Number.isFinite(confidence)
        ? `${Math.round(confidence * 100)}%`
        : "";
    const sourceLabel = CURRENT_TRACK.discogsMatchSource === "sequence_inferred"
        ? "Sequence estimate"
        : (CURRENT_TRACK.discogsMatchSource === "sequence" ? "Sequence match" : "Collection match");
    setText("discogs-match-label", [sourceLabel, confidenceLabel].filter(Boolean).join(" · "));
    setText("discogs-position", CURRENT_TRACK.discogsPosition || "Collection");

    const progressParts = [];
    if (CURRENT_TRACK.discogsSide) progressParts.push(`Side ${CURRENT_TRACK.discogsSide}`);
    if (CURRENT_TRACK.discogsSideTrackNumber && CURRENT_TRACK.discogsSideTrackCount) {
        progressParts.push(`track ${CURRENT_TRACK.discogsSideTrackNumber} of ${CURRENT_TRACK.discogsSideTrackCount}`);
    } else if (CURRENT_TRACK.discogsTrackIndex !== null && CURRENT_TRACK.discogsTrackCount) {
        progressParts.push(`track ${CURRENT_TRACK.discogsTrackIndex} of ${CURRENT_TRACK.discogsTrackCount}`);
    }
    setText("discogs-track-progress", progressParts.join(" · "));

    const next = document.getElementById("discogs-next-track");
    if (!next) return;
    if (CURRENT_TRACK.discogsExpectedNextTitle) {
        const nextPosition = CURRENT_TRACK.discogsExpectedNextPosition
            ? `${CURRENT_TRACK.discogsExpectedNextPosition} · `
            : "";
        const sideChange = CURRENT_TRACK.discogsExpectedNextSide
            && CURRENT_TRACK.discogsSide
            && CURRENT_TRACK.discogsExpectedNextSide !== CURRENT_TRACK.discogsSide;
        next.textContent = `${sideChange ? "Next side" : "Next"}: ${nextPosition}${CURRENT_TRACK.discogsExpectedNextTitle}`;
        next.classList.remove("hidden");
    } else {
        next.textContent = "End of release";
        next.classList.remove("hidden");
    }

    renderSideFlipPrompt();
}

function formatTracklistDuration(seconds) {
    const value = Number(seconds);
    if (!Number.isFinite(value) || value <= 0) return "";
    const totalSeconds = Math.round(value);
    const minutes = Math.floor(totalSeconds / 60);
    const remainder = String(totalSeconds % 60).padStart(2, "0");
    return `${minutes}:${remainder}`;
}

// Compatibility with existing prebuilt Rust binaries: those already expose
// /api/discogs/releases/:id/tracklist, but may return no durations. Resolve
// missing values from an identically ordered MusicBrainz release in the browser
// without requiring users to compile Rust on a Pi Zero 2 W. New binaries perform
// this server-side and set duration_lookup_attempted to avoid duplicate lookups.
function normalizeTracklistTitle(value) {
    return String(value || "").normalize("NFKD")
        .replace(/[\u0300-\u036f]/g, "")
        .toLowerCase().replace(/[^a-z0-9]+/g, " ").trim().replace(/\s+/g, " ");
}

function alignMusicBrainzTrackDurations(tracks, release) {
    if (!Array.isArray(tracks) || !Array.isArray(release?.media)) return null;
    const candidates = release.media.flatMap(medium => Array.isArray(medium.tracks) ? medium.tracks : []);
    if (!tracks.length || tracks.length !== candidates.length) return null;
    const aligned = tracks.every((track, i) => {
        const title = candidates[i].title || candidates[i].recording?.title;
        return normalizeTracklistTitle(track.title)
            && normalizeTracklistTitle(track.title) === normalizeTracklistTitle(title);
    });
    if (!aligned) return null;
    return candidates.map(track => {
        const milliseconds = Number(track.length ?? track.recording?.length);
        return Number.isFinite(milliseconds) && milliseconds >= 15000 && milliseconds <= 86400000
            ? Math.round(milliseconds / 1000) : null;
    });
}

async function fallbackMusicBrainzTrackDurations(data, releaseId, signal) {
    const tracks = data?.tracks;
    if (data?.duration_lookup_attempted || !Array.isArray(tracks)
        || !tracks.some(track => !Number.isFinite(Number(track.duration_seconds)) || Number(track.duration_seconds) <= 0)) {
        return false;
    }
    const title = String(data.title || "").trim();
    const artist = String(data.artist || "").trim();
    if (!title || !artist) return false;

    const cacheKey = `vinylpi-mb-track-durations-v1:${releaseId}`;
    let durations;
    try {
        const saved = JSON.parse(sessionStorage.getItem(cacheKey) || "null");
        if (saved && Date.now() - saved.at < (saved.durations ? 30 : 1) * 86400000) {
            durations = saved.durations;
        }
    } catch (_) { /* Session storage can be disabled. */ }

    if (durations === undefined) {
        const getJson = async url => {
            const response = await fetch(url, { signal, cache: "no-store" });
            if (!response.ok) throw new Error(`MusicBrainz HTTP ${response.status}`);
            return response.json();
        };
        const clean = value => value.replace(/["\\]/g, " ");
        const query = `release:"${clean(title)}" AND artist:"${clean(artist)}"`;
        const searchUrl = new URL("https://musicbrainz.org/ws/2/release");
        searchUrl.search = new URLSearchParams({ query, fmt: "json", limit: "12" }).toString();
        const search = await getJson(searchUrl);
        durations = null;
        let checked = 0;
        for (const candidate of search.releases || []) {
            if (normalizeTracklistTitle(candidate.title) !== normalizeTracklistTitle(title)
                || Number(candidate.score) < 90 || !candidate.id) continue;
            if (checked++ >= 4) break;
            // MusicBrainz permits roughly one request per second per client.
            await new Promise(resolve => setTimeout(resolve, 1150));
            if (signal?.aborted) return false;
            const url = new URL(`https://musicbrainz.org/ws/2/release/${encodeURIComponent(candidate.id)}`);
            url.search = new URLSearchParams({ inc: "recordings", fmt: "json" }).toString();
            const detail = await getJson(url);
            const matched = alignMusicBrainzTrackDurations(tracks, detail);
            if (matched?.some(seconds => seconds > 0)) {
                durations = matched;
                break;
            }
        }
        try { sessionStorage.setItem(cacheKey, JSON.stringify({ at: Date.now(), durations })); }
        catch (_) { /* Optional cache. */ }
    }

    if (signal?.aborted || !Array.isArray(durations) || durations.length !== tracks.length) return false;
    let changed = false;
    tracks.forEach((track, i) => {
        if (Number(track.duration_seconds) > 0 || !Number.isFinite(durations[i]) || durations[i] <= 0) return;
        track.duration_seconds = durations[i];
        track.duration_approximate = true;
        track.duration_source = "musicbrainz";
        changed = true;
    });
    return changed;
}

function resetDiscogsTracklist({ preserveRelease = false } = {}) {
    discogsTracklistRequest?.abort();
    discogsTracklistRequest = null;

    const toggle = document.getElementById("discogs-tracklist-toggle");
    const panel = document.getElementById("discogs-tracklist-panel");
    if (toggle) {
        toggle.setAttribute("aria-expanded", "false");
        toggle.classList.remove("expanded");
        if (!preserveRelease) toggle.dataset.releaseId = "";
    }
    if (panel) {
        panel.classList.add("hidden");
        panel.replaceChildren();
    }
    renderedDiscogsTracklist = null;
}

// Update the playing marker in place. Replacing the full tracklist on every
// status poll can disturb scroll anchoring while someone is reading lyrics.
function setTracklistRowPlaying(row, isCurrent) {
    row.classList.toggle("is-current", isCurrent);
    if (isCurrent) row.setAttribute("aria-current", "true");
    else row.removeAttribute("aria-current");

    const trailing = row.querySelector(".discogs-tracklist-trailing");
    if (!trailing) return;
    const playing = trailing.querySelector(".discogs-tracklist-playing");
    if (!isCurrent) {
        playing?.remove();
    } else if (!playing) {
        const marker = document.createElement("span");
        marker.className = "discogs-tracklist-playing";
        marker.innerHTML = '<span class="discogs-tracklist-playing-dot" aria-hidden="true"></span><span>Playing</span>';
        // Keep the length anchored to the right edge, including on the playing row.
        trailing.prepend(marker);
    }
}

function makeTracklistRow(track, releaseArtist) {
    const row = document.createElement("div");
    row.className = "discogs-tracklist-row";

    const index = Number(track.track_index);
    row.dataset.trackIndex = Number.isFinite(index) && track.track_index != null ? String(index) : "";
    const isCurrent = CURRENT_TRACK.discogsTrackIndex !== null
        && row.dataset.trackIndex !== ""
        && index === CURRENT_TRACK.discogsTrackIndex;

    const position = document.createElement("span");
    position.className = "discogs-tracklist-position";
    position.textContent = track.position || (Number.isFinite(index) ? String(index) : "–");

    const copy = document.createElement("span");
    copy.className = "discogs-tracklist-track-copy";

    const title = document.createElement("span");
    title.className = "discogs-tracklist-title";
    title.textContent = track.title || "Unknown track";
    copy.appendChild(title);

    const artist = String(track.artist || "").trim();
    if (artist && artist.toLocaleLowerCase() !== String(releaseArtist || "").trim().toLocaleLowerCase()) {
        const artistLine = document.createElement("span");
        artistLine.className = "discogs-tracklist-artist";
        artistLine.textContent = artist;
        copy.appendChild(artistLine);
    }

    const trailing = document.createElement("span");
    trailing.className = "discogs-tracklist-trailing";

    const duration = formatTracklistDuration(track.duration_seconds);
    const durationElement = document.createElement("span");
    durationElement.className = "discogs-tracklist-duration";
    if (duration) {
        durationElement.textContent = `${track.duration_approximate ? "≈ " : ""}${duration}`;
        if (track.duration_approximate) {
            durationElement.title = track.duration_source === "musicbrainz"
                ? "Approximate duration from MusicBrainz; this vinyl pressing may differ"
                : "Approximate duration from a related Discogs master release; this pressing may differ";
        }
    } else {
        // Discogs does not always supply lengths. Never present guessed times.
        durationElement.textContent = "—";
        durationElement.title = "No reliable track duration available";
    }
    trailing.appendChild(durationElement);

    row.append(position, copy, trailing);
    setTracklistRowPlaying(row, isCurrent);
    return row;
}

function renderDiscogsTracklist(data) {
    const panel = document.getElementById("discogs-tracklist-panel");
    if (!panel) return;

    const tracks = Array.isArray(data?.tracks) ? data.tracks : [];
    if (!tracks.length) {
        renderedDiscogsTracklist = null;
        panel.textContent = "No tracklist available for this release.";
        panel.classList.add("discogs-tracklist-message");
        return;
    }
    panel.classList.remove("discogs-tracklist-message");

    reconcileDiscogsTracklist(tracks);
    setText("discogs-position", CURRENT_TRACK.discogsPosition || "Collection");
    if (CURRENT_TRACK.discogsSideTrackNumber && CURRENT_TRACK.discogsSideTrackCount) {
        setText("discogs-track-progress", `Side ${CURRENT_TRACK.discogsSide} · track ${CURRENT_TRACK.discogsSideTrackNumber} of ${CURRENT_TRACK.discogsSideTrackCount}`);
    }
    const next = document.getElementById("discogs-next-track");
    if (next) {
        const nextTitle = CURRENT_TRACK.discogsExpectedNextTitle;
        const nextPosition = CURRENT_TRACK.discogsExpectedNextPosition;
        const differentSide = CURRENT_TRACK.discogsExpectedNextSide && CURRENT_TRACK.discogsSide
            && CURRENT_TRACK.discogsExpectedNextSide !== CURRENT_TRACK.discogsSide;
        next.textContent = nextTitle
            ? `${differentSide ? "Next side" : "Next"}: ${nextPosition ? `${nextPosition} · ` : ""}${nextTitle}`
            : "End of release";
    }

    const releaseId = String(CURRENT_TRACK.discogsReleaseId || "");
    if (renderedDiscogsTracklist?.releaseId === releaseId
        && renderedDiscogsTracklist.data === data
        && panel.querySelector(".discogs-tracklist-row")) {
        // Status updates may arrive every few seconds. Keep the existing DOM
        // and the user's scroll position; only change the playing highlight.
        if (renderedDiscogsTracklist.trackIndex !== CURRENT_TRACK.discogsTrackIndex) {
            for (const row of panel.querySelectorAll(".discogs-tracklist-row")) {
                const isCurrent = CURRENT_TRACK.discogsTrackIndex !== null
                    && row.dataset.trackIndex !== ""
                    && Number(row.dataset.trackIndex) === CURRENT_TRACK.discogsTrackIndex;
                setTracklistRowPlaying(row, isCurrent);
            }
            renderedDiscogsTracklist.trackIndex = CURRENT_TRACK.discogsTrackIndex;
        }
        return;
    }

    const groups = [];
    for (const track of tracks) {
        const side = String(track.side || "").trim().toUpperCase();
        let group = groups.length ? groups[groups.length - 1] : null;
        if (!group || group.side !== side) {
            group = { side, tracks: [] };
            groups.push(group);
        }
        group.tracks.push(track);
    }

    const fragment = document.createDocumentFragment();
    const showSideHeadings = groups.some((group) => group.side);

    for (const group of groups) {
        const section = document.createElement("section");
        section.className = "discogs-tracklist-side";

        if (showSideHeadings) {
            const heading = document.createElement("div");
            heading.className = "discogs-tracklist-side-heading";

            const sideName = document.createElement("strong");
            sideName.textContent = group.side ? `Side ${group.side}` : "Other";
            const count = document.createElement("span");
            count.textContent = `${group.tracks.length} ${group.tracks.length === 1 ? "track" : "tracks"}`;
            heading.append(sideName, count);
            section.appendChild(heading);
        }

        const list = document.createElement("div");
        list.className = "discogs-tracklist-list";
        for (const track of group.tracks) {
            list.appendChild(makeTracklistRow(track, data.artist));
        }
        section.appendChild(list);
        fragment.appendChild(section);
    }

    panel.replaceChildren(fragment);
    renderedDiscogsTracklist = {
        releaseId,
        data,
        trackIndex: CURRENT_TRACK.discogsTrackIndex,
    };
}

function syncDiscogsTracklist() {
    const toggle = document.getElementById("discogs-tracklist-toggle");
    const panel = document.getElementById("discogs-tracklist-panel");
    if (!toggle || !panel || !CURRENT_TRACK.discogsReleaseId) return;

    const releaseId = String(CURRENT_TRACK.discogsReleaseId);
    const releaseChanged = toggle.dataset.releaseId !== releaseId;
    if (releaseChanged) {
        resetDiscogsTracklist({ preserveRelease: true });
        toggle.dataset.releaseId = releaseId;
    }

    const count = Number(CURRENT_TRACK.discogsTrackCount);
    setText(
        "discogs-tracklist-summary",
        Number.isFinite(count) && count > 0 ? `${count} ${count === 1 ? "track" : "tracks"}` : "Show full release",
    );

    if (toggle.getAttribute("aria-expanded") !== "true") return;
    const cached = discogsTracklistCache.get(releaseId);
    if (cached) renderDiscogsTracklist(cached);
}

async function toggleDiscogsTracklist() {
    const toggle = document.getElementById("discogs-tracklist-toggle");
    const panel = document.getElementById("discogs-tracklist-panel");
    if (!toggle || !panel || !CURRENT_TRACK.discogsReleaseId) return;

    const expanded = toggle.getAttribute("aria-expanded") === "true";
    if (expanded) {
        toggle.setAttribute("aria-expanded", "false");
        toggle.classList.remove("expanded");
        panel.classList.add("hidden");
        return;
    }

    const releaseId = String(CURRENT_TRACK.discogsReleaseId);
    toggle.dataset.releaseId = releaseId;
    toggle.setAttribute("aria-expanded", "true");
    toggle.classList.add("expanded");
    panel.classList.remove("hidden");

    const cached = discogsTracklistCache.get(releaseId);
    if (cached) {
        renderDiscogsTracklist(cached);
        return;
    }

    panel.classList.add("discogs-tracklist-message");
    panel.textContent = "Loading tracklist…";

    discogsTracklistRequest?.abort();
    const controller = new AbortController();
    discogsTracklistRequest = controller;

    try {
        const response = await fetch(`/api/discogs/releases/${encodeURIComponent(releaseId)}/tracklist`, {
            cache: "no-store",
            signal: controller.signal,
        });
        const data = await response.json();
        if (!response.ok || !data.ok) throw new Error(data.error || `Tracklist request failed: ${response.status}`);
        if (String(CURRENT_TRACK.discogsReleaseId || "") !== releaseId) return;

        discogsTracklistCache.set(releaseId, data);
        renderDiscogsTracklist(data);
        // Render the locally stored list immediately. Older Rust binaries may
        // need an additional (optional) MusicBrainz lookup for missing times.
        try {
            if (await fallbackMusicBrainzTrackDurations(data, releaseId, controller.signal)
                && String(CURRENT_TRACK.discogsReleaseId || "") === releaseId
                && !controller.signal.aborted) {
                // Same object is cached; invalidate the render identity so the
                // newly found durations appear without waiting for another song.
                renderedDiscogsTracklist = null;
                renderDiscogsTracklist(data);
            }
        } catch (lookupError) {
            if (lookupError.name !== "AbortError") console.warn("Optional track duration lookup failed:", lookupError);
        }
    } catch (error) {
        if (error.name === "AbortError") return;
        console.error(error);
        panel.classList.add("discogs-tracklist-message");
        panel.textContent = "Tracklist could not be loaded.";
    } finally {
        if (discogsTracklistRequest === controller) discogsTracklistRequest = null;
    }
}

function renderSideFlipPrompt() {
    const box = document.getElementById("discogs-side-flip");
    if (!box) return;

    const active = Boolean(CURRENT_TRACK.sideFlipPromptActive);
    box.classList.toggle("hidden", !active);
    if (!active) return;

    const fromSide = CURRENT_TRACK.sideFlipFromSide ? `Side ${CURRENT_TRACK.sideFlipFromSide}` : "Current side";
    const toSide = CURRENT_TRACK.sideFlipToSide ? `side ${CURRENT_TRACK.sideFlipToSide}` : "the next side";
    setText("discogs-side-flip-heading", `${fromSide} finished`);

    const nextParts = [];
    if (CURRENT_TRACK.sideFlipNextPosition) nextParts.push(CURRENT_TRACK.sideFlipNextPosition);
    if (CURRENT_TRACK.sideFlipNextTitle) nextParts.push(CURRENT_TRACK.sideFlipNextTitle);
    const nextText = nextParts.length ? ` Next: ${nextParts.join(" · ")}.` : "";
    setText("discogs-side-flip-detail", `Turn the record to ${toSide} to continue.${nextText}`);
}

function renderEmptyStatus(message = "No recognized song yet") {
    setText("now-playing-label", "Now playing");
    setText("song-artist", "");
    setText("song-title", message);
    setText("song-album", "");
    setText("song-genre", "");

    const genre = document.getElementById("song-genre");
    if (genre) genre.classList.add("hidden");

    const cover = document.getElementById("song-cover");
    if (cover) cover.src = "/static/images/logo.webp";

    document.getElementById("discogs-context")?.classList.add("hidden");
    document.getElementById("discogs-add-link")?.classList.add("hidden");
    document.getElementById("discogs-side-flip")?.classList.add("hidden");
    resetDiscogsTracklist();

    const songCard = document.querySelector(".song-card");
    if (songCard) songCard.style.setProperty("--song-bg", "#2b2b34");
}

function renderStatus(status) {
    document.dispatchEvent(new CustomEvent("vinylpi:visible-status", {
        detail: { mode: status.source || "off" },
    }));
    const nextTrackKey = getTrackKey({
        artist: status.artist,
        title: status.title,
        track_id: status.track_id,
    });
    const trackChanged = Boolean(currentTrackKey && nextTrackKey && currentTrackKey !== nextTrackKey);

    if (trackChanged) resetTrackDependentUI();

    updateCurrentTrack(status);
    currentTrackKey = getTrackKey();

    const isOff = CURRENT_TRACK.source === "off";
    if (isOff) {
        setText("now-playing-label", "Off");
        setText("song-artist", "");
        setText("song-title", CURRENT_TRACK.title || "Playback off");
        setText("song-album", "");
    } else {
        setText(
            "now-playing-label",
            status.runout_detected ? "Turn record · run-out groove" : status.recognition_source === "predicted" ? "Predicted track" : status.recognition_source === "unconfirmed" ? "Waiting for recognition" : CURRENT_TRACK.discogsMatchSource === "sequence_inferred" ? "Likely playing" : "Now playing",
        );
        setText("song-artist", CURRENT_TRACK.artist || "Unknown artist");
        setText("song-title", CURRENT_TRACK.title || "Unknown title");
        setText("song-album", CURRENT_TRACK.album);
    }

    const genre = document.getElementById("song-genre");
    if (genre) {
        genre.textContent = CURRENT_TRACK.genre;
        genre.classList.toggle("hidden", isOff || !CURRENT_TRACK.genre);
    }

    if (isOff) {
        document.getElementById("discogs-context")?.classList.add("hidden");
        document.getElementById("discogs-add-link")?.classList.add("hidden");
        document.getElementById("discogs-side-flip")?.classList.add("hidden");
        resetDiscogsTracklist();
    } else {
        renderDiscogsContext();
    }

    const cover = document.getElementById("song-cover");
    if (cover) {
        cover.src = CURRENT_TRACK.coverUrl || "/static/images/logo.webp";
        cover.onerror = () => {
            cover.onerror = null;
            cover.src = "/static/images/logo.webp";
        };
    }

    const songCard = document.querySelector(".song-card");
    if (songCard) {
        const color = Array.isArray(status.bg_color) && status.bg_color.length === 3
            ? `rgb(${status.bg_color.map(v => Math.max(0, Math.min(255, Number(v) || 0))).join(", ")})`
            : (typeof status.bg_color === "string" ? status.bg_color : "#2b2b34");
        songCard.style.setProperty("--song-bg", color);
    }
}

async function loadStatus() {
    try {
        const response = await fetch("/api/status", { cache: "no-store" });
        if (!response.ok) throw new Error(`Status request failed: ${response.status}`);

        const status = await response.json();
        if (!status || status.status === null) {
            renderEmptyStatus();
            return;
        }

        renderStatus(status);
    } catch (error) {
        console.error(error);
        renderEmptyStatus("Error loading track status");
    }
}

async function loadRecognizerStatus() {
    const statusElement = document.getElementById("rec-status-text");
    const toggle = document.getElementById("recognizerToggle");
    if (!statusElement || !toggle) return;

    try {
        const response = await fetch("/api/recognizer/status", { cache: "no-store" });
        if (!response.ok) throw new Error(`Recognizer request failed: ${response.status}`);

        const data = await response.json();
        const running = Boolean(data.running);
        toggle.checked = running;
        statusElement.classList.toggle("rec-status-running", running);
        statusElement.classList.toggle("rec-status-stopped", !running);
        statusElement.textContent = running ? "Running" : "Stopped";
    } catch (error) {
        console.error(error);
        statusElement.classList.remove("rec-status-running", "rec-status-stopped");
        statusElement.textContent = "Status unavailable";
    }
}

async function setRecognizerRunning(shouldRun) {
    const toggle = document.getElementById("recognizerToggle");
    const statusElement = document.getElementById("rec-status-text");
    if (!toggle || !statusElement) return;

    toggle.disabled = true;
    statusElement.textContent = "Changing status…";

    try {
        const endpoint = shouldRun ? "/api/recognizer/start" : "/api/recognizer/stop";
        const response = await fetch(endpoint, { method: "POST" });
        if (!response.ok) throw new Error(`Recognizer update failed: ${response.status}`);
    } catch (error) {
        console.error(error);
    } finally {
        await loadRecognizerStatus();
        toggle.disabled = false;
    }
}

function setLyricsToggleState(collapsed) {
    const button = document.getElementById("btn-lyrics-toggle");
    if (!button) return;

    const expanded = !collapsed;
    button.setAttribute("aria-expanded", String(expanded));
    button.setAttribute("aria-label", expanded ? "Collapse lyrics" : "Expand lyrics");
    button.title = expanded ? "Collapse lyrics" : "Expand lyrics";
}

function setLyricsLoading(loading) {
    document.getElementById("lyrics-loading")?.classList.toggle("hidden", !loading);
    const lyricsButton = document.getElementById("btn-lyrics");
    if (lyricsButton) {
        lyricsButton.disabled = loading;
        lyricsButton.setAttribute("aria-busy", String(loading));
    }
}

async function loadLyrics() {
    const box = document.getElementById("lyrics-box");
    const toggleButton = document.getElementById("btn-lyrics-toggle");
    const card = document.getElementById("lyrics-card");
    if (!box || !toggleButton) return;

    if (lyricsAbortController) return; // Avoid duplicate Genius requests.
    box.classList.add("hidden", "collapsed");
    box.textContent = "";
    toggleButton.classList.add("hidden");
    setLyricsToggleState(true);
    if (card) {
        card.classList.remove("hidden", "expanded");
    }

    const artist = CURRENT_TRACK.artist.trim();
    const title = CURRENT_TRACK.title.trim();
    const requestedTrackKey = getTrackKey();
    if (!artist || !title) {
        box.textContent = "No track information available.";
        box.classList.remove("hidden");
        return;
    }

    const controller = new AbortController();
    lyricsAbortController = controller;
    setLyricsLoading(true);

    try {
        const response = await fetch(
            `/api/lyrics?artist=${encodeURIComponent(artist)}&title=${encodeURIComponent(title)}`,
            { cache: "no-store", signal: controller.signal },
        );
        const result = await response.json();

        if (requestedTrackKey !== getTrackKey() || lyricsAbortController !== controller) return;

        box.classList.remove("hidden");
        if (!response.ok || !result.ok || !result.lyrics) {
            box.textContent = "No lyrics found. Opening Genius search…";
            window.open(
                `https://genius.com/search?q=${encodeURIComponent(`${artist} ${title}`)}`,
                "_blank",
                "noopener,noreferrer",
            );
            return;
        }

        if (result.lyrics_html) {
            // The API only returns a small, server-sanitized formatting subset
            // (<em>/<strong>/<br>) from Genius. This preserves performer-specific
            // emphasis without exposing arbitrary third-party HTML.
            box.innerHTML = result.lyrics_html;
        } else {
            box.textContent = result.lyrics;
        }
        toggleButton.classList.remove("hidden");
        setLyricsToggleState(true);
    } catch (error) {
        if (error.name === "AbortError") return;
        console.error(error);
        if (lyricsAbortController === controller && requestedTrackKey === getTrackKey()) {
            box.classList.remove("hidden");
            box.textContent = "Error loading lyrics.";
        }
    } finally {
        if (lyricsAbortController === controller) {
            lyricsAbortController = null;
            setLyricsLoading(false);
        }
    }
}

function openTrackInfoDrawer() {
    document.getElementById("track-info-drawer")?.classList.add("open");
    document.getElementById("info-backdrop")?.classList.remove("hidden");
}

function closeTrackInfoDrawer() {
    document.getElementById("track-info-drawer")?.classList.remove("open");
    document.getElementById("info-backdrop")?.classList.add("hidden");
}

function findFirstUrl(value, visited = new WeakSet()) {
    if (!value || typeof value !== "object") return "";
    if (visited.has(value)) return "";
    visited.add(value);

    for (const key of ["url", "href", "sharehref", "weburl"]) {
        if (typeof value[key] === "string" && value[key].startsWith("http")) return value[key];
    }

    for (const nested of Object.values(value)) {
        if (typeof nested === "string" && nested.startsWith("http")) return nested;
        if (nested && typeof nested === "object") {
            const result = findFirstUrl(nested, visited);
            if (result) return result;
        }
    }
    return "";
}

function extractTrackDetails(data) {
    const track = data?.track || {};
    const primaryGenre = track.genres?.primary;
    return {
        title: track.title || track.heading?.title || CURRENT_TRACK.title,
        artist: track.subtitle || track.heading?.subtitle || CURRENT_TRACK.artist,
        album: CURRENT_TRACK.album,
        genre: Array.isArray(primaryGenre) ? primaryGenre.join(", ") : (primaryGenre || CURRENT_TRACK.genre),
        url: findFirstUrl(track),
    };
}

function extractArtistDetails(data) {
    const artist = data?.artist || {};
    return {
        name: artist.name || artist.data?.attributes?.name || CURRENT_TRACK.artist,
        url: findFirstUrl(artist),
    };
}

function appendInfoRow(container, label, value) {
    if (!value) return;
    const row = document.createElement("div");
    row.className = "track-info-row";

    const strong = document.createElement("strong");
    strong.textContent = `${label}: `;
    row.append(strong, document.createTextNode(String(value)));
    container.appendChild(row);
}

function appendInfoLink(container, label, url) {
    if (!url) return;
    const row = document.createElement("div");
    row.className = "track-info-row";

    const link = document.createElement("a");
    link.className = "track-info-link";
    link.href = url;
    link.target = "_blank";
    link.rel = "noopener noreferrer";
    link.textContent = label;

    row.appendChild(link);
    container.appendChild(row);
}

function createInfoBlock(title) {
    const block = document.createElement("section");
    block.className = "track-info-block";
    const heading = document.createElement("h3");
    heading.textContent = title;
    block.appendChild(heading);
    return block;
}

function renderTrackInfo(data = {}) {
    const content = document.getElementById("track-info-content");
    if (!content) return;

    const track = extractTrackDetails(data);
    const artist = extractArtistDetails(data);
    setText("track-info-heading", track.title || "Track Info");

    const songBlock = createInfoBlock("Song");
    appendInfoRow(songBlock, "Title", track.title || "Unknown");
    appendInfoRow(songBlock, "Artist", track.artist || "Unknown");
    appendInfoRow(songBlock, "Album", track.album || "Unknown");
    appendInfoRow(songBlock, "Genre", track.genre);
    appendInfoRow(songBlock, "Duration", formatDuration(CURRENT_TRACK.durationMs));
    appendInfoRow(songBlock, "Shazam track ID", CURRENT_TRACK.trackId);
    appendInfoLink(songBlock, "Open Shazam track", track.url);

    const artistBlock = createInfoBlock("Artist");
    appendInfoRow(artistBlock, "Name", artist.name || "Unknown");
    appendInfoRow(artistBlock, "Shazam artist ID", CURRENT_TRACK.artistId);
    appendInfoLink(artistBlock, "Open Shazam artist", artist.url);

    const blocks = [songBlock, artistBlock];
    if (CURRENT_TRACK.discogsReleaseId) {
        const discogsBlock = createInfoBlock("Discogs collection");
        appendInfoRow(discogsBlock, "Position", CURRENT_TRACK.discogsPosition);
        appendInfoRow(discogsBlock, "Side", CURRENT_TRACK.discogsSide);
        appendInfoRow(discogsBlock, "Year", CURRENT_TRACK.discogsYear);
        appendInfoRow(discogsBlock, "Label", CURRENT_TRACK.discogsLabel);
        appendInfoRow(discogsBlock, "Catalog number", CURRENT_TRACK.discogsCatalogNumber);
        appendInfoRow(
            discogsBlock,
            "Match",
            `${CURRENT_TRACK.discogsMatchSource === "sequence_inferred" ? "Sequence estimate" : (CURRENT_TRACK.discogsMatchSource === "sequence" ? "Record sequence" : "Collection")}${CURRENT_TRACK.discogsConfidence !== null ? ` (${Math.round(Number(CURRENT_TRACK.discogsConfidence) * 100)}%)` : ""}`,
        );
        appendInfoLink(
            discogsBlock,
            "Open Discogs release",
            `https://www.discogs.com/release/${CURRENT_TRACK.discogsReleaseId}`,
        );
        blocks.push(discogsBlock);
    }

    content.replaceChildren(...blocks);
}

async function showTrackInfo() {
    const content = document.getElementById("track-info-content");
    const requestedTrackKey = getTrackKey();
    openTrackInfoDrawer();
    if (content) content.textContent = "Loading Shazam info…";

    if (!CURRENT_TRACK.trackId && !CURRENT_TRACK.artistId) {
        renderTrackInfo();
        return;
    }

    trackInfoAbortController?.abort();
    const controller = new AbortController();
    trackInfoAbortController = controller;

    try {
        const params = new URLSearchParams();
        if (CURRENT_TRACK.trackId) params.set("track_id", CURRENT_TRACK.trackId);
        if (CURRENT_TRACK.artistId) params.set("artist_id", CURRENT_TRACK.artistId);

        const response = await fetch(`/api/shazam/info?${params.toString()}`, {
            cache: "no-store",
            signal: controller.signal,
        });
        const data = await response.json();
        if (requestedTrackKey !== getTrackKey()) return;
        renderTrackInfo(response.ok && data.ok ? data : {});
    } catch (error) {
        if (error.name === "AbortError") return;
        console.error(error);
        if (requestedTrackKey === getTrackKey()) renderTrackInfo();
    } finally {
        if (trackInfoAbortController === controller) trackInfoAbortController = null;
    }
}

function startStatusFallbackPolling() {
    if (!statusInterval) statusInterval = window.setInterval(loadStatus, 2000);
}

function stopStatusFallbackPolling() {
    if (statusInterval) window.clearInterval(statusInterval);
    statusInterval = null;
}

function startRecognizerPolling() {
    if (!recognizerInterval) recognizerInterval = window.setInterval(loadRecognizerStatus, 5000);
}

function stopRecognizerPolling() {
    if (recognizerInterval) window.clearInterval(recognizerInterval);
    recognizerInterval = null;
}

function connectStatusEvents() {
    if (statusEventSource || typeof EventSource === "undefined") {
        if (typeof EventSource === "undefined") startStatusFallbackPolling();
        return;
    }

    statusEventSource = new EventSource("/api/events");
    statusEventSource.addEventListener("open", () => {
        stopStatusFallbackPolling();
    });
    statusEventSource.addEventListener("status", (event) => {
        try {
            const status = JSON.parse(event.data);
            if (!status || status.status === null) {
                renderEmptyStatus();
                return;
            }
            renderStatus(status);
        } catch (error) {
            console.error("Invalid status event", error);
        }
    });
    statusEventSource.addEventListener("error", () => {
        startStatusFallbackPolling();
    });
}

function disconnectStatusEvents() {
    statusEventSource?.close();
    statusEventSource = null;
}

document.addEventListener("DOMContentLoaded", () => {
    document.getElementById("recognizerToggle")?.addEventListener("change", (event) => {
        setRecognizerRunning(event.target.checked);
    });
    document.getElementById("btn-lyrics")?.addEventListener("click", loadLyrics);
    document.getElementById("btn-track-info")?.addEventListener("click", showTrackInfo);
    document.getElementById("discogs-tracklist-toggle")?.addEventListener("click", toggleDiscogsTracklist);
    document.getElementById("btn-track-info-close")?.addEventListener("click", closeTrackInfoDrawer);
    document.getElementById("info-backdrop")?.addEventListener("click", closeTrackInfoDrawer);

    document.getElementById("btn-lyrics-toggle")?.addEventListener("click", () => {
        const box = document.getElementById("lyrics-box");
        const card = document.getElementById("lyrics-card");
        const button = document.getElementById("btn-lyrics-toggle");
        if (!box || !button) return;

        const collapsed = box.classList.toggle("collapsed");
        card?.classList.toggle("expanded", !collapsed);
        setLyricsToggleState(collapsed);
    });

    document.addEventListener("keydown", (event) => {
        if (event.key === "Escape") closeTrackInfoDrawer();
    });

    loadStatus();
    loadRecognizerStatus();
    connectStatusEvents();
    startRecognizerPolling();
});

document.addEventListener("visibilitychange", () => {
    if (document.hidden) {
        disconnectStatusEvents();
        stopStatusFallbackPolling();
        stopRecognizerPolling();
        return;
    }

    loadStatus();
    loadRecognizerStatus();
    connectStatusEvents();
    startRecognizerPolling();
});
