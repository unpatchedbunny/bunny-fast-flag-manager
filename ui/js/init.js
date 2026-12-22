// Bunny Fast Flag Manager UI: Loading screen and app initialisation (bridgeready).
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// === Loading Screen Logic ===
function updateLoadingScreen(percent, text, subtext) {
    const bar = document.getElementById("loading-bar");
    const txt = document.getElementById("loading-text");
    const sub = document.getElementById("loading-subtext");
    if (bar) bar.style.width = percent + "%";
    for (const [el, value] of [[txt, text], [sub, subtext]]) {
        if (!el || el.textContent === value) continue;
        el.textContent = value;
        if (typeof uxSwapIn === "function") uxSwapIn(el); // new caption eases in
    }
}

function hideLoadingScreen() {
    const screen = document.getElementById("loading-screen");
    const root = document.getElementById("app-root");
    if (!screen) return;

    // Fade in the app (ux-revealed: it settles into place, css/motion.css)
    if (root) {
        root.style.opacity = "1";
        root.classList.add("ux-revealed");
    }

    // Fade out the loader
    screen.style.opacity = "0";
    screen.style.transition =
        "opacity 0.8s ease-in-out, visibility 0.8s";
    screen.style.visibility = "hidden";

    setTimeout(() => screen.remove(), 800);
    if (typeof loadInitialFlags === "function") {
        loadInitialFlags();
    }
}

// === Init ===
// Let mouse side buttons (X1/X2 = back/forward) and middle-click
// pass through to the OS / mouse driver instead of being consumed
// by the embedded browser for navigation. Without this, side-button
// macros (e.g. media skip) don't fire while Bunny Fast Flag Manager is focused. We only
// cancel the browser's default action — events still reach our own
// listeners (e.g. the kill-switch bind capture).
(function suppressBrowserMouseNav() {
    const sideButtons = new Set([1, 3, 4]); // middle, X1, X2
    const cancel = (e) => {
        if (sideButtons.has(e.button)) e.preventDefault();
    };
    window.addEventListener("mousedown", cancel, true);
    window.addEventListener("mouseup", cancel, true);
    window.addEventListener("auxclick", cancel, true);
})();

// Window-drag shield: native -webkit-app-region drag breaks if an ad
// iframe/overlay swallows the pointer-up mid-drag — the window then
// "sticks" to the cursor. On title-bar mousedown we lay a transparent
// full-window drag region on top so the release always lands on a
// drag surface, then remove it. Multiple removal triggers ensure it
// can never get stuck.
(function setupWindowDragShield() {
    let shield = null;
    function removeShield() {
        if (shield) {
            shield.remove();
            shield = null;
        }
    }
    function onTitlebarDown(e) {
        if (e.button !== 0) return;
        if (e.target.closest && (
            e.target.closest(".titlebar-controls") ||
            e.target.closest(".vc-actionable") ||
            e.target.closest(".flags-off-chip")
        )) return; // let min/max/close, the version pill and Flags off work
        if (shield) return;
        shield = document.createElement("div");
        shield.style.cssText =
            "position:fixed;inset:0;z-index:2147483647;background:transparent;-webkit-app-region:drag;";
        shield.addEventListener("mouseup", removeShield);
        document.body.appendChild(shield);
    }
    function attach() {
        const tb = document.querySelector(".titlebar");
        if (tb) tb.addEventListener("mousedown", onTitlebarDown);
        // Safety nets so the shield can never linger and block clicks.
        window.addEventListener("mouseup", removeShield, true);
        window.addEventListener("blur", removeShield);
        window.addEventListener(
            "mousemove",
            (e) => {
                if (e.buttons === 0) removeShield();
            },
            true,
        );
    }
    if (document.readyState === "loading")
        document.addEventListener("DOMContentLoaded", attach);
    else attach();
})();

