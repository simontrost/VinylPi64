const test = require("node:test");
const assert = require("node:assert/strict");
const vm = require("node:vm");
const fs = require("node:fs");
const path = require("node:path");

test("Keep and discard target only the displayed selection, including repeat plays", async () => {
    const controls = new Map();
    function getElementById(id) {
        if (!controls.has(id)) {
            const el = {
                dataset: {},
                classList: {
                    toggle: (_, value) => { el.hidden = value; },
                    add: () => { el.hidden = true; },
                    remove: () => { el.hidden = false; },
                },
                addEventListener: (event, fn) => { el[event] = fn; },
                querySelectorAll: () => [],
            };
            controls.set(id, el);
        }
        return controls.get(id);
    }
    const calls = [];
    const context = vm.createContext({
        document: { getElementById },
        fetch: async (url, opts) => { calls.push([url, opts.method]); return {ok:true}; },
    });
    const file = path.join(__dirname, "../web/static/js/pages/dashboard/status.js");
    vm.runInContext(fs.readFileSync(file, "utf8"), context);
    context.loadStatus = async () => {};
    const banner = getElementById("selected-record");
    const show = (selection_id, acknowledged = false) => context.renderRecordHint({
        selected_record: { release_id: 7, selection_id, acknowledged, title: "Dirt" },
    });
    show(123);
    assert.equal(banner.hidden, false);
    await getElementById("selected-record-accept").click();
    show(123);
    assert.equal(banner.hidden, true);
    show(124, true);
    assert.equal(banner.hidden, true);
    show(125);
    assert.equal(banner.hidden, false);
    await getElementById("selected-record-clear").click();
    assert.equal(banner.hidden, true);
    assert.deepEqual(calls, [
        ["/api/discogs/selection/123/accept", "POST"],
        ["/api/discogs/selection?selection_id=125", "DELETE"],
    ]);
});
