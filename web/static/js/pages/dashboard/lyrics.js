let syncedLyricLines = [];
let vinylLyrics = null;
let activeLyricIndex = -1;

function findActiveLyric(lines, position) {
    if (!validPlaybackNumber(position)) return -1;
    let low = 0;
    let high = lines.length;
    while (low < high) {
        const mid = Math.floor((low + high) / 2);
        if (lines[mid].time_ms <= position) low = mid + 1;
        else high = mid;
    }
    return low - 1;
}

function showLyricsSource(source, timed = false) {
    const label = document.getElementById("lyrics-source");
    if (!label) return;
    const provider = source === "lrclib" && !timed ? "LRCLIB" : source === "genius" ? "Genius" : "";
    label.textContent = provider ? provider + (timed ? " · Timed lyrics" : " · Plain text") : "";
    label.classList.toggle("hidden", !provider);
}

function clearSyncedLyrics() {
    showLyricsSource(null);
    vinylLyrics = null;
    syncedLyricLines = [];
    activeLyricIndex = -1;
    const box = document.getElementById("lyrics-box");
    box?.classList.remove("synced");
    if (box) box.scrollTop = 0;
}

function updateSyncedLyrics(position, forceScroll = false) {
    const box = document.getElementById("lyrics-box");
    if (!box) return;
    // Keep both forms so a later valid match can resume without a second fetch.
    if (vinylLyrics && position === null && syncedLyricLines.length) {
        syncedLyricLines = [];
        activeLyricIndex = -1;
        box.classList.remove("synced");
        box.textContent = vinylLyrics.lyrics;
        showLyricsSource(vinylLyrics.source);
        box.scrollTop = 0;
    } else if (vinylLyrics && position !== null && !syncedLyricLines.length) {
        if (!renderSyncedLyrics(box, vinylLyrics.synced_lines)) return;
        showLyricsSource(vinylLyrics.source, true);
        forceScroll = true;
    }
    if (!syncedLyricLines.length) return;
    const next = findActiveLyric(syncedLyricLines, position);
    if (next === activeLyricIndex && !forceScroll) return;
    const old = box.children[activeLyricIndex];
    old?.classList.remove("active");
    old?.removeAttribute("aria-current");
    activeLyricIndex = next;
    const active = box.children[next];
    if (active && syncedLyricLines[next].text.trim()) {
        active.classList.add("active");
        active.setAttribute("aria-current", "true");
    }
    // Scroll only the lyrics viewport, never the whole dashboard.
    if (active && position !== null) {
        box.scrollTop += active.getBoundingClientRect().top - box.getBoundingClientRect().top
            - (box.clientHeight - active.offsetHeight) / 2;
    } else if (position !== null) {
        box.scrollTop = 0;
    }
}

function renderSyncedLyrics(box, lines) {
    syncedLyricLines = lines.filter(line => validPlaybackNumber(line.time_ms) && typeof line.text === "string")
        .sort((a, b) => a.time_ms - b.time_ms);
    if (!syncedLyricLines.some(line => line.text.trim())) {
        clearSyncedLyrics();
        return false;
    }
    box.classList.add("synced");
    box.replaceChildren(...syncedLyricLines.map(line => {
        const element = document.createElement("span");
        element.className = "synced-lyric-line";
        element.textContent = line.text;
        if (!line.text.trim()) element.classList.add("instrumental-gap");
        return element;
    }));
    return true;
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

    if (lyricsAbortController) return; // Avoid duplicate lyrics requests.
    clearSyncedLyrics();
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
        const query = new URLSearchParams({ artist, title });
        if (CURRENT_TRACK.album) query.set("album", CURRENT_TRACK.album);
        if (validPlaybackNumber(CURRENT_TRACK.durationMs) && CURRENT_TRACK.durationMs > 0) {
            query.set("duration_ms", String(CURRENT_TRACK.durationMs));
        }
        const response = await fetch(
            `/api/lyrics?${query}`,
            { cache: "no-store", signal: controller.signal },
        );
        const result = await response.json();

        if (requestedTrackKey !== getTrackKey() || lyricsAbortController !== controller) return;

        box.classList.remove("hidden");
        if (response.ok && result.ok && result.instrumental) {
            box.textContent = "Instrumental track.";
            return;
        }
        if (!response.ok || !result.ok || !result.lyrics) {
            box.textContent = "No lyrics found. Opening Genius search…";
            window.open(
                `https://genius.com/search?q=${encodeURIComponent(`${artist} ${title}`)}`,
                "_blank",
                "noopener,noreferrer",
            );
            return;
        }

        const timed = Array.isArray(result.synced_lines) && result.synced_lines.length > 0;
        if (CURRENT_TRACK.source === "vinyl" && timed) {
            vinylLyrics = result;
        }
        const position = playbackPosition(playbackAnchor);
        const canSync = CURRENT_TRACK.source === "spotify" || (vinylLyrics && position !== null);
        if (canSync && timed && renderSyncedLyrics(box, result.synced_lines)) {
            updateSyncedLyrics(position, true);
        } else if (result.lyrics_html) {
            // The API only returns a small, server-sanitized formatting subset
            // (<em>/<strong>/<br>) from Genius. This preserves performer-specific
            // emphasis without exposing arbitrary third-party HTML.
            box.innerHTML = result.lyrics_html;
        } else {
            box.textContent = result.lyrics;
        }
        showLyricsSource(result.source, syncedLyricLines.length > 0);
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
