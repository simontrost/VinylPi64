(() => {
    const get = name => document.getElementById("live-" + name);
    const dialog = document.getElementById("living-cover");
    if (!dialog) return;
    const message = get("message");
    const consent = get("consent");
    const generate = get("generate");
    const buttons = Array.from(get("sources").querySelectorAll("button"));
    let session;

    function resetConsent() {
        consent.checked = false;
        generate.disabled = true;
    }

    function select(button) {
        if (!session || button.disabled) return;
        resetConsent();
        session.token = button.dataset.token;
        buttons.forEach(b => b.setAttribute("aria-pressed", String(b === button)));
        get("confirm").hidden = session.blocked;
    }
    buttons.forEach(button => button.addEventListener("click", () => select(button)));

    async function request(current, method = "GET", payload) {
        const response = await fetch(current.url, {
            method, cache: "no-store",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify(payload),
        });
        const data = await response.json();
        if (!response.ok) throw new Error(data.error || "Request failed.");
        return data;
    }

    async function loadSource(current, button) {
        const source = button.dataset.source;
        // Use a fresh element so reopening the dialog cannot reuse a stale image request.
        const image = new Image();
        image.alt = button.querySelector("img").alt;
        const note = button.querySelector("small");
        try {
            const response = await fetch(current.url + "/source/" + source, {
                cache: "no-store", signal: current.controller.signal,
            });
            if (!response.ok) throw new Error((await response.json()).error);
            const token = response.headers.get("x-cover-token");
            if (!token) throw new Error("Missing preview token. Reopen this album.");
            const blob = await response.blob();
            if (session !== current) return;
            if (!blob.size || !blob.type.startsWith("image/")) {
                throw new Error("The server returned no image.");
            }
            // Wait for the load event instead of calling decode() on a hidden image.
            await new Promise((resolve, reject) => {
                image.onload = resolve;
                image.onerror = () => reject(new Error("Could not display this cover."));
                current.controller.signal.addEventListener("abort", reject, { once: true });
                image.src = URL.createObjectURL(blob);
                current.urls.push(image.src);
            });
            if (session !== current) return;
            button.querySelector("img").replaceWith(image);
            button.dataset.token = token;
            note.hidden = true;
            image.hidden = false;
            button.disabled = false;
        } catch (error) {
            if (session === current) note.textContent = error.message || "Unavailable";
        }
    }

    async function readStatus(current) {
        try {
            const data = await request(current);
            if (session !== current) return;
            if (data.ready) {
                current.version = data.version;
                get("image").classList.add("is-live");
                get("image").src = get("download").href = current.url + "/preview?v=" + data.version;
                get("image").hidden = get("actions").hidden = false;
                message.textContent = data.live ? "Saved locally. Live playback is enabled."
                    : "Saved locally. Select Live under Settings → Display to use it on your Pixoo.";
            } else if (data.busy) {
                message.textContent = data.running ? "Generating… You can close this window and return later."
                    : "Another album is being animated. Please wait.";
                current.timer = setTimeout(() => readStatus(current), 3000);
            } else {
                current.blocked = data.used >= data.daily_limit;
                get("usage").textContent = "Last 24 hours · " + data.used
                    + (data.used === 1 ? " attempt" : " attempts") + " · Limit " + data.daily_limit;
                get("usage").hidden = false;
                const restriction = data.daily_limit === 0 ? "Generation paused in Settings → Display."
                    : current.blocked ? "Daily limit reached. You can change it in Settings → Display." : "";
                message.textContent = [data.error, restriction].filter(Boolean).join(" ") || "Choose the artwork to animate.";
                get("sources").hidden = false;
                await Promise.all(buttons.map(b => loadSource(current, b)));
                if (session !== current || current.token) return;
                const preferred = buttons.find(b => !b.disabled && b.dataset.source === data.preferred);
                if (preferred) select(preferred);
                else if (!current.blocked && buttons.every(b => b.disabled)) message.textContent = data.error || "No artwork available.";
            }
        } catch (error) {
            if (session === current) message.textContent = error.message || "Could not load cover status.";
        }
    }

    function dispose() {
        if (!session) return;
        clearTimeout(session.timer);
        session.controller.abort();
        session.urls.forEach(url => URL.revokeObjectURL(url));
        session = null;
    }

    function resetForm() {
        resetConsent();
        for (const name of ["image", "actions", "warning", "sources", "confirm", "usage"]) get(name).hidden = true;
        get("remove").disabled = get("cancel").disabled = false;
        buttons.forEach(button => {
            button.disabled = true;
            delete button.dataset.token;
            button.setAttribute("aria-pressed", "false");
            button.querySelector("img").hidden = true;
            button.querySelector("small").hidden = false;
            button.querySelector("small").textContent = "Loading…";
        });
    }

    function openAlbum(url) {
        dispose();
        resetForm();
        session = { url, urls: [], controller: new AbortController() };
        message.textContent = "Checking saved artwork…";
        readStatus(session);
    }

    document.addEventListener("vinylpi:living-cover", ({ detail: record }) => {
        if (dialog.open) return;
        get("album").textContent = record.title;
        get("artist").textContent = record.artist;
        openAlbum("/api/live-covers/" + record.release_id);
        dialog.showModal();
    });
    dialog.addEventListener("close", () => {
        if (!dialog.open) dispose();
    });
    consent.addEventListener("change", () => { generate.disabled = !consent.checked; });
    generate.addEventListener("click", async () => {
        if (!session?.token || !consent.checked || generate.disabled || get("confirm").hidden) return;
        const current = session;
        resetForm();
        message.textContent = "Starting generation…";
        try {
            await request(current, "POST", { confirm_paid_generation: true, preview_token: current.token });
            if (session === current) openAlbum(current.url);
        } catch (error) {
            if (session === current) message.textContent = error.message + " Reopen to check status.";
        }
    });

    get("delete").addEventListener("click", () => {
        get("actions").hidden = true;
        get("warning").hidden = false;
        get("cancel").focus();
    });
    get("cancel").addEventListener("click", () => {
        get("warning").hidden = true;
        get("actions").hidden = false;
        get("delete").focus();
    });
    get("remove").addEventListener("click", async () => {
        if (!session?.version || get("warning").hidden || get("remove").disabled) return;
        const current = session;
        get("remove").disabled = get("cancel").disabled = true;
        try {
            await request(current, "DELETE", { confirm_delete: true, version: current.version });
            if (session === current) openAlbum(current.url);
        } catch (error) {
            if (session !== current) return;
            message.textContent = error.message;
            get("cancel").disabled = get("remove").disabled = false;
        }
    });
})();
