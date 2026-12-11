const albumTracklistCache = new Map();
let displayedAlbumKey = "";
let albumTracklistRequest = null;
let renderedAlbumTracks = null;

function currentAlbumSource() {
    if (CURRENT_TRACK.source === "vinyl" && CURRENT_TRACK.discogsReleaseId) {
        const id = String(CURRENT_TRACK.discogsReleaseId);
        return {
            key: `vinyl:${id}`,
            id,
            spotify: false,
            count: CURRENT_TRACK.discogsTrackCount,
            url: `/api/discogs/releases/${encodeURIComponent(id)}/tracklist`,
        };
    }
    if (CURRENT_TRACK.source === "spotify" && CURRENT_TRACK.spotifyAlbumId) {
        const id = CURRENT_TRACK.spotifyAlbumId;
        return {
            key: `spotify:${CURRENT_TRACK.spotifyAccountId}:${id}`,
            id,
            spotify: true,
            count: CURRENT_TRACK.spotifyAlbumTrackCount,
            url: `/api/spotify/albums/${encodeURIComponent(id)}/tracks`,
        };
    }
    return null;
}

function cachedAlbumTracklist(key) {
    const cached = albumTracklistCache.get(key);
    if (!cached) return null;
    if (Date.now() >= cached.expiresAt) {
        albumTracklistCache.delete(key);
        return null;
    }
    return cached.data;
}

function setAlbumTracklistExpanded(expanded) {
    const toggle = document.getElementById("album-tracklist-toggle");
    const panel = document.getElementById("album-tracklist-panel");
    toggle.setAttribute("aria-expanded", String(expanded));
    toggle.classList.toggle("expanded", expanded);
    panel.classList.toggle("hidden", !expanded);
}

function showAlbumTracklistMessage(message) {
    const panel = document.getElementById("album-tracklist-panel");
    panel.classList.add("album-tracklist-message");
    panel.textContent = message;
    renderedAlbumTracks = null;
}

function syncAlbumTracklist() {
    const source = currentAlbumSource();
    const section = document.getElementById("album-tracklist");
    const toggle = document.getElementById("album-tracklist-toggle");
    const open = toggle.getAttribute("aria-expanded") === "true";
    const key = source?.key || "";
    const changed = key !== displayedAlbumKey;

    section.classList.toggle("hidden", !source);
    if (changed) {
        albumTracklistRequest?.abort();
        albumTracklistRequest = null;
        displayedAlbumKey = key;
        renderedAlbumTracks = null;
        document.getElementById("album-tracklist-panel").replaceChildren();
    }
    if (!source) {
        setAlbumTracklistExpanded(false);
        return;
    }

    const cached = cachedAlbumTracklist(key);
    const count = cached ? cached.tracks.length : Number(source.count);
    setText("album-tracklist-summary",
        count > 0 ? `${count} ${count === 1 ? "track" : "tracks"}` : "Show full release");
    if (!open) return;
    if (cached) renderAlbumTracklist(cached, source);
    else if (changed) loadAlbumTracklist(source);
}

function toggleAlbumTracklist() {
    const source = currentAlbumSource();
    const toggle = document.getElementById("album-tracklist-toggle");
    if (!source) return;
    const open = toggle.getAttribute("aria-expanded") !== "true";
    setAlbumTracklistExpanded(open);
    if (open) loadAlbumTracklist(source);
}

async function loadAlbumTracklist(source) {
    const cached = cachedAlbumTracklist(source.key);
    if (cached) {
        renderAlbumTracklist(cached, source);
        return;
    }
    if (albumTracklistRequest) return;

    showAlbumTracklistMessage("Loading tracklist…");
    const controller = new AbortController();
    albumTracklistRequest = controller;
    const current = () => !controller.signal.aborted && currentAlbumSource()?.key === source.key;

    try {
        const response = await fetch(source.url, { cache: "no-store", signal: controller.signal });
        const data = await response.json().catch(() => null);
        if (!response.ok || !data?.ok || !Array.isArray(data.tracks)) {
            throw new Error(data?.error || "Tracklist could not be loaded.");
        }
        if (!current()) return;
        if (albumTracklistCache.size >= 32) {
            albumTracklistCache.delete(albumTracklistCache.keys().next().value);
        }
        albumTracklistCache.set(source.key, {
            data,
            expiresAt: source.spotify ? Date.now() + 10 * 60 * 1000 : Infinity,
        });
        syncAlbumTracklist();

        // Older VinylPi64 binaries can return Discogs rows with missing lengths.
        if (!source.spotify) {
            try {
                if (await fallbackMusicBrainzTrackDurations(data, source.id, controller.signal) && current()) {
                    renderedAlbumTracks = null;
                    syncAlbumTracklist();
                }
            } catch (error) {
                if (error.name !== "AbortError") console.warn("Optional track duration lookup failed:", error);
            }
        }
    } catch (error) {
        if (current()) {
            showAlbumTracklistMessage(source.spotify ? error.message : "Tracklist could not be loaded.");
        }
    } finally {
        if (albumTracklistRequest === controller) albumTracklistRequest = null;
    }
}

