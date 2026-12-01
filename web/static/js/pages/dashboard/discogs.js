function buildDiscogsSearchUrl() {
    const artist = String(CURRENT_TRACK.artist || "").trim();
    const releaseTitle = String(CURRENT_TRACK.album || CURRENT_TRACK.title || "").trim();
    if (!artist || !releaseTitle) return "";

    const params = new URLSearchParams({
        q: `${artist} ${releaseTitle}`,
        type: "release",
        format_exact: "Vinyl",
    });
    return `https://www.discogs.com/search/?${params.toString()}`;
}

// An older saved recognition status may have been recorded before the Discogs
// index-track positions were repaired. Once the tracklist is loaded, use its
// authoritative positions for the visible dashboard (not the Pixoo output).
function reconcileDiscogsTracklist(tracks) {
    if (!Array.isArray(tracks) || CURRENT_TRACK.discogsTrackIndex === null) return;
    const currentIndex = CURRENT_TRACK.discogsTrackIndex;
    const current = tracks.find((track) => Number(track.track_index) === currentIndex);
    if (!current) return;

    const position = String(current.position || "").trim();
    const side = String(current.side || "").trim().toUpperCase();
    if (position) CURRENT_TRACK.discogsPosition = position;
    if (side) {
        CURRENT_TRACK.discogsSide = side;
        const onSide = tracks.filter((track) => String(track.side || "").trim().toUpperCase() === side);
        const sideIndex = onSide.findIndex((track) => Number(track.track_index) === currentIndex);
        if (sideIndex >= 0) {
            CURRENT_TRACK.discogsSideTrackNumber = sideIndex + 1;
            CURRENT_TRACK.discogsSideTrackCount = onSide.length;
        }
    }
    const next = tracks.find((track) => Number(track.track_index) === currentIndex + 1);
    CURRENT_TRACK.discogsExpectedNextTitle = next?.title || "";
    CURRENT_TRACK.discogsExpectedNextArtist = next?.artist || "";
    CURRENT_TRACK.discogsExpectedNextPosition = next?.position || "";
    CURRENT_TRACK.discogsExpectedNextSide = next?.side || "";
}

function renderDiscogsContext() {
    const context = document.getElementById("discogs-context");
    const addLink = document.getElementById("discogs-add-link");
    if (!context) return;

    const matched = Boolean(CURRENT_TRACK.discogsReleaseId);
    const searchUrl = matched ? "" : buildDiscogsSearchUrl();

    context.classList.toggle("hidden", !matched);
    if (addLink) {
        addLink.classList.toggle("hidden", matched || !searchUrl);
        if (searchUrl) {
            const releaseTitle = CURRENT_TRACK.album || CURRENT_TRACK.title;
            addLink.href = searchUrl;
            addLink.setAttribute(
                "aria-label",
                `Find ${CURRENT_TRACK.artist} – ${releaseTitle} on Discogs and add the correct vinyl release`,
            );
        }
    }

    if (!matched) {
        resetDiscogsTracklist();
        return;
    }

    const savedTracklist = discogsTracklistCache.get(String(CURRENT_TRACK.discogsReleaseId));
    if (savedTracklist) reconcileDiscogsTracklist(savedTracklist.tracks);
    syncDiscogsTracklist();

    const confidence = Number(CURRENT_TRACK.discogsConfidence);
    const confidenceLabel = Number.isFinite(confidence)
        ? `${Math.round(confidence * 100)}%`
        : "";
    const sourceLabel = CURRENT_TRACK.discogsMatchSource === "sequence_inferred"
        ? "Sequence estimate"
        : (CURRENT_TRACK.discogsMatchSource === "sequence" ? "Sequence match" : "Collection match");
    setText("discogs-match-label", [sourceLabel, confidenceLabel].filter(Boolean).join(" · "));
    setText("discogs-position", CURRENT_TRACK.discogsPosition || "Collection");

    const progressParts = [];
    if (CURRENT_TRACK.discogsSide) progressParts.push(`Side ${CURRENT_TRACK.discogsSide}`);
    if (CURRENT_TRACK.discogsSideTrackNumber && CURRENT_TRACK.discogsSideTrackCount) {
        progressParts.push(`track ${CURRENT_TRACK.discogsSideTrackNumber} of ${CURRENT_TRACK.discogsSideTrackCount}`);
    } else if (CURRENT_TRACK.discogsTrackIndex !== null && CURRENT_TRACK.discogsTrackCount) {
        progressParts.push(`track ${CURRENT_TRACK.discogsTrackIndex} of ${CURRENT_TRACK.discogsTrackCount}`);
    }
    setText("discogs-track-progress", progressParts.join(" · "));

    const next = document.getElementById("discogs-next-track");
    if (!next) return;
    if (CURRENT_TRACK.discogsExpectedNextTitle) {
        const nextPosition = CURRENT_TRACK.discogsExpectedNextPosition
            ? `${CURRENT_TRACK.discogsExpectedNextPosition} · `
            : "";
        const sideChange = CURRENT_TRACK.discogsExpectedNextSide
            && CURRENT_TRACK.discogsSide
            && CURRENT_TRACK.discogsExpectedNextSide !== CURRENT_TRACK.discogsSide;
        next.textContent = `${sideChange ? "Next side" : "Next"}: ${nextPosition}${CURRENT_TRACK.discogsExpectedNextTitle}`;
        next.classList.remove("hidden");
    } else {
        next.textContent = "End of release";
        next.classList.remove("hidden");
    }

    renderSideFlipPrompt();
}

