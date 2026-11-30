(() => {
    "use strict";
    const byId = id => document.getElementById(id);
    const dialog = byId("audioCalibrationDialog");
    if (!dialog) return;
    const next = byId("calibrationNext");
    const cancel = byId("calibrationCancel");
    const progress = byId("calibrationProgress");
    const results = byId("calibrationResults");
    const steps = [
        { key: "off", title: "Turntable off", instruction: "Switch off the turntable, leaving the USB cable connected. Wait for the input to settle. If USB disconnects when powered off, skip this optional step.", seconds: 10 },
        { key: "idle", title: "Stylus lifted", instruction: "Switch on the turntable and start the platter. Keep the stylus lifted and wait until the power-on transient has passed.", seconds: 15 },
        { key: "music", title: "Music playback", instruction: "Lower the stylus and play a representative track, including some quieter passages. Avoid touching the tonearm during the measurement.", seconds: 30 },
        { key: "groove", title: "Run-out groove", instruction: "Let the needle reach the locked groove at the end of a record. Leave it there during the measurement; do not lower or lift the stylus while measuring.", seconds: 20 },
    ];
    let session = null;
    let generation = 0;
    let step = -1;
    let measurements = {};
    let recommendations = {};
    let input = null;
    let busy = false;
    let timer = null;

    const skip = document.createElement("button");
    skip.type = "button";
    skip.textContent = "Skip power-off test";
    skip.hidden = true;
    next.before(skip);

    async function post(path, body = {}, keepalive = false) {
        const response = await fetch(`/api/${path}`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body), keepalive });
        const data = await response.json().catch(() => ({}));
        if (!response.ok || data.ok === false) throw new Error(data.error || data.message || `Request failed (${response.status})`);
        return data;
    }
    function stopTimer() {
        clearInterval(timer);
        timer = null;
        progress.hidden = true;
        progress.value = 0;
    }
    function endSession(id) {
        if (id) return post("audio-calibration/end", { session: id }, true).catch(() => {});
        return Promise.resolve();
    }
    function close() {
        generation++;
        const old = session;
        session = null;
        busy = false;
        stopTimer();
        dialog.close();
        void endSession(old);
    }
    function render() {
        next.disabled = false;
        skip.hidden = step !== 0;
        results.replaceChildren();
        if (step < 0) {
            byId("calibrationStep").textContent = "Audio input · step 1 of 6";
            const device = byId("audioDeviceName");
            input = { device_name_contains: device.value.trim(), sample_rate: Number(byId("audioSampleRate").value), channels: Number(byId("audioChannels").value) };
            byId("calibrationInstructions").textContent = `Selected input: ${device.selectedOptions[0]?.textContent || input.device_name_contains || "Default"} · ${input.sample_rate} Hz · ${input.channels} channel(s). To change it, close the wizard and select another device in Audio settings. Starting saves only this input selection and pauses recognition and pickup accounting during the session.`;
            next.textContent = "Use input and start";
        } else if (step < steps.length) {
            const current = steps[step];
            byId("calibrationStep").textContent = `${current.title} · step ${step + 2} of 6`;
            byId("calibrationInstructions").textContent = current.instruction;
            next.textContent = `Measure ${current.seconds} seconds`;
        } else {
            renderResults();
        }
    }
    function quantile(values, q) {
        const sorted = [...values].sort((a, b) => a - b);
        const index = (sorted.length - 1) * q;
        return sorted[Math.floor(index)] + (sorted[Math.ceil(index)] - sorted[Math.floor(index)]) * (index % 1);
    }
    function stats(values) {
        const medians = [];
        for (let i = 9; i < values.length; i++) medians.push(quantile(values.slice(i - 9, i + 1), .5));
        return { low: quantile(values, .05), median: quantile(values, .5), high: quantile(values, .95),
            smoothLow: quantile(medians, .05), smoothHigh: quantile(medians, .95) };
    }
    function round(value, min = -120) { return Math.min(-1, Math.max(min, Math.round(value * 2) / 2)); }
    function appendText(tag, text, className) {
        const element = document.createElement(tag);
        element.textContent = text;
        if (className) element.className = className;
        results.append(element);
    }
    function recommend(data) {
        const out = {}, warnings = [];
        const idle = Math.max(data.idle.high, data.off?.high ?? -120);
        const idleSmooth = Math.max(data.idle.smoothHigh, data.off?.smoothHigh ?? -120);
        const contact = Math.min(data.groove.low, data.music.low);
        const pickupGap = contact - idle;
        if (pickupGap >= 4) {
            const start = round(idle + pickupGap * .65, -100);
            const stop = round(idle + pickupGap * .35);
            if (start > stop) {
                out.pickupStartThreshold = start;
                out.pickupStopThreshold = stop;
            } else warnings.push("Pickup thresholds outside supported input range; kept unchanged.");
        } else warnings.push("Pickup: lifted needle and groove contact overlap. Pickup thresholds kept unchanged.");
        const lowerGap = data.groove.smoothLow - idleSmooth;
        const upperGap = data.music.smoothLow - data.groove.smoothHigh;
        if (lowerGap >= 4 && upperGap >= 4) {
            const lower = round(idleSmooth + lowerGap * .5);
            const upper = round(data.groove.smoothHigh + upperGap * .5);
            if (lower < upper) {
                out.runoutMin = lower;
                out.runoutMax = upper;
            } else warnings.push("Run-out thresholds outside supported input range; kept unchanged.");
        } else warnings.push("Run-out / music: level ranges overlap or are too close. Run-out thresholds kept unchanged. Try a longer or more representative record.");
        // Standby is a POWER-state detector, not a music/contact detector.
        // Match the continuous, unsmoothed 0.5-second RMS readings in the engine.
        if (data.off) {
            const gap = data.idle.low - data.off.high;
            if (gap >= 4) {
                const wake = round(data.off.high + gap * .65, -100);
                const sleep = round(data.off.high + gap * .35);
                if (data.off.high < sleep && sleep < wake && wake < data.idle.low) {
                    out.vinylAutoWakeThreshold = wake;
                    out.vinylAudioSleepThreshold = sleep;
                } else warnings.push("Power: thresholds outside the supported range. Wake and sleep kept unchanged.");
            } else warnings.push("Power: powered-off and powered-on levels overlap. Wake and sleep kept unchanged.");
        } else warnings.push("Power-off measurement skipped. Wake and sleep kept unchanged; measure both power states to calibrate standby.");
        return { out, warnings };
    }
    function renderResults() {
        byId("calibrationStep").textContent = "Review thresholds · step 6 of 6";
        byId("calibrationInstructions").textContent = "Power thresholds distinguish switched-off from switched-on with the stylus lifted; pickup and groove thresholds are independent. Results are estimates, not a guarantee of correct classification. Apply fills the settings fields; use Save Settings to persist them. Feature toggles and confirmation times are not changed.";
        for (const [key, values] of Object.entries(measurements)) {
            appendText("p", `${steps.find(s => s.key === key).title}: median ${values.median.toFixed(1)} dBFS · P5–P95 ${values.low.toFixed(1)} to ${values.high.toFixed(1)} dBFS`);
        }
        const { out, warnings } = recommend(measurements);
        recommendations = out;
        for (const warning of warnings) appendText("p", warning, "calibration-warning");
        const labels = { pickupStartThreshold: "Pickup start", pickupStopThreshold: "Pickup stop", runoutMin: "Run-out lower", runoutMax: "Run-out upper / music", vinylAutoWakeThreshold: "Power-on wake", vinylAudioSleepThreshold: "Power-off sleep" };
        const list = document.createElement("dl");
        for (const [key, value] of Object.entries(out)) {
            const dt = document.createElement("dt");
            const dd = document.createElement("dd");
            dt.textContent = labels[key];
            dd.textContent = `${value} dBFS`;
            list.append(dt, dd);
        }
        results.append(list);
        next.textContent = "Apply recommendations";
        next.disabled = Object.keys(out).length === 0;
    }
    byId("openAudioCalibration").addEventListener("click", () => {
        generation++;
        session = null;
        busy = false;
        step = -1;
        measurements = {};
        recommendations = {};
        render();
        dialog.showModal();
    });
    cancel.addEventListener("click", close);
    dialog.addEventListener("cancel", event => { event.preventDefault(); close(); });
    window.addEventListener("pagehide", () => { void endSession(session); });
    skip.addEventListener("click", () => { if (!busy && step === 0) { step++; render(); } });
    next.addEventListener("click", async () => {
        if (busy) return;
        if (step === steps.length) {
            for (const [key, value] of Object.entries(recommendations)) byId(key).value = value;
            close();
            showToast("Calibration values filled. Save Settings to apply them.");
            return;
        }
        const token = generation;
        busy = true;
        next.disabled = true;
        skip.disabled = true;
        try {
            if (step < 0) {
                await post("config", { audio: input });
                // Keep the loaded config in sync without discarding other unsaved form fields.
                if (CURRENT_CFG?.audio) Object.assign(CURRENT_CFG.audio, input);
                if (generation !== token) return;
                const data = await post("audio-calibration/start");
                if (generation !== token) { await endSession(data.session); return; }
                session = data.session;
            } else {
                const current = steps[step];
                const start = performance.now();
                progress.hidden = false;
                timer = setInterval(() => {
                    const elapsed = (performance.now() - start) / 1000;
                    progress.value = Math.min(99, elapsed / current.seconds * 100);
                    next.textContent = elapsed < current.seconds ? `Measuring… ${Math.ceil(current.seconds - elapsed)}s` : "Waiting for audio…";
                }, 100);
                const data = await post("audio-calibration/measure", { session, seconds: current.seconds });
                if (generation !== token) return;
                if (data.device !== input.device_name_contains || data.sample_rate !== input.sample_rate || data.channels !== input.channels) throw new Error("Audio input changed; restart calibration.");
                if (!Array.isArray(data.levels) || data.levels.length < 10 || !data.levels.every(Number.isFinite)) throw new Error("Incomplete audio measurement; retry this step.");
                measurements[current.key] = stats(data.levels);
            }
            step++;
            render();
        } catch (error) {
            if (generation === token) {
                render();
                appendText("p", error.message || "Measurement failed. Check USB input and retry.", "calibration-warning");
            }
        } finally {
            if (generation === token) {
                stopTimer();
                busy = false;
                skip.disabled = false;
            }
        }
    });
})();
