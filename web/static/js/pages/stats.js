const MAX_VISIBLE = 5;
let radarChart = null;
let radarGenreSignature = null;
let albumCarouselTimer = null;
let albumCarouselIndex = 0;
let shareAsset = { blob: null, file: null, url: null };
let sharePreviewPending = false;

function formatCount(value, singular, plural = `${singular}s`) {
    const count = Number(value) || 0;
    return `${count} ${count === 1 ? singular : plural}`;
}

function formatPickupDuration(value) {
    const totalSeconds = Math.max(0, Math.round(Number(value) || 0));
    const hours = Math.floor(totalSeconds / 3600);
    const minutes = Math.floor((totalSeconds % 3600) / 60);
    if (hours > 0) {
        return `${hours.toLocaleString()} h ${minutes} min`;
    }
    return `${minutes} min`;
}

function createEmptyItem(message) {
    const item = document.createElement("li");
    item.className = "stats-empty";
    item.textContent = message;
    return item;
}

function createRankedItem(rank, title, subtitle, countText, metaText = "", record = null, kind = "song") {
    const item = document.createElement("li");
    item.className = "stats-item";

    const rankElement = document.createElement("span");
    rankElement.className = "stats-rank";
    rankElement.textContent = `#${rank}`;

    const text = document.createElement("div");
    text.className = "stats-text";

    const main = document.createElement(record ? "a" : "div");
    if (record) musicLink(main, record, kind, vinylPiStatsScope, vinylPiStatsYear);
    main.classList.add("stats-main");
    main.textContent = title || "Unknown";
    text.appendChild(main);

    const sub = document.createElement("div");
    sub.className = "stats-sub";
    sub.textContent = [subtitle, metaText].filter(Boolean).join(" · ") || "\u00a0";
    text.appendChild(sub);

    const badge = document.createElement("span");
    badge.className = "stats-badge";
    badge.textContent = countText;

    item.append(rankElement, text, badge);
    return item;
}

function setupExpandableList(listElement, items, renderItem, emptyMessage) {
    // A background stats refresh must not collapse a list that the user opened.
    const wasExpanded = listElement.classList.contains("is-expanded");
    listElement.replaceChildren();
    listElement.classList.toggle("is-expanded", wasExpanded && items.length > MAX_VISIBLE);

    if (!items.length) {
        listElement.appendChild(createEmptyItem(emptyMessage));
        return;
    }

    const extraRows = [];
    items.forEach((item, index) => {
        const element = renderItem(item, index);
        if (index >= MAX_VISIBLE) {
            element.hidden = !wasExpanded;
            extraRows.push(element);
        }
        listElement.appendChild(element);
    });

    if (extraRows.length) {
        const wrapper = document.createElement("li");
        wrapper.className = "stats-toggle-wrapper";
        const button = document.createElement("button");
        button.type = "button";
        button.className = "stats-toggle";
        button.setAttribute("aria-expanded", String(wasExpanded));
        button.textContent = wasExpanded ? "Show less" : `Show all ${items.length}`;
        button.addEventListener("click", () => {
            const expanded = button.getAttribute("aria-expanded") !== "true";
            extraRows.forEach(row => { row.hidden = !expanded; });
            listElement.classList.toggle("is-expanded", expanded);
            button.setAttribute("aria-expanded", String(expanded));
            button.textContent = expanded ? "Show less" : `Show all ${items.length}`;
            // Let the card grow naturally. All ranks remain visible without an
            // inner scrollbar, and the genre chart is not rebuilt or re-fetched.
        });
        wrapper.appendChild(button);
        listElement.appendChild(wrapper);
    }
}

function setFeedback(targetId, message, type = "") {
    const element = document.getElementById(targetId);
    if (!element) return;
    element.textContent = message || "";
    element.classList.remove("is-error", "is-success", "is-muted");
    if (type) {
        element.classList.add(`is-${type}`);
    }
}

function clearShareAsset() {
    if (shareAsset.url) {
        URL.revokeObjectURL(shareAsset.url);
    }
    shareAsset = { blob: null, file: null, url: null };
}