function formatTracklistDuration(seconds) {
    const value = Number(seconds);
    if (!Number.isFinite(value) || value <= 0) return "";
    const totalSeconds = Math.round(value);
    const minutes = Math.floor(totalSeconds / 60);
    const remainder = String(totalSeconds % 60).padStart(2, "0");
    return `${minutes}:${remainder}`;
}

// Compatibility with existing prebuilt Rust binaries: those already expose
// /api/discogs/releases/:id/tracklist, but may return no durations. Resolve
// missing values from an identically ordered MusicBrainz release in the browser
// without requiring users to compile Rust on a Pi Zero 2 W. New binaries perform
// this server-side and set duration_lookup_attempted to avoid duplicate lookups.
function normalizeTracklistTitle(value) {
    return String(value || "").normalize("NFKD")
        .replace(/[\u0300-\u036f]/g, "")
        .toLowerCase().replace(/[^a-z0-9]+/g, " ").trim().replace(/\s+/g, " ");
}

function alignMusicBrainzTrackDurations(tracks, release) {
    if (!Array.isArray(tracks) || !Array.isArray(release?.media)) return null;
    const candidates = release.media.flatMap(medium => Array.isArray(medium.tracks) ? medium.tracks : []);
    if (!tracks.length || tracks.length !== candidates.length) return null;
    const aligned = tracks.every((track, i) => {
        const title = candidates[i].title || candidates[i].recording?.title;
        return normalizeTracklistTitle(track.title)
            && normalizeTracklistTitle(track.title) === normalizeTracklistTitle(title);
    });
    if (!aligned) return null;
    return candidates.map(track => {
        const milliseconds = Number(track.length ?? track.recording?.length);
        return Number.isFinite(milliseconds) && milliseconds >= 15000 && milliseconds <= 86400000
            ? Math.round(milliseconds / 1000) : null;
    });
}

