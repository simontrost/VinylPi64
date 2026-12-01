/* One shared tooltip keeps help outside clipped accordion panels. */
document.addEventListener("DOMContentLoaded", () => {
    const buttons = document.querySelectorAll("button[data-setting-help]");
    if (!buttons.length) return;

    const tooltip = document.createElement("div");
    tooltip.id = "settings-help-tooltip";
    tooltip.className = "settings-help-tooltip";
    tooltip.setAttribute("role", "tooltip");
    tooltip.hidden = true;
    document.body.append(tooltip);

    let active = null;
    let pinned = false;
    let closeTimer;

    function close() {
        clearTimeout(closeTimer);
        if (active) {
            active.removeAttribute("aria-describedby");
            active.setAttribute("aria-expanded", "false");
        }
        active = null;
        pinned = false;
        tooltip.hidden = true;
    }

    function position() {
        if (!active || tooltip.hidden) return;
        const rect = active.getBoundingClientRect();
        const width = document.documentElement.clientWidth;
        const height = document.documentElement.clientHeight;
        if (!active.getClientRects().length || rect.bottom < 0 || rect.top > height) {
            close();
            return;
        }
        const gap = 7;
        const margin = 12;
        const left = Math.max(margin, Math.min(rect.left, width - tooltip.offsetWidth - margin));
        const below = rect.bottom + gap;
        const top = below + tooltip.offsetHeight <= height - margin
            ? below : Math.max(margin, rect.top - tooltip.offsetHeight - gap);
        tooltip.style.left = `${left}px`;
        tooltip.style.top = `${top}px`;
    }

    function show(button, pin = false) {
        clearTimeout(closeTimer);
        if (active !== button) {
            close();
            active = button;
            tooltip.textContent = button.dataset.settingHelp;
            button.setAttribute("aria-describedby", tooltip.id);
        }
        pinned ||= pin;
        button.setAttribute("aria-expanded", String(pinned));
        tooltip.hidden = false;
        position();
    }

    function scheduleClose() {
        clearTimeout(closeTimer);
        if (!pinned) closeTimer = setTimeout(() => {
            if (!pinned && document.activeElement !== active) close();
        }, 160);
    }

    buttons.forEach(button => {
        button.setAttribute("aria-expanded", "false");
        button.addEventListener("pointerenter", event => {
            if (event.pointerType === "mouse" && !pinned) show(button);
        });
        button.addEventListener("pointerleave", () => {
            if (active === button) scheduleClose();
        });
        button.addEventListener("focus", () => show(button));
        button.addEventListener("blur", () => {
            if (active === button) close();
        });
        button.addEventListener("click", () => {
            if (active === button && pinned) close();
            else show(button, true);
        });
    });
    tooltip.addEventListener("pointerenter", () => clearTimeout(closeTimer));
    tooltip.addEventListener("pointerleave", scheduleClose);
    document.addEventListener("pointerdown", event => {
        if (active && !active.contains(event.target) && !tooltip.contains(event.target)) close();
    });
    document.addEventListener("keydown", event => {
        if (event.key === "Escape" && active) close();
    });
    window.addEventListener("resize", position);
    window.addEventListener("scroll", position, true);
});
