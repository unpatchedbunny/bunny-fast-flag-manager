// Bunny Fast Flag Manager UI: Settings load/save and the flag-enforcement toggle.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// === Settings ===

// Settings › "Reset flags to": what every reset puts back ("server" or
// "original"). Read by the Editor's and Browser's Reset entries.
let flagResetTarget = "server";

async function setResetTarget(val) {
    flagResetTarget = val === "original" ? "original" : "server";
    try {
        await studioBridge.api.set_reset_target(flagResetTarget);
    } catch (e) {
        console.error(e);
        showToast("Could not save the reset target: " + errText(e), { type: "error" });
    }
}

// Generic on/off preference stored through save_setting (returns a bool).
// A refused or failed save snaps the toggle back and says so.
async function setBoolSetting(key, val, inputEl) {
    const want = !!val;
    if (inputEl) inputEl.disabled = true;
    let ok = false;
    let why = "";
    try {
        ok = (await studioBridge.api.save_setting(key, want)) !== false;
    } catch (e) {
        console.error(e);
        why = errText(e);
    } finally {
        if (inputEl) inputEl.disabled = false;
    }
    if (!ok) {
        if (inputEl) inputEl.checked = !want;
        showToast("Setting not saved" + (why ? ": " + why : "."), { type: "error" });
    }
    return ok;
}

async function setTooltipsSetting(on, inputEl) {
    if (typeof setTooltipsEnabled === "function") setTooltipsEnabled(on);
    const ok = await setBoolSetting("tooltips_enabled", on, inputEl);
    if (!ok && typeof setTooltipsEnabled === "function") setTooltipsEnabled(!on);
}

