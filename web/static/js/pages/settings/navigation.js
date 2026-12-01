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

        const openCategory = (targetId, label) => {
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
            window.scrollTo({ top: 0, behavior: "smooth" });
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