async function fetchShareAsset(scope, year = "all", account = "") {
    const response = await fetch(`/api/stats/share-card?scope=${encodeURIComponent(scope)}&year=${encodeURIComponent(year)}${account ? `&account_id=${encodeURIComponent(account)}` : ""}`, { cache: "no-store" });
    if (!response.ok) {
        throw new Error(`Share card request failed: ${response.status}`);
    }

    const blob = await response.blob();
    clearShareAsset();
    shareAsset.blob = blob;
    shareAsset.file = new File([blob], `vinylpi-spin-report-${scope}-${year}.png`, { type: blob.type || "image/png" });
    shareAsset.url = URL.createObjectURL(blob);
    return shareAsset;
}

function openShareModal() {
    const modal = document.getElementById("stats-share-modal");
    if (!modal) return;
    modal.classList.remove("hidden");
    modal.setAttribute("aria-hidden", "false");
    document.body.classList.add("stats-share-open");
}

function closeShareModal() {
    const modal = document.getElementById("stats-share-modal");
    if (!modal) return;
    modal.classList.add("hidden");
    modal.setAttribute("aria-hidden", "true");
    document.body.classList.remove("stats-share-open");
}

function canNativeShareFile() {
    return (
        typeof navigator !== "undefined" &&
        typeof navigator.share === "function" &&
        typeof navigator.canShare === "function" &&
        shareAsset.file &&
        navigator.canShare({ files: [shareAsset.file] })
    );
}

function setShareLoadingState(loading) {
    const desktop = document.getElementById("stats-share-button");
    const mobile = document.getElementById("stats-mobile-share");
    const label = document.getElementById("stats-share-button-label");
    const status = document.getElementById("stats-share-loading-status");

    if (desktop) {
        desktop.disabled = loading;
        desktop.classList.toggle("is-loading", loading);
        desktop.setAttribute("aria-busy", String(loading));
    }
    if (mobile) {
        mobile.disabled = loading;
        mobile.classList.toggle("is-loading", loading);
        mobile.setAttribute("aria-busy", String(loading));
        mobile.setAttribute("aria-label", loading ? "Preparing Spin Report" : "Share Spin Report");
        mobile.title = loading ? "Preparing Spin Report" : "Share Spin Report";
    }
    if (label) label.textContent = loading ? "Preparing…" : "Share";
    status?.classList.toggle("hidden", !loading);
}

function startShareButtonLoading() {
    setShareLoadingState(true);
}

function stopShareButtonLoading(success) {
    window.setTimeout(() => {
        setShareLoadingState(false);
        sharePreviewPending = false;
    }, success ? 180 : 0);
}

function updateShareCapabilities() {
    const nativeButton = document.getElementById("stats-native-share-button");
    if (!nativeButton) return;
    nativeButton.disabled = !canNativeShareFile();
}

async function showSharePreview() {
    if (sharePreviewPending) return;
    sharePreviewPending = true;
    setFeedback("stats-share-feedback", "", "");
    setFeedback("stats-share-modal-feedback", "", "");
    startShareButtonLoading();

    try {
        // Snapshot the active tab before the request; never silently export Vinyl.
        const scope = typeof vinylPiStatsScope === "string" ? vinylPiStatsScope : "vinyl";
        const year = typeof vinylPiStatsYear === "string" ? vinylPiStatsYear : "all";
        const asset = await fetchShareAsset(scope, year, typeof statsAccountId === "function" ? statsAccountId() : "");
        const image = document.getElementById("stats-share-image");
        if (image) {
            image.src = asset.url;
        }
        updateShareCapabilities();
        stopShareButtonLoading(true);
        openShareModal();
    } catch (error) {
        console.error(error);
        stopShareButtonLoading(false);
        setFeedback("stats-share-feedback", "Could not create the share preview right now.", "error");
    }
}

async function shareFileWithNative() {
    if (!canNativeShareFile()) {
        throw new Error("Native sharing is not available in this browser.");
    }

    await navigator.share({
        title: "VinylPi Spin Report",
        files: [shareAsset.file],
    });
}

