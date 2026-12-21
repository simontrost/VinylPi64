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

    if (!matched) return;
    const releaseLink = document.getElementById("dashboard-release");
    if (releaseLink) releaseLink.href = "/collection.html?release=" + encodeURIComponent(CURRENT_TRACK.discogsReleaseId);
    const savedTracklist = cachedAlbumTracklist(`vinyl:${CURRENT_TRACK.discogsReleaseId}`);
    if (savedTracklist) reconcileDiscogsTracklist(savedTracklist.tracks);
    renderDiscogsTrackStatus();
}

function renderDiscogsTrackStatus() {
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
