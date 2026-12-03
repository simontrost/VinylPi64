/* Spotify account management on Settings. */

function setSpotifySettingsFeedback(message = "", isError = false) {
    const element = document.getElementById("spotifySettingsFeedback");
    if (!element) return;
    element.textContent = message;
    element.classList.toggle("spotify-settings-error", Boolean(isError));
}

function renderSpotifySettings(status = {}) {
    const configured = Boolean(status.configured);
    const connected = Boolean(status.connected);
    const account = status.account || {};

    const dot = document.getElementById("spotifySettingsStatusDot");
    const title = document.getElementById("spotifySettingsStatusTitle");
    const copy = document.getElementById("spotifySettingsStatusCopy");
    const connect = document.getElementById("spotifySettingsConnect");
    const appStatus = document.getElementById("spotifySettingsAppStatus");

    dot?.classList.toggle("connected", connected);

    if (title) {
        if (connected) {
            const displayName = account.display_name || account.spotify_user_id || account.account_id || "Spotify account";
            title.textContent = `Connected as ${displayName}`;
        } else {
            title.textContent = configured ? "No Spotify account connected" : "Spotify app not configured";
        }
    }

    if (copy) {
        if (connected) {
            copy.textContent = "Only the selected account is monitored.";
        } else if (configured) {
            copy.textContent = "Connect your Spotify account.";
        } else {
            copy.textContent = "Add the Spotify app credentials to vinylpi.env before connecting an account.";
        }
    }

    if (connect) {
        connect.disabled = !configured;
        connect.textContent = connected ? "Connect another account" : "Connect Spotify";
        connect.dataset.connected = connected ? "true" : "false";
    }
    const list = document.getElementById("spotifySettingsAccounts");
    if (list) {
        list.replaceChildren();
        for (const entry of status.accounts || []) {
            const row = document.createElement("div");
            row.className = "spotify-account-item";
            const name = document.createElement("span");
            const active = entry.account_id === status.active_account_id;
            name.textContent = (entry.display_name || entry.spotify_user_id || entry.account_id) + (active ? " · Active" : "");
            const activate = document.createElement("button");
            activate.type = "button";
            activate.textContent = active ? "Active" : "Activate";
            activate.disabled = active;
            activate.addEventListener("click", () => changeSpotifySettingsAccount(entry.account_id, false));
            const remove = document.createElement("button");
            remove.type = "button";
            remove.textContent = "Disconnect";
            remove.addEventListener("click", () => changeSpotifySettingsAccount(entry.account_id, true));
            row.append(name, activate, remove);
            list.append(row);
        }
    }

    if (appStatus) {
        appStatus.textContent = configured ? "Configured" : "Not configured";
        appStatus.classList.toggle("is-configured", configured);
    }
}

async function loadSpotifySettingsStatus() {
    try {
        const response = await fetch("/api/spotify/status", { cache: "no-store" });
        const data = await response.json();
        if (!response.ok || !data.ok) throw new Error(data.error || "Spotify status unavailable");
        renderSpotifySettings(data);
    } catch (error) {
        console.error(error);
        setSpotifySettingsFeedback(error.message || "Could not load Spotify status.", true);
    }
}

async function connectSpotifyFromSettings() {
    const button = document.getElementById("spotifySettingsConnect");
    if (!button) return;
    button.disabled = true;
    setSpotifySettingsFeedback("Opening Spotify authorization…");

    const force = button.dataset.connected === "true" ? "&force=1" : "";
    try {
        const response = await fetch(`/api/spotify/auth-url?return_to=settings${force}`, { cache: "no-store" });
        const data = await response.json();
        if (!response.ok || !data.ok || !data.auth_url) {
            throw new Error(data.error || "Spotify authorization URL unavailable.");
        }
        window.location.assign(data.auth_url);
    } catch (error) {
        console.error(error);
        setSpotifySettingsFeedback(error.message || "Could not start Spotify authorization.", true);
        button.disabled = false;
    }
}

async function changeSpotifySettingsAccount(id, disconnect) {
    if (disconnect && !window.confirm("Disconnect this Spotify account? Listening statistics will be retained.")) return;
    document.querySelectorAll("#spotifySettingsAccounts button, #spotifySettingsConnect").forEach(button => button.disabled = true);
    try {
        const response = await fetch(disconnect ? `/api/spotify/disconnect?account_id=${encodeURIComponent(id)}` : "/api/spotify/select", {
            method: "POST",
            ...(disconnect ? {} : {headers: {"Content-Type": "application/json"}, body: JSON.stringify({account_id: id})}),
        });
        const data = await response.json();
        if (!response.ok || !data.ok) throw new Error(data.error || "Spotify account change failed");
        setSpotifySettingsFeedback(disconnect ? "Spotify account disconnected." : "Active Spotify account changed.");
    } catch (error) {
        setSpotifySettingsFeedback(error.message, true);
    } finally {
        await loadSpotifySettingsStatus();
    }
}

function consumeSpotifySettingsCallback() {
    const url = new URL(window.location.href);
    const result = url.searchParams.get("spotify");
    if (!result) return;

    if (result === "connected") {
        setSpotifySettingsFeedback("Spotify account connected to this device.");
    } else {
        const reason = url.searchParams.get("reason") || "authorization_failed";
        setSpotifySettingsFeedback(`Spotify connection failed: ${reason.replaceAll("_", " ")}.`, true);
    }

    url.searchParams.delete("spotify");
    url.searchParams.delete("reason");
    window.history.replaceState({}, "", `${url.pathname}${url.search}${url.hash}`);
}

document.addEventListener("DOMContentLoaded", () => {
    document.getElementById("spotifySettingsConnect")?.addEventListener("click", connectSpotifyFromSettings);
    consumeSpotifySettingsCallback();
    loadSpotifySettingsStatus();
});
