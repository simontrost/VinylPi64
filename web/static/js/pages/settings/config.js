let initialFormConfig = null;
let configLoadPromise = null;
let configSaving = false;

function syncConfigActions() {
    const ready = Boolean(CURRENT_CFG && initialFormConfig && !configLoadPromise && !configSaving);
    document.querySelectorAll('#settings-form button[type="submit"], #reset-defaults').forEach(button => {
        button.disabled = !ready;
    });
}

// Only a completely hydrated form may be saved. If any field or script is
// missing, do not allow a partially populated form to overwrite settings.
function loadConfig() {
    if (configLoadPromise) return configLoadPromise;
    CURRENT_CFG = null;
    initialFormConfig = null;
    configLoadPromise = hydrateConfig().then(cfg => {
        const initial = collectSettingsConfig(cfg);
        if (!initial) throw new Error("Configuration form is incomplete");
        CURRENT_CFG = cfg;
        initialFormConfig = initial;
    }).catch(error => {
        CURRENT_CFG = null;
        initialFormConfig = null;
        console.error(error);
        showToast("Configuration could not be loaded. Saving is disabled; reload the page.", true);
        throw error;
    }).finally(() => {
        configLoadPromise = null;
        syncConfigActions();
    });
    syncConfigActions();
    return configLoadPromise;
}

