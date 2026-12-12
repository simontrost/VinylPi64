(() => {
    const dialog = document.getElementById("living-cover");
    if (!dialog) return;
    const image = document.getElementById("live-image");
    const message = document.getElementById("live-message");
    const confirm = document.getElementById("live-confirm");
    const consent = document.getElementById("live-consent");
    const generate = document.getElementById("live-generate");
    const download = document.getElementById("live-download");
    let session;
    let timer;

    function resetConsent() {
        consent.checked = false;
        generate.disabled = true;
        confirm.hidden = true;
    }

    async function readStatus(current) {
        try {
            const response = await fetch(current.url, { cache: "no-store" });
            const data = await response.json();
            if (session !== current) return;
            if (!response.ok) throw new Error(data.error);
            if (data.ready) {
                image.classList.add("is-live");
                image.src = download.href = current.url + "/preview";
                download.hidden = false;
                message.textContent = data.live ? "Saved locally. Live playback is enabled."
                    : "Saved locally. Select Live under Settings → Display to use it on your Pixoo.";
            } else if (data.busy) {
                message.textContent = data.running ? "Generating… You can close this window and return later."
                    : "Another album is being animated. Please wait.";
                timer = setTimeout(() => readStatus(current), 3000);
            } else if (!current.cover) {
                message.textContent = "This release has no cover to animate.";
            } else {
                message.textContent = data.error || "";
                confirm.hidden = false;
            }
        } catch (error) {
            if (session === current) message.textContent = error.message || "Could not load cover status.";
        }
    }

    document.addEventListener("vinylpi:living-cover", ({ detail: record }) => {
        if (dialog.open) return;
        session = { url: "/api/live-covers/" + record.release_id, cover: record.cover_url };
        resetConsent();
        document.getElementById("live-album").textContent = record.title;
        document.getElementById("live-artist").textContent = record.artist;
        image.classList.remove("is-live");
        image.removeAttribute("src");
        if (session.cover) image.src = session.cover;
        download.hidden = true;
        message.textContent = "Checking saved artwork…";
        dialog.showModal();
        readStatus(session);
    });
    dialog.addEventListener("close", () => {
        clearTimeout(timer);
        session = null;
        resetConsent();
    });
    consent.addEventListener("change", () => { generate.disabled = !consent.checked; });
    generate.addEventListener("click", async () => {
        if (!session || !consent.checked || generate.disabled || confirm.hidden) return;
        const current = session;
        resetConsent();
        message.textContent = "Starting generation…";
        try {
            const response = await fetch(current.url, {
                method: "POST",
                headers: { "Content-Type": "application/json" },
                body: JSON.stringify({ confirm_paid_generation: true }),
            });
            const data = await response.json();
            if (session !== current) return;
            if (!response.ok) throw new Error(data.error);
            readStatus(current);
        } catch (error) {
            if (session === current) message.textContent = error.message + " Reopen to check status.";
        }
    });
})();
