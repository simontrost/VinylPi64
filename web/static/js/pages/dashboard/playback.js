// Advance locally between Spotify samples or fresh Shazam matches.
let playbackAnchor = null;

function validPlaybackNumber(value) {
    return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

function playbackPosition(anchor, now = performance.now()) {
    if (!anchor) return null;
    const elapsed = anchor.playing ? Math.max(0, now - anchor.receivedAt) : 0;
    const position = anchor.position + Math.min(elapsed, anchor.remainingFreshMs);
    return Math.min(anchor.duration, position);
}

function isActiveVinyl(status) {
    return status.source === "vinyl" && status.recognition_source === "shazam"
        && status.is_playing === true && !status.restored && !status.runout_detected
        && !status.side_flip_prompt_active;
}

function makePlaybackAnchor(status, now = performance.now()) {
    const vinyl = status.source === "vinyl";
    if (vinyl && !isActiveVinyl(status)) return null;
    const knownDuration = validPlaybackNumber(status.duration_ms) && status.duration_ms > 0;
    if ((!vinyl && !["spotify", "alexa"].includes(status.source)) || status.restored || (!vinyl && status.error)
        || !validPlaybackNumber(status.progress_ms)
        || (!vinyl && !knownDuration)
        || !validPlaybackNumber(status.playback_observed_at)
        || !validPlaybackNumber(status.server_time_ms)) return null;
    if (vinyl && status.server_time_ms < status.playback_observed_at) return null;
    const age = Math.max(0, status.server_time_ms - status.playback_observed_at);
    const poll = validPlaybackNumber(status.playback_poll_ms) ? status.playback_poll_ms : 2000;
    // Vinyl stops on the engine's fallback event, even during a capture.
    // A second browser timeout would cut off longer fallback intervals.
    const freshness = vinyl ? Infinity : Math.max(5000, poll * 2 + 2000);
    const playing = status.is_playing === true;
    if (playing && age > freshness) return null;
    // A Shazam offset can time lyrics even before a track length is available.
    const duration = knownDuration ? status.duration_ms : Infinity;
    if (vinyl && status.progress_ms > duration) return null;
    const position = status.progress_ms + (playing ? age : 0);
    return {
        position: Math.min(duration, position),
        duration,
        receivedAt: now,
        remainingFreshMs: Math.max(0, freshness - age),
        playing,
    };
}

function formatPlaybackTime(ms) {
    const seconds = Math.max(0, Math.floor(ms / 1000));
    return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

function updatePlayback(status, continuing = false) {
    const progress = document.getElementById("song-playback-progress");
    const duration = document.getElementById("song-duration");
    const next = makePlaybackAnchor(status);
    // Keep the original time reference across incomplete matches, never across fallback.
    if (next || !continuing || !isActiveVinyl(status)) {
        playbackAnchor = next;
    } else if (playbackAnchor && validPlaybackNumber(status.duration_ms) && status.duration_ms > 0) {
        playbackAnchor.duration = status.duration_ms;
    }
    const hasDuration = Boolean(status.artist && status.title && validPlaybackNumber(status.duration_ms) && status.duration_ms > 0);
    const showProgress = Boolean(playbackAnchor && Number.isFinite(playbackAnchor.duration) && hasDuration);
    progress?.classList.toggle("hidden", !showProgress);
    const showDuration = status.source !== "off" && hasDuration && !showProgress;
    duration?.classList.toggle("hidden", !showDuration);
    if (showDuration) setText("song-duration", `Duration · ${formatDuration(status.duration_ms)}`);
    renderPlaybackClock();
}

function renderPlaybackClock() {
    const position = playbackPosition(playbackAnchor);
    const bar = document.getElementById("song-progress-track");
    if (position !== null && playbackAnchor && Number.isFinite(playbackAnchor.duration) && bar) {
        const percent = 100 * position / playbackAnchor.duration;
        document.getElementById("song-progress-fill").style.width = `${percent}%`;
        setText("song-progress-elapsed", formatPlaybackTime(position));
        setText("song-progress-total", formatDuration(playbackAnchor.duration));
        bar.setAttribute("aria-valuenow", String(Math.floor(percent)));
        bar.setAttribute("aria-valuetext", `${formatPlaybackTime(position)} of ${formatDuration(playbackAnchor.duration)}`);
    }
    updateSyncedLyrics(position);
}

document.addEventListener("DOMContentLoaded", () => {
    window.setInterval(() => {
        if (!document.hidden) renderPlaybackClock();
    }, 200);
});