async function loadSettings() {
    try {
        const s = await studioBridge.api.get_settings();
        document.getElementById("auto-apply-toggle").checked =
            s.auto_apply;
        document.getElementById("settings-auto-apply").checked =
            s.auto_apply;

        // First-run notice (js/updates.js).
        if (typeof riskNoticeAccepted !== "undefined")
            riskNoticeAccepted = !!s.risk_notice_accepted;

        // Hover tooltips (js/tooltip.js), off by default.
        const tipsOn = !!s.tooltips_enabled;
        if (typeof setTooltipsEnabled === "function") setTooltipsEnabled(tipsOn);
        const tipsToggle = document.getElementById("settings-tooltips");
        if (tipsToggle) tipsToggle.checked = tipsOn;

        // Apply sound (A3) on/off + volume.
        if (typeof s.apply_sound_enabled !== "undefined") {
            applySoundEnabled = !!s.apply_sound_enabled;
            const ast = document.getElementById(
                "settings-apply-sound",
            );
            if (ast) ast.checked = applySoundEnabled;
            const avr = document.getElementById(
                "apply-sound-volume-row",
            );
            if (avr)
                avr.style.display = applySoundEnabled
                    ? "flex"
                    : "none";
        }
        // Automatic Launch (B1): reflect the saved opt-in state.
        if (typeof s.auto_launch_enabled !== "undefined") {
            const alt = document.getElementById(
                "settings-auto-launch",
            );
            if (alt) alt.checked = !!s.auto_launch_enabled;
        }
        if (typeof s.apply_sound_volume !== "undefined") {
            const av = Math.max(
                0,
                Math.min(parseInt(s.apply_sound_volume) || 0, 100),
            );
            applySoundVolume = av;
            const asl = document.getElementById(
                "settings-apply-sound-volume",
            );
            if (asl) asl.value = av;
            const alb = document.getElementById(
                "apply-sound-volume-val",
            );
            if (alb) alb.textContent = av;
        }
        fpsLive = s.fps_live === true;
        fpsFile = s.fps_file !== false;
        const fpsLiveToggle = document.getElementById("settings-fps-unlocker");
        if (fpsLiveToggle) fpsLiveToggle.checked = fpsLive;
        const fpsFileToggle = document.getElementById("settings-fps-file");
        if (fpsFileToggle) fpsFileToggle.checked = fpsFile;
        if (typeof s.fps_cap !== "undefined" && typeof syncFpsCapUI === "function") {
            const cap = parseInt(s.fps_cap, 10);
            if (Number.isFinite(cap)) fpsCapValue = cap;
            syncFpsCapUI();
        }
        const fpsBackground = document.getElementById("settings-fps-background");
        if (fpsBackground) {
            fpsBackground.checked = s.fps_background === true;
            fpsBackgroundCap = s.fps_background_cap || 30;
            syncFpsBackgroundUI();
        }

        const isLight = s.theme === "light";
        document.getElementById("settings-theme").checked = isLight;
        // Backend is authoritative — toggle (not just add) so a stale
        // early-applied light class from the loading screen is undone.
        document.body.classList.toggle("light-theme", isLight);
        try {
            localStorage.setItem("ffm_light", isLight ? "1" : "0");
        } catch (e) {}
        // Other settings

        const autoClearJsonToggle = document.getElementById(
            "settings-auto-clear-json",
        );
        if (autoClearJsonToggle)
            autoClearJsonToggle.checked =
                s.auto_clear_json !== false;

        // Both default to on when the backend doesn't send them.
        const focusOnly = document.getElementById("settings-hotkeys-focus-only");
        if (focusOnly) focusOnly.checked = s.hotkeys_focus_only !== false;
        const waitServer = document.getElementById("settings-wait-server");
        if (waitServer) waitServer.checked = s.wait_for_server_settings !== false;
        // Off unless the backend says it is on.
        const earlyWrite = document.getElementById("settings-early-write");
        if (earlyWrite) earlyWrite.checked = s.early_write === true;
        if (typeof uxSetShortcuts === "function") uxSetShortcuts(s.shortcuts || {});

        flagResetTarget = s.reset_target === "original" ? "original" : "server";
        const resetSel = document.getElementById("settings-reset-target");
        if (resetSel) resetSel.value = flagResetTarget;

        const closeTray = document.getElementById(
            "settings-close-tray",
        );
        if (closeTray) closeTray.checked = s.close_to_tray || false;
        const limitSlider = document.getElementById(
            "settings-history-limit",
        );
        if (limitSlider && s.history_limit !== undefined) {
            // 0 => Off; otherwise clamp into the 1..100 range.
            const stored = s.history_limit;
            const val =
                stored <= 0 ? 0 : Math.min(100, stored);
            limitSlider.value = val;
            updateHistoryLimitUI(val);
        }

        const enfSelect = document.getElementById(
            "settings-enforcement-mode",
        );
        if (enfSelect && s.enforcement_mode) {
            enfSelect.value = s.enforcement_mode;
        }


        // Scheduled Apply (B2)
        const schedSlider = document.getElementById(
            "settings-sched-apply",
        );
        if (
            schedSlider &&
            s.scheduled_apply_delay !== undefined
        ) {
            const sv = Math.max(
                0,
                Math.min(parseInt(s.scheduled_apply_delay) || 0, 60),
            );
            schedSlider.value = sv;
            updateSchedApplyUI(sv);
        }

        if (s.sort_mode) {
            currentSortMode = s.sort_mode;
            document.getElementById("config-sort").value =
                s.sort_mode;
        }

        // Load Layout from settings
        loadLayout(s);

        // Reflect kill-switch state (toggle, hotkey label, banner)
        if (typeof refreshKillswitchUI === "function")
            refreshKillswitchUI();

    } catch (e) {
        console.error(e);
        showToast("Could not load settings: " + errText(e), { type: "error" });
    }
}

// === Flag enforcement toggle ===
let _ksBinding = false;
// Reentrancy guard for both toggle entry points (pill + Settings
// switch). A rapid double-click used to fire two back-to-back
// disable/restore calls; the second one's `apply_flags_hybrid`
// would enter a race with the first's revert loop over the shared
// RobloxManager handle and the mem-lock, leaving stale "Scheduling
// lock for N flag address(es)..." messages with no follow-up.
let _ksBusy = false;

