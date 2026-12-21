/* Vinyl / Spotify / Combined statistics selector. Loaded after stats.js. */

let vinylPiStatsScope = "vinyl";
let vinylPiStatsYear = "all";
let vinylPiStatsAccount = "";
function statsAccountId() { return vinylPiStatsScope === "vinyl" ? "" : vinylPiStatsAccount; }
function statsAccountQuery(id = statsAccountId()) { return id ? `&account_id=${encodeURIComponent(id)}` : ""; }
let vinylPiStatsRequestId = 0;
let vinylPiStatsController = null;
// Keep already rendered scopes in memory while this page is open. Values are
// always revalidated, but switching tabs no longer flashes an empty overview.
const vinylPiStatsCache = new Map();

function statsScopeCopy(scope) {
    return {
        vinyl: {
            label: "Vinyl listening overview",
        },
        spotify: {
            label: "Spotify listening overview",
        },
        combined: {
            label: "Combined listening overview",
        },
    }[scope] || {};
}

function updateStatsScopeUI() {
    const layout = document.querySelector(".stats-content-layout");
    if (layout) layout.dataset.statsScope = vinylPiStatsScope;
    document.querySelectorAll("[data-stats-scope]").forEach((button) => {
        const active = button.dataset.statsScope === vinylPiStatsScope;
        button.classList.toggle("active", active);
        button.setAttribute("aria-pressed", active ? "true" : "false");
    });

    const libraryLink = document.getElementById("stats-library-link");
    if (libraryLink) {
        const params = new URLSearchParams({ scope: vinylPiStatsScope, year: vinylPiStatsYear });
        libraryLink.href = `/library.html?${params}`;
    }

    const recentLink = document.getElementById("stats-recent-link");
    if (recentLink) recentLink.href = `/recent.html?scope=${encodeURIComponent(vinylPiStatsScope)}`;

    const picker = document.getElementById("stats-account-select");
    document.getElementById("stats-account-picker")?.classList.toggle("hidden", vinylPiStatsScope === "vinyl" || !picker || picker.options.length < 2);
    // Library/history are global views and do not inherit an individual filter.
    if (libraryLink) libraryLink.title = statsAccountId() ? "Search music library (all accounts)" : "Search music library";
    if (recentLink) recentLink.title = statsAccountId() ? "Recently played songs (all accounts)" : "Recently played songs";
    const copy = statsScopeCopy(vinylPiStatsScope);
    const overview = document.getElementById("stats-overview-label");
    if (overview) overview.textContent = (copy.label || "Listening overview") + (statsAccountId() ? ` · ${picker?.selectedOptions[0]?.textContent || "Account"}` : "");

    const shareDescription = document.getElementById("stats-share-description");
    if (shareDescription) {
        shareDescription.textContent = statsAccountId()
            ? (vinylPiStatsScope === "combined" ? "Share this account’s Spotify statistics and shared Vinyl statistics." : "Share this account’s Spotify statistics.")
            : "Share your VinylPi listening statistics with friends.";
    }

    const pickupUsageRow = document.getElementById("stats-pickup-usage-row");
    if (pickupUsageRow) pickupUsageRow.classList.toggle("hidden", vinylPiStatsScope !== "vinyl");
}

