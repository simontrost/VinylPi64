let pixooGifLoaded = false;
let pixooGifLoading = false;
let pixooGifRequestVersion = 0;

function setSavedPixooGif(selectedId = "") {
    const select = document.getElementById("pixooStopGifSelect");
    if (!select) return;
    const savedId = String(selectedId || "");
    select.replaceChildren(new Option("No GIF selected", ""));
    if (savedId) select.add(new Option(`Saved GIF (${savedId})`, savedId));
    select.value = savedId;
}

async function loadPixooAutomationGifs(selectedId = "", refresh = false) {
    const select = document.getElementById("pixooStopGifSelect");
    const status = document.getElementById("pixooStopGifStatus");
    if (!select || pixooGifLoading) return;

    const divoom = CURRENT_CFG?.divoom || {};
    if (!divoom.device_id || !String(divoom.device_mac || "").trim()) {
        if (status) status.textContent = "Configure your Pixoo in Settings to browse community GIFs.";
        return;
    }

    const version = ++pixooGifRequestVersion;
    const previousSelection = String(selectedId || select.value || "");
    pixooGifLoading = true;
    if (status) status.textContent = "Loading liked GIFs…";
    try {
        const response = await fetch(`/api/pixoo/liked-gifs${refresh ? "?refresh=1" : ""}`);
        const data = await response.json();
        if (version !== pixooGifRequestVersion) return;
        if (!response.ok || !data.ok) throw new Error(data.error || "Could not load GIFs");
        if (data.needs_setup) {
            if (status) status.textContent = "Configure your Pixoo to browse community GIFs.";
            return;
        }
        select.replaceChildren(new Option("No GIF selected", ""));
        for (const gif of (data.gifs || [])) {
            if (gif.file_id != null) select.add(new Option(gif.file_name || String(gif.file_id), String(gif.file_id)));
        }
        if (previousSelection && !Array.from(select.options).some(o => o.value === previousSelection)) {
            select.add(new Option(`Saved GIF (${previousSelection})`, previousSelection));
        }
        select.value = previousSelection;
        pixooGifLoaded = true;
        if (status) status.textContent = `${(data.gifs || []).length} liked GIFs`;
    } catch (error) {
        if (version !== pixooGifRequestVersion) return;
        // Keep a saved selection when Divoom is unavailable.
        setSavedPixooGif(previousSelection);
        if (status) status.textContent = "Could not load GIFs. Your saved selection is unchanged.";
    } finally {
        if (version === pixooGifRequestVersion) pixooGifLoading = false;
    }
}

function syncPixooAnimationMode() {
    const mode = document.querySelector('input[name="divoomAnimationMode"]:checked')?.value || "stream";
    const hint = document.getElementById("pixooAnimationHint");
    const hints = {
        stream: "Continuous frame updates; no initial GIF loading.",
        gif_url: "Smooth on-device animation; a short load may occur when the track changes.",
        rgb_animation: "Experimental on-device RGB animation without color quantization. Up to 59 frames; longer text may use larger scroll steps and loading may take longer.",
    };
    if (hint) hint.textContent = hints[mode] || hints.stream;
}

function syncPixooOffAction({ loadGifs = false } = {}) {
    const enabled = Boolean(document.getElementById("pixooOffEnabled")?.checked);
    const action = document.querySelector('input[name="pixooOffAction"]:checked')?.value;
    const details = document.querySelector('[data-setting-row="pixoo-off-action-details"]');
    const gif = document.querySelector('[data-setting-row="pixoo-off-gif-details"]');
    const showGif = enabled && action === "community_gif";
    if (details) details.hidden = !enabled;
    if (gif) gif.hidden = !showGif;
    // Only an explicit user action may trigger the GIF catalog request.
    if (loadGifs && showGif && !pixooGifLoaded && !pixooGifLoading) {
        loadPixooAutomationGifs(document.getElementById("pixooStopGifSelect")?.value || "");
    }
}
