const test = require("node:test");
const assert = require("node:assert/strict");
const vm = require("node:vm");
const fs = require("node:fs");
const code = fs.readFileSync(require.resolve("../web/static/js/pages/collection_tools.js"), "utf8");

class Element {
    children = [];
    events = {};
    addEventListener(event, fn) { this.events[event] = fn; }
    append(...items) { this.children.push(...items); }
    replaceChildren(...items) { this.children = items; }
    emit(event) { return this.events[event]({preventDefault() {}}); }
}

async function setup(result, owned = []) {
    const ids = {};
    const get = key => ids[key] ??= new Element();
    const writes = [];
    const hit = {id: 42, title: "Test", year: 1992, country: "DE", catalog: "ABC"};
    const context = {
        document: Object.assign(new Element(), {getElementById:get, createElement:()=>new Element()}),
        window:new Element(), Option:Element, AbortSignal,
        VinylBarcode:{valid:()=>true},
        async fetch(url, opts) {
            if (opts.method === "POST") {
                writes.push([url, JSON.parse(opts.body)]);
                if (!result) throw new Error("Offline");
                return {ok:true, json:async()=>result};
            }
            return {ok:true, json:async()=>url.includes("/barcode/") ? {results:[hit]} :
                {...hit, username:"test", variant:"Clear", folders:[
                    {id:0,name:"All"},{id:1,name:"Uncategorized"},{id:7,name:"Rock"}
                ]}};
        }
    };
    vm.runInNewContext(code, context);
    context.createCollectionTools({records:()=>owned});
    get("scan-code").value = "842812109140";
    get("scan-form").emit("submit");
    await new Promise(resolve=>setImmediate(resolve));
    return {get, writes, first:get("scan-results").children[0]};
}

test("No write before confirmation, excludes folder zero, double submit sends once", async () => {
    const {get,writes,first} = await setup({state:"added",local:true});
    await first.emit("click");
    assert.equal(writes.length,0);
    assert.equal(get("scan-folder").children.length,2);
    get("scan-folder").value = "7";
    const submit = () => get("scan-picker").emit("submit");
    await Promise.all([submit(), submit()]);
    assert.deepEqual(writes, [["/api/discogs/add/42", {folder_id:7, username:"test"}]]);
    assert.equal(get("scan-open-record").href,"/collection.html?release=42");
});

test("Existing pressing stays a local result", async () => {
    const {get,writes} = await setup(null,[{release_id:42, title:"Test"}]);
    assert.equal(get("scan-results").children.length,1);
    assert.equal(writes.length,0);
});

for (const [result, message] of [
    [null, /Check Discogs/],
    [{state:"unknown"}, /Check Discogs/],
    [{state:"owned",local:true}, /Already in Discogs/],
    [{state:"added",local:false}, /Run Sync/]
]) {
    test("No repeated POST after " + JSON.stringify(result), async () => {
        const {get,writes,first} = await setup(result);
        await first.emit("click");
        await get("scan-picker").emit("submit");
        await get("scan-picker").emit("submit");
        assert.match(get("scan-feedback").textContent,message);
        assert.equal(writes.length,1);
    });
}
