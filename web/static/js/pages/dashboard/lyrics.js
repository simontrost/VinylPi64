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
