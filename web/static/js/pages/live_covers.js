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

    async function request(current, method = "GET", payload, suffix = "") {
        const response = await fetch(current.url + suffix, {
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

    const motions = {
        waves: "Keep the silver sphere and lettering still. Send a rolling wave through the entire striped field from left to right. Bend the lines around the sphere and let a broad wake ripple behind it. Move the crests by 4–6 pixels at 64px, completing one continuous cycle.",
        prism: "Hold the glass prism and black background still. A bright pulse travels along the white beam into the prism, refracts and runs outward along all the rainbow bands. Keep the beam paths fixed. The pulse fades at the right edge as the next enters from the left.",
        bolts: "Keep the chair, logo and lettering still. Trace distinct blue-white lightning forks from top to bottom in sequence, with a short local afterglow. Avoid full-frame flashes.",
        clear: "",
    };
    for (const button of dialog.querySelectorAll("[data-motion]")) {
        button.addEventListener("click", () => {
            const field = get("prompt");
            const next = motions[button.dataset.motion];
            if (next && field.value.trim() && !Object.values(motions).includes(field.value)
                && !window.confirm("Replace your motion instructions with this example?")) return;
            field.value = next;
            resetConsent();
        });
    }
    for (const name of ["model", "quality", "prompt"]) get(name).addEventListener("input", resetConsent);

    function switchMode(local) {
        resetConsent();
        get("ai").setAttribute("aria-pressed", String(!local));
        get("local").setAttribute("aria-pressed", String(local));
        get("paid").hidden = local;
        get("upload").hidden = !local;
        message.textContent = local ? "" : session.notice;
        if (!local && !session.loaded) loadChoices(session);
    }
    get("ai").addEventListener("click", () => switchMode(false));
    get("local").addEventListener("click", () => switchMode(true));

    async function loadChoices(current) {
        current.loaded = true;
        await Promise.all(buttons.map(b => loadSource(current, b)));
        if (session !== current || current.token) return;
        const preferred = buttons.find(b => !b.disabled && b.dataset.source === current.data.preferred);
        const first = preferred || buttons.find(b => !b.disabled);
        if (first) select(first);
        else {
            current.notice = "No artwork available. You can still upload a GIF.";
            if (!get("paid").hidden) message.textContent = current.notice;
        }
    }

    function edit(current, local) {
        const data = current.data;
        get("image").hidden = get("actions").hidden = true;
        get("back").hidden = !current.version;
        get("editor").hidden = get("sources").hidden = false;
        current.blocked = data.used >= data.daily_limit;
        get("usage").textContent = "Last 24 hours · " + data.used
            + (data.used === 1 ? " attempt" : " attempts") + " · Limit " + data.daily_limit;
        const restriction = data.daily_limit === 0 ? "Generation paused in Settings → Display."
            : current.blocked ? "Daily limit reached. You can change it in Settings → Display." : "";
        current.notice = [data.error, restriction].filter(Boolean).join(" ") || "Choose the artwork to animate.";
        generate.textContent = current.version ? "Generate & replace" : "Generate cover";
        get("save").textContent = current.version ? "Replace saved GIF" : "Save GIF";
        switchMode(local);
    }

    function confirmReplace(current) {
        return !current.version || window.confirm("Replace the saved GIF and its original for all editions sharing this cover? Download the current GIF first if you want to keep it.");
    }
    get("replace").addEventListener("click", () => edit(session, true));
    get("back").addEventListener("click", () => openAlbum(session.url));

    async function previewFile() {
        const current = session;
        const file = get("file").files[0];
        const attempt = Symbol();
        current.attempt = attempt;
        current.upload = null;
        get("save").hidden = get("proof").hidden = true;
        get("progress").textContent = "";
        if (!file) return;
        if (file.size > 8 * 1024 * 1024) {
            get("progress").textContent = "Choose a GIF up to 8 MiB.";
            return;
        }
        get("progress").textContent = "Preparing Pixoo preview…";
        get("file").disabled = get("crop").disabled = true;
        try {
            const header = new DataView(await file.slice(0, 10).arrayBuffer());
            if (session !== current || current.attempt !== attempt) return;
            const layout = header.byteLength === 10 && header.getUint16(6, true) === 64 && header.getUint16(8, true) === 64;
            get("crop-row").hidden = !layout;
            const response = await fetch(current.url + "/upload", {
                method: "POST", body: file, signal: current.controller.signal,
                headers: { "Content-Type": "image/gif", "X-Pixoo-Crop": layout && get("crop").checked ? "46" : "none" },
            });
            if (!response.ok) throw new Error((await response.json()).error);
            const blob = await response.blob();
            if (session !== current || current.attempt !== attempt) return;
            const token = response.headers.get("x-upload-token");
            if (!token) throw new Error("Missing upload preview. Choose a file again.");
            if (current.proof) URL.revokeObjectURL(current.proof);
            current.proof = URL.createObjectURL(blob);
            get("proof").src = current.proof;
            get("progress").textContent = "Pixoo preview · 64 × 64";
            current.upload = token;
            get("proof").hidden = get("save").hidden = false;
        } catch (error) {
            if (session === current && current.attempt === attempt) get("progress").textContent = error.message;
        } finally {
            if (session === current && current.attempt === attempt) get("file").disabled = get("crop").disabled = false;
        }
    }
    get("file").addEventListener("change", () => {
        get("crop").checked = false;
        get("crop-row").hidden = true;
        previewFile();
    });
    get("crop").addEventListener("change", previewFile);
    get("save").addEventListener("click", async () => {
        const current = session;
        if (!current?.upload || !confirmReplace(current)) return;
        get("editor").hidden = true;
        message.textContent = "Saving…";
        try {
            await request(current, "POST", { upload_token: current.upload, replace_version: current.version }, "/save");
            if (session === current) openAlbum(current.url);
        } catch (error) {
            if (session !== current) return;
            message.textContent = error.message;
            get("editor").hidden = false;
        }
    });

    async function readStatus(current) {
        try {
            const data = await request(current);
            if (session !== current) return;
            current.data = data;
            if (data.ready && !data.running) {
                current.version = data.version;
                get("download").download = (get("artist").textContent + " - " + get("album").textContent)
                    .replace(/[^\p{L}\p{N} ._-]/gu, "_").slice(0, 100) + ".gif";
                get("image").classList.add("is-live");
                get("image").src = get("download").href = current.url + "/preview?v=" + data.version;
                get("image").hidden = get("actions").hidden = false;
                message.textContent = data.error || (data.live ? "Saved locally. Live playback is enabled."
                    : "Saved locally. Select Live under Settings → Display to use it on your Pixoo.");
            } else if (data.busy) {
                message.textContent = data.running ? "Generating… You can close this window and return later."
                    : "Another album is being animated. Please wait.";
                current.timer = setTimeout(() => readStatus(current), 3000);
            } else {
                edit(current, data.daily_limit === 0);
            }
        } catch (error) {
            if (session === current) message.textContent = error.message || "Could not load cover status.";
        }
    }

    function dispose() {
        if (!session) return;
        clearTimeout(session.timer);
        session.controller.abort();
        if (session.proof) URL.revokeObjectURL(session.proof);
        session.urls.forEach(url => URL.revokeObjectURL(url));
        session = null;
    }

    function resetForm() {
        resetConsent();
        for (const name of ["image", "actions", "warning", "sources", "confirm", "editor", "proof", "save", "crop-row"]) get(name).hidden = true;
        get("file").value = get("prompt").value = get("progress").textContent = "";
        get("crop").checked = get("file").disabled = get("crop").disabled = false;
        get("model").selectedIndex = 0;
        get("quality").value = "medium";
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
        if (current.blocked || get("paid").hidden || !confirmReplace(current)) return;
        const options = { model: get("model").value, quality: get("quality").value, prompt: get("prompt").value.trim() };
        resetConsent();
        get("editor").hidden = true;
        message.textContent = "Starting generation…";
        try {
            await request(current, "POST", { confirm_paid_generation: true, preview_token: current.token, replace_version: current.version, options });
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
