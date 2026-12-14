(() => {
    const gallery = document.getElementById("shelf-gallery");
    const stage = document.getElementById("shelf-stage");
    const viewport = document.getElementById("shelf-scroll");
    const track = document.getElementById("shelf-track");
    const prev = document.getElementById("shelf-prev");
    const next = document.getElementById("shelf-next");
    const title = document.getElementById("shelf-title");
    const artist = document.getElementById("shelf-artist");
    const caption = document.getElementById("shelf-caption");
    const position = document.getElementById("shelf-position");
    const pressingAnnouncement = document.getElementById("shelf-pressing-announcement");
    const play = document.getElementById("shelf-play");
    const random = document.getElementById("shelf-random");
    const hint = document.getElementById("shelf-play-hint");
    const help = document.getElementById("shelf-play-help");
    const folder = document.getElementById("shelf-folder");
    const order = document.getElementById("shelf-order");
    const message = document.getElementById("shelf-message");
    const retry = document.getElementById("shelf-retry");
    const settings = document.getElementById("shelf-settings");
    const reduceMotion = matchMedia("(prefers-reduced-motion: reduce)");
    const covers = new Map();
    const failedImages = new Set();
    const pressingRequests = new Map();

    let allRecords = [];
    let records = [];
    let matchingEnabled = false;
    let saving = false;
    let step = 0;
    let active = -1;
    let target = null;
    let frame = 0;
    let settleTimer = 0;
    let spin = null;
    let drag = null;
    let pointerDragged = false;

    const live = document.getElementById("shelf-live");
    const editor = document.getElementById("living-cover");
    let statusTimer;
    let statusRequest;

    function markCover(ready) {
        live.classList.toggle("has-cover", ready);
        live.title = ready ? "Living cover saved" : "Living cover";
        live.setAttribute("aria-label", live.title);
    }

    function refreshCover(delay = 200) {
        if (!live) return;
        clearTimeout(statusTimer);
        statusRequest?.abort();
        const record = records[active];
        if (!record || editor?.open) return;
        const controller = new AbortController();
        statusRequest = controller;
        statusTimer = setTimeout(async () => {
            try {
                const response = await fetch("/api/live-covers/" + record.release_id, {
                    cache: "no-store", signal: controller.signal,
                });
                const data = await response.json();
                if (controller.signal.aborted || !response.ok || typeof data.ready !== "boolean") return;
                markCover(data.ready);
                if (data.running) refreshCover(3000);
            } catch { /* The editor remains usable if the status check fails. */ }
        }, delay);
    }

    editor?.addEventListener("close", () => refreshCover(0));
    live?.addEventListener("click", () => {
        if (!spin && records[active]) {
            document.dispatchEvent(new CustomEvent("vinylpi:living-cover", { detail: records[active] }));
        }
    });

    function coverFor(index) {
        if (covers.has(index)) return covers.get(index);
        const record = records[index];
        const cover = document.createElement("button");
        cover.type = "button";
        cover.className = "record-shelf-cover";
        cover.tabIndex = -1;
        cover.dataset.index = String(index);
        cover.setAttribute("aria-label", [record.title, record.artist].filter(Boolean).join(" — "));
        const turner = document.createElement("span");
        turner.className = "record-shelf-turner";
        turner.setAttribute("aria-hidden", "true");
        const front = document.createElement("span");
        front.className = "record-shelf-face record-shelf-front";
        const back = document.createElement("span");
        back.className = "record-shelf-face record-shelf-back";
        const heading = document.createElement("span");
        heading.className = "record-shelf-pressing-heading";
        heading.textContent = "Pressing details";
        const data = document.createElement("span");
        data.className = "record-shelf-pressing-data";
        back.append(heading, data);
        turner.append(front, back);
        const icon = document.createElement("span");
        icon.className = "record-shelf-flip-icon";
        icon.setAttribute("aria-hidden", "true");
        icon.innerHTML = '<svg viewBox="0 0 24 24"><path d="M5 10a7 7 0 0 1 12-4l2 2m0-4v4h-4M19 14a7 7 0 0 1-12 4l-2-2m0 4v-4h4"/></svg>';
        cover.append(turner, icon);

        if (record.cover_url && !failedImages.has(record.cover_url)) {
            try {
                const url = new URL(record.cover_url);
                if (url.protocol === "https:" || url.protocol === "http:") {
                    const image = new Image();
                    image.alt = "";
                    image.draggable = false;
                    image.decoding = "async";
                    image.addEventListener("error", () => {
                        failedImages.add(record.cover_url);
                        image.remove();
                    }, { once: true });
                    image.src = url.href;
                    front.append(image);
                }
            } catch { /* The sleeve placeholder also covers invalid URLs. */ }
        }
        track.append(cover);
        covers.set(index, cover);
        return cover;
    }

    function formatPressing(cover, record, message = "") {
        const panel = cover.querySelector(".record-shelf-back");
        const content = panel.querySelector(".record-shelf-pressing-data");
        const rows = [
            ["Released", [record?.year, record?.country]],
            ["Genre", [record?.genre, record?.style]],
            ["Format", [record?.format, record?.edition, record?.variant]],
            ["Label", [record?.label, record?.catalog_number]],
        ];
        content.replaceChildren();
        for (const [label, parts] of rows) {
            const value = [...new Set(parts.filter(Boolean))].join(" · ");
            if (!value) continue;
            const row = document.createElement("span");
            row.className = "record-shelf-pressing-row";
            const key = document.createElement("span");
            key.className = "record-shelf-pressing-label";
            key.textContent = label;
            const text = document.createElement("span");
            text.className = "record-shelf-pressing-value";
            text.textContent = value;
            row.append(key, text);
            content.append(row);
        }
        if (!content.childElementCount) {
            content.textContent = message || "No pressing details are available for this release.";
        }
        fitPressing(cover);
        pressingAnnouncement.textContent = content.childElementCount
            ? Array.from(content.children)
                .filter(row => !row.hidden)
                .map(row => `${row.firstElementChild.textContent}: ${row.lastElementChild.textContent}`)
                .join(". ")
            : content.textContent;
    }

    function fitPressing(cover) {
        const panel = cover.querySelector(".record-shelf-back");
        const rows = panel.querySelectorAll(".record-shelf-pressing-row");
        for (const row of rows) row.hidden = true;
        for (const row of rows) {
            row.hidden = false;
            if (panel.scrollHeight > panel.clientHeight) row.hidden = true;
        }
    }

    function pressingFor(id) {
        if (!pressingRequests.has(id)) {
            const request = fetch(`/api/discogs/releases/${encodeURIComponent(id)}/pressing`, { cache: "no-store" })
                .then(response => {
                    if (!response.ok) throw new Error("Pressing details unavailable");
                    return response.json();
                })
                .catch(error => {
                    pressingRequests.delete(id);
                    throw error;
                });
            pressingRequests.set(id, request);
        }
        return pressingRequests.get(id);
    }

    function showBack(cover, visible) {
        cover.setAttribute("aria-pressed", String(visible));
        cover.title = visible ? "Show front cover" : "Show pressing details";
    }

    async function flipCover(cover) {
        const record = records[Number(cover.dataset.index)];
        const opening = cover.getAttribute("aria-pressed") !== "true";
        showBack(cover, opening);
        if (!opening) {
            pressingAnnouncement.textContent = "";
            return;
        }

        formatPressing(cover, null, "Loading pressing details…");
        const isShowing = () => covers.get(active) === cover && cover.getAttribute("aria-pressed") === "true";
        try {
            const detail = await pressingFor(record.release_id);
            if (isShowing()) formatPressing(cover, detail);
        } catch {
            if (isShowing()) formatPressing(cover, null, "Could not load pressing details. Turn the cover over to try again.");
        }
    }

    function render() {
        frame = 0;
        if (!step || !records.length) return;
        const center = viewport.scrollLeft / step;
        const midpoint = viewport.clientWidth / 2;
        const index = Math.min(records.length - 1, Math.max(0, Math.round(center)));
        const coverHadFocus = covers.get(active) === document.activeElement;
        const first = Math.max(0, index - 3);
        const last = Math.min(records.length - 1, index + 3);
        for (const [key, cover] of covers) {
            if (key >= first && key <= last) continue;
            cover.remove();
            covers.delete(key);
        }
        for (let i = first; i <= last; i++) {
            const cover = coverFor(i);
            const offset = i - center;
            const distance = Math.abs(offset);
            cover.style.left = `${midpoint + i * step}px`;
            cover.style.setProperty("--scale", Math.max(0.66, 1 - distance * 0.15));
            cover.style.setProperty("--angle", `${offset * -14}deg`);
            cover.style.opacity = String(Math.max(0.2, 1 - distance * 0.23));
            cover.style.zIndex = String(10 - Math.round(distance * 2));
            cover.tabIndex = i === index ? 0 : -1;
            if (i === index && !cover.hasAttribute("aria-current")) {
                cover.setAttribute("aria-current", "true");
                showBack(cover, false);
            } else if (i !== index && cover.hasAttribute("aria-current")) {
                cover.removeAttribute("aria-current");
                cover.removeAttribute("aria-pressed");
                cover.removeAttribute("title");
            }
        }
        if (spin || active === index) return;
        active = index;
        pressingAnnouncement.textContent = "";
        if (coverHadFocus) covers.get(index).focus({ preventScroll: true });
        const record = records[active];
        if (live) markCover(false);
        refreshCover();
        title.textContent = record.title;
        artist.textContent = record.artist;
        position.textContent = `${active + 1} / ${records.length}`;
        prev.disabled = active === 0;
        next.disabled = active === records.length - 1;
        play.disabled = saving || !matchingEnabled;
        random.disabled = saving || records.length < 2;
    }

    function measure() {
        if (gallery.hidden || !records.length) return;
        // The cover width follows the viewport and provides the sleeve spacing.
        const coverWidth = coverFor(Math.max(0, active)).offsetWidth;
        const center = spin ? viewport.scrollLeft / step : Math.max(0, active);
        step = Math.max(42, Math.round(coverWidth * 0.43));
        track.style.width = `${viewport.clientWidth + (records.length - 1) * step}px`;
        viewport.scrollLeft = center * step;
        render();
        const cover = covers.get(active);
        if (cover?.getAttribute("aria-pressed") === "true") fitPressing(cover);
    }

    function goTo(index, behavior = reduceMotion.matches ? "auto" : "smooth") {
        if (!step) return;
        target = Math.min(records.length - 1, Math.max(0, index));
        if (Math.abs(viewport.scrollLeft - target * step) < 1) {
            target = null;
            return;
        }
        viewport.scrollTo({ left: target * step, behavior });
    }

    viewport.addEventListener("scroll", () => {
        if (!frame) frame = requestAnimationFrame(render);
        clearTimeout(settleTimer);
        if (spin) return;
        settleTimer = setTimeout(() => {
            if (drag?.moved) return;
            target = null;
            goTo(Math.round(viewport.scrollLeft / step));
        }, 155);
    }, { passive: true });

    viewport.addEventListener("wheel", (event) => {
        if (event.ctrlKey || event.shiftKey || Math.abs(event.deltaX) >= Math.abs(event.deltaY)
            || records.length < 2) return;
        event.preventDefault();
        target = null;
        const scale = event.deltaMode === 1 ? 18 : (event.deltaMode === 2 ? viewport.clientWidth : 1);
        viewport.scrollBy({ left: event.deltaY * scale, behavior: "auto" });
    }, { passive: false });

    viewport.addEventListener("pointerdown", (event) => {
        pointerDragged = false;
        if (event.pointerType !== "mouse" || event.button !== 0 || !event.target.closest(".record-shelf-cover")) return;
        drag = { id: event.pointerId, x: event.clientX, left: viewport.scrollLeft, moved: false };
    });
    viewport.addEventListener("pointermove", (event) => {
        if (!drag || drag.id !== event.pointerId) return;
        const distance = event.clientX - drag.x;
        if (!drag.moved && Math.abs(distance) < 6) return;
        if (!drag.moved) {
            drag.moved = true;
            viewport.setPointerCapture(event.pointerId);
            viewport.classList.add("is-dragging");
        }
        target = null;
        viewport.scrollLeft = drag.left - distance;
    });
    function endDrag(event) {
        if (!drag || drag.id !== event.pointerId) return;
        if (drag.moved) {
            pointerDragged = true;
            viewport.classList.remove("is-dragging");
            goTo(Math.round(viewport.scrollLeft / step));
        }
        drag = null;
    }
    window.addEventListener("pointerup", endDrag);
    window.addEventListener("pointercancel", endDrag);
    viewport.addEventListener("mousedown", (event) => {
        if (event.button === 0 && event.target.closest(".record-shelf-cover")) event.preventDefault();
    });
    viewport.addEventListener("click", (event) => {
        const cover = event.target.closest(".record-shelf-cover");
        if (!cover || (pointerDragged && event.detail > 0)) return;
        const index = Number(cover.dataset.index);
        if (index === active && Math.abs(viewport.scrollLeft - index * step) < 1) {
            flipCover(cover);
        } else {
            goTo(index);
        }
    });

    viewport.addEventListener("keydown", (event) => {
        const cover = covers.get(active);
        const flipKey = event.key === "Enter" || event.key === " ";
        if (cover && (event.target === viewport && flipKey
            || event.key === "Escape" && cover.getAttribute("aria-pressed") === "true")) {
            event.preventDefault();
            flipCover(cover);
            return;
        }
        const index = target ?? active;
        const commands = { ArrowLeft: index - 1, ArrowRight: index + 1, Home: 0, End: records.length - 1 };
        if (!Object.hasOwn(commands, event.key)) return;
        event.preventDefault();
        goTo(commands[event.key]);
    });
    prev.addEventListener("click", () => goTo((target ?? active) - 1));
    next.addEventListener("click", () => goTo((target ?? active) + 1));
    new ResizeObserver(measure).observe(viewport);

    function stopSpin() {
        if (!spin) return;
        spin.cancel();
        spin = null;
        stage.inert = false;
        find.disabled = false;
        random.removeAttribute("aria-disabled");
        caption.removeAttribute("aria-busy");
    }

    function landOnRecord(index) {
        stopSpin();
        viewport.scrollLeft = index * step;
        cancelAnimationFrame(frame);
        render();
    }

    random.addEventListener("click", () => {
        if (active < 0 || drag || spin || saving || records.length < 2) return;
        // Draw from every record in the current folder except the selected one.
        const draw = Math.floor(Math.random() * (records.length - 1));
        const index = draw >= active ? draw + 1 : draw;
        const start = viewport.scrollLeft / step;
        clearTimeout(settleTimer);
        target = null;
        if (reduceMotion.matches || Math.abs(start - index) * step < 1) {
            landOnRecord(index);
            return;
        }

        stage.inert = true;
        find.disabled = true;
        random.setAttribute("aria-disabled", "true");
        caption.setAttribute("aria-busy", "true");
        play.disabled = true;
        spin = {
            index,
            cancel: animateRecordSpin(start, index,
                position => { viewport.scrollLeft = position * step; },
                () => landOnRecord(index)),
        };
    });

    reduceMotion.addEventListener("change", event => {
        if (event.matches && spin) landOnRecord(spin.index);
    });

    play.addEventListener("click", async () => {
        const record = records[active];
        if (!record || spin || saving || !matchingEnabled) return;
        saving = true;
        play.disabled = true;
        random.disabled = true;
        folder.disabled = true;
        order.disabled = true;
        message.textContent = "Starting vinyl recognition…";
        try {
            const response = await fetch("/api/discogs/selection", {
                method: "POST",
                headers: { "Content-Type": "application/json" },
                body: JSON.stringify({ release_id: record.release_id }),
            });
            const data = await response.json();
            if (!response.ok || !data.ok) throw new Error(data.error || "Could not select this record.");
            window.location.assign("/");
        } catch (error) {
            message.textContent = error.message || "Could not select this record.";
            saving = false;
            play.disabled = false;
            random.disabled = records.length < 2;
            folder.disabled = false;
            order.disabled = false;
        }
    });

    const find = document.getElementById("shelf-find");
    const search = document.getElementById("shelf-search");
    const query = document.getElementById("shelf-query");
    const results = document.getElementById("shelf-results");
    const count = document.getElementById("shelf-count");
    const normalize = value => value.toLowerCase().normalize("NFD").replace(/\p{M}/gu, "");
    let searchKeys = [];

    function showResults() {
        const words = normalize(query.value).split(/\s+/).filter(Boolean);
        const fragment = document.createDocumentFragment();
        let matches = 0;
        searchKeys.forEach((key, index) => {
            if (!words.every(word => key.includes(word))) return;
            matches++;
            const button = document.createElement("button");
            button.type = "button";
            button.dataset.index = index;
            const detail = document.createElement("small");
            detail.textContent = records[index].artist + " · #" + (index + 1);
            button.append(records[index].title, detail);
            fragment.append(button);
        });
        count.textContent = matches ? matches + " / " + records.length : "No matching records";
        results.replaceChildren(fragment);
        results.scrollTop = 0;
    }

    find.addEventListener("click", () => {
        query.value = "";
        showResults();
        search.showModal();
    });
    query.addEventListener("input", showResults);
    search.addEventListener("keydown", event => {
        if (event.isComposing) return;
        if (event.target === query && event.key === "Enter") {
            event.preventDefault();
            results.firstElementChild?.click();
        } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            const item = event.target.closest("[data-index]");
            event.preventDefault();
            if (event.key === "ArrowDown") {
                (item ? item.nextElementSibling : results.firstElementChild)?.focus();
            } else {
                (item?.previousElementSibling || query).focus();
            }
        }
    });
    results.addEventListener("click", event => {
        const item = event.target.closest("[data-index]");
        if (!item) return;
        search.close();
        clearTimeout(settleTimer);
        target = null;
        landOnRecord(Number(item.dataset.index));
        viewport.focus({ preventScroll: true });
    });

    function arrangeRecords() {
        stopSpin();
        const folderId = Number(folder.value);
        records = allRecords.filter(record => !folderId || record.folder_id === folderId);
        if (order.value === "shuffle") {
            for (let i = records.length - 1; i > 0; i--) {
                const j = Math.floor(Math.random() * (i + 1));
                [records[i], records[j]] = [records[j], records[i]];
            }
        }

        clearTimeout(settleTimer);
        cancelAnimationFrame(frame);
        frame = 0;
        active = -1;
        target = null;
        viewport.scrollLeft = 0;
        track.replaceChildren();
        covers.clear();
        searchKeys = records.map(record => normalize(record.artist + " " + record.title));
        find.disabled = !records.length;
        gallery.hidden = records.length === 0;
        message.textContent = records.length ? "" : "There are no synced records in this folder.";
        measure();
    }

    function folderOptions(names = new Map()) {
        const selected = folder.value;
        const counts = new Map();
        for (const { folder_id: id } of allRecords) {
            if (id > 0) counts.set(id, (counts.get(id) || 0) + 1);
        }
        const entries = Array.from(counts, ([id, count]) => ({
            id, count, name: names.get(id) || `Folder ${id}`,
        }));
        entries.sort((a, b) => a.name.localeCompare(b.name) || a.id - b.id);
        entries.unshift({ id: 0, name: "All records", count: allRecords.length });
        folder.replaceChildren(...entries.map(({ id, name, count }) =>
            new Option(`${name} (${count})`, String(id)),
        ));
        folder.value = selected;
    }

    async function refreshFolderNames() {
        try {
            const response = await fetch("/api/discogs/folders", { cache: "no-store" });
            const data = await response.json();
            if (response.ok && data.ok && Array.isArray(data.folders)) {
                folderOptions(new Map(data.folders.map(({ id, name }) => [id, name])));
            }
        } catch { /* The synced folder IDs are still available locally. */ }
    }

    folder.addEventListener("change", arrangeRecords);
    order.addEventListener("change", arrangeRecords);
    help.addEventListener("click", () => {
        help.setAttribute("aria-expanded", String(help.getAttribute("aria-expanded") !== "true"));
    });
    document.addEventListener("pointerdown", (event) => {
        if (!help.contains(event.target)) help.setAttribute("aria-expanded", "false");
    });
    document.addEventListener("keydown", (event) => {
        if (event.key === "Escape") help.setAttribute("aria-expanded", "false");
    });

    async function loadCollection() {
        retry.hidden = true;
        message.textContent = "Loading your Discogs collection…";
        try {
            const response = await fetch("/api/discogs/collection", { cache: "no-store" });
            const data = await response.json();
            if (!response.ok || !data.ok || !Array.isArray(data.records)) {
                throw new Error(data.error || "Could not load your collection.");
            }
            allRecords = data.records;
            matchingEnabled = data.enabled;
            if (!allRecords.length) {
                message.textContent = "Sync your Discogs collection in Settings to fill your record shelf.";
                settings.hidden = false;
                return;
            }
            if (!matchingEnabled) {
                hint.textContent = "Enable Discogs matching in Settings to use Play record.";
                settings.hidden = false;
            }
            folderOptions();
            folder.disabled = false;
            order.disabled = false;
            arrangeRecords();
            refreshFolderNames();
        } catch (error) {
            message.textContent = error.message || "Could not load your collection.";
            retry.hidden = false;
        }
    }

    retry.addEventListener("click", loadCollection);
    loadCollection();
})();
