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
    spotifyAlbumId: "",
    spotifyAlbumArtist: "",
    spotifyAlbumTrackCount: null,
    spotifyDiscNumber: null,
    spotifyTrackNumber: null,
    spotifyAccountId: "",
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
    const source = track.source || "vinyl";
    // Shazam can return different recording IDs for the same vinyl track.
    if (source !== "vinyl" && trackId) return `${source}:id:${trackId}`;

    const artist = String(track.artist || "").trim().toLocaleLowerCase();
    const original = source === "vinyl" && (track.shazamOriginalTitle || track.shazam_original_title);
    const title = String(original || track.title || "").trim().toLocaleLowerCase();
    if (!artist && !title && trackId) return `${source}:id:${trackId}`;
    return artist || title ? `${source}:text:${artist}|${title}` : "";
}

function resetTrackDependentUI() {
    lyricsAbortController?.abort();
    lyricsAbortController = null;
    setLyricsLoading(false);
    clearSyncedLyrics();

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
    CURRENT_TRACK.shazamOriginalTitle = status.shazam_original_title || "";
    CURRENT_TRACK.album = status.album || "";
    CURRENT_TRACK.genre = status.genre || "";
    CURRENT_TRACK.coverUrl = status.cover_url || "";
    CURRENT_TRACK.trackId = status.track_id || "";
    CURRENT_TRACK.artistId = status.artist_id || "";
    CURRENT_TRACK.durationMs = status.duration_ms || null;
    CURRENT_TRACK.source = status.source || "vinyl";
    CURRENT_TRACK.spotifyUrl = status.spotify_url || "";
    CURRENT_TRACK.spotifyAlbumId = status.spotify_album_id || "";
    CURRENT_TRACK.spotifyAlbumArtist = status.spotify_album_artist || status.artist || "";
    CURRENT_TRACK.spotifyAlbumTrackCount = status.spotify_album_track_count ?? null;
    CURRENT_TRACK.spotifyDiscNumber = status.spotify_disc_number ?? null;
    CURRENT_TRACK.spotifyTrackNumber = status.spotify_track_number ?? null;
    CURRENT_TRACK.spotifyAccountId = status.spotify_account_id || "";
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

document.addEventListener("DOMContentLoaded", () => {
    document.getElementById("recognizerToggle")?.addEventListener("change", (event) => {
        setRecognizerRunning(event.target.checked);
    });
    document.getElementById("btn-lyrics")?.addEventListener("click", loadLyrics);
    document.getElementById("btn-track-info")?.addEventListener("click", showTrackInfo);
    document.getElementById("album-tracklist-toggle")?.addEventListener("click", toggleAlbumTracklist);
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
        updateSyncedLyrics(playbackPosition(playbackAnchor), true);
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