function downloadShareImage() {
    if (!shareAsset.url) {
        throw new Error("Share image is not ready yet.");
    }

    const link = document.createElement("a");
    link.href = shareAsset.url;
    link.download = shareAsset.file?.name || "vinylpi-spin-report.png";
    document.body.appendChild(link);
    link.click();
    link.remove();
}

async function handleShareAction(action) {
    try {
        switch (action) {
            case "native":
                await shareFileWithNative();
                setFeedback("stats-share-modal-feedback", "", "");
                break;
            case "download":
                downloadShareImage();
                setFeedback("stats-share-modal-feedback", "", "");
                break;
            default:
                break;
        }
    } catch (error) {
        if (error && (error.name === "AbortError" || error.name === "NotAllowedError")) {
            setFeedback("stats-share-modal-feedback", "Sharing cancelled.", "muted");
            return;
        }
        console.error(error);
        setFeedback("stats-share-modal-feedback", error.message || "This action is not available right now.", "error");
    }
}

function renderGenreChart(genres = []) {
    const canvas = document.getElementById("genre-radar");
    const empty = document.getElementById("genre-empty");
    if (!canvas || !empty) return;

    const signature = JSON.stringify(genres.map(genre => [String(genre.name || ""), Number(genre.count) || 0]));
    // Unchanged statistics must not rebuild or restart the plot.
    if (radarChart && signature === radarGenreSignature) return;

    if (radarChart) {
        radarChart.destroy();
        radarChart = null;
    }
    radarGenreSignature = null;

    if (!genres.length || typeof Chart === "undefined") {
        canvas.classList.add("hidden");
        empty.classList.remove("hidden");
        return;
    }

    canvas.classList.remove("hidden");
    empty.classList.add("hidden");

    const styles = getComputedStyle(document.documentElement);
    const textColor = styles.getPropertyValue("--text").trim() || "#f2f2f4";
    const gridColor = "rgba(255, 255, 255, 0.13)";

    radarChart = new Chart(canvas, {
        type: "radar",
        data: {
            labels: genres.map((genre) => genre.name),
            datasets: [{
                label: "Recognitions",
                data: genres.map((genre) => Number(genre.count) || 0),
                fill: true,
                backgroundColor: "rgba(124, 58, 237, 0.24)",
                borderColor: "rgba(239, 45, 143, 0.95)",
                pointBackgroundColor: "rgba(245, 197, 66, 1)",
                pointBorderColor: "rgba(245, 197, 66, 1)",
                borderWidth: 2,
            }],
        },
        options: {
            responsive: true,
            maintainAspectRatio: false,
            resizeDelay: 100,
            // No hover or click behavior is needed; it causes Chart.js redraws.
            events: [],
            animation: false,
            plugins: { legend: { display: false }, tooltip: { enabled: false } },
            scales: {
                r: {
                    beginAtZero: true,
                    ticks: { display: false, precision: 0 },
                    grid: { color: gridColor },
                    angleLines: { color: gridColor },
                    pointLabels: { color: textColor, font: { size: 11 } },
                },
            },
        },
    });
    radarGenreSignature = signature;
}