async function hydrateConfig() {
    const r = await fetch("/api/config", { cache: "no-store" });
    if (!r.ok) throw new Error(`Configuration request failed: ${r.status}`);
    const cfg = await r.json();
    for (const section of ["audio", "image", "fallback", "divoom", "debug", "behavior", "shazam", "spotify", "discogs", "homeassistant", "pixoo_automations"]) {
        if (!cfg?.[section] || typeof cfg[section] !== "object" || Array.isArray(cfg[section])) {
            throw new Error(`Missing configuration section: ${section}`);
        }
    }
    // These fields are required by the current form schema. An old API or
    // mixed HTML/JS version must not silently substitute defaults.
    if (![cfg.fallback.after_seconds, cfg.behavior.stats_min_consecutive,
        cfg.behavior.runout_min_dbfs, cfg.behavior.runout_max_dbfs,
        cfg.behavior.runout_confirm_seconds].every(Number.isFinite)) {
        throw new Error("Configuration schema does not match the settings page");
    }

    const audio = cfg.audio || {};
    const image = cfg.image || {};
    const fallback = cfg.fallback || {};
    const divoom = cfg.divoom || {};
    const discovery = divoom.discovery || {};
    const debug = cfg.debug || {};
    const behavior = cfg.behavior || {};
    const shazam = cfg.shazam || {};
    const spotify = cfg.spotify || {};
    const discogs = cfg.discogs || {};
    const homeassistant = cfg.homeassistant || {};
    const pixooAutomations = cfg.pixoo_automations || {};

    // AUDIO
    await loadAudioDevices(audio.device_name_contains || "");
    document.querySelectorAll('input[name="recognitionMode"]').forEach(input => {
        input.checked = input.value === (audio.recognition_mode === "progressive" ? "progressive" : "sampling");
    });
    const progressive = audio.progressive || {};
    document.getElementById("progressiveMinSeconds").value = progressive.min_seconds ?? 3;
    document.getElementById("progressiveMaxSeconds").value = progressive.max_seconds ?? 12;
    document.getElementById("progressiveRetryInterval").value = progressive.retry_interval_seconds ?? 2;
    document.getElementById("audioSampleSeconds").value =
        audio.sample_seconds ?? 4;
    document.getElementById("audioSampleRate").value =
        audio.sample_rate ?? 44100;
    document.getElementById("audioChannels").value =
        audio.channels ?? 1;
    const adaptiveSample = audio.adaptive_sample || {};
    const adaptiveDurations = Array.isArray(adaptiveSample.failure_durations_seconds)
        ? adaptiveSample.failure_durations_seconds
        : [6, 8];
    document.getElementById("adaptiveSampleEnabled").checked =
        !!adaptiveSample.enabled;
    document.getElementById("adaptiveSampleFirstFailure").value =
        adaptiveDurations[0] ?? 6;
    document.getElementById("adaptiveSampleLaterFailures").value =
        adaptiveDurations[1] ?? adaptiveDurations[0] ?? 8;
    const pickupUsage = audio.pickup_usage || {};
    document.getElementById("pickupUsageEnabled").checked =
        pickupUsage.enabled !== false;
    document.getElementById("pickupStartThreshold").value =
        pickupUsage.start_threshold_dbfs ?? -48;
    document.getElementById("pickupStopThreshold").value =
        pickupUsage.stop_threshold_dbfs ?? -61;
    document.getElementById("pickupStartConfirmSeconds").value =
        pickupUsage.start_confirm_seconds ?? 3;
    document.getElementById("pickupStopConfirmSeconds").value =
        pickupUsage.stop_confirm_seconds ?? 30;
    syncRecognitionMode();
    document.getElementById("trackConfirmations").value = behavior.stats_min_consecutive ?? 3;

    // IMAGE / DISPLAY
    const coverMode = image.live_covers === true ? "live" : "static";
    const coverRadio = document.querySelector(`input[name="imageLiveCovers"][value="${coverMode}"]`);
    if (coverRadio) coverRadio.checked = true;
    const dailyLimit = document.getElementById("liveCoverDailyLimit");
    if (dailyLimit) dailyLimit.value = image.live_cover_daily_limit ?? 10;
    document.getElementById("imageShowCover").checked = image.show_cover !== false;
    document.getElementById("imageShowArtist").checked = image.show_artist !== false;
    document.getElementById("imageShowTitle").checked = image.show_title !== false;
    document.getElementById("imageShowAlbum").checked = !!image.show_album;
    document.getElementById("imageTopMargin").value = image.top_margin ?? 1;
    document.getElementById("imageCoverSize").value = image.cover_size ?? 46;
    document.getElementById("imageMarginImageText").value = image.margin_image_text ?? 3;
    document.getElementById("imageLineSpacingMargin").value = image.line_spacing_margin ?? 3;
    setSelectedFontPath(image.font_path || "");
    document.getElementById("imageFontSize").value = image.font_size ?? 5;

    document.getElementById("textColor").value =
        rgbToHex(image.text_color || [255, 255, 255]);
    document.getElementById("bgColor").value =
        rgbToHex(image.manual_bg_color || [0, 0, 0]);

    document.getElementById("imageUppercase").checked =
        !!image.uppercase;
    document.getElementById("useDynamicBg").checked =
        !!image.use_dynamic_bg;
    document.getElementById("useDynamicText").checked =
        !!image.use_dynamic_text_color;
    document.getElementById("invertDynamicColors").checked =
        !!image.invert_dynamic_colors;
    syncAllManualColorStates();

    document.getElementById("marqueeSpeed").value =
        image.marquee_speed ?? 20;
    syncDisplayDesigner();

    // FALLBACK
    document.getElementById("fallbackEnabled").checked =
        !!fallback.enabled;
    document.getElementById("sideFlipEnabled").checked =
        fallback.side_flip_enabled !== false;
    setSelectedImagePath(
        "fallbackImage",
        "fallbackImagePath",
        fallback.image_path || "",
    );
    setSelectedImagePath(
        "sideFlipImage",
        "sideFlipImagePath",
        fallback.side_flip_image_path || "assets/fallback/turn/turn_record.png",
    );
    document.getElementById("fallbackAfterSeconds").value =
        fallback.after_seconds ?? 15;

    // DIVOOM / PIXOO
    pixooDiscoveredDevices = [];
    populatePixooDeviceSelect(divoom.ip || "");
    setPixooDeviceStatus();
    document.getElementById("divoomDeviceName").value =
        divoom.device_name || "";
    document.getElementById("divoomDeviceID").value = 
        divoom.device_id || "";
    document.getElementById("divoomDeviceMAC").value = 
        divoom.device_mac || "";
    document.getElementById("divoomTimeout").value =
        divoom.timeout ?? 2.0;
    document.getElementById("divoomAutoResetGif").checked =
        !!divoom.auto_reset_gif_id;
    const selectedAnimation = ["stream", "gif_url", "rgb_animation"].includes(divoom.animation_mode)
        ? divoom.animation_mode : "stream";
    document.querySelector(`input[name="divoomAnimationMode"][value="${selectedAnimation}"]`).checked = true;
    syncPixooAnimationMode();

    document.getElementById("discoveryEnabled").checked =
        !!discovery.enabled;
    document.getElementById("subnetPrefix").value =
        discovery.subnet_prefix || "";
    document.getElementById("ipRangeStart").value =
        discovery.ip_range_start ?? 100;
    document.getElementById("ipRangeEnd").value =
        discovery.ip_range_end ?? 199;

    // DISCOGS
    document.getElementById("discogsEnabled").checked = !!discogs.enabled;
    const preferredCover = discogs.cover_source === "discogs" ? "discogs" : "shazam";
    document.querySelector(`input[name="discogsCoverSource"][value="${preferredCover}"]`).checked = true;
    document.getElementById("discogsSequenceMatching").checked = discogs.sequence_matching !== false;
    document.getElementById("predictionEnabled").checked = behavior.predictive_recognition_enabled === true;
    document.getElementById("predictionCountStats").checked = behavior.prediction_count_stats === true;
    document.getElementById("predictionMode").value = behavior.prediction_multiple === true ? "multiple" : "single";
    document.getElementById("predictionMinFailures").value = behavior.prediction_min_failures ?? 2;
    document.getElementById("predictionUnknownMax").value = behavior.prediction_unknown_max_seconds ?? 300;
    document.getElementById("runoutEnabled").checked = behavior.runout_enabled === true;
    document.getElementById("runoutMin").value = behavior.runout_min_dbfs ?? -60;
    document.getElementById("runoutMax").value = behavior.runout_max_dbfs ?? -40;
    document.getElementById("runoutConfirm").value = behavior.runout_confirm_seconds ?? 15;
    document.getElementById("discogsVinylOnly").checked = discogs.vinyl_only !== false;
    document.getElementById("discogsMinConfidence").value = discogs.min_match_confidence ?? 0.72;

    // SPOTIFY
    document.getElementById("spotifyPollSeconds").value =
        spotify.poll_seconds ?? 2;
    document.getElementById("spotifyAutoSleepEnabled").checked =
        spotify.auto_sleep_enabled !== false;
    document.getElementById("spotifyAutoSleepIterations").value =
        spotify.auto_sleep_iterations ?? 30;

    // BEHAVIOR
    document.getElementById("behaviorLoopDelay").value =
        behavior.loop_delay_seconds ?? 1;
    document.getElementById("vinylAutoWakeEnabled").checked =
        behavior.vinyl_auto_wake_enabled !== false;
    document.getElementById("vinylAutoWakeThreshold").value =
        behavior.vinyl_auto_wake_threshold_dbfs ?? -75;
    document.getElementById("vinylAutoWakeConfirmSeconds").value =
        behavior.vinyl_auto_wake_confirm_seconds ?? 2;
    document.getElementById("vinylAudioSleepEnabled").checked =
        behavior.vinyl_audio_sleep_enabled !== false;
    document.getElementById("vinylAudioSleepThreshold").value =
        behavior.vinyl_audio_sleep_threshold_dbfs ?? -80;
    document.getElementById("vinylAudioSleepConfirmSeconds").value =
        behavior.vinyl_audio_sleep_confirm_seconds ?? pickupUsage.stop_confirm_seconds ?? 30;
    document.getElementById("vinylManualShutdownOnly").checked =
        behavior.vinyl_manual_shutdown_only !== false;
    document.getElementById("shazamTimeout").value =
        shazam.timeout_seconds ?? 15;

    // DEBUG
    document.getElementById("debugPixooFrameEnabled").checked =
        !!debug.pixoo_frame_path;
    document.getElementById("debugPreviewEnabled").checked =
        !!debug.preview_path;
    document.getElementById("debugPixooGifEnabled").checked = !!debug.save_pixoo_gif;
    document.getElementById("debugPreviewGifEnabled").checked = !!debug.save_preview_gif;
    document.getElementById("debugWavEnabled").checked =
        !!debug.wav_path;

    // PIXOO AUTOMATIONS: source-independent, global settings.
    document.getElementById("pixooOnVinylStart").checked = !!(pixooAutomations.turn_on_on_start ?? pixooAutomations.turn_on_on_vinyl_start);
    const offAction = ["community_gif", "brightness_off"].includes(pixooAutomations.off_action)
        ? pixooAutomations.off_action
        : pixooAutomations.play_gif_on_stop ? "community_gif" : "none";
    document.getElementById("pixooOffEnabled").checked = offAction !== "none";
    document.querySelector(`input[name="pixooOffAction"][value="${offAction === "brightness_off" ? "brightness_off" : "community_gif"}"]`).checked = true;
    // Preserve the selected GIF, but do not call Divoom on every page load.
    pixooGifRequestVersion++;
    pixooGifLoaded = false;
    pixooGifLoading = false;
    setSavedPixooGif(String(pixooAutomations.stop_gif_file_id || ""));
    const gifStatus = document.getElementById("pixooStopGifStatus");
    if (gifStatus) gifStatus.textContent = "Select Community GIF to load available GIFs, or use Refresh.";

    // HOME ASSISTANT
    document.getElementById("useHA").checked =
        !!homeassistant.use_ha;
    document.getElementById("baseURL").value =
        homeassistant.base_url || "";
    document.getElementById("webHookID").value =
        homeassistant.webhook_id || "";

    syncDependentSettingStates();
    return cfg;
}

