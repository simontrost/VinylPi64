let CURRENT_CFG = null;
let toastTimer = null;
let discogsStatusTimer = null;

function showToast(message, isError = false) {
    const toast = document.getElementById("settingsToast");
    if (!toast) return;

    toast.textContent = message;
    toast.style.borderColor = isError
        ? "rgba(239, 68, 68, 0.55)"
        : "rgba(34, 197, 94, 0.45)";
    toast.classList.add("show");

    if (toastTimer) window.clearTimeout(toastTimer);
    toastTimer = window.setTimeout(() => toast.classList.remove("show"), 3200);
}


function rgbToHex(arr) {
    const [r, g, b] = arr;
    return "#" + [r, g, b]
        .map(x => x.toString(16).padStart(2, "0"))
        .join("");
}

function hexToRgb(hex) {
    hex = hex.replace("#", "");
    return [
        parseInt(hex.slice(0, 2), 16),
        parseInt(hex.slice(2, 4), 16),
        parseInt(hex.slice(4, 6), 16),
    ];
}

function syncManualColorState(toggleId, colorId) {
    const toggle = document.getElementById(toggleId);
    const color = document.getElementById(colorId);
    if (!toggle || !color) return;

    color.disabled = toggle.checked;
    color.setAttribute("aria-disabled", String(toggle.checked));
}

function syncAllManualColorStates() {
    syncManualColorState("useDynamicBg", "bgColor");
    syncManualColorState("useDynamicText", "textColor");
}

function selectedRecognitionMode() {
    return document.querySelector('input[name="recognitionMode"]:checked')?.value || "sampling";
}

function syncRecognitionMode() {
    const mode = selectedRecognitionMode();
    document.querySelectorAll("[data-recognition-mode]").forEach(panel => {
        const active = panel.dataset.recognitionMode === mode;
        panel.hidden = !active;
        panel.querySelectorAll("input, button").forEach(control => {
            control.disabled = !active;
        });
    });
    syncAdaptiveSampleState();
}

function syncAdaptiveSampleState() {
    const enabled = selectedRecognitionMode() === "sampling"
        && (document.getElementById("adaptiveSampleEnabled")?.checked ?? false);
    const details = document.querySelector('[data-setting-row="adaptive-sample-details"]');
    if (!details) return;
    details.classList.toggle("setting-disabled", !enabled);
    details.querySelectorAll("input").forEach((input) => {
        input.disabled = !enabled;
    });
}

function setDependentState(toggleId, rowName, enabledOverride = null) {
    const toggle = document.getElementById(toggleId);
    const details = document.querySelector(`[data-setting-row="${rowName}"]`);
    if (!details) return;

    const enabled = enabledOverride === null
        ? Boolean(toggle?.checked)
        : Boolean(enabledOverride);
    details.classList.toggle("setting-disabled", !enabled);
    details.setAttribute("aria-disabled", String(!enabled));
    details.querySelectorAll("input, button, select, textarea").forEach((control) => {
        control.disabled = !enabled;
    });
}

function syncFallbackStates() {
    const normalEnabled = Boolean(document.getElementById("fallbackEnabled")?.checked);
    const turnEnabled = Boolean(document.getElementById("sideFlipEnabled")?.checked);
    setDependentState("fallbackEnabled", "fallback-normal-details", normalEnabled);
    setDependentState("sideFlipEnabled", "fallback-turn-details", turnEnabled);
    setDependentState("fallbackEnabled", "fallback-shared-details", normalEnabled || turnEnabled);
}

function syncDependentSettingStates() {
    syncRecognitionMode();
    syncFallbackStates();
    setDependentState("discoveryEnabled", "discovery-details");
    setDependentState("useHA", "ha-details");
    setDependentState("discogsEnabled", "discogs-details");
    syncPixooOffAction();
    setDependentState("vinylAutoWakeEnabled", "vinyl-auto-wake-details");
    setDependentState("vinylAudioSleepEnabled", "vinyl-audio-sleep-details");
    setDependentState("predictionEnabled", "prediction-details");
    setDependentState("spotifyAutoSleepEnabled", "spotify-auto-sleep-details");
    setDependentState("pickupUsageEnabled", "pickup-usage-details");
}

function setSelectedImagePath(inputId, pathId, path) {
    const normalized = String(path || "").trim();
    const input = document.getElementById(inputId);
    const label = document.getElementById(pathId);
    if (input) input.value = normalized;
    if (label) {
        label.textContent = normalized || "No image selected";
        label.title = normalized;
    }
}

function setSelectedFontPath(path) {
    const normalized = String(path || "").trim();
    const input = document.getElementById("imageFontPath");
    const label = document.getElementById("imageFontPathLabel");
    if (input) input.value = normalized;
    if (label) {
        label.textContent = normalized || "No font selected";
        label.title = normalized;
    }
    loadDisplayPreviewFont(normalized);
}
