function formatDiscogsTimestamp(value) {
    const seconds = Number(value);
    if (!Number.isFinite(seconds) || seconds <= 0) return "Never synced";
    return new Intl.DateTimeFormat(undefined, {
        dateStyle: "medium",
        timeStyle: "short",
    }).format(new Date(seconds * 1000));
}

function renderDiscogsStatus(status) {
    const connected = !!status.connected;
    const syncing = !!status.syncing;
    const tokenStatus = document.getElementById("discogsTokenStatus");
    if (tokenStatus) {
        tokenStatus.textContent = connected ? "Configured" : "Not configured";
        tokenStatus.classList.toggle("is-configured", connected);
    }
    const dot = document.getElementById("discogsStatusDot");
    const title = document.getElementById("discogsStatusTitle");
    const copy = document.getElementById("discogsStatusCopy");
    const connect = document.getElementById("discogsConnect");
    const sync = document.getElementById("discogsSync");
    const progress = document.getElementById("discogsProgress");
    const progressBar = document.getElementById("discogsProgressBar");
    const progressCopy = document.getElementById("discogsProgressCopy");

    if (dot) dot.className = `discogs-status-dot ${connected ? "connected" : ""} ${syncing ? "syncing" : ""}`;
    if (title) {
        title.textContent = connected && status.username
            ? `Connected as ${status.username}`
            : connected
                ? "Token configured"
                : "Token not configured";
    }
    if (copy) {
        if (status.last_error) {
            copy.textContent = status.last_error;
        } else if (connected && status.username) {
            copy.textContent = `${formatDiscogsTimestamp(status.last_synced_at)} · ${status.sync_status || "ready"}`;
        } else if (connected) {
            copy.textContent = "Token found in vinylpi.env. Check the connection or start a sync.";
        } else {
            copy.textContent = "Set DISCOGS_API_TOKEN in vinylpi.env and restart VinylPi.";
        }
    }
    const releases = document.getElementById("discogsReleaseCount");
    const tracks = document.getElementById("discogsTrackCount");
    if (releases) releases.textContent = String(status.releases_count || 0);
    if (tracks) tracks.textContent = String(status.tracks_count || 0);
    if (connect) connect.disabled = syncing;
    if (sync) sync.disabled = !connected || syncing;

    if (progress) progress.classList.toggle("hidden", !syncing);
    if (syncing) {
        const current = Number(status.current || 0);
        const total = Number(status.total || 0);
        const percent = total > 0 ? Math.min(100, Math.round((current / total) * 100)) : 4;
        if (progressBar) progressBar.style.width = `${percent}%`;
        if (progressCopy) progressCopy.textContent = status.message || "Synchronizing collection…";
    }
}

async function loadDiscogsStatus() {
    try {
        const response = await fetch("/api/discogs/status", { cache: "no-store" });
        const status = await response.json();
        if (!response.ok || !status.ok) throw new Error(status.error || "Discogs status failed");
        renderDiscogsStatus(status);
        if (discogsStatusTimer) window.clearTimeout(discogsStatusTimer);
        discogsStatusTimer = window.setTimeout(loadDiscogsStatus, status.syncing ? 1000 : 8000);
    } catch (error) {
        console.error(error);
        if (discogsStatusTimer) window.clearTimeout(discogsStatusTimer);
        discogsStatusTimer = window.setTimeout(loadDiscogsStatus, 10000);
    }
}

async function connectDiscogs() {
    try {
        const response = await fetch("/api/discogs/connect", { method: "POST" });
        const data = await response.json();
        if (!response.ok || !data.ok) throw new Error(data.error || "Connection failed");
        showToast(`Discogs token is valid. Connected as ${data.username}.`);
        await loadConfig();
        await loadDiscogsStatus();
    } catch (error) {
        console.error(error);
        showToast(error.message || "Discogs connection failed.", true);
    }
}

async function startDiscogsSync() {
    try {
        const response = await fetch("/api/discogs/sync", { method: "POST" });
        const data = await response.json();
        if (!response.ok || !data.ok) throw new Error(data.error || "Sync could not start");
        showToast(data.started === false ? data.message : "Discogs synchronization started.");
        await loadDiscogsStatus();
    } catch (error) {
        console.error(error);
        showToast(error.message || "Discogs synchronization failed.", true);
    }
}
