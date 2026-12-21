function createCollectionTools({ records, select, change, colored }) {
    const get = id => document.getElementById(id);
    const el = (tag, text) => {
        const node = document.createElement(tag);
        node.textContent = text;
        return node;
    };
    const strip = get("crate-strip");
    const day = 86400;
    let selected = 0;
    const crates = [
        ["All", "All records", () => true],
        ["Never Played", "No recorded vinyl track plays", r => !r.plays],
        ["Collecting Dust", "Last played at least 180 days ago", (r, now) => r.last_played > 0 && now - r.last_played >= 180*day],
        ["Heavy Rotation", "At least 5 vinyl track plays in 30 days", r => r.recent >= 5],
        ["Fresh Arrivals", "Added to Discogs in the past 30 days", (r, now) => {
            const age = now - Date.parse(r.date_added)/1000;
            return age >= 0 && age <= 30*day;
        }],
        ["Hidden Gems", "Rated 4–5 stars with fewer than 3 track plays", r => r.rating >= 4 && r.plays < 3],
        ["Favorites", "Rated 5 stars", r => r.rating === 5],
        ["Quick Spins", "Complete known runtime under 30 minutes", r => r.runtime > 0 && r.runtime < 1800],
        ["Colored Vinyl", "Known non-black vinyl or custom color", colored],
    ];
    const buttons = crates.map(([name, title], i) => {
        const button = el("button", name);
        button.title = title;
        button.addEventListener("click", () => {
            selected = i;
            change();
            button.scrollIntoView({ block: "nearest", inline: "nearest" });
        });
        strip.append(button);
        return button;
    });
    function filter(rows) {
        const now = Date.now()/1000;
        let result;
        crates.forEach(([name, , test], i) => {
            const hits = rows.filter(r => test(r, now));
            if (i === selected) result = hits;
            buttons[i].setAttribute("aria-pressed", String(i === selected));
            buttons[i].replaceChildren(name, el("small", hits.length));
        });
        return result;
    }

    // Only retain price responses in this page, for up to 15 minutes.
    const cache = new Map();
    async function request(url) {
        const hit = cache.get(url);
        if (hit && Date.now() < hit.expires) return hit.data;
        const response = await fetch(url, { cache: "no-store", signal: AbortSignal.timeout(20000) });
        if (!response.ok) throw new Error("Discogs unavailable");
        const data = await response.json();
        if (cache.size >= 100) cache.delete(cache.keys().next().value);
        cache.set(url, { data, expires: Date.now() + 900000 });
        return data;
    }
    function money(price) {
        if (typeof price === "string") return price;
        if (!price || price.value == null || !price.currency) return "";
        return new Intl.NumberFormat(undefined, { style: "currency", currency: price.currency }).format(price.value);
    }
    function priceRow(root, label, value) {
        const line = el("div", label);
        line.className = "price-line";
        line.append(el("strong", value || "—"));
        root.append(line);
    }
    const errorText = "Discogs unavailable. Check your connection and token, then try again.";
    get("value-open").addEventListener("click", async () => {
        const root = get("value-result");
        root.textContent = "Checking Discogs…";
        get("value-dialog").showModal();
        try {
            const data = await request("/api/discogs/value");
            root.replaceChildren();
            for (const [label, key] of [["Minimum","minimum"], ["Median","median"], ["Maximum","maximum"]]) {
                priceRow(root, label, money(data[key]));
            }
            if (data.minimum == null && data.maximum == null && data.median == null) root.textContent = "No collection estimate available.";
        } catch { root.textContent = errorText; }
    });
    const panel = get("record-value");
    const prices = get("record-prices");
    let priceRequest = 0;
    function drawRange(range) {
        const parts = [];
        for (const [i, label] of ["Min", "Median", "Max"].entries()) {
            if (i) parts.push(el("i", ""));
            const cell = el("span", "");
            cell.append(el("small", label), el("strong", range ? money(range[i]) : "—"));
            parts.push(cell);
        }
        prices.replaceChildren(...parts);
    }
    async function setRecord(id) {
        const token = ++priceRequest;
        panel.href = "https://www.discogs.com/sell/history/" + id;
        drawRange(null);
        panel.setAttribute("aria-busy", "true");
        try {
            // Let rapid navigation settle before using the shared Discogs rate limit.
            await new Promise(resolve => setTimeout(resolve, 220));
            if (token !== priceRequest || !get("record-detail").open) return;
            const data = await request("/api/discogs/releases/" + id + "/value");
            if (token === priceRequest) drawRange(suggestionRange(data.suggestions));
        } catch {
            if (token === priceRequest) drawRange(null);
        } finally {
            if (token === priceRequest) panel.setAttribute("aria-busy", "false");
        }
    }

    const dialog = get("scan-dialog");
    const video = get("scan-video");
    const camera = get("scan-camera");
    const file = get("scan-file");
    const input = get("scan-code");
    const status = get("scan-message");
    const results = get("scan-results");
    const clean = text => text.replace(/[\s-]/g, "");
    const key = code => code.length === 12 ? "0" + code : code;
    let generation = 0;
    function stop() {
        generation++;
        video.srcObject?.getTracks().forEach(track => track.stop());
        video.srcObject = null;
        video.hidden = true;
        camera.textContent = "Live camera";
    }
    const picker = get("scan-picker");
    const lookup = get("scan-lookup");
    const addButton = get("scan-add");
    const back = get("scan-back");
    const folders = get("scan-folder");
    const feedback = get("scan-feedback");
    const close = get("scan-close");
    let refreshAfterAdd = false;
    let pending = false;
    let choice = null;

    function resultCard(row, hit, label) {
        row.className = "scan-edition";
        const cover = el("span", "");
        const url = hit.thumb || hit.cover || hit.thumb_url || hit.cover_url;
        if (/^https:\/\/(?:[\w-]+\.)*discogs\.com\//i.test(url)) {
            const img = new Image();
            img.alt = "";
            img.loading = "lazy";
            img.referrerPolicy = "no-referrer";
            img.addEventListener("error", () => img.remove());
            img.src = url;
            cover.append(img);
        }
        const text = el("span", "");
        const variant = hit.variant || hit.formats?.find(f => f.name === "Vinyl")?.text;
        const meta = [hit.year, hit.country, hit.catalog || hit.catalog_number, variant].filter(Boolean);
        text.append(el("strong", hit.artist ? hit.artist + " — " + hit.title : hit.title));
        if (meta.length) text.append(el("small", meta.join(" · ")));
        if (hit.format?.length) text.append(el("small", hit.format.join(" · ")));
        if (label) text.append(el("em", label));
        row.replaceChildren(cover, text);
    }
    function localResult(r, label) {
        const row = el("button", "");
        row.type = "button";
        resultCard(row, r, label);
        row.addEventListener("click", () => { dialog.close(); select(r.release_id); });
        results.append(row);
    }
    function resetPicker() {
        choice = null;
        lookup.hidden = false;
        picker.hidden = true;
        folders.replaceChildren();
        addButton.disabled = true;
    }
    back.addEventListener("click", () => {
        if (pending) return;
        generation++;
        resetPicker();
    });
    dialog.addEventListener("cancel", event => { if (pending) event.preventDefault(); });
    async function preview(hit) {
        const run = ++generation;
        resetPicker();
        picker.hidden = false;
        lookup.hidden = true;
        dialog.scrollTop = 0;
        const card = get("scan-chosen");
        resultCard(card, hit);
        get("scan-release").href = "https://www.discogs.com/release/" + hit.id;
        feedback.textContent = "Loading pressing…";
        folders.disabled = true;
        try {
            const response = await fetch("/api/discogs/add/" + hit.id, {cache:"no-store"});
            const data = await response.json();
            if (run !== generation) return;
            if (!response.ok || data.id !== hit.id || !data.username || !data.folders?.length) {
                feedback.textContent = data.error || "Check your Discogs connection.";
                return;
            }
            resultCard(card, {...hit, ...data, thumb: data.cover || hit.thumb});
            for (const f of data.folders) {
                if (Number.isSafeInteger(f.id) && f.id > 0) folders.append(new Option(f.name, f.id));
            }
            if (!folders.children.length) throw new Error();
            if (data.folders.some(f => f.id === 1)) folders.value = "1";
            folders.disabled = false;
            feedback.textContent = "";
            choice = data;
            addButton.disabled = false;
        } catch {
            if (run === generation) feedback.textContent = "Could not load pressing or folders.";
        }
    }
    picker.addEventListener("submit", async event => {
        event.preventDefault();
        if (pending || !choice || addButton.disabled) return;
        const folder = Number(folders.value);
        if (!choice.folders.some(f => f.id === folder && folder > 0)) return;
        pending = true;
        back.disabled = close.disabled = folders.disabled = addButton.disabled = true;
        feedback.textContent = "Checking collection…";
        const unknown = "Check Discogs and sync before trying again.";
        try {
            const response = await fetch("/api/discogs/add/" + choice.id, {
                method:"POST", headers:{"Content-Type":"application/json"},
                body:JSON.stringify({folder_id:folder, username:choice.username})
            });
            const data = await response.json();
            if (!response.ok) {
                feedback.textContent = data.error || unknown;
            } else if (data.state === "added" || data.state === "owned") {
                const message = data.state === "owned" ? "Already in Discogs." : "Added to Discogs.";
                if (!data.local) {
                    feedback.textContent = message + " Run Sync collection in Settings.";
                } else {
                    feedback.textContent = message;
                    get("scan-open-record").href = "/collection.html?release=" + choice.id;
                    get("scan-open-record").hidden = false;
                    // Re-read local records when leaving the confirmation.
                    refreshAfterAdd = true;
                    addButton.hidden = back.hidden = true;
                }
            } else feedback.textContent = unknown;
        } catch {
            feedback.textContent = unknown;
        } finally {
            pending = false;
            close.disabled = false;
            back.disabled = refreshAfterAdd;
        }
    });

    async function search(code) {
        stop();
        const run = generation;
        input.value = code;
        results.replaceChildren();
        get("scan-source").hidden = true;
        if (!VinylBarcode.valid(code)) {
            status.textContent = "Check your EAN-8, EAN-13 or UPC-A and its check digit.";
            return;
        }
        const owned = records();
        const seen = new Set();
        for (const r of owned) {
            if ((r.barcodes || "").split("|").some(b => key(clean(b)) === key(code))) {
                localResult(r, "Barcode in collection");
                seen.add(r.release_id);
            }
        }
        const source = get("scan-source");
        source.href = "https://www.discogs.com/mycollection";
        source.hidden = !seen.size;
        status.textContent = "Checking Discogs…";
        try {
            const url = "/api/discogs/barcode/";
            let barcode = code;
            let data = await request(url + barcode);
            if (run !== generation) return;
            if (!data.results.length && key(code).startsWith("0") && key(code).length === 13) {
                barcode = code.length === 12 ? key(code) : code.slice(1);
                data = await request(url + barcode);
                if (run !== generation) return;
            }
            const ids = new Set(data.results.map(item => item.id));
            const masters = new Set(data.results.map(item => item.master_id).filter(Boolean));
            for (const r of owned) {
                if (seen.has(r.release_id)) continue;
                if (ids.has(r.release_id) || masters.has(r.master_id)) {
                    localResult(r, ids.has(r.release_id) ? "In collection" : "Another edition in collection");
                    seen.add(r.release_id);
                }
            }
            status.textContent = seen.size ? "Compare pressings" : data.results.length ? "Select pressing" : "No matches";
            if (data.results.length) {
                source.href = "https://www.discogs.com/search/?type=release&barcode=" + encodeURIComponent(barcode);
                source.hidden = false;
            }
            for (const hit of data.results) {
                if (!Number.isSafeInteger(hit.id) || seen.has(hit.id)) continue;
                const row = el("button", "");
                row.type = "button";
                resultCard(row, hit, owned.some(r => hit.master_id && r.master_id === hit.master_id)
                    ? "Another edition in collection" : "");
                row.addEventListener("click", () => preview(hit));
                results.append(row);
            }
        } catch {
            if (run === generation) status.textContent = seen.size
                ? "Local matches · Discogs unavailable" : "No saved barcode match · Discogs unavailable";
        }
    }

    camera.hidden = !window.isSecureContext || !navigator.mediaDevices?.getUserMedia;
    get("scan-open").addEventListener("click", () => {
        stop();
        results.replaceChildren();
        get("scan-source").hidden = true;
        status.textContent = "";
        resetPicker();
        input.value = "";
        dialog.showModal();
    });
    dialog.addEventListener("close", () => {
        stop();
        if (refreshAfterAdd) location.reload();
    });
    document.addEventListener("visibilitychange", () => { if (document.hidden && !video.hidden) stop(); });
    window.addEventListener("pagehide", stop);
    get("scan-form").addEventListener("submit", event => {
        event.preventDefault();
        search(clean(input.value));
    });
    get("scan-photo").addEventListener("click", () => {
        stop();
        file.value = "";
        file.click();
    });
    const retry = "Move closer and keep the barcode straight, or enter its number.";
    file.addEventListener("change", async () => {
        if (!file.files[0]) return;
        stop();
        const run = generation;
        const url = URL.createObjectURL(file.files[0]);
        results.replaceChildren();
        get("scan-source").hidden = true;
        status.textContent = "Reading…";
        try {
            const image = new Image();
            image.src = url;
            await image.decode();
            const code = await VinylBarcode.detect(image, false);
            if (run !== generation) return;
            if (code) search(code);
            else status.textContent = retry;
        } catch { if (run === generation) status.textContent = retry; }
        finally { URL.revokeObjectURL(url); }
    });
    camera.addEventListener("click", async () => {
        if (!video.hidden) { stop(); status.textContent = ""; return; }
        stop();
        const run = generation;
        results.replaceChildren();
        get("scan-source").hidden = true;
        status.textContent = "Starting camera…";
        try {
            const stream = await navigator.mediaDevices.getUserMedia({video: {facingMode: {ideal: "environment"}}, audio: false});
            if (run !== generation || !dialog.open || document.hidden) {
                stream.getTracks().forEach(track => track.stop());
                return;
            }
            video.srcObject = stream;
            video.hidden = false;
            camera.textContent = "Stop camera";
            await video.play();
            if (run !== generation) return;
            status.textContent = "Center the barcode";
            while (run === generation && dialog.open) {
                const code = await VinylBarcode.detect(video, true);
                if (run !== generation) return;
                if (code) { search(code); return; }
                await new Promise(resolve => setTimeout(resolve, 300));
            }
        } catch {
            if (run === generation) {
                stop();
                status.textContent = "Camera unavailable. Try a photo or enter the number.";
            }
        }
    });
    return { filter, setRecord, reset() { selected = 0; strip.scrollLeft = 0; } };
}


// One price per condition. This is not a distribution of marketplace sales.
function suggestionRange(suggestions) {
    const prices = Object.values(suggestions || {}).filter(price =>
        /^[A-Z]{3}$/.test(price?.currency) && price.value != null &&
        String(price.value).trim() && Number.isFinite(Number(price.value)) && Number(price.value) > 0
    );
    if (!prices.length || prices.some(p => p.currency !== prices[0].currency)) return null;
    const values = prices.map(p => Number(p.value)).sort((a, b) => a - b);
    const mid = Math.floor(values.length / 2);
    const median = values.length % 2 ? values[mid] : (values[mid - 1] + values[mid]) / 2;
    return [values[0], median, values.at(-1)].map(value => ({ currency: prices[0].currency, value }));
}
if (typeof module !== "undefined") module.exports = suggestionRange;