async function fallbackMusicBrainzTrackDurations(data, releaseId, signal) {
    const tracks = data?.tracks;
    if (data?.duration_lookup_attempted || !Array.isArray(tracks)
        || !tracks.some(track => !Number.isFinite(Number(track.duration_seconds)) || Number(track.duration_seconds) <= 0)) {
        return false;
    }
    const title = String(data.title || "").trim();
    const artist = String(data.artist || "").trim();
    if (!title || !artist) return false;

    const cacheKey = `vinylpi-mb-track-durations-v1:${releaseId}`;
    let durations;
    try {
        const saved = JSON.parse(sessionStorage.getItem(cacheKey) || "null");
        if (saved && Date.now() - saved.at < (saved.durations ? 30 : 1) * 86400000) {
            durations = saved.durations;
        }
    } catch (_) { /* Session storage can be disabled. */ }

    if (durations === undefined) {
        const getJson = async url => {
            const response = await fetch(url, { signal, cache: "no-store" });
            if (!response.ok) throw new Error(`MusicBrainz HTTP ${response.status}`);
            return response.json();
        };
        const clean = value => value.replace(/["\\]/g, " ");
        const query = `release:"${clean(title)}" AND artist:"${clean(artist)}"`;
        const searchUrl = new URL("https://musicbrainz.org/ws/2/release");
        searchUrl.search = new URLSearchParams({ query, fmt: "json", limit: "12" }).toString();
        const search = await getJson(searchUrl);
        durations = null;
        let checked = 0;
        for (const candidate of search.releases || []) {
            if (normalizeTracklistTitle(candidate.title) !== normalizeTracklistTitle(title)
                || Number(candidate.score) < 90 || !candidate.id) continue;
            if (checked++ >= 4) break;
            // MusicBrainz permits roughly one request per second per client.
            await new Promise(resolve => setTimeout(resolve, 1150));
            if (signal?.aborted) return false;
            const url = new URL(`https://musicbrainz.org/ws/2/release/${encodeURIComponent(candidate.id)}`);
            url.search = new URLSearchParams({ inc: "recordings", fmt: "json" }).toString();
            const detail = await getJson(url);
            const matched = alignMusicBrainzTrackDurations(tracks, detail);
            if (matched?.some(seconds => seconds > 0)) {
                durations = matched;
                break;
            }
        }
        try { sessionStorage.setItem(cacheKey, JSON.stringify({ at: Date.now(), durations })); }
        catch (_) { /* Optional cache. */ }
    }

    if (signal?.aborted || !Array.isArray(durations) || durations.length !== tracks.length) return false;
    let changed = false;
    tracks.forEach((track, i) => {
        if (Number(track.duration_seconds) > 0 || !Number.isFinite(durations[i]) || durations[i] <= 0) return;
        track.duration_seconds = durations[i];
        track.duration_approximate = true;
        track.duration_source = "musicbrainz";
        changed = true;
    });
    return changed;
}

function resetDiscogsTracklist({ preserveRelease = false } = {}) {
    discogsTracklistRequest?.abort();
    discogsTracklistRequest = null;

    const toggle = document.getElementById("discogs-tracklist-toggle");
    const panel = document.getElementById("discogs-tracklist-panel");
    if (toggle) {
        toggle.setAttribute("aria-expanded", "false");
        toggle.classList.remove("expanded");
        if (!preserveRelease) toggle.dataset.releaseId = "";
    }
    if (panel) {
        panel.classList.add("hidden");
        panel.replaceChildren();
    }
    renderedDiscogsTracklist = null;
}

// Update the playing marker in place. Replacing the full tracklist on every
// status poll can disturb scroll anchoring while someone is reading lyrics.
function setTracklistRowPlaying(row, isCurrent) {
    row.classList.toggle("is-current", isCurrent);
    if (isCurrent) row.setAttribute("aria-current", "true");
    else row.removeAttribute("aria-current");

    const trailing = row.querySelector(".discogs-tracklist-trailing");
    if (!trailing) return;
    const playing = trailing.querySelector(".discogs-tracklist-playing");
    if (!isCurrent) {
        playing?.remove();
    } else if (!playing) {
        const marker = document.createElement("span");
        marker.className = "discogs-tracklist-playing";
        marker.innerHTML = '<span class="discogs-tracklist-playing-dot" aria-hidden="true"></span><span>Playing</span>';
        // Keep the length anchored to the right edge, including on the playing row.
        trailing.prepend(marker);
    }
}

function makeTracklistRow(track, releaseArtist) {
    const row = document.createElement("div");
    row.className = "discogs-tracklist-row";

    const index = Number(track.track_index);
    row.dataset.trackIndex = Number.isFinite(index) && track.track_index != null ? String(index) : "";
    const isCurrent = CURRENT_TRACK.discogsTrackIndex !== null
        && row.dataset.trackIndex !== ""
        && index === CURRENT_TRACK.discogsTrackIndex;

    const position = document.createElement("span");
    position.className = "discogs-tracklist-position";
    position.textContent = track.position || (Number.isFinite(index) ? String(index) : "–");

    const copy = document.createElement("span");
    copy.className = "discogs-tracklist-track-copy";

    const title = document.createElement("span");
    title.className = "discogs-tracklist-title";
    title.textContent = track.title || "Unknown track";
    copy.appendChild(title);

    const artist = String(track.artist || "").trim();
    if (artist && artist.toLocaleLowerCase() !== String(releaseArtist || "").trim().toLocaleLowerCase()) {
        const artistLine = document.createElement("span");
        artistLine.className = "discogs-tracklist-artist";
        artistLine.textContent = artist;
        copy.appendChild(artistLine);
    }

    const trailing = document.createElement("span");
    trailing.className = "discogs-tracklist-trailing";

    const duration = formatTracklistDuration(track.duration_seconds);
    const durationElement = document.createElement("span");
    durationElement.className = "discogs-tracklist-duration";
    if (duration) {
        durationElement.textContent = `${track.duration_approximate ? "≈ " : ""}${duration}`;
        if (track.duration_approximate) {
            durationElement.title = track.duration_source === "musicbrainz"
                ? "Approximate duration from MusicBrainz; this vinyl pressing may differ"
                : "Approximate duration from a related Discogs master release; this pressing may differ";
        }
    } else {
        // Discogs does not always supply lengths. Never present guessed times.
        durationElement.textContent = "—";
        durationElement.title = "No reliable track duration available";
    }
    trailing.appendChild(durationElement);

    row.append(position, copy, trailing);
    setTracklistRowPlaying(row, isCurrent);
    return row;
}

function renderDiscogsTracklist(data) {
    const panel = document.getElementById("discogs-tracklist-panel");
    if (!panel) return;

    const tracks = Array.isArray(data?.tracks) ? data.tracks : [];
    if (!tracks.length) {
        renderedDiscogsTracklist = null;
        panel.textContent = "No tracklist available for this release.";
        panel.classList.add("discogs-tracklist-message");
        return;
    }
    panel.classList.remove("discogs-tracklist-message");

    reconcileDiscogsTracklist(tracks);
    setText("discogs-position", CURRENT_TRACK.discogsPosition || "Collection");
    if (CURRENT_TRACK.discogsSideTrackNumber && CURRENT_TRACK.discogsSideTrackCount) {
        setText("discogs-track-progress", `Side ${CURRENT_TRACK.discogsSide} · track ${CURRENT_TRACK.discogsSideTrackNumber} of ${CURRENT_TRACK.discogsSideTrackCount}`);
    }
    const next = document.getElementById("discogs-next-track");
    if (next) {
        const nextTitle = CURRENT_TRACK.discogsExpectedNextTitle;
        const nextPosition = CURRENT_TRACK.discogsExpectedNextPosition;
        const differentSide = CURRENT_TRACK.discogsExpectedNextSide && CURRENT_TRACK.discogsSide
            && CURRENT_TRACK.discogsExpectedNextSide !== CURRENT_TRACK.discogsSide;
        next.textContent = nextTitle
            ? `${differentSide ? "Next side" : "Next"}: ${nextPosition ? `${nextPosition} · ` : ""}${nextTitle}`
            : "End of release";
    }

    const releaseId = String(CURRENT_TRACK.discogsReleaseId || "");
    if (renderedDiscogsTracklist?.releaseId === releaseId
        && renderedDiscogsTracklist.data === data
        && panel.querySelector(".discogs-tracklist-row")) {
        // Status updates may arrive every few seconds. Keep the existing DOM
        // and the user's scroll position; only change the playing highlight.
        if (renderedDiscogsTracklist.trackIndex !== CURRENT_TRACK.discogsTrackIndex) {
            for (const row of panel.querySelectorAll(".discogs-tracklist-row")) {
                const isCurrent = CURRENT_TRACK.discogsTrackIndex !== null
                    && row.dataset.trackIndex !== ""
                    && Number(row.dataset.trackIndex) === CURRENT_TRACK.discogsTrackIndex;
                setTracklistRowPlaying(row, isCurrent);
            }
            renderedDiscogsTracklist.trackIndex = CURRENT_TRACK.discogsTrackIndex;
        }
        return;
    }

    const groups = [];
    for (const track of tracks) {
        const side = String(track.side || "").trim().toUpperCase();
        let group = groups.length ? groups[groups.length - 1] : null;
        if (!group || group.side !== side) {
            group = { side, tracks: [] };
            groups.push(group);
        }
        group.tracks.push(track);
    }

    const fragment = document.createDocumentFragment();
    const showSideHeadings = groups.some((group) => group.side);

    for (const group of groups) {
        const section = document.createElement("section");
        section.className = "discogs-tracklist-side";

        if (showSideHeadings) {
            const heading = document.createElement("div");
            heading.className = "discogs-tracklist-side-heading";

            const sideName = document.createElement("strong");
            sideName.textContent = group.side ? `Side ${group.side}` : "Other";
            const count = document.createElement("span");
            count.textContent = `${group.tracks.length} ${group.tracks.length === 1 ? "track" : "tracks"}`;
            heading.append(sideName, count);
            section.appendChild(heading);
        }

        const list = document.createElement("div");
        list.className = "discogs-tracklist-list";
        for (const track of group.tracks) {
            list.appendChild(makeTracklistRow(track, data.artist));
        }
        section.appendChild(list);
        fragment.appendChild(section);
    }

    panel.replaceChildren(fragment);
    renderedDiscogsTracklist = {
        releaseId,
        data,
        trackIndex: CURRENT_TRACK.discogsTrackIndex,
    };
}

function syncDiscogsTracklist() {
    const toggle = document.getElementById("discogs-tracklist-toggle");
    const panel = document.getElementById("discogs-tracklist-panel");
    if (!toggle || !panel || !CURRENT_TRACK.discogsReleaseId) return;

    const releaseId = String(CURRENT_TRACK.discogsReleaseId);
    const releaseChanged = toggle.dataset.releaseId !== releaseId;
    if (releaseChanged) {
        resetDiscogsTracklist({ preserveRelease: true });
        toggle.dataset.releaseId = releaseId;
    }

    const count = Number(CURRENT_TRACK.discogsTrackCount);
    setText(
        "discogs-tracklist-summary",
        Number.isFinite(count) && count > 0 ? `${count} ${count === 1 ? "track" : "tracks"}` : "Show full release",
    );

    if (toggle.getAttribute("aria-expanded") !== "true") return;
    const cached = discogsTracklistCache.get(releaseId);
    if (cached) renderDiscogsTracklist(cached);
}

async function toggleDiscogsTracklist() {
    const toggle = document.getElementById("discogs-tracklist-toggle");
    const panel = document.getElementById("discogs-tracklist-panel");
    if (!toggle || !panel || !CURRENT_TRACK.discogsReleaseId) return;

    const expanded = toggle.getAttribute("aria-expanded") === "true";
    if (expanded) {
        toggle.setAttribute("aria-expanded", "false");
        toggle.classList.remove("expanded");
        panel.classList.add("hidden");
        return;
    }

    const releaseId = String(CURRENT_TRACK.discogsReleaseId);
    toggle.dataset.releaseId = releaseId;
    toggle.setAttribute("aria-expanded", "true");
    toggle.classList.add("expanded");
    panel.classList.remove("hidden");

    const cached = discogsTracklistCache.get(releaseId);
    if (cached) {
        renderDiscogsTracklist(cached);
        return;
    }

    panel.classList.add("discogs-tracklist-message");
    panel.textContent = "Loading tracklist…";

    discogsTracklistRequest?.abort();
    const controller = new AbortController();
    discogsTracklistRequest = controller;

    try {
        const response = await fetch(`/api/discogs/releases/${encodeURIComponent(releaseId)}/tracklist`, {
            cache: "no-store",
            signal: controller.signal,
        });
        const data = await response.json();
        if (!response.ok || !data.ok) throw new Error(data.error || `Tracklist request failed: ${response.status}`);
        if (String(CURRENT_TRACK.discogsReleaseId || "") !== releaseId) return;

        discogsTracklistCache.set(releaseId, data);
        renderDiscogsTracklist(data);
        // Render the locally stored list immediately. Older Rust binaries may
        // need an additional (optional) MusicBrainz lookup for missing times.
        try {
            if (await fallbackMusicBrainzTrackDurations(data, releaseId, controller.signal)
                && String(CURRENT_TRACK.discogsReleaseId || "") === releaseId
                && !controller.signal.aborted) {
                // Same object is cached; invalidate the render identity so the
                // newly found durations appear without waiting for another song.
                renderedDiscogsTracklist = null;
                renderDiscogsTracklist(data);
            }
        } catch (lookupError) {
            if (lookupError.name !== "AbortError") console.warn("Optional track duration lookup failed:", lookupError);
        }
    } catch (error) {
        if (error.name === "AbortError") return;
        console.error(error);
        panel.classList.add("discogs-tracklist-message");
        panel.textContent = "Tracklist could not be loaded.";
    } finally {
        if (discogsTracklistRequest === controller) discogsTracklistRequest = null;
    }
}

function renderSideFlipPrompt() {
    const box = document.getElementById("discogs-side-flip");
    if (!box) return;

    const active = Boolean(CURRENT_TRACK.sideFlipPromptActive);
    box.classList.toggle("hidden", !active);
    if (!active) return;

    const fromSide = CURRENT_TRACK.sideFlipFromSide ? `Side ${CURRENT_TRACK.sideFlipFromSide}` : "Current side";
    const toSide = CURRENT_TRACK.sideFlipToSide ? `side ${CURRENT_TRACK.sideFlipToSide}` : "the next side";
    setText("discogs-side-flip-heading", `${fromSide} finished`);

    const nextParts = [];
    if (CURRENT_TRACK.sideFlipNextPosition) nextParts.push(CURRENT_TRACK.sideFlipNextPosition);
    if (CURRENT_TRACK.sideFlipNextTitle) nextParts.push(CURRENT_TRACK.sideFlipNextTitle);
    const nextText = nextParts.length ? ` Next: ${nextParts.join(" · ")}.` : "";
    setText("discogs-side-flip-detail", `Turn the record to ${toSide} to continue.${nextText}`);
}