function collectSettingsConfig(source) {
    // Disabled controls are also populated from config and can be saved later.
    // Never turn a blank numeric field into a hard-coded default on save.
    const incomplete = [...document.querySelectorAll('#settings-form input[type="number"]')]
        .find(input => !Number.isFinite(input.valueAsNumber));
    if (incomplete) {
        showToast(`Missing numeric setting: ${incomplete.id}. Check the settings or reload.`, true);
        return null;
    }
    const cfg = JSON.parse(JSON.stringify(source));

    cfg.audio = cfg.audio || {};
    cfg.audio.adaptive_sample = cfg.audio.adaptive_sample || {};
    cfg.audio.progressive = cfg.audio.progressive || {};
    cfg.audio.pickup_usage = cfg.audio.pickup_usage || {};
    cfg.image = cfg.image || {};
    cfg.fallback = cfg.fallback || {};
    cfg.divoom = cfg.divoom || {};
    cfg.divoom.discovery = cfg.divoom.discovery || {};
    cfg.debug = cfg.debug || {};
    cfg.behavior = cfg.behavior || {};
    cfg.shazam = cfg.shazam || {};
    cfg.spotify = cfg.spotify || {};
    cfg.discogs = cfg.discogs || {};
    cfg.homeassistant = cfg.homeassistant || {};
    cfg.pixoo_automations = cfg.pixoo_automations || {};

    const audio = cfg.audio;
    const adaptiveSample = cfg.audio.adaptive_sample;
    const pickupUsage = cfg.audio.pickup_usage;
    const image = cfg.image;
    const fallback = cfg.fallback;
    const divoom = cfg.divoom;
    const discovery = cfg.divoom.discovery;
    const debug = cfg.debug;
    const behavior = cfg.behavior;
    const shazam = cfg.shazam;
    const spotify = cfg.spotify;
    const discogs = cfg.discogs;
    const homeassistant = cfg.homeassistant;
    const pixooAutomations = cfg.pixoo_automations;

    // AUDIO
    audio.device_name_contains =
        document.getElementById("audioDeviceName").value.trim();
    audio.recognition_mode = selectedRecognitionMode();
    if (audio.recognition_mode === "sampling") {
        audio.sample_seconds = parseFloat(document.getElementById("audioSampleSeconds").value) || 4;
        adaptiveSample.enabled = document.getElementById("adaptiveSampleEnabled").checked;
        adaptiveSample.failure_durations_seconds = [
            Math.max(0.5, parseFloat(document.getElementById("adaptiveSampleFirstFailure").value) || 6),
            Math.max(0.5, parseFloat(document.getElementById("adaptiveSampleLaterFailures").value) || 8),
        ];
    } else {
        const min = document.getElementById("progressiveMinSeconds").valueAsNumber;
        const max = document.getElementById("progressiveMaxSeconds").valueAsNumber;
        const interval = document.getElementById("progressiveRetryInterval").valueAsNumber;
        if (!Number.isFinite(min) || !Number.isFinite(max) || !Number.isFinite(interval)
            || min < 2 || max > 12 || min > max || interval < 1 || interval > 6) {
            showToast("Progressive recognition requires 2–12 seconds (minimum ≤ maximum) and a 1–6 second retry interval.", true);
            return;
        }
        Object.assign(audio.progressive, { min_seconds: min, max_seconds: max, retry_interval_seconds: interval });
    }
    behavior.stats_min_consecutive = document.getElementById("trackConfirmations").valueAsNumber;
    audio.sample_rate =
        parseInt(document.getElementById("audioSampleRate").value) || 44100;
    audio.channels =
        parseInt(document.getElementById("audioChannels").value) || 1;

    const pickupStartThreshold = parseFloat(document.getElementById("pickupStartThreshold").value);
    const pickupStopThreshold = parseFloat(document.getElementById("pickupStopThreshold").value);
    if (Number.isFinite(pickupStartThreshold) && Number.isFinite(pickupStopThreshold)
        && pickupStartThreshold <= pickupStopThreshold) {
        showToast("Pickup start threshold must be louder than the stop threshold.", true);
        return;
    }
    pickupUsage.enabled = document.getElementById("pickupUsageEnabled").checked;
    pickupUsage.start_threshold_dbfs = Number.isFinite(pickupStartThreshold)
        ? pickupStartThreshold
        : -48;
    pickupUsage.stop_threshold_dbfs = Number.isFinite(pickupStopThreshold)
        ? pickupStopThreshold
        : -61;
    pickupUsage.start_confirm_seconds = Math.max(0.1,
        parseFloat(document.getElementById("pickupStartConfirmSeconds").value) || 3);
    pickupUsage.stop_confirm_seconds = Math.max(0.1,
        parseFloat(document.getElementById("pickupStopConfirmSeconds").value) || 30);

    // IMAGE / DISPLAY
    const fittedDisplay = syncDisplayDesigner();
    image.canvas_size = 64;
    const coverMode = document.querySelector('input[name="imageLiveCovers"]:checked');
    if (coverMode) image.live_covers = coverMode.value === "live";
    const dailyLimit = document.getElementById("liveCoverDailyLimit");
    if (dailyLimit) image.live_cover_daily_limit = dailyLimit.valueAsNumber;
    image.show_cover = fittedDisplay.showCover;
    image.show_artist = fittedDisplay.showArtist;
    image.show_title = fittedDisplay.showTitle;
    image.show_album = fittedDisplay.showAlbum;
    image.top_margin = fittedDisplay.topMargin;
    image.cover_size = fittedDisplay.coverSize;
    image.margin_image_text = fittedDisplay.coverGap;
    image.line_spacing_margin = fittedDisplay.lineGap;
    image.font_path = document.getElementById("imageFontPath").value;
    image.font_size = fittedDisplay.fontSize;

    image.text_color =
        hexToRgb(document.getElementById("textColor").value);
    image.manual_bg_color =
        hexToRgb(document.getElementById("bgColor").value);

    image.uppercase =
        document.getElementById("imageUppercase").checked;
    image.use_dynamic_bg =
        document.getElementById("useDynamicBg").checked;
    image.use_dynamic_text_color =
        document.getElementById("useDynamicText").checked;
    image.invert_dynamic_colors =
        document.getElementById("invertDynamicColors").checked;

    image.marquee_speed =
        parseInt(document.getElementById("marqueeSpeed").value) || 20;

    // FALLBACK
    fallback.enabled =
        document.getElementById("fallbackEnabled").checked;
    fallback.image_path =
        document.getElementById("fallbackImage").value;
    fallback.side_flip_enabled =
        document.getElementById("sideFlipEnabled").checked;
    fallback.side_flip_image_path =
        document.getElementById("sideFlipImage").value || "assets/fallback/turn/turn_record.png";
    delete fallback.allowed_failures;
    fallback.after_seconds = document.getElementById("fallbackAfterSeconds").valueAsNumber;

    // DIVOOM
    divoom.ip =
        document.getElementById("divoomIp").value;
    divoom.device_name =
        document.getElementById("divoomDeviceName").value;
    divoom.device_id =
        parseInt(document.getElementById("divoomDeviceID").value) || 0;
    divoom.device_mac =
        document.getElementById("divoomDeviceMAC").value;
    divoom.timeout =
        parseFloat(document.getElementById("divoomTimeout").value) || 2.0;
    divoom.auto_reset_gif_id =
        document.getElementById("divoomAutoResetGif").checked;
    divoom.animation_mode = document.querySelector('input[name="divoomAnimationMode"]:checked')?.value || "stream";
    delete divoom.native_text_font;
    delete divoom.native_text_height;

    // DISCOVERY
    discovery.enabled =
        document.getElementById("discoveryEnabled").checked;
    discovery.subnet_prefix =
        document.getElementById("subnetPrefix").value;
    discovery.ip_range_start =
        parseInt(document.getElementById("ipRangeStart").value) || 100;
    discovery.ip_range_end =
        parseInt(document.getElementById("ipRangeEnd").value) || 199;

    // DISCOGS
    discogs.enabled = document.getElementById("discogsEnabled").checked;
    delete discogs.prefer_collection;
    delete discogs.infer_unrecognized_next;
    discogs.cover_source = document.querySelector('input[name="discogsCoverSource"]:checked')?.value === "discogs"
        ? "discogs" : "shazam";
    discogs.sequence_matching = document.getElementById("discogsSequenceMatching").checked;
    behavior.predictive_recognition_enabled = document.getElementById("predictionEnabled").checked;
    behavior.prediction_count_stats = document.getElementById("predictionCountStats").checked;
    behavior.prediction_multiple = document.getElementById("predictionMode").value === "multiple";
    behavior.prediction_min_failures = document.getElementById("predictionMinFailures").valueAsNumber;
    behavior.prediction_unknown_max_seconds = document.getElementById("predictionUnknownMax").valueAsNumber;
    if (!Number.isFinite(behavior.prediction_unknown_max_seconds) || behavior.prediction_unknown_max_seconds < 30 || behavior.prediction_unknown_max_seconds > 1800) {
        showToast("Unknown prediction duration limit must be between 30 and 1800 seconds.", true);
        return;
    }
    behavior.runout_enabled = document.getElementById("runoutEnabled").checked;
    behavior.runout_min_dbfs = document.getElementById("runoutMin").valueAsNumber;
    behavior.runout_max_dbfs = document.getElementById("runoutMax").valueAsNumber;
    behavior.runout_confirm_seconds = document.getElementById("runoutConfirm").valueAsNumber;
    if (![behavior.runout_min_dbfs, behavior.runout_max_dbfs, behavior.runout_confirm_seconds, behavior.prediction_min_failures].every(Number.isFinite)
        || behavior.runout_min_dbfs >= behavior.runout_max_dbfs) {
        showToast("Run-out lower threshold must be below its upper threshold. Check numeric settings.", true);
        return;
    }
    discogs.vinyl_only = document.getElementById("discogsVinylOnly").checked;
    discogs.min_match_confidence = Math.min(
        0.95,
        Math.max(0.5, parseFloat(document.getElementById("discogsMinConfidence").value) || 0.72),
    );

    // SPOTIFY
    spotify.poll_seconds = Math.min(
        60,
        Math.max(1, parseFloat(document.getElementById("spotifyPollSeconds").value) || 2),
    );
    spotify.auto_sleep_enabled =
        document.getElementById("spotifyAutoSleepEnabled").checked;
    spotify.auto_sleep_iterations = Math.max(
        1,
        parseInt(document.getElementById("spotifyAutoSleepIterations").value, 10) || 30,
    );

    // BEHAVIOR
    behavior.loop_delay_seconds =
        parseFloat(document.getElementById("behaviorLoopDelay").value) || 1;
    behavior.vinyl_auto_wake_enabled =
        document.getElementById("vinylAutoWakeEnabled").checked;
    behavior.vinyl_auto_wake_threshold_dbfs = Math.min(
        -1,
        Math.max(-100, parseFloat(document.getElementById("vinylAutoWakeThreshold").value) || -75),
    );
    behavior.vinyl_auto_wake_confirm_seconds = Math.min(
        30,
        Math.max(0.1, parseFloat(document.getElementById("vinylAutoWakeConfirmSeconds").value) || 2),
    );
    behavior.vinyl_audio_sleep_enabled =
        document.getElementById("vinylAudioSleepEnabled").checked;
    behavior.vinyl_audio_sleep_threshold_dbfs = Math.min(
        -1,
        Math.max(-120, parseFloat(document.getElementById("vinylAudioSleepThreshold").value) || -80),
    );
    behavior.vinyl_audio_sleep_confirm_seconds = Math.min(
        600,
        Math.max(0.1, parseFloat(document.getElementById("vinylAudioSleepConfirmSeconds").value) || 30),
    );
    behavior.vinyl_manual_shutdown_only =
        document.getElementById("vinylManualShutdownOnly").checked;
    // Vinyl failures do not trigger standby.
    behavior.vinyl_auto_sleep_enabled = false;
    delete behavior.auto_sleep;
    shazam.timeout_seconds = Math.min(
        60,
        Math.max(5, parseFloat(document.getElementById("shazamTimeout").value) || 15),
    );

    // DEBUG
    debug.logs = true;
    // Fixed destinations inside the persistent data directory.
    debug.pixoo_frame_path = document.getElementById("debugPixooFrameEnabled").checked
        ? "data/debug/pixoo_frame.png" : "";
    debug.preview_path = document.getElementById("debugPreviewEnabled").checked
        ? "data/debug/preview.png" : "";
    debug.save_pixoo_gif = document.getElementById("debugPixooGifEnabled").checked;
    debug.save_preview_gif = document.getElementById("debugPreviewGifEnabled").checked;
    debug.wav_path = document.getElementById("debugWavEnabled").checked
        ? "data/debug/recording.wav" : "";

    // PIXOO AUTOMATIONS (no Home Assistant dependency)
    pixooAutomations.turn_on_on_start = document.getElementById("pixooOnVinylStart").checked;
    delete pixooAutomations.turn_on_on_vinyl_start;
    pixooAutomations.off_action = document.getElementById("pixooOffEnabled").checked
        ? (document.querySelector('input[name="pixooOffAction"]:checked')?.value || "community_gif") : "none";
    delete pixooAutomations.play_gif_on_stop;
    pixooAutomations.stop_gif_file_id = document.getElementById("pixooStopGifSelect").value.trim();
    // Remove unused Pixoo-via-HA fields from the next config save.
    for (const key of ["stop_webhook_id", "wake_webhook_id", "replay_on_stop_enabled", "wake_webhook_enabled"]) {
        delete homeassistant[key];
    }

    // HOME ASSISTANT
    homeassistant.use_ha =
        document.getElementById("useHA").checked;
    homeassistant.base_url =
        document.getElementById("baseURL").value;
    homeassistant.webhook_id =
        document.getElementById("webHookID").value;

    return cfg;
}

