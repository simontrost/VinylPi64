// Page initialization; feature functions are loaded by the deferred scripts above.
initSettingsGallery();

// A GIF choice is persisted immediately, independently of the full Settings Save button.
document.getElementById("pixooStopGifSelect")?.addEventListener("change", async (event) => {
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

loadConfig().catch((error) => {
    console.error(error);
    showToast("Configuration could not be loaded.", true);
});

const resetBtn = document.getElementById("reset-defaults");
if (resetBtn) {
    resetBtn.addEventListener("click", async () => {
        if (!confirm("Reset all settings to defaults?")) return;

        const res = await fetch("/api/config/reset", {
            method: "POST",
        });

        const data = await res.json().catch(() => ({}));
        if (data.ok) {
            await loadConfig();
            showToast("Settings reset to defaults.");
        } else {
            showToast("Reset failed.", true);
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