window.addEventListener("bridgeready", async function () {
    const startTime = Date.now();
    const minTotalTime = 1150; // 1.15 seconds as requested
    isReady = true;
    try {
        if (window.studioBridge && window.studioBridge.api &&
            window.studioBridge.api.get_content_filter) {
            window.studioBridge.api.get_content_filter();
        }
    } catch (e) {}

    async function runStage(
        percent,
        title,
        subtext,
        minMs,
        taskFn,
    ) {
        updateLoadingScreen(percent, title, subtext);
        const stageStart = Date.now();
        if (taskFn) {
            try {
                await taskFn();
            } catch (e) {
                console.error(`Error in ${title}:`, e);
            }
        }
        const elapsed = Date.now() - stageStart;
        if (elapsed < minMs) {
            await new Promise((r) =>
                setTimeout(r, minMs - elapsed),
            );
        }
    }

    // Sequence the stages with distributed minimum times totaling ~1.15s
    await runStage(
        20,
        "Loading Settings",
        "Fetching user preferences...",
        150,
        loadSettings,
    );

    await runStage(
        40,
        "Scanning Roblox",
        "Checking active processes...",
        300,
        async () => {
            await refreshConfig();
            await updateStatus();
        },
    );

    await runStage(
        60,
        "Indexing Flags",
        "Processing FastFlag database...",
        250,
        loadInitialFlags,
    );

    await runStage(
        80,
        "Syncing Presets",
        "Preparing saved configurations...",
        200,
        loadPresets,
    );

    await runStage(
        100,
        "Ready",
        "System deployment complete.",
        250,
    );

    // Initialize Layout
    initResizers();

    // First start: what Bunny Fast Flag Manager changes, and the account risk.
    if (typeof showRiskNotice === "function") showRiskNotice(false);

    // Start checking for updates in the background

    // Setup shared listeners. keydown (not keypress): the Enter that
    // moved focus into the value box from a flag row must not also save.
    const onEnter = (fn) => (e) => {
        if (e.key !== "Enter" || e.isComposing || e.repeat) return;
        if (e.ctrlKey || e.altKey || e.metaKey) return; // Ctrl+Enter = Apply
        e.preventDefault();
        fn();
    };
    ["edit-value", "edit-value-bool"].forEach((id) => {
        const el = document.getElementById(id);
        if (el) el.addEventListener("keydown", onEnter(() => saveFlag()));
    });
    ["add-value", "add-value-bool"].forEach((id) => {
        const el = document.getElementById(id);
        if (el) el.addEventListener("keydown", onEnter(() => addFlag()));
    });

    // Fetch the bindable key list once, before the first capture needs it.
    if (typeof getSupportedBindKeys === "function") getSupportedBindKeys();

    // SortableJS init
    new Sortable(document.getElementById("config-list"), {
        animation: 150,
        handle: ".config-item",
        filter: ".config-empty, .unavailable-group, .config-no-match",
        preventOnFilter: false,
        onEnd: function (evt) {
            if (evt && evt.oldIndex === evt.newIndex) return; // dropped in place
            if (currentSortMode !== "custom") {
                // A manual order only sticks in Custom mode: switch the
                // saved mode too, or the next refresh re-sorts the list.
                currentSortMode = "custom";
                document.getElementById("config-sort").value =
                    "custom";
                Promise.resolve(studioBridge.api.set_sort_mode("custom")).catch((e) =>
                    console.error("set_sort_mode failed", e),
                );
            }
            const itemEls = document.querySelectorAll(
                "#config-list .config-item",
            );
            const newOrder = Array.from(itemEls)
                .map((el) => el.getAttribute("data-fname"))
                .filter((x) => x);
            Promise.resolve(studioBridge.api.reorder_flags(newOrder)).catch((e) => {
                console.error(e);
                showToast("Could not save the new order: " + errText(e), { type: "error" });
                refreshConfig();
            });
        },
    });

    // Kick these once at boot so the first paint has real data
    // instead of an empty console + stale status for the first
    // 800-2000 ms after the loading screen dismisses.
    setInterval(updateStatus, 2000);
    updateStatus();
    setInterval(pollLogs, 800);
    pollLogs();
    // Version card: first call at boot for immediate paint, then
    // poll every 10 s. Was 1 s — that flooded Roblox's CDN once
    // per second and made every transient CDN blip fire the
    // "Could not resolve latest production Roblox version" log
    // dozens of times in a row. Backend now caches for 5 min on
    // success / 30 s on failure and rate-limits the warning.
    checkVersionStatus();
    setInterval(checkVersionStatus, 10000);


    // Final check to ensure we met the total minimum time
    const totalElapsed = Date.now() - startTime;
    const remaining = Math.max(0, minTotalTime - totalElapsed);
    setTimeout(hideLoadingScreen, remaining);

});

let currentSortMode = "custom";
function changeSortMode(mode) {
    currentSortMode = mode;
    if (window.studioBridge && studioBridge.api) {
        Promise.resolve(studioBridge.api.set_sort_mode(mode)).catch((e) => {
            console.error(e);
            showToast("Sort order not saved: " + errText(e), { type: "error" });
        });
    }
    refreshConfig();
}
