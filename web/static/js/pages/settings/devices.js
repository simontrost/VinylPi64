function setAudioDeviceStatus(message = "") {
    const status = document.getElementById("audioDeviceStatus");
    if (!status) return;
    const text = String(message || "").trim();
    status.textContent = text;
    status.hidden = !text;
}

// ALSA lists several PCM paths for each physical device. The ordinary picker
// only shows one stable, conversion-capable path per real input. All raw paths
// remain available behind an explicit advanced option.
let availableAudioDevices = [];

function audioPathInfo(device) {
    const name = String(device?.name || "").trim();
    const rawLabel = String(device?.display_name || device?.label || name).replace(/\s+/g, " ").trim();
    const card = name.match(/(?:^|:)CARD=([^,\s]+)/i)?.[1] || "";
    const deviceNumber = name.match(/(?:^|,)DEV=(\d+)/i)?.[1] || "0";
    const generic = name === "default" || name === "sysdefault";
    const baseLabel = (card ? rawLabel.split(",")[0] : rawLabel.split(" · ")[0]).trim();
    const friendly = generic ? "System default" :
        /^USB\s+Audio\s+CODEC$/i.test(baseLabel) ? "USB Audio CODEC" :
        baseLabel || name;
    const kind = name.startsWith("plughw:") ? "compatible" :
        name.startsWith("hw:") ? "direct" :
        name.startsWith("dsnoop:") ? "shared" :
        name.startsWith("sysdefault:") || name.startsWith("default:") || generic ? "standard" : "other";
    const kindLabel = {
        compatible: "Compatible (recommended)",
        direct: "Direct hardware",
        shared: "Shared capture",
        standard: "ALSA default",
        other: "Custom ALSA path",
    }[kind];
    return {
        name, friendly, kind, kindLabel, card,
        family: card ? `${card.toLowerCase()}:${deviceNumber}` : "",
        usb: /usb/i.test(rawLabel) || /usb/i.test(name),
    };
}

function preferredAudioPaths(devices) {
    const groups = new Map();
    for (const device of devices) {
        const entry = audioPathInfo(device);
        if (!entry.family) continue;
        const priority = { compatible: 4, standard: 3, direct: 2, shared: 1, other: 0 }[entry.kind];
        const previous = groups.get(entry.family);
        if (!previous || priority > previous.priority) groups.set(entry.family, { ...entry, priority });
    }
    const preferred = [...groups.values()];
    // If ALSA exposes no physical hardware, keep the system default usable.
    if (!preferred.length) {
        const fallback = devices.find((device) => ["default", "sysdefault"].includes(device.name));
        if (fallback) preferred.push(audioPathInfo(fallback));
    }
    return preferred.sort((a, b) => Number(b.usb) - Number(a.usb) || a.friendly.localeCompare(b.friendly));
}

function audioDeviceOptions(devices, configuredName = "", showAdvanced = false) {
    const valid = devices.filter((device) => device?.name && device.name.toLowerCase() !== "null");
    const preferred = preferredAudioPaths(valid);
    const options = [{ value: "", label: "Automatic (detect USB input)", mode: "auto" }];
    for (const entry of preferred) {
        const duplicateName = preferred.filter((other) => other.friendly === entry.friendly).length > 1;
        const suffix = duplicateName ? ` · ${entry.card} (${entry.family.split(":")[1]})` : "";
        options.push({ value: entry.name, label: `${entry.friendly}${suffix} · ${entry.kind === "compatible" ? "Recommended" : entry.kindLabel}`, mode: "primary" });
    }

    const configured = String(configuredName || "").trim();
    const normalized = configured.toLowerCase();
    const exact = valid.find((device) => device.name.toLowerCase() === normalized);
    const nameKey = configured.split(": Audio (hw:")[0].replace(/[^a-z0-9]/gi, "").toLowerCase();
    const nameMatch = !exact && nameKey.length > 3 && preferred.find((entry) =>
        entry.kind === "compatible" && entry.friendly.replace(/[^a-z0-9]/gi, "").toLowerCase().includes(nameKey));
    let selected = exact?.name || nameMatch?.name || configured;

    if (showAdvanced) {
        for (const device of valid) {
            if (options.some((option) => option.value === device.name)) continue;
            const entry = audioPathInfo(device);
            // The technical name is essential for distinguishing ALSA paths here.
            options.push({ value: entry.name, label: `${entry.friendly} · ${entry.kindLabel} (${entry.name})`, mode: "advanced" });
        }
    } else if (exact && !options.some((option) => option.value === exact.name)) {
        const entry = audioPathInfo(exact);
        options.push({ value: exact.name, label: `${entry.friendly} · Current (${entry.kindLabel})`, mode: "current" });
    }
    if (selected && !options.some((option) => option.value === selected)) {
        options.push({ value: selected, label: `${selected} · Not available`, mode: "unavailable" });
    }
    return { options, selected, preferred, matchedByName: Boolean(nameMatch) };
}