// Calendar arithmetic in UTC keeps the server's local day labels intact across DST.
function renderListeningActivity(activity) {
    const card = document.getElementById("listening-activity");
    if (!card) return;
    card.hidden = !activity;
    if (!activity) return;

    const { year, today, days } = activity;
    const counts = new Map(days.map(({ day, plays }) => [day, plays]));
    const grid = document.getElementById("activity-grid");
    const detail = document.getElementById("activity-detail");
    const start = Date.UTC(year, 0, 1);
    const length = (Date.UTC(year + 1, 0, 1) - start) / 86400000;
    const first = (new Date(start).getUTCDay() + 6) % 7;
    const weeks = Math.ceil((first + length) / 7);
    grid.style.setProperty("--weeks", weeks);
    const fragment = document.createDocumentFragment();
    const label = (name, col, row) => {
        const span = document.createElement("span");
        span.textContent = name;
        span.style.gridColumn = col;
        span.style.gridRow = row;
        fragment.append(span);
    };
    ["Mon", "Wed", "Fri"].forEach((name, i) => label(name, 1, 2 + i * 2));
    const month = new Intl.DateTimeFormat("en-US", { month: "short", timeZone: "UTC" });
    const dateLabel = new Intl.DateTimeFormat("en-US", {
        weekday: "short", day: "numeric", month: "short", year: "numeric", timeZone: "UTC",
    });
    let total = 0;
    let activeDays = 0;
    const cells = [];
    let selected;
    const show = cell => {
        if (selected) {
            selected.tabIndex = -1;
            selected.classList.remove("selected");
        }
        selected = cell;
        cell.tabIndex = 0;
        cell.classList.add("selected");
        detail.textContent = cell.title;
    };
    const steps = { ArrowLeft: -7, ArrowRight: 7, ArrowUp: -1, ArrowDown: 1 };
    for (let i = 0; i < length; i++) {
        const date = new Date(start + i * 86400000);
        const day = date.toISOString().slice(0, 10);
        const column = 2 + Math.floor((first + i) / 7);
        if (date.getUTCDate() === 1) label(month.format(date), column, 1);
        const future = day > today;
        const cell = document.createElement(future ? "i" : "button");
        cell.style.gridColumn = column;
        cell.style.gridRow = 2 + (first + i) % 7;
        fragment.append(cell);
        if (future) continue;
        const plays = counts.get(day) || 0;
        total += plays;
        if (plays) activeDays++;
        cell.type = "button";
        cell.tabIndex = -1;
        cell.dataset.level = plays >= 20 ? 4 : plays >= 10 ? 3 : plays >= 5 ? 2 : plays ? 1 : 0;
        cell.title = dateLabel.format(date) + " · " + formatCount(plays, "play");
        cell.setAttribute("aria-label", cell.title);
        if (day === today) cell.setAttribute("aria-current", "date");
        cell.onfocus = cell.onclick = () => show(cell);
        cell.onmouseenter = () => { detail.textContent = cell.title; };
        cell.onmouseleave = () => { detail.textContent = selected.title; };
        cell.onkeydown = event => {
            if (!(event.key in steps)) return;
            event.preventDefault();
            cells[i + steps[event.key]]?.focus();
        };
        cells.push(cell);
    }
    grid.replaceChildren(fragment);
    document.getElementById("activity-summary").textContent =
        year + " · " + formatCount(total, "play") + " · " + formatCount(activeDays, "active day");
    detail.textContent = "";
    if (cells.length) {
        const current = cells.findLast(cell => cell.dataset.level !== "0") || cells.at(-1);
        show(current);
        const scroll = grid.parentElement;
        scroll.scrollLeft = current.offsetLeft - scroll.clientWidth * 0.75;
    }
}

function renderStats(data = {}) {
    renderListeningActivity(data.activity);
    const minutes = Number(data.total_minutes_listened) || 0;
    const minutesElement = document.getElementById("stats-minutes");
    if (minutesElement) minutesElement.textContent = Math.round(minutes).toLocaleString();
    const pickupUsage = document.getElementById("stats-pickup-usage");
    if (pickupUsage) pickupUsage.textContent = formatPickupDuration(data.pickup_usage_seconds);

    const songs = Array.isArray(data.top_songs) ? data.top_songs : [];
    const artists = Array.isArray(data.top_artists) ? data.top_artists : [];
    const albums = Array.isArray(data.top_albums) ? data.top_albums : [];
    const albumUnit = String(data.album_count_unit || (vinylPiStatsScope === "vinyl" ? "session" : "play"));

    const songsList = document.getElementById("stats-songs");
    const artistsList = document.getElementById("stats-artists");
    const albumsList = document.getElementById("stats-albums");

    if (songsList) {
        setupExpandableList(
            songsList,
            songs,
            (song, index) => createRankedItem(
                index + 1,
                song.title,
                song.artist,
                formatCount(song.count, "play"),
                song.genre || "", song,
            ),
            vinylPiStatsScope === "spotify" ? "No Spotify songs tracked yet." : "No songs recorded yet.",
        );
    }

    if (artistsList) {
        setupExpandableList(
            artistsList,
            artists,
            (artist, index) => createRankedItem(index + 1, artist.name, "", formatCount(artist.count, "play")),
            "No artists recorded yet.",
        );
    }

    if (albumsList) {
        setupExpandableList(
            albumsList,
            albums,
            (album, index) => createRankedItem(
                index + 1,
                album.name,
                album.artist || "",
                formatCount(album.count, albumUnit), "", album, true,
            ),
            "No albums recorded yet.",
        );
    }

    const genreEmpty = document.getElementById("genre-empty");
    if (genreEmpty) {
        genreEmpty.textContent = vinylPiStatsScope === "spotify"
            ? "No genre data available yet. Spotify genres are supplemented with Last.fm tags when needed."
            : (vinylPiStatsScope === "combined"
                ? "No genre data available yet."
                : "Genre statistics will appear after songs are recognized again.");
    }

    renderGenreChart(data.radar_genres || data.top_genres || []);
    renderAlbumCarousel(data.top_album_covers || []);
};

