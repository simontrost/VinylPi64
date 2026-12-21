(() => {
    'use strict';
    const panel = document.getElementById('aboutUpdatePanel');
    if (!panel) return;
    const el = (id) => document.getElementById(id);
    const title = el('aboutUpdateStatus');
    const detail = el('aboutUpdateDetail');
    const check = el('aboutUpdateCheck');
    const open = el('aboutUpdateOpen');
    const form = el('aboutUpdateForm');
    const token = el('aboutUpdateToken');
    const install = el('aboutUpdateInstall');
    const cancel = el('aboutUpdateCancel');
    const notes = el('aboutReleaseNotes');
    const content = el('aboutReleaseContent');

    // Render the headings and lists produced by git-cliff as plain DOM text.
    function renderNotes(content, body) {
        content.replaceChildren();
        let list = null;
        const lines = typeof body === 'string' ? body.split(/\r?\n/) : [];
        for (const raw of lines) {
            const line = raw.trim();
            if (/^Tested ARM64 commit:/i.test(line)) break;
            if (!line || line === '---' || /^##?\s+\[?v?\d+\.\d+\.\d+/.test(line)) continue;
            const heading = /^#{1,6}\s+(.+)/.exec(line);
            const item = /^[-*+]\s+(.+)/.exec(line);
            const text = (heading?.[1] || item?.[1] || line)
                .replace(/\[([^\]]+)\]\(https?:\/\/[^)]+\)/g, '$1')
                .replace(/\*\*|\x60/g, '').replace(/^\*(\([^)]+\))\*/, '$1');
            const node = document.createElement(heading ? 'h3' : item ? 'li' : 'p');
            node.textContent = text;
            if (item) {
                if (!list) {
                    list = document.createElement('ul');
                    content.append(list);
                }
                list.append(node);
            } else {
                list = null;
                content.append(node);
            }
        }
        return content.childElementCount > 0;
    }

    const installed = el('aboutInstalledNotes');
    const installedContent = el('aboutInstalledContent');
    let loaded = false;
    let loading = false;
    installed.addEventListener('toggle', async () => {
        if (!installed.open || loaded || loading) return;
        loading = true;
        installedContent.textContent = 'Loading…';
        try {
            const result = await api('notes');
            loaded = renderNotes(installedContent, result.release_notes);
            if (!loaded) installedContent.textContent = 'No release notes available.';
        } catch {
            installedContent.textContent = 'Release notes unavailable.';
        } finally {
            loading = false;
        }
    });

    function showNotes(version, body) {
        if (!renderNotes(content, body)) return;
        el('aboutReleaseLink').href = 'https://github.com/simontrost/VinylPi64/releases/tag/v' + encodeURIComponent(version);
        notes.hidden = false;
    }

    let target = null;
    let polling = false;
    let checking = false;
    const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms));

    function show(state, heading, message = '') {
        panel.dataset.state = state;
        title.textContent = heading;
        detail.textContent = message;
    }
    async function api(path, options = {}, timeout = 25000) {
        const controller = new AbortController();
        const timer = setTimeout(() => controller.abort(), timeout);
        try {
            const response = await fetch(`/api/update/${path}`, {
                cache: 'no-store', ...options, signal: controller.signal,
            });
            const data = await response.json();
            if (!response.ok || data.ok !== true) {
                throw new Error(data.error || `HTTP ${response.status}`);
            }
            return data;
        } finally {
            clearTimeout(timer);
        }
    }
    function closeForm() {
        form.hidden = true;
        token.value = '';
        install.disabled = false;
        cancel.disabled = false;
    }
    function resetControls() {
        notes.open = false;
        notes.hidden = true;
        check.disabled = false;
        open.hidden = true;
        target = null;
        closeForm();
    }
    async function checkUpdates() {
        if (checking || polling) return;
        checking = true;
        resetControls();
        check.disabled = true;
        show('checking', 'Checking for updates…');
        let job = null;
        try {
            const result = await api('status');
            if (result.state === 'busy') {
                job = result.job;
            } else if (result.state === 'up_to_date') {
                show('up_to_date', 'Up to date', 'The latest master build is installed.');
            } else if (result.state === 'build_pending') {
                show('build_pending', 'Build pending', 'A newer master commit exists. Its tested ARM64 build is not published yet.');
            } else if (result.state === 'available') {
                target = result.target_commit;
                showNotes(result.target_version, result.release_notes);
                const sameVersion = result.target_version === result.installed_version;
                const message = sameVersion
                    ? `A newer build of v${result.target_version} is ready.`
                    : `v${result.target_version} is ready to install.`;
                show('available', 'Update available', result.web_enabled ? message
                    : `${message} Run scripts/install-web-updater.sh once on the Pi to enable browser updates.`);
                open.hidden = !result.web_enabled;
            } else {
                show('error', 'Unable to check for updates', 'Unexpected update status.');
            }
            if (!job && result.job?.state === 'failed') {
                detail.textContent += ' Previous update failed; see journalctl -u vinylpi64-update.service.';
            }
        } catch (error) {
            show('error', 'Unable to check for updates', error.message);
        } finally {
            checking = false;
            check.disabled = false;
        }
        if (job) await followJob(job.id, job.commit);
    }

    async function followJob(id, commit) {
        if (polling) return;
        polling = true;
        resetControls();
        check.disabled = true;
        show('busy', 'Installing update…', 'VinylPi64 will restart. This page reconnects automatically.');
        // The worker is independent of the web service. Missing HTTP responses
        // while it restarts are expected, not evidence that the update failed.
        const deadline = Date.now() + 16 * 60 * 1000;
        while (Date.now() < deadline) {
            await sleep(2200);
            let job;
            try {
                job = await api('progress', {}, 5000);
            } catch {
                show('busy', 'Waiting for VinylPi64…', 'Reconnecting after the application restart.');
                continue;
            }
            if (job.id !== id || job.commit !== commit) {
                if (job.busy && job.id && job.commit) {
                    id = job.id;
                    commit = job.commit;
                    continue;
                }
                show('error', 'Update status unavailable', 'Check again or inspect the update service journal.');
                break;
            }
            if (job.busy) {
                show('busy', job.state === 'queued' ? 'Update queued…' : 'Installing update…', 'VinylPi64 will restart automatically.');
                continue;
            }
            if (job.state === 'succeeded') {
                show('up_to_date', 'Update installed', 'Reloading the About page…');
                // The worker reports success only after update.sh's health check.
                await sleep(900);
                window.location.reload();
                return;
            }
            if (job.state === 'failed') {
                show('failed', 'Update failed', 'Check journalctl -u vinylpi64-update.service on the Pi, then try again.');
                break;
            }
            show('error', 'Update status unavailable', 'Check again to refresh the status.');
            break;
        }
        if (Date.now() >= deadline) {
            show('error', 'Update status unavailable', 'The worker may still be running. Check again or inspect the journal.');
        }
        polling = false;
        check.disabled = false;
    }
    check.addEventListener('click', checkUpdates);
    open.addEventListener('click', () => {
        if (!target || polling) return;
        form.hidden = false;
        open.hidden = true;
        token.focus();
    });
    cancel.addEventListener('click', () => {
        closeForm();
        open.hidden = !target;
    });
    form.addEventListener('submit', async (event) => {
        event.preventDefault();
        if (!target || polling || checking) return;
        const secret = token.value.trim();
        if (!/^[a-f0-9]{64}$/.test(secret)) {
            show('error', 'Invalid update token', 'Enter the 64-character token from the Pi.');
            return;
        }
        install.disabled = true;
        cancel.disabled = true;
        check.disabled = true;
        checking = true;
        token.value = '';
        try {
            const job = await api('install', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json', 'X-VinylPi-Update-Token': secret },
                body: JSON.stringify({ commit: target }),
            });
            checking = false;
            await followJob(job.id, job.commit);
        } catch (error) {
            show('error', 'Could not confirm update request', `${error.message}. Check again before retrying.`);
            closeForm();
            open.hidden = true;
            target = null;
        } finally {
            checking = false;
            check.disabled = false;
            install.disabled = false;
            cancel.disabled = false;
        }
    });
    checkUpdates();
})();
