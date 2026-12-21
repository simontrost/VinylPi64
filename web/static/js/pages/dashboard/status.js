function renderEmptyStatus(message = "No recognized song yet") {
    if (currentTrackKey) resetTrackDependentUI();
    updateCurrentTrack({ source: "off" });
    currentTrackKey = "";
    updatePlayback({ source: "off" });
    renderRecordHint({});
    renderSpotifyAlbumLink();
    renderDiscogsAlbumLink();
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
    syncAlbumTracklist();

    const songCard = document.querySelector(".song-card");
    if (songCard) songCard.style.setProperty("--song-bg", "#2b2b34");
}

function renderStatus(status) {
    document.dispatchEvent(new CustomEvent("vinylpi:visible-status", {
        detail: { mode: status.source || "off" },
    }));
    const nextTrackKey = getTrackKey(status);
    const trackChanged = Boolean(currentTrackKey && nextTrackKey && currentTrackKey !== nextTrackKey);

    if (trackChanged) resetTrackDependentUI();

    const continuing = Boolean(nextTrackKey && nextTrackKey === currentTrackKey);
    if (continuing && isActiveVinyl(status) && !(status.duration_ms > 0) && CURRENT_TRACK.durationMs > 0) {
        status = { ...status, duration_ms: CURRENT_TRACK.durationMs };
    }
    updateCurrentTrack(status);
    currentTrackKey = getTrackKey();
    updatePlayback(status, continuing);
    renderRecordHint(status);
    renderSpotifyAlbumLink();
    renderDiscogsAlbumLink();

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
    } else {
        renderDiscogsContext();
    }
    syncAlbumTracklist();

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

function renderSpotifyAlbumLink() {
    const actions = document.getElementById("album-spotify-actions");
    const app = document.getElementById("album-spotify-link");
    const web = document.getElementById("album-spotify-web");
    const id = CURRENT_TRACK.spotifyAlbumId;
    const available = CURRENT_TRACK.source === "spotify" && /^[a-zA-Z0-9]{22}$/.test(id);
    actions.classList.toggle("hidden", !available);
    if (available) {
        app.href = `spotify:album:${id}`;
        web.href = `https://open.spotify.com/album/${id}`;
    } else {
        app.removeAttribute("href");
        web.removeAttribute("href");
    }
}

function renderDiscogsAlbumLink() {
    const actions = document.getElementById("album-discogs-actions");
    const link = document.getElementById("album-discogs-link");
    const id = CURRENT_TRACK.discogsReleaseId;
    const available = CURRENT_TRACK.source === "vinyl" && Number.isSafeInteger(id) && id > 0;
    actions.classList.toggle("hidden", !available);
    if (available) {
        // Discogs associates this HTTPS route with its mobile apps.
        link.href = `https://www.discogs.com/release/${id}`;
        document.getElementById("context-source").href = link.href;
    } else {
        link.removeAttribute("href");
    }
}

function renderRecordHint(status) {
    const container = document.getElementById("selected-record");
    if (!container) return;
    const selected = status.selected_record;
    const id = String(selected?.selection_id ?? "");
    const visible = Boolean(selected && !selected.acknowledged && id !== handledHint);
    if (!visible || container.dataset.selection !== id) {
        document.getElementById("selected-record-error")?.classList.add("hidden");
    }
    container.dataset.selection = id;
    container.classList.toggle("hidden", !visible);
    if (!visible) return;

    const matched = status.is_playing && status.discogs_release_id === selected.release_id;
    const state = document.getElementById("selected-record-state");
    const title = document.getElementById("selected-record-title");
    const source = document.getElementById("hint-source");
    if (source) {
        source.href = "https://www.discogs.com/release/" + encodeURIComponent(selected.release_id);
        // The adjacent track block already links to this exact pressing.
        source.hidden = status.source === "vinyl" && selected.release_id > 0
            && status.discogs_release_id === selected.release_id;
    }
    const stateLabel = matched ? "Selected pressing" : "Recognition hint";
    const titleLabel = [selected.title, selected.artist].filter(Boolean).join(" — ");
    if (state.textContent !== stateLabel) state.textContent = stateLabel;
    if (title.textContent !== titleLabel) title.textContent = titleLabel;
}

let handledHint = null;
async function respondToHint(accept) {
    const container = document.getElementById("selected-record");
    const id = container.dataset.selection;
    const buttons = container.querySelectorAll("button");
    const feedback = document.getElementById("selected-record-error");
    buttons.forEach(button => button.disabled = true);
    feedback.classList.add("hidden");
    try {
        const path = "/api/discogs/selection";
        const url = accept ? path + "/" + id + "/accept" : path + "?selection_id=" + id;
        const response = await fetch(url, { method: accept ? "POST" : "DELETE" });
        if (!response.ok) throw new Error();
        handledHint = id;
        if (container.dataset.selection === id) container.classList.add("hidden");
    } catch {
        if (container.dataset.selection === id) {
            feedback.textContent = "Could not update recognition hint. Please retry.";
            feedback.classList.remove("hidden");
        }
    } finally {
        buttons.forEach(button => button.disabled = false);
        await loadStatus();
    }
}

document.getElementById("selected-record-clear")?.addEventListener("click", () => respondToHint(false));
document.getElementById("selected-record-accept")?.addEventListener("click", () => respondToHint(true));

// A live event supersedes any older HTTP snapshot still in flight.
let statusRevision = 0;
let appliedRevision = 0;
async function loadStatus() {
    const revision = ++statusRevision;
    try {
        const response = await fetch("/api/status", { cache: "no-store" });
        if (!response.ok) throw new Error(`Status request failed: ${response.status}`);

        const status = await response.json();
        if (revision <= appliedRevision) return;
        appliedRevision = revision;
        if (!status || status.status === null) {
            renderEmptyStatus();
            return;
        }

        renderStatus(status);
    } catch (error) {
        console.error(error);
        // Network errors do not establish that playback stopped.
        if (!currentTrackKey && revision === statusRevision) renderEmptyStatus("Error loading track status");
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
            appliedRevision = ++statusRevision;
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
    appliedRevision = ++statusRevision;
    statusEventSource?.close();
    statusEventSource = null;
}
