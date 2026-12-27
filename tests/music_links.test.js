const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const context = vm.createContext({ URLSearchParams });
vm.runInContext(fs.readFileSync(path.join(__dirname, "../web/static/js/collection_links.js"), "utf8"), context);

function link(kind, scope, fields) {
    const element = { classList: { add() {} } };
    context.musicLink(element, fields, kind, scope, "2025");
    return element;
}

test("Spotify routes to a track, artist or album without using Collection", () => {
    const spotify_id = "1234567890abcdefghijAB";
    for (const [kind, type] of [["song", "track"], ["artist", "artist"], ["album", "album"]]) {
        const a = link(kind, "spotify", { spotify_id });
        assert.equal(a.href, "https://open.spotify.com/" + type + "/" + spotify_id);
        assert.equal(a.target, "_blank");
        assert.match(a.rel, /noopener/);
    }
});

test("Spotify imports without a usable ID fall back to encoded Spotify search", () => {
    const item = { artist: "A & B", title: "Title #1", spotify_id: "../invalid" };
    assert.equal(link("song", "spotify", item).href, "https://open.spotify.com/search/A%20%26%20B%20Title%20%231");
});

test("Combined keeps search type, title, source and period in Explore", () => {
    for (const kind of ["artist", "album", "song"]) {
        const title = "A & B #1";
        const a = link(kind, "combined", kind === "song" ? { title } : { name: title });
        const url = new URL(a.href, "http://localhost");
        assert.equal(url.pathname, "/recent.html");
        assert.deepEqual(Object.fromEntries(url.searchParams), {
            view: "explore", scope: "combined", year: "2025", type: kind, q: title,
        });
    }
});

test("Vinyl keeps the pressing, artist search and album links", () => {
    const item = { release_id: 7, artist: "Pink Floyd", album: "Meddle", title: "Echoes" };
    assert.equal(link("song", "vinyl", item).href, "/collection.html?release=7&album=Meddle&artist=Pink+Floyd&track=Echoes");
    assert.equal(link("artist", "vinyl", { name: item.artist }).href, "/collection.html?artist=Pink+Floyd");
    assert.equal(link("album", "vinyl", { name: item.album, artist: item.artist }).href, "/collection.html?album=Meddle&artist=Pink+Floyd");
});
