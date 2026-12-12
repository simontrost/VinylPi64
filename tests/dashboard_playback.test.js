const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const context = vm.createContext({
    document: { addEventListener() {} },
    performance: { now: () => 100 },
});
for (const name of ['playback', 'lyrics']) {
    vm.runInContext(fs.readFileSync(path.join(__dirname, '../web/static/js/pages/dashboard', `${name}.js`), 'utf8'), context);
}
const { makePlaybackAnchor, playbackPosition, formatPlaybackTime, findActiveLyric } = context;
const status = {
    source: 'spotify', artist: 'Artist', title: 'Track', progress_ms: 10_000,
    duration_ms: 30_000, is_playing: true, playback_observed_at: 20_000,
    server_time_ms: 20_500, playback_poll_ms: 2000,
};

test('progress advances locally and uses fresh server samples without browser wall clock', () => {
    const anchor = makePlaybackAnchor(status, 100);
    assert.equal(playbackPosition(anchor, 100), 10_500);
    assert.equal(playbackPosition(anchor, 1100), 11_500);
    // Stop extrapolating when the observation is no longer fresh.
    assert.equal(playbackPosition(anchor, 99_000), 16_000);
    assert.equal(playbackPosition(makePlaybackAnchor({ ...status, progress_ms: 29_900 }, 100), 200), 30_000);
});

test('pause, seeks, stale status and source switches', () => {
    const paused = makePlaybackAnchor({ ...status, is_playing: false }, 100);
    assert.equal(playbackPosition(paused, 3000), 10_000);
    const seek = makePlaybackAnchor({ ...status, progress_ms: 1000 }, 100);
    assert.equal(playbackPosition(seek, 100), 1500);
    for (const change of [{ source: 'vinyl' }, { source: 'off' }, { restored: true }, { error: 'network' }, { progress_ms: null }, { server_time_ms: 99_000 }]) {
        assert.equal(makePlaybackAnchor({ ...status, ...change }), null);
    }
    assert.equal(formatPlaybackTime(0), '0:00');
    assert.equal(formatPlaybackTime(75_900), '1:15');
});

test('timed lyrics select the last timestamp, including seek backwards and blank gaps', () => {
    const lines = [{ time_ms: 2000, text: 'one' }, { time_ms: 5000, text: '' }, { time_ms: 8000, text: 'two' }];
    assert.equal(findActiveLyric(lines, null), -1);
    assert.equal(findActiveLyric(lines, 1999), -1);
    assert.equal(findActiveLyric(lines, 2000), 0);
    assert.equal(findActiveLyric(lines, 7000), 1);
    assert.equal(findActiveLyric(lines, 8000), 2);
    assert.equal(findActiveLyric(lines, 3500), 0);
});

const vinyl = {
    ...status, source: 'vinyl', recognition_source: 'shazam', playback_poll_ms: 5000,
};

test('vinyl clock corrects for server age, resyncs and holds at the end until fallback', () => {
    const anchor = makePlaybackAnchor(vinyl, 100);
    assert.equal(playbackPosition(anchor, 1100), 11500);
    assert.equal(playbackPosition(anchor, 14600), 25000);
    const next = makePlaybackAnchor({ ...vinyl, progress_ms: 1200 }, 1100);
    assert.equal(playbackPosition(next, 1100), 1700);
    const end = makePlaybackAnchor({ ...vinyl, progress_ms: 29000 }, 100);
    assert.equal(playbackPosition(end, 600), 30000);
    const unknown = makePlaybackAnchor({ ...vinyl, duration_ms: null }, 100);
    assert.equal(playbackPosition(unknown, 1100), 11500);
});

test('vinyl only trusts fresh, playing Shazam matches with a usable offset', () => {
    for (const change of [
        { recognition_source: 'predicted' }, { recognition_source: 'unconfirmed' },
        { restored: true }, { is_playing: false }, { progress_ms: null }, { progress_ms: -1 },
        { runout_detected: true }, { side_flip_prompt_active: true }, { error: 'audio', is_playing: false },
        { server_time_ms: 100 }, { progress_ms: 30001 },
    ]) {
        assert.equal(makePlaybackAnchor({ ...vinyl, ...change }), null);
    }
});

test('vinyl follows backend fallback even with long gaps and transient errors', () => {
    const gap = { ...vinyl, duration_ms: 280000, server_time_ms: 99000 };
    assert.equal(playbackPosition(makePlaybackAnchor(gap, 100), 1100), 90000);
    assert.equal(playbackPosition(makePlaybackAnchor({ ...gap, error: 'retry' }, 100), 1100), 90000);
    assert.equal(makePlaybackAnchor({ ...gap, is_playing: false }), null);
});
