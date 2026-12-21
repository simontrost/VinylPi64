const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

function dashboard() {
    const noop = () => {};
    const nodes = {};
    function get(id) {
        const flags = new Set();
        return nodes[id] ??= {
            dataset: {}, style: {}, addEventListener: noop, removeAttribute: noop, setAttribute: noop,
            classList: {
                add: (...keys) => keys.forEach(k => flags.add(k)),
                remove: (...keys) => keys.forEach(k => flags.delete(k)),
                toggle: (k, on) => on ? flags.add(k) : flags.delete(k),
                contains: k => flags.has(k),
            },
        };
    }
    const ctx = vm.createContext({
        performance: { now: () => 100 }, console: {error: noop}, CustomEvent: class {},
        document: { getElementById: get, querySelector: noop, addEventListener: noop, dispatchEvent: noop },
        closeTrackInfoDrawer: noop, renderDiscogsContext: noop, syncAlbumTracklist: noop,
        setLyricsLoading: noop, setLyricsToggleState: noop, clearSyncedLyrics: noop, updateSyncedLyrics: noop,
    });
    for (const file of ["dashboard/status", "dashboard/playback", "dashboard"]) {
        vm.runInContext(fs.readFileSync(path.join(__dirname, "../web/static/js/pages", file + ".js"), "utf8"), ctx);
    }
    const song = {
        source: "vinyl", artist: "The Doors", title: "Soul Kitchen", track_id: "a",
        is_playing: true, recognition_source: "shazam", duration_ms: 210000,
        progress_ms: 118000, playback_observed_at: 10000, server_time_ms: 10000,
    };
    const send = patch => ctx.renderStatus({...song, ...patch});
    send({});
    const lyrics = get("lyrics-card").classList;
    lyrics.add("expanded");
    return {ctx, send, lyrics, bar: get("song-playback-progress").classList,
        elapsed: () => get("song-progress-elapsed").textContent};
}

test("Vinyl lyrics survive provider IDs and Discogs title edits, then close on a new song", () => {
    const {send, lyrics, ctx} = dashboard();
    const key = ctx.getTrackKey();
    for (const track_id of ["b", null, "a"]) {
        send({track_id, title:"Soul Kitchen (Mono)", shazam_original_title:"Soul Kitchen"});
        assert.equal(lyrics.contains("expanded"), true);
        assert.equal(ctx.getTrackKey(), key);
    }
    send({title:"The Crystal Ship", track_id:"c"});
    assert.equal(lyrics.contains("expanded"), false);
});

test("Missing length or offset keeps the vinyl clock, fresh samples resync, fallback clears it", () => {
    const {send, bar, elapsed} = dashboard();
    send({duration_ms:null, progress_ms:125000});
    assert.equal(bar.contains("hidden"), false);
    assert.equal(elapsed(), "2:05");
    send({progress_ms:null, playback_observed_at:null});
    assert.equal(bar.contains("hidden"), false);
    send({progress_ms:134000});
    assert.equal(elapsed(), "2:14");
    send({is_playing:false});
    assert.equal(bar.contains("hidden"), true);
    send({progress_ms:null});
    assert.equal(bar.contains("hidden"), true);
});

test("Never transfer a vinyl clock across tracks, predictions, side changes or runout", () => {
    for (const patch of [{title:"Next",track_id:"b"}, {recognition_source:"predicted"},
        {restored:true}, {side_flip_prompt_active:true}, {runout_detected:true}]) {
        const {send, bar} = dashboard();
        send({...patch, progress_ms:null});
        assert.equal(bar.contains("hidden"), true);
    }
});

test("A transient HTTP failure does not clear an expanded song", async () => {
    const {ctx, lyrics, bar} = dashboard();
    ctx.fetch = async () => ({ok:false,status:503});
    await ctx.loadStatus();
    assert.equal(lyrics.contains("expanded"), true);
    assert.equal(bar.contains("hidden"), false);
});

test("A delayed HTTP snapshot cannot undo a newer Shazam event", async () => {
    const {ctx, lyrics, elapsed} = dashboard();
    const events = {};
    ctx.EventSource = class { addEventListener(name, fn) { events[name] = fn; } };
    ctx.connectStatusEvents();
    let resolve;
    ctx.fetch = () => new Promise(done => { resolve = done; });
    const pending = ctx.loadStatus();
    events.status({data:JSON.stringify({
        source:"vinyl", artist:"The Doors", title:"Soul Kitchen", track_id:"b",
        recognition_source:"shazam", is_playing:true, progress_ms:134000,
        playback_observed_at:20000, server_time_ms:20000,
    })});
    resolve({ok:true, json:async () => ({status:null})});
    await pending;
    assert.equal(elapsed(), "2:14");
    assert.equal(lyrics.contains("expanded"), true);
});