async function refreshKillswitchUI() {
    try {
        const st = await studioBridge.api.get_killswitch_state();
        const active = !!(st && st.active);
        const bind = (st && st.bind) || "";

        // Both switches read "Flags on": checked = flags apply = not paused.
        const toggle =
            document.getElementById("settings-killswitch");
        if (toggle) toggle.checked = !active;

        const bindBtn =
            document.getElementById("killswitch-bind-btn");
        if (bindBtn && !_ksBinding) {
            bindBtn.textContent = bind ? prettyBind(bind) : "Set Key";
            bindBtn.title = bind ? "Click to change" : "Click, then press a key";
        }
        const rm = document.getElementById(
            "killswitch-bind-remove",
        );
        if (rm) rm.style.display = bind ? "inline-flex" : "none";

        // Flags off: a small red status chip in the title bar.
        const offChip = document.getElementById("flags-off-chip");
        if (offChip) offChip.hidden = !active;
        document.body.classList.toggle("killswitch-on", active);

        // Editor action bar: the Flags on switch and its hotkey chip.
        const flagsOn = !active;
        const sw = document.getElementById("flags-on-toggle");
        if (sw) sw.checked = flagsOn;
        const lbl = document.getElementById("flags-on-label");
        if (lbl) {
            lbl.textContent = flagsOn ? "Flags on" : "Flags off";
            lbl.classList.toggle("is-off", !flagsOn);
        }
        const chip = document.getElementById("flags-hotkey-chip");
        if (chip) {
            chip.textContent = bind ? prettyBind(bind) : "Set key";
            chip.classList.toggle("is-empty", !bind);
            chip.title = "Flags on/off hotkey";
        }
    } catch (e) {
        console.error(e);
    }
}

async function toggleKillswitchSetting(checked) {
    if (_ksBusy) {
        // Snap the toggle back so it doesn't visually lie about state.
        refreshKillswitchUI();
        return;
    }
    _ksBusy = true;
    _setKsBusyUI(true);
    try {
        if (checked) await studioBridge.api.disable_all_flags();
        else await studioBridge.api.restore_flags();
    } catch (e) {
        console.error(e);
        showToast("Could not " + (checked ? "pause" : "resume") + " flags: " + errText(e), { type: "error" });
    } finally {
        _ksBusy = false;
        _setKsBusyUI(false);
        refreshKillswitchUI();
    }
}

// Pill / Settings-toggle busy-state visual: greys the pill and the
// Settings-panel toggle while a click is in flight so the user gets
// a clear "we heard you, working on it" cue. Reverts on completion.
function _setKsBusyUI(busy) {
    const sw = document.getElementById("flags-on-toggle");
    if (sw) sw.disabled = busy;
    const swl = document.getElementById("flags-on-switch");
    if (swl) swl.classList.toggle("busy", busy);
    const toggle = document.getElementById("settings-killswitch");
    if (toggle) toggle.disabled = busy;
}

// Editor hotkey chip: open Settings > Flags at the Flags on/off hotkey.
function openFlagsHotkeySetting() {
    if (typeof switchTab === "function") switchTab("settings");
    if (typeof showSettingsCat === "function") showSettingsCat("flags");
    setTimeout(() => {
        const btn = document.getElementById("killswitch-bind-btn");
        if (!btn) return;
        btn.scrollIntoView({ block: "center", behavior: "smooth" });
        const row = btn.closest(".settings-row");
        if (row) {
            row.classList.remove("flash-highlight");
            void row.offsetWidth;
            row.classList.add("flash-highlight");
        }
        btn.focus({ preventScroll: true });
    }, 120);
}

// Flips killswitch_active (flags off <-> on) from code that has no switch
// state of its own: reverts every applied flag on off, re-applies on on.
async function toggleFlagEnforcement() {
    if (_ksBusy) return; // second click while first is in flight → drop
    _ksBusy = true;
    _setKsBusyUI(true);
    let active = false;
    try {
        const st = await studioBridge.api.get_killswitch_state();
        active = !!(st && st.active);
    } catch (e) {}
    try {
        if (active) await studioBridge.api.restore_flags();
        else await studioBridge.api.disable_all_flags();
    } catch (e) {
        console.error(e);
        showToast("Could not " + (active ? "resume" : "pause") + " flags: " + errText(e), { type: "error" });
    } finally {
        _ksBusy = false;
        _setKsBusyUI(false);
        refreshKillswitchUI();
    }
}