function updateAudioDeviceDetails() {
    const select = document.getElementById("audioDeviceName");
    const description = document.getElementById("audioDeviceDetails");
    if (!select || !description) return;
    const selected = availableAudioDevices.find((device) => device.name === select.value);
    if (!select.value) {
        description.textContent = "Automatic prioritizes USB inputs. For a fixed turntable, select USB Audio CODEC to avoid switching devices.";
    } else if (selected) {
        const entry = audioPathInfo(selected);
        description.textContent = entry.kind === "compatible"
            ? `Recommended USB input · ALSA: ${entry.name}. Format conversion is handled automatically.`
            : `${entry.kindLabel} · ALSA: ${entry.name}. For a USB turntable, the compatible input is usually preferable.`;
    } else {
        description.textContent = "The saved audio input is unavailable. Select USB Audio CODEC or Automatic and save your settings.";
    }
}

function populateAudioDeviceSelect(devices, configuredName = "") {
    const select = document.getElementById("audioDeviceName");
    if (!select) return;
    availableAudioDevices = devices;
    const advanced = document.getElementById("audioDeviceAdvanced")?.checked || false;
    const { options, selected, matchedByName } = audioDeviceOptions(devices, configuredName, advanced);
    select.replaceChildren();
    for (const item of options) {
        const option = document.createElement("option");
        option.value = item.value;
        option.textContent = item.label;
        option.dataset.mode = item.mode;
        select.appendChild(option);
    }
    select.value = selected;
    const status = devices.length ? "" : "No audio inputs detected. Check the USB cable and refresh.";
    setAudioDeviceStatus(matchedByName ? "Audio input matched. Save settings to use the recommended ALSA path." : status);
    updateAudioDeviceDetails();
}

async function loadAudioDevices(configuredName = null, { announce = false } = {}) {
    const select = document.getElementById("audioDeviceName");
    const refresh = document.getElementById("refreshAudioDevices");
    if (!select) return;
    const preferred = configuredName === null ? String(select.value || "") : String(configuredName || "");
    if (refresh) refresh.disabled = true;
    try {
        const response = await fetch("/api/audio-devices", { cache: "no-store" });
        const data = await response.json().catch(() => ({}));
        if (!response.ok || !data.ok) throw new Error(data.error || "Audio device scan failed");
        const devices = Array.isArray(data.devices) ? data.devices : [];
        populateAudioDeviceSelect(devices, preferred);
        if (announce) {
            showToast(`${preferredAudioPaths(devices).length} input device${preferredAudioPaths(devices).length === 1 ? "" : "s"} found.`);
        }
    } catch (error) {
        console.error(error);
        populateAudioDeviceSelect([], preferred);
        setAudioDeviceStatus("Audio devices could not be loaded.");
        if (announce) showToast("Audio device scan failed.", true);
    } finally {
        if (refresh) refresh.disabled = false;
    }
}

// The Pixoo is not probed when Settings loads. Only the selected/saved IP is
// displayed; explicit scans enumerate the configured local /24 subnet.
let pixooDiscoveredDevices = [];
let pixooSelectionBusy = false;

function setPixooDeviceStatus(message = "", isError = false) {
    const target = document.getElementById("pixooDeviceStatus");
    if (!target) return;
    target.textContent = message;
    target.hidden = !message;
    target.style.color = isError ? "#f87171" : "";
}

