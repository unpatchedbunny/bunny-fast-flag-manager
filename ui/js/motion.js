// Bunny Fast Flag Manager UI: motion helpers. Sliding tab underline, exit animations for
// dialogs and menus, easing for the collapsible panes and the toast stack,
// the Light Mode reveal and the Apply pulse. The styles live in css/motion.css.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.
// Everything here is cosmetic: callers check `typeof fn === "function"`,
// failures are swallowed, and nothing animates when Windows asks for
// reduced motion (Settings > Accessibility > Visual effects).

const UX_EASE_OUT = "cubic-bezier(0.16, 1, 0.3, 1)";
const UX_EASE_IN = "cubic-bezier(0.4, 0, 1, 1)";
const _uxReducedQuery = window.matchMedia
    ? window.matchMedia("(prefers-reduced-motion: reduce)")
    : null;

function uxReducedMotion() {
    return !!(_uxReducedQuery && _uxReducedQuery.matches);
}

function uxCanAnimate(el) {
    return !!(el && typeof el.animate === "function" && !uxReducedMotion());
}

// ===== Exit animations that never delay the real hide =====
// Close functions hide a dialog or menu at once, and other code relies on
// that straight away (focus goes back, "is it open?" checks, a confirm that
// reopens immediately). So the element itself is never kept on screen:
// an inert copy is laid exactly over it and faded out instead.
// Call right before hiding. kind: "dialog" (backdrop + card) | "menu".
const UX_GHOST_MAX_NODES = 2000;

function uxGhostOut(el, kind) {
    try {
        if (!uxCanAnimate(el) || !el.isConnected) return;
        const cs = getComputedStyle(el);
        if (cs.display === "none" || cs.visibility === "hidden" || cs.opacity === "0") return;
        // A very long list (big preset preview) would cost a frame to copy: just hide.
        if (el.getElementsByTagName("*").length > UX_GHOST_MAX_NODES) return;

        const ghost = el.cloneNode(true);
        // Scroll offsets aren't cloned: note them while both trees still match.
        const from = el.querySelectorAll("*");
        const to = ghost.querySelectorAll("*");
        const scrolled = [];
        if (el.scrollTop || el.scrollLeft) scrolled.push([ghost, el.scrollTop, el.scrollLeft]);
        for (let i = 0; i < from.length; i++) {
            if (from[i].scrollTop || from[i].scrollLeft)
                scrolled.push([to[i], from[i].scrollTop, from[i].scrollLeft]);
        }
        // The copy must never join a radio group (a checked copy would
        // uncheck the real button) and must never load anything.
        ghost.querySelectorAll("[name]").forEach((n) => n.removeAttribute("name"));
        ghost.querySelectorAll("iframe, video, audio, object, embed").forEach((n) => n.remove());
        ghost.classList.add("ux-ghost");
        ghost.setAttribute("aria-hidden", "true");
        ghost.inert = true;
        // Right after the original: same stacking context and look, and
        // getElementById() keeps returning the original (first in the tree).
        el.after(ghost);
        for (const [node, top, left] of scrolled) {
            node.scrollTop = top;
            node.scrollLeft = left;
        }

        let anim;
        if (kind === "menu") {
            anim = ghost.animate(
                [
                    { opacity: 1, transform: "none" },
                    { opacity: 0, transform: "scale(0.97)" },
                ],
                { duration: 120, easing: UX_EASE_IN, fill: "forwards" },
            );
        } else {
            const timing = { duration: 160, easing: UX_EASE_IN, fill: "forwards" };
            anim = ghost.animate([{ opacity: 1 }, { opacity: 0 }], timing);
            const card = ghost.querySelector('[role="dialog"], [role="alertdialog"]');
            if (card) {
                card.animate(
                    [{ transform: "none" }, { transform: "translateY(6px) scale(0.98)" }],
                    timing,
                );
            }
            // Shown again at once (one confirm replaced by the next): its
            // backdrop never left, so a second one would dim the screen
            // twice. Keep only the old card, fading over the new one.
            // (Before the first paint of the fade.)
            requestAnimationFrame(() => {
                try {
                    if (ghost.isConnected && el.isConnected && el.getClientRects().length &&
                        !el.getAnimations().length) {
                        ghost.style.background = "transparent";
                        ghost.style.backdropFilter = "none";
                    }
                } catch (_) {}
            });
        }
        const remove = () => ghost.remove();
        anim.finished.then(remove, remove);
        setTimeout(remove, 600); // never outlive a stalled animation
    } catch (_) {}
}

