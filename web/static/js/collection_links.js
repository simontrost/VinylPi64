// History carries the actual release when available. Rankings can span pressings.
function collectionLink(element, item, albumOnly = false) {
    const params = new URLSearchParams();
    if (item.release_id) params.set("release", item.release_id);
    const album = albumOnly ? item.name || item.title : item.album;
    if (album) params.set("album", album);
    if (item.artist) params.set("artist", item.artist);
    if (!albumOnly && item.title) params.set("track", item.title);
    element.href = "/collection.html?" + params;
    element.title = "View in Collection";
    element.classList.add("collection-target");
}

// Scope controls ranking links. History rows use the actual playback source.
function musicLink(element, item, kind, source, year = "all") {
    const title = item.name || item.title || "";
    const artist = kind === "artist" ? title : item.artist;
    if (source === "vinyl") {
        collectionLink(element, kind === "artist" ? { artist } : item, kind === "album");
        return;
    }
    element.classList.add("collection-target");
    if (source === "combined") {
        const params = new URLSearchParams({
            view: "explore", scope: source, year, type: kind, q: title.slice(0, 120),
        });
        element.href = "/recent.html?" + params;
        element.title = "View in Listening History";
        return;
    }

    const type = kind === "song" ? "track" : kind;
    const direct = /^[a-zA-Z0-9]{22}$/.test(item.spotify_id || "");
    const query = kind === "artist" ? title : [artist, title].filter(Boolean).join(" ");
    element.href = "https://open.spotify.com/" + (direct
        ? type + "/" + item.spotify_id
        : "search/" + encodeURIComponent(query));
    element.title = direct ? "Open in Spotify" : "Search Spotify";
    element.target = "_blank";
    element.rel = "noopener noreferrer";
}
