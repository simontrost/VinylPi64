// A read-only clock based on the existing Spotify observation stream. No extra
// requests to Spotify; use a monotonic browser clock between observations.
let playbackAnchor = null;

function validPlaybackNumber(value) {
    return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

function playbackPosition(anchor, now = performance.now()) {
    if (!anchor) return null;
    const elapsed = anchor.playing ? Math.max(0, now - anchor.receivedAt) : 0;
    return Math.min(anchor.duration, anchor.position + Math.min(elapsed, anchor.remainingFreshMs));
}

function makePlaybackAnchor(status, now = performance.now()) {
    if (status.source !== "spotify" || status.restored || status.error
        || !validPlaybackNumber(status.progress_ms)
        || !validPlaybackNumber(status.duration_ms) || status.duration_ms <= 0
        || !validPlaybackNumber(status.playback_observed_at)
        || !validPlaybackNumber(status.server_time_ms)) return null;
    const age = Math.max(0, status.server_time_ms - status.playback_observed_at);
    const poll = validPlaybackNumber(status.playback_poll_ms) ? status.playback_poll_ms : 2000;
    const freshness = Math.max(5000, poll * 2 + 2000);
    const playing = status.is_playing === true;
    if (playing && age > freshness) return null;
    return {
        position: Math.min(status.duration_ms, status.progress_ms + (playing ? age : 0)),
        duration: status.duration_ms,
        receivedAt: now,
        remainingFreshMs: Math.max(0, freshness - age),
        playing,
    };
}

function formatPlaybackTime(ms) {
    const seconds = Math.max(0, Math.floor(ms / 1000));
    return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

function updatePlayback(status) {
    const progress = document.getElementById("song-playback-progress");
    const duration = document.getElementById("song-duration");
    playbackAnchor = makePlaybackAnchor(status);
    const hasDuration = Boolean(status.artist && status.title && validPlaybackNumber(status.duration_ms) && status.duration_ms > 0);
    progress?.classList.toggle("hidden", !playbackAnchor);
    // In Vinyl mode we know the total length, not the current position. Also
    // show the known length alone when Spotify has no fresh playback sample.
    const showDuration = status.source !== "off" && hasDuration && !playbackAnchor;
    duration?.classList.toggle("hidden", !showDuration);
    if (showDuration) setText("song-duration", `Duration · ${formatDuration(status.duration_ms)}`);
    renderPlaybackClock();
}

function renderPlaybackClock() {
    const position = playbackPosition(playbackAnchor);
    const bar = document.getElementById("song-progress-track");
    if (position !== null && playbackAnchor && bar) {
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