// ===== Menus grow out of the point that opened them =====
// x, y: that point relative to the menu's top-left corner.
// Called by each open, once the menu is placed.
function uxMenuOrigin(el, x, y) {
    if (!el) return;
    const ox = Math.max(0, Math.min(el.offsetWidth, Number(x) || 0));
    const oy = Math.max(0, Math.min(el.offsetHeight, Number(y) || 0));
    el.style.setProperty("--ux-origin", ox + "px " + oy + "px");
    _uxReplayEntrance(el);
}

// A menu closed and reopened in the same frame (right-click on another row)
// keeps its finished entrance, so it would just jump: start it over.
// getAnimations() flushes styles, so a fresh open already shows a running one.
function _uxReplayEntrance(el) {
    try {
        if (uxReducedMotion() || typeof el.getAnimations !== "function") return;
        if (el.getAnimations().length) return;
        if (getComputedStyle(el).animationName === "none") return;
        el.style.animation = "none";
        void el.offsetWidth;
        el.style.animation = "";
    } catch (_) {}
}

// ===== Tab underline =====
// One bar slides to the active tab (it replaces each tab's own border).
let _uxInk = null;

function uxTabInk(instant) {
    const bar = document.querySelector(".tab-bar");
    if (!bar) return;
    if (!_uxInk || !_uxInk.isConnected) {
        _uxInk = document.createElement("span");
        _uxInk.className = "ux-tab-ink";
        _uxInk.setAttribute("aria-hidden", "true");
        bar.appendChild(_uxInk);
        bar.classList.add("ux-has-ink");
        instant = true;
    }
    const tab = bar.querySelector(".tab-btn.active");
    if (!tab || !tab.offsetWidth) {
        _uxInk.style.opacity = "0";
        return;
    }
    const place = () => {
        _uxInk.style.width = tab.offsetWidth + "px";
        _uxInk.style.transform = "translateX(" + tab.offsetLeft + "px)";
        _uxInk.style.opacity = "1";
    };
    if (instant || uxReducedMotion()) {
        _uxInk.style.transition = "none";
        place();
        void _uxInk.offsetWidth; // commit the jump before transitions return
        _uxInk.style.transition = "";
    } else {
        place();
    }
}

// Called by switchTab() once the new tab is showing.
function uxAfterTabSwitch(tab, prevTab) {
    try {
        uxTabInk(false);
        if (tab === "presets" && prevTab !== "presets")
            uxStaggerOnce(document.getElementById("presets-grid"), 1200);
    } catch (_) {}
}

// Let a list's items cascade in once (css: .ux-stagger), then drop the class
// so a later rebuild of the same list doesn't replay the entrance.
function uxStaggerOnce(el, ms) {
    if (!el || uxReducedMotion()) return;
    clearTimeout(el._uxStaggerTimer);
    el.classList.add("ux-stagger");
    el._uxStaggerTimer = setTimeout(() => el.classList.remove("ux-stagger"), ms || 1200);
}

// ===== Collapsible panes (sidebar) =====
// Call right before toggling .collapsed: width/height ease for this one
// change only, so dragging a splitter stays 1:1 with the pointer.
function uxBeginLayoutAnim(el) {
    if (!el || uxReducedMotion()) return;
    if (el._uxLayoutDone) el._uxLayoutDone();
    el.classList.add("ux-layout-anim");
    let timer = 0;
    const done = (e) => {
        if (e && (e.target !== el || (e.propertyName !== "width" && e.propertyName !== "height")))
            return;
        el.removeEventListener("transitionend", done);
        el.removeEventListener("transitioncancel", done);
        clearTimeout(timer);
        el._uxLayoutDone = null;
        el.classList.remove("ux-layout-anim");
    };
    el._uxLayoutDone = done;
    el.addEventListener("transitionend", done);
    el.addEventListener("transitioncancel", done);
    timer = setTimeout(done, 700);
}

// ===== Toast stack =====
// A toast grows its height in from zero and folds it away on dismiss, so the
// others slide instead of jumping. The negative top margin cancels the
// stack's gap while the toast has no height.
function _uxStackFrames(el) {
    const cs = getComputedStyle(el);
    const host = el.parentElement;
    const gap = host ? parseFloat(getComputedStyle(host).rowGap) || 0 : 0;
    return [
        {
            height: "0px",
            paddingTop: "0px",
            paddingBottom: "0px",
            borderTopWidth: "0px",
            borderBottomWidth: "0px",
            marginTop: -gap + "px",
        },
        {
            height: el.offsetHeight + "px",
            paddingTop: cs.paddingTop,
            paddingBottom: cs.paddingBottom,
            borderTopWidth: cs.borderTopWidth,
            borderBottomWidth: cs.borderBottomWidth,
            marginTop: cs.marginTop,
        },
    ];
}

