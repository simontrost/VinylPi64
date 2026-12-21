const {test} = require("node:test");
const assert = require("node:assert/strict");
const vm = require("node:vm");
const fs = require("node:fs");

test("About renders only notes for the available build and clears them on recheck", async () => {
    const ids = {};
    function element(tag) {
        return {
            tag, children: [], dataset: {},
            get childElementCount() { return this.children.length; },
            append(node) { this.children.push(node); },
            replaceChildren() { this.children = []; },
            addEventListener(name, fn) { this[name] = fn; },
        };
    }
    const document = {createElement:element, getElementById:id => ids[id] ??= element(id)};
    const reply = {
        ok:true, state:"available", target_version:"0.7.0", target_commit:"abcd", web_enabled:true,
        release_notes:"## [0.7.0] - 2026-12-21\n### Features\n- Record crates\n- Barcode scanner\n### Bug Fixes\n- <img>\n---\nTested ARM64 commit: abc",
    };
    vm.runInNewContext(fs.readFileSync(require.resolve("../web/static/js/pages/about.js"), "utf8"), {
        document, setTimeout, clearTimeout, AbortController,
        fetch:async () => ({ok:true, json:async () => reply}),
    });
    await new Promise(resolve => setImmediate(resolve));
    const notes = ids.aboutReleaseNotes;
    assert.equal(notes.hidden, false);
    assert.deepEqual(ids.aboutReleaseContent.children.map(n=>n.tag), ["h3","ul","h3","ul"]);
    assert.equal(ids.aboutReleaseContent.children[1].children.length, 2);
    assert.equal(ids.aboutReleaseContent.children[3].children[0].textContent, "<img>");
    assert.match(ids.aboutReleaseLink.href, /releases\/tag\/v0\.7\.0$/);
    notes.open = true;
    reply.state = "up_to_date";
    await ids.aboutUpdateCheck.click();
    assert.equal(notes.hidden, true);
    assert.equal(notes.open, false);
    reply.state = "available";
    reply.release_notes = null;
    await ids.aboutUpdateCheck.click();
    assert.equal(notes.hidden, true);
    assert.equal(ids.aboutUpdateOpen.hidden, false);
});