function renderAlbumCarousel(albums = []) {
    const root = document.getElementById("album-carousel");
    if (!root) return;

    if (albumCarouselTimer) {
        clearInterval(albumCarouselTimer);
        albumCarouselTimer = null;
    }

    root.replaceChildren();
    const caption = document.getElementById("album-carousel-caption");
    if (caption) {
        caption.textContent = "";
        caption.hidden = true;
    }
    albumCarouselIndex = 0;
    const items = albums.filter((album) => album.cover_url).slice(0, 10);

    if (!items.length) {
        const empty = document.createElement("div");
        empty.className = "stats-empty";
        empty.textContent = "No album covers available yet.";
        root.appendChild(empty);
        return;
    }

    items.forEach((album) => {
        const slide = document.createElement("a");
        slide.className = "album-slide";
        musicLink(slide, album, "album", vinylPiStatsScope, vinylPiStatsYear);

        const image = document.createElement("img");
        image.src = album.cover_url;
        image.alt = `${album.name || "Album"} cover`;
        image.loading = "lazy";
        slide.dataset.caption = [album.name || "Unknown album", album.artist].filter(Boolean).join(" - ");
        image.addEventListener("error", () => {
            // A previous filter's detached image must not change this carousel.
            if (slide.parentElement !== root) return;
            const previous = Array.from(root.querySelectorAll(".album-slide"));
            const removedIndex = previous.indexOf(slide);
            slide.remove();
            if (removedIndex < albumCarouselIndex) albumCarouselIndex--;
            updateAlbumCarousel();
        }, { once: true });

        slide.appendChild(image);
        root.appendChild(slide);
    });

    updateAlbumCarousel();

    if (items.length > 1) {
        albumCarouselTimer = window.setInterval(() => {
            const slides = root.querySelectorAll(".album-slide");
            if (!slides.length) return;
            albumCarouselIndex = (albumCarouselIndex + 1) % slides.length;
            updateAlbumCarousel();
        }, 3200);
    }
}

function updateAlbumCarousel() {
    const root = document.getElementById("album-carousel");
    if (!root) return;
    const caption = document.getElementById("album-carousel-caption");
    const slides = Array.from(root.querySelectorAll(".album-slide"));
    const total = slides.length;
    if (!total) {
        if (caption) {
            caption.textContent = "";
            caption.hidden = true;
        }
        if (albumCarouselTimer) clearInterval(albumCarouselTimer);
        albumCarouselTimer = null;
        if (!root.querySelector(".stats-empty")) {
            const empty = document.createElement("div");
            empty.className = "stats-empty";
            empty.textContent = "No album covers available yet.";
            root.appendChild(empty);
        }
        return;
    }
    albumCarouselIndex = ((albumCarouselIndex % total) + total) % total;
    if (caption) {
        caption.textContent = slides[albumCarouselIndex].dataset.caption || "";
        caption.hidden = false;
    }

    slides.forEach((slide, index) => {
        let offset = index - albumCarouselIndex;
        if (offset > total / 2) offset -= total;
        if (offset < -total / 2) offset += total;

        const distance = Math.abs(offset);
        const translateX = offset * 96;
        const scale = offset === 0 ? 1.18 : Math.max(0.72, 1 - distance * 0.13);
        const opacity = distance > 3 ? 0 : Math.max(0.25, 1 - distance * 0.2);

        slide.classList.toggle("active", offset === 0);
        slide.classList.toggle("side", offset !== 0);
        slide.tabIndex = distance > 3 ? -1 : 0;
        slide.style.pointerEvents = distance > 3 ? "none" : "auto";
        slide.style.zIndex = String(100 - distance);
        slide.style.opacity = String(opacity);
        slide.style.transform = `translate(-50%, -50%) translateX(${translateX}px) scale(${scale}) rotateY(${offset * -16}deg)`;
    });
}

document.addEventListener("DOMContentLoaded", () => {
    const shareButton = document.getElementById("stats-share-button");
    const nativeShareButton = document.getElementById("stats-native-share-button");
    const downloadButton = document.getElementById("stats-download-button");
    const closeButton = document.getElementById("stats-share-close");
    const backdrop = document.getElementById("stats-share-backdrop");

    if (shareButton) {
        shareButton.addEventListener("click", showSharePreview);
    }
    const mobileShareButton = document.getElementById('stats-mobile-share');
    if (mobileShareButton) mobileShareButton.addEventListener('click', showSharePreview);
    if (nativeShareButton) {
        nativeShareButton.addEventListener("click", () => handleShareAction("native"));
    }
    if (downloadButton) {
        downloadButton.addEventListener("click", () => handleShareAction("download"));
    }
    if (closeButton) {
        closeButton.addEventListener("click", closeShareModal);
    }
    if (backdrop) {
        backdrop.addEventListener("click", closeShareModal);
    }

    document.addEventListener("keydown", (event) => {
        if (event.key === "Escape") {
            closeShareModal();
        }
    });

    window.addEventListener("beforeunload", clearShareAsset);
});
