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
    if (!url.startsWith("/")) link.target = "_blank";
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
        appendInfoLink(discogsBlock, "View in Collection",
            "/collection.html?release=" + encodeURIComponent(CURRENT_TRACK.discogsReleaseId));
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
            "Data provided by Discogs.",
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
