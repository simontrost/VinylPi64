// Page initialization; feature functions are loaded by the deferred scripts above.
initSettingsGallery();

// A GIF choice is persisted immediately, independently of the full Settings Save button.
document.getElementById("pixooStopGifSelect")?.addEventListener("change", async (event) => {
    if (!CURRENT_CFG || !initialFormConfig || configLoadPromise) return;
    const fileId = event.target.value;
    const status = document.getElementById("pixooStopGifStatus");
    try {
        const res = await fetch("/api/pixoo/selected-gif", {
            method: "POST", headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ file_id: fileId }),
        });
        if (!res.ok) throw new Error("Failed saving selected GIF");
        if (CURRENT_CFG) {
            CURRENT_CFG.pixoo_automations = CURRENT_CFG.pixoo_automations || {};
            CURRENT_CFG.pixoo_automations.stop_gif_file_id = fileId;
            if (initialFormConfig) initialFormConfig.pixoo_automations.stop_gif_file_id = fileId;
        }
        if (status) status.textContent = fileId ? "GIF selection saved." : "GIF selection cleared.";
    } catch (error) {
        console.error(error);
        if (status) status.textContent = "Could not save GIF selection.";
    }
});

document.getElementById("pixooRefreshLikes")?.addEventListener("click", () => {
    loadPixooAutomationGifs(document.getElementById("pixooStopGifSelect")?.value || "", true);
});

document.getElementById("settings-form").addEventListener("submit", saveConfig);

loadConfig().catch(() => {
    // loadConfig reports the failure and leaves Save / Reset disabled.
});

const resetBtn = document.getElementById("reset-defaults");
if (resetBtn) {
    resetBtn.addEventListener("click", async () => {
        if (!CURRENT_CFG || !initialFormConfig || configLoadPromise || configSaving) return;
        if (!confirm("Reset all settings to defaults?")) return;
        configSaving = true;
        syncConfigActions();
        try {
            const res = await fetch("/api/config/reset", { method: "POST" });
            const data = await res.json().catch(() => ({}));
            if (!res.ok || !data.ok) throw new Error("Reset failed");
            await loadConfig();
            showToast("Settings reset to defaults.");
        } catch (error) {
            console.error(error);
            showToast("Reset or reload failed. Check your settings before saving.", true);
        } finally {
            configSaving = false;
            syncConfigActions();
        }
    });
}

initSettingsNavigation();

document.querySelectorAll('input[name="recognitionMode"]').forEach(input => {
    input.addEventListener("change", syncRecognitionMode);
});
syncRecognitionMode();

document.querySelectorAll('input[name="divoomAnimationMode"]').forEach(input => {
    input.addEventListener("change", syncPixooAnimationMode);
});
document.getElementById("pixooOffEnabled")?.addEventListener("change", () => syncPixooOffAction({ loadGifs: true }));
document.querySelectorAll('input[name="pixooOffAction"]').forEach(input => {
    input.addEventListener("change", () => syncPixooOffAction({ loadGifs: true }));
});