// Compare to the initial form representation, not the raw API payload:
// display normalization and legacy defaults must not become implicit edits.
function settingsPatch(before, after) {
    const patch = {};
    for (const [key, value] of Object.entries(after)) {
        const previous = before?.[key];
        if (value !== null && typeof value === "object" && !Array.isArray(value)
            && previous !== null && typeof previous === "object" && !Array.isArray(previous)) {
            const child = settingsPatch(previous, value);
            if (Object.keys(child).length) patch[key] = child;
        } else if (JSON.stringify(value) !== JSON.stringify(previous)) {
            patch[key] = value;
        }
    }
    return patch;
}

function applySettingsPatch(target, patch) {
    for (const [key, value] of Object.entries(patch)) {
        if (value !== null && typeof value === "object" && !Array.isArray(value)) {
            target[key] = applySettingsPatch(target[key] || {}, value);
        } else {
            target[key] = value;
        }
    }
    return target;
}

async function saveConfig(e) {
    e.preventDefault();
    if (!CURRENT_CFG || !initialFormConfig || configLoadPromise || configSaving) {
        showToast("Settings are not ready. Reload the page before saving.", true);
        return;
    }
    configSaving = true;
    syncConfigActions();
    try {
        const edited = collectSettingsConfig(CURRENT_CFG);
        if (!edited) return;
        const patch = settingsPatch(initialFormConfig, edited);
        if (!Object.keys(patch).length) {
            showToast("No settings changed.");
            return;
        }
        const response = await fetch("/api/config", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify(patch),
        });
        if (!response.ok) throw new Error(`Save failed: ${response.status}`);
        const result = await response.json();
        applySettingsPatch(CURRENT_CFG, patch);
        initialFormConfig = edited;
        showToast(result.display_refresh_requested
            ? "Settings saved. Pixoo display refresh requested."
            : "Settings saved.");
    } catch (error) {
        console.error(error);
        showToast("Settings could not be saved.", true);
    } finally {
        configSaving = false;
        syncConfigActions();
    }
}
