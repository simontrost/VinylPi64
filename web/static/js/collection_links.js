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
