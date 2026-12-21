function initSettingsNavigation() {
    // Desktop accordion behavior. Keep the user's open/closed sections across
    // reloads. On a browser with no saved preference, all sections start closed.
    // Mobile uses the category-first navigation and does not write accordion state.
    document.addEventListener("DOMContentLoaded", () => {
        const storageKey = "vinylpi.settings.openSections";
        const cards = Array.from(document.querySelectorAll(".settings-card"));
        const isDesktopSettings = () => !window.matchMedia("(max-width: 900px)").matches;

        const setCardOpen = (card, isOpen) => {
            card.classList.toggle("is-open", isOpen);
            card.querySelector(".settings-card-header")?.setAttribute("aria-expanded", String(isOpen));
        };

        const restoreAccordionState = () => {
            if (!isDesktopSettings()) return;

            let openIds = [];
            try {
                const stored = window.localStorage.getItem(storageKey);
                const parsed = stored ? JSON.parse(stored) : [];
                if (Array.isArray(parsed)) {
                    openIds = parsed.filter((value) => typeof value === "string");
                }
            } catch (error) {
                console.debug("Could not restore settings accordion state.", error);
            }

            const openSet = new Set(openIds);
            cards.forEach((card) => setCardOpen(card, Boolean(card.id && openSet.has(card.id))));
        };

        const saveAccordionState = () => {
            if (!isDesktopSettings()) return;
            const openIds = cards
                .filter((card) => card.id && card.classList.contains("is-open"))
                .map((card) => card.id);
            try {
                window.localStorage.setItem(storageKey, JSON.stringify(openIds));
            } catch (error) {
                console.debug("Could not save settings accordion state.", error);
            }
        };

        restoreAccordionState();

        document.querySelectorAll(".settings-card-header").forEach((btn) => {
            btn.addEventListener("click", () => {
                if (!isDesktopSettings()) return;
                const card = btn.closest(".settings-card");
                if (!card) return;
                const isOpen = !card.classList.contains("is-open");
                setCardOpen(card, isOpen);
                saveAccordionState();
            });
        });
    });


    // Mobile settings use a category-first view instead of one long page.
    document.addEventListener("DOMContentLoaded", () => {
        const form = document.getElementById("settings-form");
        const detailHeader = form?.querySelector(".mobile-settings-detail-header");
        const currentLabel = form?.querySelector(".mobile-settings-current");
        const backButton = form?.querySelector(".mobile-settings-back");
        const categoryButtons = form?.querySelectorAll("[data-settings-target]") || [];
        const previewButton = document.getElementById("mobileDisplayPreviewButton");
        const previewModal = document.getElementById("mobileDisplayPreviewModal");
        const previewCloseButtons = previewModal?.querySelectorAll("[data-display-preview-close]") || [];

        if (!form || !detailHeader || !backButton) return;

        const isMobileSettings = () => window.matchMedia("(max-width: 900px)").matches;

        const closeDisplayPreview = () => {
            if (!previewModal) return;
            previewModal.classList.add("hidden");
            previewModal.setAttribute("aria-hidden", "true");
            previewButton?.setAttribute("aria-expanded", "false");
            document.body.classList.remove("mobile-display-preview-open");
        };

        const openDisplayPreview = () => {
            if (!previewModal || !previewButton || !isMobileSettings()) return;
            syncDisplayDesigner();
            previewModal.classList.remove("hidden");
            previewModal.setAttribute("aria-hidden", "false");
            previewButton.setAttribute("aria-expanded", "true");
            document.body.classList.add("mobile-display-preview-open");
            previewModal.querySelector(".mobile-display-preview-close")?.focus();
        };

        const setDisplayPreviewAvailability = (targetId) => {
            const enabled = targetId === "section-display" && isMobileSettings();
            form.classList.toggle("mobile-display-category-open", enabled);
            if (previewButton) previewButton.hidden = !enabled;
            if (!enabled) closeDisplayPreview();
        };

        const openCategory = (targetId, label, scroll = true) => {
            const target = document.getElementById(targetId);
            if (!target) return;

            form.querySelectorAll(".settings-card.mobile-selected-category").forEach((card) => {
                card.classList.remove("mobile-selected-category");
            });
            target.classList.add("mobile-selected-category", "is-open");
            target.querySelector(".settings-card-header")?.setAttribute("aria-expanded", "true");
            form.classList.add("mobile-category-open");
            detailHeader.hidden = false;
            if (currentLabel) currentLabel.textContent = label || "Settings";
            setDisplayPreviewAvailability(targetId);
            if (scroll) window.scrollTo({ top: 0, behavior: "smooth" });
        };

        const closeCategory = () => {
            form.classList.remove("mobile-category-open", "mobile-display-category-open");
            detailHeader.hidden = true;
            if (previewButton) previewButton.hidden = true;
            closeDisplayPreview();
            form.querySelectorAll(".settings-card.mobile-selected-category").forEach((card) => {
                card.classList.remove("mobile-selected-category");
            });
            window.scrollTo({ top: 0, behavior: "smooth" });
        };

        categoryButtons.forEach((button) => {
            button.addEventListener("click", () => {
                openCategory(
                    button.dataset.settingsTarget,
                    button.querySelector("strong")?.textContent?.trim(),
                );
            });
        });

        backButton.addEventListener("click", closeCategory);
        previewButton?.addEventListener("click", openDisplayPreview);
        previewCloseButtons.forEach((button) => button.addEventListener("click", closeDisplayPreview));
        document.addEventListener("keydown", (event) => {
            if (event.key === "Escape" && !previewModal?.classList.contains("hidden")) {
                closeDisplayPreview();
                previewButton?.focus();
            }
        });

        initSettingsSearch(form, (card, label) => {
            if (isMobileSettings()) openCategory(card.id, label, false);
            else if (!card.classList.contains("is-open")) card.querySelector(".settings-card-header")?.click();
        });

        const hashTarget = window.location.hash.replace("#", "");
        if (isMobileSettings() && hashTarget) {
            const matchingButton = [...categoryButtons].find(
                (button) => button.dataset.settingsTarget === hashTarget,
            );
            if (matchingButton) {
                openCategory(hashTarget, matchingButton.querySelector("strong")?.textContent?.trim());
            }
        }
    });
}