function populatePixooDeviceSelect(savedIp = "", devices = []) {
    const select = document.getElementById("divoomIp");
    if (!select) return;
    const saved = String(savedIp || "").trim();
    const byIp = new Map();
    devices.forEach((device) => {
        if (device && device.ip) byIp.set(String(device.ip), device);
    });
    select.replaceChildren(new Option("Automatic discovery", ""));
    if (saved && !byIp.has(saved)) {
        select.add(new Option(`Saved Pixoo · ${saved}`, saved));
    }
    for (const device of byIp.values()) {
        select.add(new Option(`${device.name || "Pixoo"} · ${device.ip}`, device.ip));
    }
    select.value = saved;
}

async function selectPixooDevice(ip, { announce = true } = {}) {
    const select = document.getElementById("divoomIp");
    if (!select || pixooSelectionBusy || !CURRENT_CFG || !initialFormConfig || configLoadPromise) return false;
    const previous = String(CURRENT_CFG?.divoom?.ip || "");
    pixooSelectionBusy = true;
    select.disabled = true;
    setPixooDeviceStatus("Saving Pixoo selection…");
    try {
        const response = await fetch("/api/pixoo/select", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ ip }),
        });
        const data = await response.json().catch(() => ({}));
        if (!response.ok || !data.ok) throw new Error(data.error || "Could not save Pixoo selection");
        if (CURRENT_CFG) {
            CURRENT_CFG.divoom = CURRENT_CFG.divoom || {};
            CURRENT_CFG.divoom.ip = data.ip || "";
            if (initialFormConfig) initialFormConfig.divoom.ip = data.ip || "";
        }
        select.value = data.ip || "";
        setPixooDeviceStatus(data.ip ? `Saved: ${data.ip}` : "Automatic discovery enabled when needed.");
        if (announce) showToast(data.ip ? "Pixoo device saved." : "Pixoo selection cleared.");
        return true;
    } catch (error) {
        console.error(error);
        select.value = previous;
        setPixooDeviceStatus(error.message || "Could not save Pixoo selection.", true);
        if (announce) showToast("Could not save Pixoo device.", true);
        return false;
    } finally {
        select.disabled = false;
        pixooSelectionBusy = false;
    }
}

async function scanPixooDevices() {
    const refresh = document.getElementById("scanPixooDevices");
    const select = document.getElementById("divoomIp");
    if (!refresh || !select || refresh.disabled) return;
    const preferred = String(CURRENT_CFG?.divoom?.ip || "");
    refresh.disabled = true;
    setPixooDeviceStatus("Searching the local subnet for Pixoo devices…");
    try {
        const response = await fetch("/api/pixoo/scan", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ subnet_prefix: document.getElementById("subnetPrefix")?.value.trim() }),
        });
        const data = await response.json().catch(() => ({}));
        if (!response.ok || !data.ok) throw new Error(data.error || "Pixoo network scan failed");
        pixooDiscoveredDevices = Array.isArray(data.devices) ? data.devices : [];
        populatePixooDeviceSelect(preferred, pixooDiscoveredDevices);
        if (pixooDiscoveredDevices.length === 1) {
            const device = pixooDiscoveredDevices[0];
            select.value = device.ip;
            const saved = await selectPixooDevice(device.ip, { announce: false });
            if (saved) {
                setPixooDeviceStatus(`Found ${device.name || "Pixoo"} at ${device.ip}. Selection saved.`);
                showToast("Pixoo found and saved.");
            }
        } else if (pixooDiscoveredDevices.length > 1) {
            setPixooDeviceStatus(`${pixooDiscoveredDevices.length} Pixoo devices found. Choose one from the dropdown.`);
        } else {
            setPixooDeviceStatus("No Pixoo found. Check Wi-Fi, subnet prefix and device power.", true);
        }
    } catch (error) {
        console.error(error);
        setPixooDeviceStatus(error.message || "Pixoo network scan failed.", true);
    } finally {
        refresh.disabled = false;
    }
}
