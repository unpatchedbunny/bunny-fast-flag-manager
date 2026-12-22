// Bunny Fast Flag Manager UI: Tab switching and Settings categories.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// === Tab Switching ===
function switchTab(tab) {
    const editorView = document.getElementById("editor-view");
    const settingsView = document.getElementById("settings-view");
    const presetsView = document.getElementById("presets-view");
    const browserView = document.getElementById("browser-view");
    const consoleView = document.getElementById("console-view");
    const tabs = document.querySelectorAll(".tab-btn");
    const prevTab = currentTab;
    // A hotkey capture or an open menu never outlives the tab it was on.
    if (typeof cancelKeyCapture === "function") cancelKeyCapture("tab");
    if (typeof uxMenuOpen === "function" && uxMenuOpen()) {
        if (typeof browserCloseCopyMenu === "function") browserCloseCopyMenu();
        if (typeof closeContextMenu === "function") closeContextMenu();
    }
    if (tab !== "browser") browserClose();

    // If we're leaving Settings while the version checker is
    // running, cancel it so it doesn't leave the Refresh button
    // wedged spinning when the user returns.
    const wasOnSettings = currentTab === "settings" &&
        currentSettingsCat === "advanced";
    if (wasOnSettings && tab !== "settings" &&
        typeof rvcCancelActive === "function") {
        rvcCancelActive();
    }

    tabs.forEach((t) => {
        t.classList.remove("active");
        t.removeAttribute("aria-current");
    });

    editorView.style.display = "none";
    settingsView.classList.remove("active");
    presetsView.classList.remove("active");
    if (browserView) browserView.classList.remove("active");
    if (consoleView) consoleView.classList.remove("active");

    if (!["browser", "editor", "presets", "console"].includes(tab)) tab = "settings";
    const tabBtn = document.getElementById(tab + "-tab-btn");
    if (tabBtn) {
        tabBtn.classList.add("active");
        tabBtn.setAttribute("aria-current", "page");
    }

    if (tab === "browser" && browserView) {
        browserView.classList.add("active");
        browserOpen();
    } else if (tab === "editor") {
        editorView.style.display = "flex";
    } else if (tab === "presets") {
        presetsView.classList.add("active");
        loadPresets();
        clearPresetsPing();
    } else if (tab === "console" && consoleView) {
        consoleView.classList.add("active");
        consoleShown();
    } else {
        settingsView.classList.add("active");
        // A5: open Settings on the last-viewed category pill.
        showSettingsCat(currentSettingsCat);
    }

    // A6: the flag-search sidebar is Editor-only.
    currentTab = tab;
    applySidebarForTab(tab);
    // Slide the tab underline; cascade the preset cards in.
    if (typeof uxAfterTabSwitch === "function") uxAfterTabSwitch(tab, prevTab);
}

// A5: pill sub-tabs. Show only the sections/rows tagged with the
// chosen data-cat, set the active pill, and update the sub-title.
const SETTINGS_CAT_TITLES = {
    flags: "Flags",
    performance: "Performance",
    roblox: "Roblox",
    app: "Application",
};
// The Roblox category holds the animated version check.
const SETTINGS_VERSION_CAT = "roblox";
function showSettingsCat(cat) {
    if (cat === "advanced") cat = SETTINGS_VERSION_CAT;   // old name
    if (!SETTINGS_CAT_TITLES[cat]) cat = "flags";
    if (typeof syncAllRanges === "function") syncAllRanges();
    const prevCat = currentSettingsCat;
    currentSettingsCat = cat;
    if (cat === "app" && typeof refreshUpdateStatus === "function") refreshUpdateStatus();
    document
        .querySelectorAll("#settings-pills .settings-pill")
        .forEach((p) =>
            p.classList.toggle("active", p.dataset.cat === cat),
        );
    // Only filter content (tagged sections + the split General
    // rows) — never the pills themselves.
    document
        .querySelectorAll(
            "#settings-view .settings-section[data-cat]," +
                " #settings-view .settings-row[data-cat]",
        )
        .forEach((el) =>
            el.classList.toggle("cat-hidden", el.dataset.cat !== cat),
        );
    const title = document.getElementById("settings-cat-title");
    if (title) title.textContent = SETTINGS_CAT_TITLES[cat];

    // If we're leaving Advanced with a version check in flight,
    // abort it cleanly — otherwise the run continues off-screen
    // (animations, polling) and, if cancelled by any of its own
    // internal !alive checks, would leave the Refresh button
    // wedged in the spinning state next time the user comes back.
    if (prevCat === SETTINGS_VERSION_CAT && cat !== SETTINGS_VERSION_CAT &&
        typeof rvcCancelActive === "function") {
        rvcCancelActive();
    }

    // Coming BACK to Advanced: sanity-reset the version-check
    // card in case a mid-collapse tab-switch left it with a
    // stuck inline height (Chromium pauses Web Animations on
    // display:none subtrees; the cleanup line then never runs).
    // Also cancel any lingering animation still pinned to the
    // card so `.style.height = ""` actually takes effect —
    // fill:forwards effects otherwise keep overriding it.
    if (cat === SETTINGS_VERSION_CAT && prevCat !== SETTINGS_VERSION_CAT) {
        const rvcCard = document.getElementById("rvc-card");
        if (rvcCard) {
            try {
                rvcCard
                    .getAnimations()
                    .forEach((a) => a.cancel());
            } catch (e) {}
            rvcCard.style.height = "";
        }
    }

    // Run the animated Roblox version check the first time the
    // Advanced panel is shown this launch (once per app open).
    // Gate on the studioBridge bridge being live so an early open
    // can't settle on a false "not detected" verdict. The check only looks.
    if (cat === SETTINGS_VERSION_CAT && !rvcRanThisLaunch &&
        typeof rvcRun === "function" && document.getElementById("rvc-card") &&
        window.studioBridge && studioBridge.api) {
        rvcRanThisLaunch = true;
        setTimeout(rvcRun, 150);
    }
}