async function loadStats() {
    const scope = vinylPiStatsScope;
    const year = vinylPiStatsYear;
    const account = statsAccountId();
    const requestId = ++vinylPiStatsRequestId;
    vinylPiStatsController?.abort();
    const controller = new AbortController();
    vinylPiStatsController = controller;
    // Never display another tab's statistics under the newly selected tab.
    updateStatsScopeUI();
    const cacheKey = JSON.stringify([scope, year, account]);
    const cached = vinylPiStatsCache.get(cacheKey);
    renderStats(cached || {});
    try {
        const response = await fetch(`/api/stats?scope=${encodeURIComponent(scope)}&year=${encodeURIComponent(year)}${statsAccountQuery(account)}`, {
            cache: "no-store", signal: controller.signal,
        });
        if (!response.ok) throw new Error(`Statistics request failed: ${response.status}`);
        const data = await response.json();
        if (requestId !== vinylPiStatsRequestId || scope !== vinylPiStatsScope || year !== vinylPiStatsYear || account !== statsAccountId()) return;
        vinylPiStatsCache.set(cacheKey, data);
        // Chart.js and the album carousel are expensive on a Pi Zero. Avoid
        // rebuilding them when a background revalidation changed nothing.
        if (!cached || JSON.stringify(cached) !== JSON.stringify(data)) {
            renderStats(data);
        }
    } catch (error) {
        if (error.name === "AbortError" || requestId !== vinylPiStatsRequestId) return;
        console.error(error);
        if (!cached) renderStats({});
    } finally {
        if (vinylPiStatsController === controller) vinylPiStatsController = null;
    }
};

document.addEventListener("DOMContentLoaded", () => {
    // Preserve the library page's source/period when returning to Statistics.
    const fromLibrary = new URLSearchParams(window.location.search);
    const initialScope = fromLibrary.get("scope");
    const initialYear = fromLibrary.get("year");
    if (["vinyl", "spotify", "combined"].includes(initialScope)) vinylPiStatsScope = initialScope;
    if (initialYear === "all" || /^\d{4}$/.test(initialYear || "")) {
        vinylPiStatsYear = initialYear;
        const yearPicker = document.getElementById("stats-year-select");
        if (yearPicker) yearPicker.value = vinylPiStatsYear;
    }
    document.querySelectorAll("[data-stats-scope]").forEach((button) => {
        button.addEventListener("click", () => {
            vinylPiStatsScope = button.dataset.statsScope || "vinyl";
            loadStats();
        });
    });
    const yearPicker = document.getElementById('stats-year-select');
    if (yearPicker) {
        yearPicker.addEventListener('change', () => {
            vinylPiStatsYear = yearPicker.value || 'all';
            loadStats();
        });
        fetch('/api/stats/years', {cache: 'no-store'})
            .then(response => response.ok ? response.json() : Promise.reject(response.status))
            .then(data => {
                const selected = vinylPiStatsYear;
                yearPicker.replaceChildren(new Option('All time', 'all'));
                (data.years || []).forEach(year => yearPicker.add(new Option(String(year), String(year))));
                yearPicker.value = selected;
            })
            .catch(error => console.warn('Could not load available statistics years:', error));
    }
    const accountPicker = document.getElementById("stats-account-select");
    if (accountPicker) {
        accountPicker.addEventListener("change", () => { vinylPiStatsAccount = accountPicker.value; loadStats(); });
        fetch("/api/stats/accounts", {cache: "no-store"})
            .then(r => r.ok ? r.json() : Promise.reject(r.status))
            .then(data => {
                accountPicker.replaceChildren(new Option("All accounts", ""));
                for (const a of data.accounts || []) accountPicker.add(new Option((a.display_name || a.account_id) + (a.connected ? "" : " (disconnected)"), a.account_id));
                accountPicker.value = vinylPiStatsAccount;
                updateStatsScopeUI();
            }).catch(error => console.warn("Could not load Spotify accounts:", error));
    }
    updateStatsScopeUI();
});
