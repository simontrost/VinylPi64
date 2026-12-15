// Run with: node --test tests/settings_config.test.js
// Exercise the real settings scripts with a small DOM fixture derived from HTML.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const root = path.join(__dirname, '..');
const read = file => fs.readFileSync(path.join(root, file), 'utf8');

function fixture({ missing, status = 200, oldSchema = false } = {}) {
    const html = read('web/templates/pages/settings.html');
    const nodes = new Map();
    const radios = [];
    function element(attrs = {}) {
        const classes = new Set();
        let value = attrs.value || '';
        return {
            ...attrs, checked: false, disabled: false, hidden: false,
            get value() { return value; }, set value(v) { value = String(v); },
            get valueAsNumber() { return value.trim() ? Number(value) : NaN; },
            classList: {
                toggle(name, on) { if (on) classes.add(name); else classes.delete(name); },
                contains(name) { return classes.has(name); },
            },
            setAttribute() {}, querySelectorAll() { return []; },
        };
    }
    for (const [tag] of html.matchAll(/<(?:input|select|button|span|div|output)\b[^>]*>/g)) {
        const attrs = Object.fromEntries([...tag.matchAll(/([\w-]+)="([^"]*)"/g)]
            .map(([, name, value]) => [name, value]));
        const node = element(attrs);
        if (attrs.id && attrs.id !== missing) nodes.set(attrs.id, node);
        if (attrs.type === 'radio') radios.push(node);
    }
    const save = element({ id: 'save' });
    const reset = nodes.get('reset-defaults');
    const groups = Object.fromEntries(['fallback-normal-details','fallback-turn-details','fallback-shared-details']
        .map(name => [name, element()]));
    const config = JSON.parse(read('config/default.json'));
    Object.assign(config.behavior, {runout_enabled: true, runout_min_dbfs: -67, runout_max_dbfs: -46, runout_confirm_seconds: 24});
    config.fallback.after_seconds = 22;
    if (oldSchema) delete config.fallback.after_seconds;
    // Keep an unrelated setting deliberately different from a form default.
    config.shazam.timeout_seconds = 3;
    const posts = [];
    const messages = [];
    function querySelectorAll(selector) {
        if (selector === '#settings-form button[type="submit"], #reset-defaults') return [save, reset];
        if (selector === '#settings-form input[type="number"]') return [...nodes.values()].filter(node => node.type === 'number');
        const radioName = selector.match(/^input\[name="([^"]+)"\]/)?.[1];
        if (radioName) {
            const radioValue = selector.match(/\[value="([^"]+)"\]/)?.[1];
            return radios.filter(node => node.name === radioName && (!radioValue || node.value === radioValue)
                && (!selector.endsWith(':checked') || node.checked));
        }
        return [];
    }
    const context = vm.createContext({
        document: {
            getElementById: id => nodes.get(id) || null,
            querySelectorAll,
            querySelector: selector => groups[selector.match(/data-setting-row="([^"]+)"/)?.[1]] || querySelectorAll(selector)[0] || null,
        },
        console: { error() {} },
        fetch: async (url, opts = {}) => {
            if (opts.method === 'POST') {
                posts.push(JSON.parse(opts.body));
                return { ok: true, json: async () => ({ ok: true }) };
            }
            return { ok: status === 200, status, json: async () => config };
        },
        loadAudioDevices: async (name) => { nodes.get('audioDeviceName').value = name; },
        loadDisplayPreviewFont() {},
        syncDisplayDesigner: () => ({showCover: true, showArtist: true, showTitle: true, showAlbum: false,
            topMargin: 1, coverSize: 46, coverGap: 3, lineGap: 3, fontSize: 5}),
        populatePixooDeviceSelect: (ip) => { nodes.get('divoomIp').value = ip; },
        setPixooDeviceStatus() {}, syncPixooAnimationMode() {}, syncPixooOffAction() {},
        pixooDiscoveredDevices: [], pixooGifRequestVersion: 0, pixooGifLoaded: false, pixooGifLoading: false,
        setSavedPixooGif: id => { nodes.get('pixooStopGifSelect').value = id; },
        messages,
    });
    vm.runInContext(read('web/static/js/pages/settings/core.js'), context);
    vm.runInContext('showToast = (message) => messages.push(message)', context);
    vm.runInContext(read('web/static/js/pages/settings/config.js'), context);
    const run = script => vm.runInContext(script, context);
    return { run, nodes, groups, posts, save, reset, messages };
}

test('loads saved run-out values and enables both fallback panels without toggling', async () => {
    const f = fixture();
    await f.run('loadConfig()');
    assert.equal(f.nodes.get('runoutMin').value, '-67');
    assert.equal(f.nodes.get('runoutMax').value, '-46');
    assert.equal(f.nodes.get('runoutConfirm').value, '24');
    assert.equal(f.nodes.get('fallbackAfterSeconds').value, '22');
    for (const group of Object.values(f.groups)) assert.equal(group.classList.contains('setting-disabled'), false);
    assert.equal(f.save.disabled, false);
    assert.equal(f.reset.disabled, false);
    await f.run('saveConfig({preventDefault(){}})');
    assert.deepEqual(f.posts, []);
    f.nodes.get('fallbackAfterSeconds').value = '31';
    await f.run('saveConfig({preventDefault(){}})');
    assert.deepEqual(f.posts, [{fallback: {after_seconds: 31}}]);
    await f.run('saveConfig({preventDefault(){}})');
    assert.equal(f.posts.length, 1);
});

test('broken markup, old API and failed requests leave Save and Reset locked', async () => {
    for (const opts of [{missing: 'fallbackAfterSeconds'}, {oldSchema: true}, {status: 500}]) {
        const f = fixture(opts);
        await assert.rejects(f.run('loadConfig()'));
        assert.equal(f.save.disabled, true);
        assert.equal(f.reset.disabled, true);
        await f.run('saveConfig({preventDefault(){}})');
        assert.deepEqual(f.posts, []);
    }
});

test('blank numeric input is not saved as a default', async () => {
    const f = fixture();
    await f.run('loadConfig()');
    f.nodes.get('fallbackAfterSeconds').value = '';
    await f.run('saveConfig({preventDefault(){}})');
    assert.deepEqual(f.posts, []);
    assert.ok(f.messages.some(message => message.includes('Missing numeric setting')));
});

test('GIF diagnostics can be saved independently of PNG exports', async () => {
    const f = fixture();
    await f.run('loadConfig()');
    for (const [id, key] of [['debugPixooGifEnabled', 'save_pixoo_gif'], ['debugPreviewGifEnabled', 'save_preview_gif']]) {
        assert.equal(f.nodes.get(id).checked, false);
        f.nodes.get(id).checked = true;
        await f.run('saveConfig({preventDefault(){}})');
        assert.deepEqual(f.posts.at(-1), {debug: {[key]: true}});
    }
});