// Kill-switch hotkey capture: keyboard only (with Ctrl/Shift/Alt), so the
// click that opens the picker can never become the bind. Esc, a click
// anywhere, switching tabs, leaving the window or 10 s idle all cancel —
// and hotkeys are always switched back on afterwards.
function startKillswitchBinding(ev) {
    ev.stopPropagation();
    if (_ksBinding) {
        // Clicking the button again while listening cancels.
        cancelKeyCapture("toggle");
        return;
    }
    const btn = document.getElementById("killswitch-bind-btn");
    _ksBinding = true;
    if (btn) btn.classList.add("listening");
    const done = () => {
        _ksBinding = false;
        if (btn) btn.classList.remove("listening");
    };
    startKeyCapture({
        allowMouse: false,
        owner: btn,
        keepInhibited: () => false,
        onHint: (t) => {
            if (btn) btn.textContent = t;
        },
        onCapture: async (bind) => {
            done();
            if (btn) btn.textContent = prettyBind(bind);
            try {
                const r = await studioBridge.api.set_killswitch_bind(bind);
                if (r && r.ok === false) showToast("Hotkey not saved: " + apiErr(r), { type: "error" });
                else showToast("Toggle-flags hotkey set to " + prettyBind(bind), { type: "success" });
            } catch (err) {
                console.error(err);
                showToast("Hotkey not saved: " + errText(err), { type: "error" });
            }
            refreshKillswitchUI();
        },
        onCancel: (reason) => {
            done();
            if (reason === "timeout") showToast("Hotkey capture timed out.", { type: "info", duration: 2500 });
            refreshKillswitchUI();
        },
    });
}

async function clearKillswitchBinding(ev) {
    ev.stopPropagation();
    cancelKeyCapture("clear");
    try {
        await studioBridge.api.set_killswitch_bind("");
    } catch (e) {
        console.error(e);
        showToast("Could not clear the hotkey: " + errText(e), { type: "error" });
    } finally {
        refreshKillswitchUI();
    }
}

async function setAutoClearJson(val) {
    try {
        await studioBridge.api.set_auto_clear_json(val);
    } catch (e) {
        console.error(e);
        const t = document.getElementById("settings-auto-clear-json");
        if (t) t.checked = !val;
        showToast("Setting not saved: " + errText(e), { type: "error" });
    }
}

async function toggleAutoApply(val) {
    try {
        await studioBridge.api.set_auto_apply(val);
        document.getElementById("auto-apply-toggle").checked = val;
        document.getElementById("settings-auto-apply").checked =
            val;
    } catch (e) {
        console.error(e);
        document.getElementById("auto-apply-toggle").checked = !val;
        document.getElementById("settings-auto-apply").checked = !val;
        showToast("Auto Apply not changed: " + errText(e), { type: "error" });
    }
}

async function toggleTheme(isLight) {
    const apply = () => {
        if (isLight) {
            document.body.classList.add("light-theme");
            document.body.style.background = "var(--bg-base)";
        } else {
            document.body.classList.remove("light-theme");
            document.body.style.background = "";
        }
    };
    // The new palette spreads out from the switch (instant where unsupported).
    if (typeof uxThemeSwap === "function") {
        const sw = document.getElementById("settings-theme");
        uxThemeSwap(apply, sw && sw.closest(".toggle"));
    } else {
        apply();
    }
    // Remember light/dark so the next launch's loading screen can
    // match it before the backend settings load.
    try {
        localStorage.setItem("ffm_light", isLight ? "1" : "0");
    } catch (e) {}

    try {
        await studioBridge.api.set_theme(isLight ? "light" : "dark");
    } catch (e) {
        console.error(e);
        showToast("Theme not saved: " + errText(e), { type: "error" });
    }
}

async function setCloseTray(val) {
    try {
        await studioBridge.api.set_close_to_tray(val);
    } catch (e) {
        console.error(e);
        const t = document.getElementById("settings-close-tray");
        if (t) t.checked = !val;
        showToast("Setting not saved: " + errText(e), { type: "error" });
    }
}

function updateHistoryLimitUI(val) {
    const n = parseInt(val) || 0;
    document.getElementById("history-limit-val").textContent =
        n <= 0 ? "Off" : n;
}

function saveHistoryLimit(val) {
    // 0 = Off (no history saved); 1..100 = keep that many snapshots.
    const n = parseInt(val) || 0;
    Promise.resolve(studioBridge.api.set_history_limit(n)).catch((e) => {
        console.error(e);
        showToast("History limit not saved: " + errText(e), { type: "error" });
    });
}