function uxGrowIn(el) {
    if (!uxCanAnimate(el) || !el.offsetHeight) return;
    try {
        const frames = _uxStackFrames(el);
        el.style.overflow = "hidden";
        const end = () => {
            el.style.overflow = "";
        };
        el.animate(frames, { duration: 260, easing: UX_EASE_OUT }).finished.then(end, end);
    } catch (_) {}
}

// Returns how long the fold takes (ms), 0 when nothing animates.
function uxFoldAway(el) {
    if (!uxCanAnimate(el) || !el.offsetHeight) return 0;
    try {
        const frames = _uxStackFrames(el).reverse();
        el.style.overflow = "hidden";
        el.animate(frames, { duration: 220, easing: UX_EASE_IN, fill: "forwards" });
        return 220;
    } catch (_) {
        return 0;
    }
}

// ===== Light Mode switch =====
// The new palette spreads in a circle from the toggle. apply() makes the
// change; it always runs, animated or not.
let _uxThemeSwaps = 0;

function uxThemeSwap(apply, originEl) {
    const root = document.documentElement;
    if (uxReducedMotion() || typeof document.startViewTransition !== "function" ||
        typeof root.animate !== "function") {
        apply();
        return;
    }
    let x = window.innerWidth / 2;
    let y = window.innerHeight / 2;
    const r = originEl && originEl.getBoundingClientRect ? originEl.getBoundingClientRect() : null;
    if (r && (r.width || r.height)) {
        x = r.left + r.width / 2;
        y = r.top + r.height / 2;
    }
    const radius = Math.hypot(
        Math.max(x, window.innerWidth - x),
        Math.max(y, window.innerHeight - y),
    );
    let vt;
    try {
        root.classList.add("ux-theme-swap");
        vt = document.startViewTransition(apply);
    } catch (_) {
        if (!_uxThemeSwaps) root.classList.remove("ux-theme-swap");
        apply();
        return;
    }
    _uxThemeSwaps++;
    vt.ready
        .then(() => {
            root.animate(
                {
                    clipPath: [
                        `circle(0px at ${x}px ${y}px)`,
                        `circle(${radius}px at ${x}px ${y}px)`,
                    ],
                },
                {
                    duration: 520,
                    easing: "cubic-bezier(0.4, 0, 0.2, 1)",
                    pseudoElement: "::view-transition-new(root)",
                },
            );
        })
        .catch(() => {});
    const done = () => {
        // A second switch mid-reveal still wants the class until it ends too.
        if (--_uxThemeSwaps <= 0) {
            _uxThemeSwaps = 0;
            root.classList.remove("ux-theme-swap");
        }
    };
    vt.finished.then(done, done);
}

// ===== Apply Flags landed =====
// A ring around the button. Skipped while it isn't on screen (the same sound
// hook also previews the volume from Settings).
function uxPulseApplied() {
    const btn = document.getElementById("inject-btn");
    if (!btn || btn.offsetParent === null || uxReducedMotion()) return;
    btn.classList.remove("ux-applied");
    void btn.offsetWidth; // restart the animation on back-to-back applies
    btn.classList.add("ux-applied");
    clearTimeout(btn._uxAppliedTimer);
    btn._uxAppliedTimer = setTimeout(() => btn.classList.remove("ux-applied"), 900);
}

// ===== Small text change (loading screen captions) =====
function uxSwapIn(el) {
    if (!uxCanAnimate(el)) return;
    try {
        el.animate(
            [
                { opacity: 0, transform: "translateY(4px)" },
                { opacity: 1, transform: "none" },
            ],
            { duration: 260, easing: UX_EASE_OUT },
        );
    } catch (_) {}
}

// ===== Wiring =====
(function uxMotionInit() {
    const start = () => {
        uxTabInk(true);
        // Keep the underline under the tab when a window-width step resizes the tabs.
        // border-box: those steps change only the padding (css/responsive.css).
        if (typeof ResizeObserver === "function") {
            const ro = new ResizeObserver(() => uxTabInk(true));
            document.querySelectorAll(".tab-bar .tab-btn").forEach((b) => ro.observe(b, { box: "border-box" }));
        }
        // A console line fades in once; drop its marker afterwards so showing
        // the console again (tab switch, expand) doesn't replay every line.
        const out = document.getElementById("console-output");
        if (out) {
            out.addEventListener("animationend", (e) => {
                if (e.animationName === "ux-log-in" && e.target.classList)
                    e.target.classList.remove("log-new");
            });
        }
    };
    if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start);
    else start();
})();