function initSettingsSearch(form, revealCategory) {
    const trigger = document.getElementById("settings-find");
    const dialog = document.getElementById("settings-search");
    const input = document.getElementById("settings-query");
    const results = document.getElementById("settings-results");
    const empty = document.getElementById("settings-empty");
    if (!trigger || !dialog) return;

    const normalize = value => value.replace(/([a-z])([A-Z])/g, "$1 $2")
        .toLowerCase().replace(/[^\p{L}\p{N}]+/gu, " ").trim();
    function caption(node) {
        if (!node) return "";
        const copy = node.cloneNode(true);
        copy.querySelectorAll("button, svg, select, input, textarea, .setting-help").forEach(el => el.remove());
        return copy.textContent.replace(/\s+/g, " ").trim();
    }
    function indexSettings() {
        const entries = [];
        for (const card of form.querySelectorAll(".settings-card")) {
            if (card.hidden || card.classList.contains("hidden")) continue;
            const category = caption(card.querySelector("h2"));
            const seen = new Set();
            const selectors = "label, .group-title, .cover-source-label, .adaptive-sample-title, button[id]:not(.setting-help), .display-preset";
            for (const node of card.querySelectorAll(selectors)) {
                if (node.closest("dialog, template, .settings-card-header")) continue;
                const name = caption(node);
                if (!name || name === "Enabled") continue;
                const group = node.closest(".form-group");
                const heading = group?.querySelector(".group-title");
                const section = caption(heading);
                const context = [category, section !== name && section].filter(Boolean).join(" · ");
                const id = node.htmlFor || node.id || node.control?.name || "";
                const key = context + "|" + name;
                if (seen.has(key)) continue;
                seen.add(key);
                entries.push({name, context, category, card, node, heading,
                    title: normalize(name), terms: normalize([name, context, id].join(" "))});
            }
        }
        return entries;
    }

    let entries = [];
    let marker;
    let timer;
    function jump(entry) {
        dialog.close();
        revealCategory(entry.card, entry.category);
        requestAnimationFrame(() => {
            const target = [entry.node, entry.heading, entry.card].find(el => el?.getClientRects().length);
            if (!target) return;
            const row = target.closest(".form-row, .setting-group-header, .adaptive-stage") || target;
            marker?.classList.remove("setting-found");
            clearTimeout(timer);
            marker = row;
            row.classList.add("setting-found");
            timer = setTimeout(() => row.classList.remove("setting-found"), 2200);
            if (!row.hasAttribute("tabindex") && row.tabIndex < 0) row.tabIndex = -1;
            row.focus({preventScroll:true});
            row.scrollIntoView({block:"center", behavior:"instant"});
        });
    }
    function render() {
        const query = normalize(input.value);
        const words = query.split(" ");
        const rank = e => e.title === query ? 0 : e.title.startsWith(query) ? 1 : e.title.includes(query) ? 2 : 3;
        const matches = entries.filter(e => words.every(word => e.terms.includes(word)));
        if (query) matches.sort((a,b) => rank(a) - rank(b));
        results.replaceChildren();
        empty.hidden = matches.length > 0;
        for (const entry of matches) {
            const button = document.createElement("button");
            button.type = "button";
            const context = document.createElement("small");
            context.textContent = entry.context;
            button.append(entry.name, context);
            button.addEventListener("click", () => jump(entry));
            results.append(button);
        }
        results.scrollTop = 0;
    }
    trigger.addEventListener("click", () => {
        entries = indexSettings();
        input.value = "";
        render();
        dialog.showModal();
        input.focus();
    });
    input.addEventListener("input", render);
    input.addEventListener("keydown", event => {
        if (event.isComposing) return;
        if (event.key === "Enter" || event.key === "ArrowDown") {
            event.preventDefault();
            if (event.key === "Enter") results.firstElementChild?.click();
            else results.firstElementChild?.focus();
        }
    });
    results.addEventListener("keydown", event => {
        if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            if (event.key === "ArrowUp") (event.target.previousElementSibling || input).focus();
            else event.target.nextElementSibling?.focus();
        }
    });
}
