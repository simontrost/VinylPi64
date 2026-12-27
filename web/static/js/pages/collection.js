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
    const detailsButton = document.getElementById("shelf-details");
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
        if (gallery.hidden || !step || !records.length) return;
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
        document.getElementById("show-source").href = "https://www.discogs.com/release/" + encodeURIComponent(record.release_id);
        artist.textContent = record.artist;
        position.textContent = `${active + 1} / ${records.length}`;
        prev.disabled = active === 0;
        next.disabled = active === records.length - 1;
        stage.classList.toggle("can-pull", matchingEnabled);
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
        if (gallery.hidden) return;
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
        if (drag?.disc) { event.preventDefault(); return; }
        if (event.ctrlKey || event.shiftKey || Math.abs(event.deltaX) >= Math.abs(event.deltaY)
            || records.length < 2) return;
        event.preventDefault();
        target = null;
        const scale = event.deltaMode === 1 ? 18 : (event.deltaMode === 2 ? viewport.clientWidth : 1);
        viewport.scrollBy({ left: event.deltaY * scale, behavior: "auto" });
    }, { passive: false });

    // Native horizontal touch scrolling stays enabled. Only an upward pull
    // starting on the centered sleeve can select a release.
    function beginPull(state) {
        const rect = state.cover.getBoundingClientRect();
        const bounds = stage.getBoundingClientRect();
        const size = rect.width * .96;
        const slot = node("div", null, "pull-window");
        slot.setAttribute("aria-hidden", "true");
        slot.style.width = size + "px";
        slot.style.left = rect.left - bounds.left + rect.width * .02 + "px";
        slot.style.top = rect.top - bounds.top - size + "px";
        const disc = node("div", null, "detail-disc");
        slot.append(disc);
        stage.append(slot);
        state.slot = slot;
        state.disc = disc;
        state.threshold = Math.max(54, Math.min(92, size * .29));
        state.travel = Math.min(size * .64, Math.max(52, rect.top - 10));
        const record = state.record;
        const paint = variant => drawDisc(variant, record.release_id, record.vinyl_color || "", disc);
        paint(record.variant || "");
        if (!record.vinyl_color && !record.variant) {
            pressingFor(record.release_id).then(data => {
                if (drag === state && data.variant) paint(data.variant);
            }).catch(() => { /* Keep the standard disc when offline. */ });
        }
    }

    function movePull(state, up) {
        state.ready = up >= state.threshold;
        const amount = Math.max(0, Math.min(1, up / (state.threshold * 1.45)));
        const travel = reduceMotion.matches ? 0 : amount * state.travel;
        state.disc.style.transform = "translateY(-" + travel + "px) rotate(" + (-35 * amount) + "deg)";
        play.classList.toggle("pull-ready", state.ready);
        position.textContent = state.ready ? "Release to play" : "Pull up to play";
    }

    viewport.addEventListener("pointerdown", event => {
        if (event.isPrimary === false) { endDrag(); return; }
        if (drag || spin || saving || event.button !== 0) return;
        pointerDragged = false;
        const cover = event.target.closest(".record-shelf-cover");
        if (!cover) return;
        const canPull = cover === covers.get(active) && !play.disabled
            && cover.getAttribute("aria-pressed") !== "true"
            && Math.abs(viewport.scrollLeft - active * step) < 2;
        if (!canPull && event.pointerType !== "mouse") return;
        drag = {
            id: event.pointerId, x: event.clientX, y: event.clientY, left: viewport.scrollLeft,
            cover, record: records[active], canPull, moved: false,
        };
    });
    viewport.addEventListener("pointermove", event => {
        if (!drag || drag.id !== event.pointerId) return;
        const distance = event.clientX - drag.x;
        const up = drag.y - event.clientY;
        if (!drag.moved) {
            if (Math.max(Math.abs(distance), Math.abs(up)) < 9) return;
            const vertical = drag.canPull && up > 1.4 * Math.abs(distance);
            if (!vertical && (event.pointerType !== "mouse" || Math.abs(up) > Math.abs(distance))) {
                pointerDragged = true;
                drag = null;
                return;
            }
            drag.moved = true;
            viewport.setPointerCapture(event.pointerId);
            viewport.classList.add("is-dragging");
            target = null;
            if (vertical) beginPull(drag);
        }
        if (drag.disc) movePull(drag, up);
        else viewport.scrollLeft = drag.left - distance;
    });
    function endDrag(event) {
        if (!drag || (event && drag.id !== event.pointerId)) return;
        const state = drag;
        drag = null;
        if (!state.moved) return;
        pointerDragged = true;
        viewport.classList.remove("is-dragging");
        if (!state.disc) {
            goTo(Math.round(viewport.scrollLeft / step));
            return;
        }
        const commit = event?.type === "pointerup" && state.ready
            && state.y - event.clientY >= state.threshold
            && state.y - event.clientY > Math.abs(event.clientX - state.x)
            && records[active] === state.record && !play.disabled && !gallery.hidden;
        play.classList.remove("pull-ready");
        position.textContent = (active + 1) + " / " + records.length;
        if (!reduceMotion.matches && state.disc.animate) {
            const end = commit ? "translateY(-" + state.travel + "px) rotate(-46deg)" : "none";
            const animation = state.disc.animate([
                { transform: state.disc.style.transform },
                { transform: end, opacity: 0 },
            ], { duration: 190, easing: "ease-out" });
            animation.finished.finally(() => state.slot.remove()).catch(() => {});
        } else state.slot.remove();
        if (commit) playRecord(state.record);
    }
    window.addEventListener("pointerup", endDrag);
    window.addEventListener("pointercancel", endDrag);
    viewport.addEventListener("lostpointercapture", event => {
        if (event.target === viewport) endDrag(event);
    });
    window.addEventListener("blur", () => endDrag());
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

    play.addEventListener("click", () => playRecord(records[active]));
    async function playRecord(record) {
        if (!record || spin || saving || !matchingEnabled) return;
        saving = true;
        if (dialog.open) {
            detailPlay.disabled = true;
            detailPlay.textContent = "Starting…";
        }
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
            if (dialog.open) {
                detailPlay.disabled = false;
                detailPlay.textContent = "Play record";
                byId("detail-feedback").textContent = message.textContent;
            }
            play.disabled = false;
            random.disabled = records.length < 2;
            folder.disabled = false;
            order.disabled = false;
        }
    }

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

    function openSearch(value = "") {
        query.value = value;
        showResults();
        search.showModal();
    }
    find.addEventListener("click", () => openSearch());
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

    const byId = id => document.getElementById(id);
    const list = byId("collection-list");
    const listButton = byId("list-view");
    const showButton = byId("show-view");
    const items = byId("list-items");
    const filter = byId("list-filter");
    const dialog = byId("record-detail");
    const info = byId("detail-info");
    const detailPlay = byId("detail-play");
    let listMode = true;
    let selectedIndex = -1;
    let detailRequest;
    try { listMode = localStorage.getItem("vinylpi.collection.view") !== "show"; }
    catch { /* Private browsing */ }

    function node(tag, text, cls) {
        const element = document.createElement(tag);
        if (text != null) element.textContent = text;
        if (cls) element.className = cls;
        return element;
    }

    function artwork(record, lazy) {
        const art = node("span", null, "list-cover");
        const src = (lazy && record.thumb_url) || record.cover_url;
        if (/^https?:\/\//i.test(src)) {
            const img = new Image();
            img.alt = "";
            if (lazy) img.loading = "lazy";
            img.addEventListener("error", () => img.remove());
            img.src = src;
            art.append(img);
        }
        return art;
    }

    function renderList() {
        const words = normalize(filter.value).split(/\s+/).filter(Boolean);
        const indices = [];
        searchKeys.forEach((key, index) => {
            if (words.every(word => key.includes(word))) indices.push(index);
        });
        byId("list-total").textContent = indices.length + " / " + records.length;
        items.replaceChildren();
        if (!indices.length) items.append(node("p", "No matching records"));
        let cursor = 0;
        const more = node("button", "Load more", "list-more");
        function batch() {
            const fragment = document.createDocumentFragment();
            for (const index of indices.slice(cursor, cursor + 80)) {
                const r = records[index];
                const row = node("button", null, "list-row");
                const name = node("span");
                name.append(node("strong", r.title), node("span", r.artist));
                const meta = [r.label, r.catalog_number, r.country].filter(Boolean).join(" · ");
                if (meta) name.append(node("small", meta));
                row.append(artwork(r, true), name, node("span", r.year || "—", "list-year"));
                row.addEventListener("click", () => openDetail(index, row));
                fragment.append(row);
            }
            cursor += 80;
            more.remove();
            if (cursor < indices.length) fragment.append(more);
            items.append(fragment);
        }
        more.addEventListener("click", batch);
        batch();
    }

    function setView(useList) {
        endDrag();
        if (spin) landOnRecord(spin.index);
        clearTimeout(settleTimer);
        target = null;
        listMode = useList;
        listButton.setAttribute("aria-pressed", String(useList));
        showButton.setAttribute("aria-pressed", String(!useList));
        find.hidden = useList;
        gallery.hidden = useList || !records.length;
        list.hidden = !useList || !records.length;
        if (useList && records.length) renderList();
        if (!useList) {
            measure();
            play.disabled = saving || !matchingEnabled;
            random.disabled = saving || records.length < 2;
        }
    }
    for (const button of [listButton, showButton]) {
        button.addEventListener("click", () => {
            if (saving || listMode === (button === listButton)) return;
            if (!clearMatch.hidden) clearDestination();
            setView(button === listButton);
            try { localStorage.setItem("vinylpi.collection.view", listMode ? "list" : "show"); }
            catch { /* Storage is optional */ }
        });
    }
    filter.addEventListener("input", renderList);
    setView(listMode);

    // Discogs format text is free-form. Use only known colors, never arbitrary CSS.
    const palette = {
        black: "#15151a", white: "#f6f1e7", red: "#cd192b", ruby: "#aa1339",
        crimson: "#aa092f", burgundy: "#741d38", oxblood: "#581220", maroon: "#741220",
        pink: "#fa79b3", magenta: "#dc258c", purple: "#7138ad", violet: "#884ee7",
        lavender: "#c5a5ff", lilac: "#bc9de1", blue: "#1761d7", navy: "#172963",
        cyan: "#23d7f0", aqua: "#57ddcf", turquoise: "#12bfb9", teal: "#117977",
        green: "#21884e", lime: "#b1de37", olive: "#727838", mint: "#9aecc8",
        orange: "#ff7216", yellow: "#ffd522", gold: "#d5a341", bronze: "#ad7145",
        brown: "#693720", amber: "#dd871a", cream: "#efe0be", beige: "#d6c3a6",
        silver: "#c8c8d0", grey: "#919199", gray: "#919199", smoke: "#888794",
        cokebottle: "#9cd8bc", skyblue: "#71bef5", hotpink: "#fa348d",
    };

    function drawDisc(variant, id, override = "", disc = dialog.querySelector(".detail-disc")) {
        const text = variant.toLowerCase().replace(/coke[ -]?bottle( green)?/g, "cokebottle")
            .replace(/sky blue/g, "skyblue").replace(/hot pink/g, "hotpink");
        const colors = (text.match(/[a-z]+/g) || []).filter(key => Object.hasOwn(palette, key))
            .map(key => palette[key]);
        const clear = /clear|transparent|translucent|crystal|cokebottle/.test(text);
        const base = override || colors[0] || (clear ? "#c5d2dd" : palette.black);
        disc.style.setProperty("--vinyl", base);
        disc.style.setProperty("--opacity", clear && !override ? ".68" : "1");
        disc.replaceChildren();
        const canvas = node("canvas");
        canvas.width = canvas.height = 600;
        const ctx = canvas.getContext("2d");
        if (ctx && !override) {
            let seed = Number(id) || 1;
            const rand = () => (seed = seed * 16807 % 2147483647) / 2147483647;
            ctx.translate(300, 300);
            if (/splatter|speckle|confetti/.test(text)) {
                for (let i = 0; i < 420; i++) {
                    ctx.rotate(rand() * 6.28);
                    ctx.fillStyle = colors[1 + i % (colors.length - 1)] || "#eee";
                    ctx.beginPath();
                    ctx.ellipse(90 + rand() * 210, 0, 2 + rand() * 12, 1 + rand() * 3, 0, 0, 6.29);
                    ctx.fill();
                }
            } else if (/marbl|swirl|smoke/.test(text)) {
                for (let i = 0; i < 100; i++) {
                    ctx.rotate(rand() * 6.28);
                    ctx.strokeStyle = colors[1] || "#f4efff";
                    ctx.lineWidth = rand() * 24;
                    ctx.globalAlpha = rand() * .28;
                    ctx.beginPath();
                    ctx.moveTo(0, 0);
                    ctx.bezierCurveTo(150, rand() * 120, 110, -160, 340, -80);
                    ctx.stroke();
                }
            } else if (colors.length > 1 && /split|half/.test(text)) {
                ctx.fillStyle = colors[1];
                ctx.fillRect(0, -300, 300, 600);
            }
            disc.append(canvas);
        }
        if (disc === dialog.querySelector(".detail-disc")) byId("detail-variant").textContent = override ? "Custom color" : variant;
    }

    const personal = byId("personal-form");
    const rating = byId("personal-rating");
    const notes = byId("personal-notes");
    const colorPicker = byId("personal-color");
    const saveButton = byId("personal-save");
    const personalStatus = byId("personal-status");
    const listening = byId("detail-listening");
    const liveButton = byId("detail-live");
    let variantText = "";
    let colorOverride = "";
    let pendingSave = false;
    let refreshCrates = false;

    function displayListening(stats) {
        listening.replaceChildren();
        listening.hidden = !stats;
        if (!stats) return;
        const last = stats.last_played ? new Date(stats.last_played * 1000).toLocaleDateString() : "—";
        for (const [label, value] of [["Vinyl sessions", stats.sessions], ["Track plays", stats.tracks], ["Last played", last]]) {
            const cell = node("div");
            cell.append(node("strong", value), node("small", label));
            listening.append(cell);
        }
        const exact = stats.pressing;
        if (exact && (exact.sessions || exact.tracks)) {
            const sessions = exact.sessions === 1 ? "1 session" : exact.sessions + " sessions";
            const tracks = exact.tracks === 1 ? "1 track play" : exact.tracks + " track plays";
            listening.append(node("small", "This pressing · " + sessions + " · " + tracks));
        }
    }

    function personalDetails(r, d) {
        displayListening(d.listening);
        if (!d.listening) return;
        personal.hidden = false;
        rating.value = String(d.personal?.rating || 0);
        notes.value = d.personal?.notes || "";
        colorOverride = d.personal?.color || "";
        byId("personal-more").open = Boolean(notes.value);
        personalStatus.textContent = "";
        saveButton.hidden = true;
        previewColor(r);
    }

    function previewColor(r) {
        drawDisc(variantText, r.release_id, colorOverride);
        colorPicker.value = colorOverride || dialog.querySelector(".detail-disc").style.getPropertyValue("--vinyl");
    }

    function dirty() {
        saveButton.hidden = false;
        personalStatus.textContent = "Unsaved changes";
    }
    rating.addEventListener("change", dirty);
    notes.addEventListener("input", dirty);
    colorPicker.addEventListener("input", () => {
        colorOverride = colorPicker.value;
        previewColor(records[selectedIndex]);
        dirty();
    });
    byId("personal-reset").addEventListener("click", () => {
        colorOverride = "";
        previewColor(records[selectedIndex]);
        dirty();
    });
    personal.addEventListener("submit", async event => {
        event.preventDefault();
        if (pendingSave || saveButton.hidden) return;
        const id = records[selectedIndex].release_id;
        const controls = Array.from(personal.elements);
        pendingSave = true;
        controls.forEach(control => control.disabled = true);
        personalStatus.textContent = "Saving…";
        try {
            const response = await fetch("/api/discogs/releases/" + encodeURIComponent(id) + "/personal", {
                method: "POST", headers: { "Content-Type": "application/json" },
                body: JSON.stringify({ rating: Number(rating.value), notes: notes.value, color: colorOverride }),
                signal: AbortSignal.timeout(10000),
            });
            if (!response.ok || !(await response.json()).ok) throw new Error();
            records[selectedIndex].vinyl_color = colorOverride;
            records[selectedIndex].rating = Number(rating.value);
            refreshCrates = true;
            personalStatus.textContent = "Saved";
            saveButton.hidden = true;
        } catch {
            personalStatus.textContent = "Could not save. Try again.";
        } finally {
            pendingSave = false;
            controls.forEach(control => control.disabled = false);
        }
    });
    const vinyl = dialog.querySelector(".detail-disc");
    let push = null;
    let settling = null;

    function resetDisc() {
        push = null;
        settling?.cancel();
        settling = null;
        vinyl.style.transform = "";
        vinyl.style.animation = "";
        vinyl.style.cursor = "";
    }
    function pushTransform(amount) {
        return `translateX(${-73 * amount}%) rotate(${-85 * amount}deg)`;
    }
    vinyl.addEventListener("pointerdown", event => {
        if (!event.isPrimary || event.button !== 0 || push || settling || pendingSave) return;
        const width = vinyl.offsetWidth;
        if (!width) return;
        push = { id: event.pointerId, x: event.clientX, y: event.clientY, travel: width * .73, amount: 0 };
        vinyl.setPointerCapture(event.pointerId);
    });
    vinyl.addEventListener("pointermove", event => {
        if (push?.id !== event.pointerId) return;
        const dx = push.x - event.clientX;
        const dy = Math.abs(event.clientY - push.y);
        if (!push.started) {
            if (Math.max(Math.abs(dx), dy) < 6) return;
            if (dx <= dy) { push = null; return; }
            push.started = true;
            vinyl.style.animation = "none";
            vinyl.style.cursor = "grabbing";
        }
        push.amount = Math.max(0, Math.min(1, dx / push.travel));
        vinyl.style.transform = pushTransform(push.amount);
    });
    function finishPush(event) {
        if (push?.id !== event.pointerId) return;
        const drag = push;
        push = null;
        if (!drag.started) return;
        vinyl.style.cursor = "";
        const close = event.type === "pointerup" && drag.amount >= .55 && mayClose();
        const from = vinyl.style.transform;
        vinyl.style.transform = pushTransform(close ? 1 : 0);
        const done = () => {
            settling = null;
            if (close && dialog.open) dialog.close();
        };
        if (reduceMotion.matches || !vinyl.animate) return done();
        settling = vinyl.animate([{ transform: from }, { transform: vinyl.style.transform }], {
            duration: 180, easing: "cubic-bezier(.2,.7,.25,1)"
        });
        settling.onfinish = done;
    }
    for (const type of ["pointerup", "pointercancel", "lostpointercapture"]) {
        vinyl.addEventListener(type, finishPush);
    }
    function mayClose() {
        return !pendingSave && (personal.hidden || saveButton.hidden || confirm("Discard unsaved changes?"));
    }
    dialog.addEventListener("cancel", event => { if (!mayClose()) event.preventDefault(); });
    dialog.querySelector(".detail-top form").addEventListener("submit", event => {
        if (!mayClose()) event.preventDefault();
    });
    liveButton?.addEventListener("click", () => {
        document.dispatchEvent(new CustomEvent("vinylpi:living-cover", { detail: records[selectedIndex] }));
    });
    async function refreshLiveButton() {
        if (!liveButton || !dialog.open) return;
        const record = records[selectedIndex];
        liveButton.textContent = "Living Cover";
        try {
            const res = await fetch("/api/live-covers/" + record.release_id, { cache: "no-store" });
            const data = await res.json();
            if (res.ok && data.ready && records[selectedIndex] === record) liveButton.textContent = "✦ Living Cover";
        } catch { /* The editor handles retry and status. */ }
    }
    editor?.addEventListener("close", refreshLiveButton);

    function showDetails(r, d) {
        const join = values => values.filter(Boolean).join(" · ");
        const lines = (values, format) => (values || []).map(format).filter(Boolean).join("\n");
        const vinyl = d.formats?.find(f => f.name === "Vinyl");
        const variant = d.variant || vinyl?.text || "";
        variantText = variant;
        personalDetails(r, d);
        if (!d.listening) drawDisc(variant, r.release_id);
        info.replaceChildren();
        function section(title, rows) {
            const body = node("dl");
            for (const [label, value] of rows) {
                if (value) body.append(node("dt", label), node("dd", value));
            }
            if (!body.children.length) return;
            const block = node("section");
            block.append(node("h3", title), body);
            info.append(block);
        }
        section("Pressing", [
            ["Released", d.released || d.year || r.year],
            ["Country", d.country || r.country],
            ["Format", lines(d.formats, f => join([f.qty && f.qty + "×", f.name, ...(f.descriptions || []), f.text])) || join([d.format || r.format_text, d.edition])],
            ["Label", lines(d.labels, l => join([l.name, l.catno])) || join([d.label || r.label, d.catalog_number || r.catalog_number])],
            ["Genre", d.genres?.join(", ") || d.genre],
            ["Style", d.styles?.join(", ") || d.style],
            ["Added", r.date_added?.slice(0, 10)],
        ]);
        if (d.tracklist?.length) {
            const tracks = node("section");
            tracks.append(node("h3", "Tracklist"));
            for (const t of d.tracklist) {
                const row = node("div", null, "detail-track");
                const secs = t.duration_seconds;
                const duration = t.duration || (secs ? Math.floor(secs / 60) + ":" + String(secs % 60).padStart(2, "0") : "");
                const artist = lines(t.artists, a => a.name) || t.artist;
                row.append(node("small", t.position), node("span", join([artist !== r.artist && artist, t.title])), node("small", duration));
                if (destination.has("track") && matchKey(t.title) === matchKey(destination.get("track"))) {
                    row.classList.add("linked-track");
                }
                tracks.append(row);
            }
            info.append(tracks);
        }
    }

    async function openDetail(index, row) {
        selectedIndex = index;
        const r = records[index];
        tools.setRecord(r.release_id);
        const from = row.firstElementChild.getBoundingClientRect();
        const sleeve = dialog.querySelector(".detail-sleeve");
        sleeve.replaceChildren(artwork(r, false));
        byId("detail-title").textContent = r.title;
        byId("detail-artist").textContent = r.artist;
        byId("detail-source").href = "https://www.discogs.com/release/" + encodeURIComponent(r.release_id);
        detailPlay.disabled = !matchingEnabled || saving;
        detailPlay.textContent = saving ? "Starting…" : "Play record";
        byId("detail-feedback").textContent = matchingEnabled ? "" : "Enable Discogs matching in Settings to use Play record.";
        info.textContent = "Loading pressing…";
        drawDisc("", r.release_id);
        personal.hidden = true;
        listening.hidden = true;
        dialog.showModal();
        refreshLiveButton();
        dialog.scrollTop = 0;
        if (!reduceMotion.matches && sleeve.animate && listMode) {
            const to = sleeve.getBoundingClientRect();
            sleeve.animate([
                { transform: `translate(${from.left-to.left}px,${from.top-to.top}px) scale(${from.width/to.width})` },
                { transform: "perspective(700px) rotateY(-16deg) rotate(-5deg) scale(1.05)", offset: .74 },
                { transform: "none" },
            ], { duration: 460, easing: "cubic-bezier(.2,.7,.25,1)" });
        }
        const controller = new AbortController();
        detailRequest = controller;
        try {
            const response = await fetch("/api/discogs/releases/" + encodeURIComponent(r.release_id) + "/pressing?details=1", { signal: controller.signal });
            if (!response.ok) throw new Error();
            const data = await response.json();
            if (!controller.signal.aborted) showDetails(r, data);
        } catch {
            if (controller.signal.aborted) return;
            showDetails(r, {});
            info.prepend(node("p", "Showing saved collection data. More details are unavailable."));
        }
    }
    dialog.addEventListener("close", () => {
        resetDisc();
        detailRequest?.abort();
        if (candidates?.size === 1) clearDestination();
        else if (refreshCrates) {
            const rows = allRecords.filter(r => !Number(folder.value) || r.folder_id === Number(folder.value));
            if (!tools.filter(rows).includes(records[selectedIndex])) arrangeRecords();
        }
        refreshCrates = false;
    });
    dialog.addEventListener("click", event => {
        if (event.target !== dialog) return;
        const box = dialog.getBoundingClientRect();
        if (event.clientX < box.left || event.clientX > box.right || event.clientY < box.top || event.clientY > box.bottom) {
            if (mayClose()) dialog.close();
        }
    });
    detailPlay.addEventListener("click", () => {
        if (mayClose()) playRecord(records[selectedIndex]);
    });

    const destination = new URLSearchParams(location.search);
    const clearMatch = byId("clear-match");
    let candidates = null;
    const matchKey = value => normalize(value || "").replace(/\s*\(\d+\)$/, "")
        .replace(/[’']/g, "").replace(/[^\p{L}\p{N}]+/gu, " ").trim();
    const albumKey = value => matchKey((value || "").replace(/\s*[(\[][^)\]]*(remaster|deluxe|anniversary|expanded)[^)\]]*[)\]]\s*$/i, ""));
    function resolveLink(matches) {
        if (!["release", "album", "track"].some(key => destination.has(key))) {
            const artist = destination.get("artist")?.trim();
            if (!artist) return;
            if (listMode) {
                filter.value = artist;
                renderList();
            } else {
                openSearch(artist);
            }
            return;
        }
        setView(true);
        const artistKey = matchKey(destination.get("artist"));
        const album = albumKey(destination.get("album"));
        const trackIds = new Set((matches || []).map(row => row.release_id));
        const exact = allRecords.filter(r => r.release_id === Number(destination.get("release")));
        const byAlbum = allRecords.filter(r => album && albumKey(r.title) === album
            && (!artistKey || matchKey(r.artist) === artistKey));
        const byTrack = allRecords.filter(r => trackIds.has(r.release_id));
        const both = byAlbum.filter(r => trackIds.has(r.release_id));
        let options = exact.length ? exact : both.length ? both : byAlbum.length ? byAlbum : byTrack;
        const uncertain = !exact.length && !byAlbum.length && Boolean(album);
        if (!options.length) {
            filter.value = destination.get("artist") || destination.get("album") || "";
            clearMatch.hidden = false;
            clearMatch.textContent = "No exact match · Show all records";
            renderList();
            return;
        }
        candidates = new Set(options.map(r => r.release_id));
        clearMatch.hidden = false;
        clearMatch.textContent = options.length > 1 ? "Choose a pressing · Show all records" :
            uncertain ? "Possible track match · Show all records" : "Show all records";
        arrangeRecords();
        if (options.length === 1 && !uncertain) items.firstElementChild?.click();
    }
    function clearDestination() {
        candidates = null;
        clearMatch.hidden = true;
        filter.value = "";
        for (const key of ["release", "track", "album", "artist"]) destination.delete(key);
        history.replaceState(null, "", location.pathname);
        arrangeRecords();
    }
    clearMatch.addEventListener("click", clearDestination);

    const tools = createCollectionTools({
        records: () => allRecords,
        select(id) {
            tools.reset();
            folder.value = "0";
            clearDestination();
            destination.set("release", id);
            resolveLink([]);
        },
        change() {
            if (!clearMatch.hidden) clearDestination();
            else arrangeRecords();
        },
        colored(record) {
            if (record.vinyl_color) return !["#000000", palette.black].includes(record.vinyl_color.toLowerCase());
            const text = (record.variant || "").toLowerCase();
            return /clear|transparent|translucent|splatter|marbl|swirl|coke bottle/.test(text)
                || (text.match(/[a-z]+/g) || []).some(key => key !== "black" && Object.hasOwn(palette, key));
        },
    });

    function arrangeRecords() {
        endDrag();
        stopSpin();
        const folderId = Number(folder.value);
        const subset = tools.filter(allRecords.filter(record => !folderId || record.folder_id === folderId));
        records = candidates ? subset.filter(record => candidates.has(record.release_id)) : subset;
        if (order.value === "year") records.sort((a, b) => (b.year || 0) - (a.year || 0));
        if (order.value === "added") records.sort((a, b) => (b.date_added || "").localeCompare(a.date_added || ""));
        if (order.value === "album") records.sort((a, b) => a.title.localeCompare(b.title));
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
        searchKeys = records.map(record => normalize([record.artist, record.title, record.label, record.catalog_number, record.year, record.country, record.track_titles].join(" ")));
        find.disabled = !records.length;
        setView(listMode);
        message.textContent = records.length ? "" : "No records match this crate and folder.";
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

    folder.addEventListener("change", () => clearMatch.hidden ? arrangeRecords() : clearDestination());
    order.addEventListener("change", arrangeRecords);
    detailsButton.addEventListener("click", () => {
        const cover = covers.get(active);
        if (!cover || spin || saving || drag) return;
        openDetail(active, cover);
    });

    async function loadCollection() {
        retry.hidden = true;
        message.textContent = "Loading your Discogs collection…";
        try {
            const request = new URLSearchParams();
            for (const key of ["track", "artist"]) {
                if (destination.has("track") && destination.has(key)) request.set(key, destination.get(key));
            }
            const response = await fetch("/api/discogs/collection" + (request.size ? "?" + request : ""), { cache: "no-store" });
            const data = await response.json();
            if (!response.ok || !data.ok || !Array.isArray(data.records)) {
                throw new Error(data.error || "Could not load your collection.");
            }
            allRecords = data.records;
            matchingEnabled = data.enabled;
            if (!allRecords.length) {
                message.textContent = "Sync your Discogs collection in Settings to fill your collection.";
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
            resolveLink(data.matches);
            refreshFolderNames();
        } catch (error) {
            message.textContent = error.message || "Could not load your collection.";
            retry.hidden = false;
        }
    }

    retry.addEventListener("click", loadCollection);
    loadCollection();
})();