function playingAlbumRow(tracks, spotify) {
    if (!spotify) {
        return tracks.findIndex(track => track.track_index != null
            && Number(track.track_index) === CURRENT_TRACK.discogsTrackIndex);
    }
    const byPosition = tracks.findIndex(track => track.disc_number != null && track.track_number != null
        && track.disc_number === CURRENT_TRACK.spotifyDiscNumber
        && track.track_number === CURRENT_TRACK.spotifyTrackNumber);
    if (byPosition >= 0) return byPosition;
    return CURRENT_TRACK.trackId
        ? tracks.findIndex(track => track.track_id === CURRENT_TRACK.trackId)
        : -1;
}

function renderAlbumTracklist(data, source) {
    const panel = document.getElementById("album-tracklist-panel");
    const tracks = data.tracks;
    if (!tracks.length) {
        showAlbumTracklistMessage("No tracks available for this release.");
        return;
    }
    panel.classList.remove("album-tracklist-message");
    if (!source.spotify) {
        reconcileDiscogsTracklist(tracks);
        renderDiscogsTrackStatus();
    }

    const current = playingAlbumRow(tracks, source.spotify);
    if (renderedAlbumTracks?.data === data) {
        if (renderedAlbumTracks.current !== current) {
            for (const row of panel.querySelectorAll(".album-tracklist-row")) {
                setCurrentAlbumTrack(row, Number(row.dataset.rowIndex) === current);
            }
            renderedAlbumTracks.current = current;
        }
        return;
    }

    const multiDisc = source.spotify && tracks.some(track => track.disc_number > 1);
    const groups = [];
    tracks.forEach((track, index) => {
        const side = String(track.side || "").trim();
        const label = source.spotify
            ? (multiDisc && track.disc_number ? `Disc ${track.disc_number}` : "")
            : (side ? `Side ${side.toUpperCase()}` : "");
        let group = groups.at(-1);
        if (!group || group.label !== label) {
            group = { label, items: [] };
            groups.push(group);
        }
        group.items.push({ track, index });
    });

    const fragment = document.createDocumentFragment();
    const showGroups = groups.some(group => group.label);
    const artist = source.spotify ? CURRENT_TRACK.spotifyAlbumArtist : data.artist;
    for (const { label, items } of groups) {
        const section = document.createElement("section");
        section.className = "album-tracklist-side";
        if (showGroups) {
            const heading = document.createElement("div");
            heading.className = "album-tracklist-side-heading";
            const name = document.createElement("strong");
            name.textContent = label || "Other";
            heading.append(name);
            section.appendChild(heading);
        }
        const list = document.createElement("div");
        list.className = "album-tracklist-list";
        for (const { track, index } of items) {
            list.appendChild(makeTracklistRow(track, artist, index, index === current));
        }
        section.appendChild(list);
        fragment.appendChild(section);
    }
    panel.replaceChildren(fragment);
    renderedAlbumTracks = { data, current };
}

function setCurrentAlbumTrack(row, isCurrent) {
    row.classList.toggle("is-current", isCurrent);
    if (isCurrent) row.setAttribute("aria-current", "true");
    else row.removeAttribute("aria-current");
}

function makeTracklistRow(track, releaseArtist, rowIndex, isCurrent) {
    const row = document.createElement("div");
    row.className = "album-tracklist-row";
    row.dataset.rowIndex = String(rowIndex);

    const position = document.createElement("span");
    position.className = "album-tracklist-position";
    position.textContent = track.position || track.track_number || track.track_index || "–";

    const copy = document.createElement("span");
    copy.className = "album-tracklist-track-copy";

    const title = document.createElement("span");
    title.className = "album-tracklist-title";
    title.textContent = track.title || "Unknown track";
    copy.appendChild(title);

    const artist = String(track.artist || "").trim();
    if (artist && artist.toLocaleLowerCase() !== String(releaseArtist || "").trim().toLocaleLowerCase()) {
        const artistLine = document.createElement("span");
        artistLine.className = "album-tracklist-artist";
        artistLine.textContent = artist;
        copy.appendChild(artistLine);
    }

    const duration = formatTracklistDuration(track.duration_seconds);
    const durationElement = document.createElement("span");
    durationElement.className = "album-tracklist-duration";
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
    row.append(position, copy, durationElement);
    setCurrentAlbumTrack(row, isCurrent);
    return row;
}

