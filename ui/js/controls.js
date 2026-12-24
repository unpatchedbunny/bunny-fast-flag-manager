// Bunny Fast Flag Manager UI: Range-slider fill, FPS unlocker and auto-launch toggles.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// ===== Range sliders: paint the filled part of the track =====
function syncRangeFill(el) {
    const min = Number(el.min || 0);
    const max = Number(el.max || 100);
    const pct = max > min ? ((Number(el.value) - min) / (max - min)) * 100 : 0;
    el.style.setProperty("--fill", Math.max(0, Math.min(100, pct)) + "%");
}
function syncAllRanges() {
    document.querySelectorAll('input[type="range"]').forEach(syncRangeFill);
}
document.addEventListener("input", (e) => {
    if (e.target && e.target.matches && e.target.matches('input[type="range"]')) {
        syncRangeFill(e.target);
    }
}, true);
if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", syncAllRanges);
} else {
    syncAllRanges();
}

// ===== FPS Unlocker =====
// The cap can be set in the running game (fpsLive) and in Roblox's settings
// file (fpsFile). While either is on, FPS flags are off (yellow ? + greyed).
let fpsLive = false;
let fpsFile = true;
const fpsCapOn = () => fpsLive || fpsFile;
const FPS_FLAG_RE =
    /(TaskSchedulerTargetFps|TaskSchedulerLimitTargetFpsTo2402)$/;

function isFpsFlag(name) {
    return FPS_FLAG_RE.test(name || "");
}

// 9999 = Unlimited. The row is greyed while nothing uses the cap; the value
// is kept either way.
const FPS_CAP_MIN = 30;
const FPS_CAP_MAX = 9999;
let fpsCapValue = FPS_CAP_MAX;
let fpsCapHold = null;
let fpsCapCommitTimer = null;

function syncFpsCapUI() {
    const input = document.getElementById("settings-fps-cap");
    if (input) {
        if (document.activeElement !== input && !fpsCapHold) input.value = fpsCapValue;
        input.setAttribute("aria-valuenow", String(fpsCapValue));
    }
    document.querySelectorAll("#fps-cap-row .fps-preset").forEach((b) => {
        const on = Number(b.dataset.fps) === fpsCapValue;
        b.classList.toggle("active", on);
        b.setAttribute("aria-pressed", on ? "true" : "false");
    });
    const row = document.getElementById("fps-cap-row");
    if (row) row.classList.toggle("is-disabled", !fpsCapOn());
}

async function setFpsCap(value) {
    let v = Math.round(Number(value));
    if (!Number.isFinite(v)) {
        syncFpsCapUI();   // not a number: put the saved value back
        return;
    }
    v = Math.max(FPS_CAP_MIN, Math.min(FPS_CAP_MAX, v));
    clearTimeout(fpsCapCommitTimer);
    if (v === fpsCapValue) {
        syncFpsCapUI();   // already saved (e.g. blur right after a step)
        return;
    }
    const prev = fpsCapValue;
    fpsCapValue = v;
    syncFpsCapUI();
    if (!hasApi("set_fps_cap")) return;
    try {
        const saved = await studioBridge.api.set_fps_cap(v);
        if (saved == null) throw new Error("not a number");
        fpsCapValue = saved;
        syncFpsCapUI();
        showToast(
            "FPS cap: " + (saved >= FPS_CAP_MAX ? "Unlimited" : saved + " FPS") +
                (fpsFile && !fpsLive ? " (applies when Roblox starts)" : ""),
            { type: "success" },
        );
    } catch (e) {
        fpsCapValue = prev;
        syncFpsCapUI();
        showToast("FPS cap not saved: " + errText(e), { type: "error" });
    }
}

// Stepper: -/+ buttons (hold to repeat, speeding up) and arrow keys move
// the shown number; it is saved once, after the last step.

function fpsCapShown() {
    const input = document.getElementById("settings-fps-cap");
    const v = parseInt(input ? input.value : "", 10);
    return Number.isFinite(v) ? v : fpsCapValue;
}

function fpsCapNudge(delta) {
    const input = document.getElementById("settings-fps-cap");
    if (!input) return;
    const v = Math.max(FPS_CAP_MIN, Math.min(FPS_CAP_MAX, fpsCapShown() + delta));
    input.value = v;
    document.querySelectorAll("#fps-cap-row .fps-preset").forEach((b) =>
        b.classList.toggle("active", Number(b.dataset.fps) === v));
}

function fpsCapCommitSoon(ms) {
    clearTimeout(fpsCapCommitTimer);
    fpsCapCommitTimer = setTimeout(() => {
        if (fpsCapShown() !== fpsCapValue) setFpsCap(fpsCapShown());
    }, ms);
}

function fpsCapHoldStart(ev, dir) {
    if (ev.button !== undefined && ev.button !== 0) return;
    ev.preventDefault();
    const btn = ev.currentTarget;
    let n = 0;
    const tick = () => {
        n += 1;
        fpsCapNudge(dir * (n > 30 ? 25 : n > 12 ? 5 : 1));
    };
    const stop = () => {
        if (!fpsCapHold) return;
        clearTimeout(fpsCapHold.t);
        fpsCapHold = null;
        btn.classList.remove("held");
        window.removeEventListener("pointerup", stop);
        window.removeEventListener("pointercancel", stop);
        btn.removeEventListener("pointerleave", stop);
        fpsCapCommitSoon(350);
    };
    clearTimeout(fpsCapCommitTimer);
    btn.classList.add("held");
    tick();
    const loop = () => {
        tick();
        fpsCapHold.t = setTimeout(loop, 55);
    };
    fpsCapHold = { t: setTimeout(loop, 380) };
    window.addEventListener("pointerup", stop);
    window.addEventListener("pointercancel", stop);
    btn.addEventListener("pointerleave", stop);
}

function fpsCapKey(ev) {
    const big = ev.shiftKey ? 10 : 1;
    let d = 0;
    if (ev.key === "ArrowUp") d = big;
    else if (ev.key === "ArrowDown") d = -big;
    else if (ev.key === "PageUp") d = 10;
    else if (ev.key === "PageDown") d = -10;
    else if (ev.key === "Enter") {
        ev.target.blur();
        return;
    } else if (ev.key === "Escape") {
        clearTimeout(fpsCapCommitTimer);
        ev.target.value = fpsCapValue;
        ev.target.blur();
        return;
    }
    if (!d) return;
    ev.preventDefault();
    fpsCapNudge(d);
    fpsCapCommitSoon(600);
}

async function setFpsWay(method, enabled, inputEl) {
    try {
        await studioBridge.api[method](enabled);
    } catch (e) {
        console.error(e);
        if (inputEl) inputEl.checked = !enabled;
        showToast("FPS setting not saved: " + errText(e), { type: "error" });
        return false;
    }
    return true;
}

async function toggleFpsUnlocker(enabled, inputEl) {
    if (await setFpsWay("set_fps_unlocker", enabled, inputEl)) fpsLive = enabled;
    fpsWayChanged();
}

async function toggleFpsFile(enabled, inputEl) {
    if (await setFpsWay("set_fps_file", enabled, inputEl)) fpsFile = enabled;
    fpsWayChanged();
}

function fpsWayChanged() {
    syncFpsCapUI();
    // Re-render the editor so FPS-flag badges/greying update now.
    if (typeof refreshConfig === "function") refreshConfig();
}

// Lower FPS in the background: its own switch and frame rate.
let fpsBackgroundCap = 30;

function syncFpsBackgroundUI() {
    const on = document.getElementById("settings-fps-background").checked;
    const group = document.getElementById("fps-background-presets");
    group.classList.toggle("is-disabled", !on);
    group.querySelectorAll(".fps-preset").forEach((b) => {
        const active = Number(b.dataset.fps) === fpsBackgroundCap;
        b.classList.toggle("active", active);
        b.setAttribute("aria-pressed", active ? "true" : "false");
    });
}

async function setFpsBackground(on, inputEl) {
    await setBoolSetting("fps_background", on, inputEl);
    syncFpsBackgroundUI();
}

async function setFpsBackgroundCap(v) {
    const prev = fpsBackgroundCap;
    fpsBackgroundCap = v;
    syncFpsBackgroundUI();
    try {
        if ((await studioBridge.api.save_setting("fps_background_cap", v)) === false) throw new Error("refused");
    } catch (e) {
        console.error(e);
        fpsBackgroundCap = prev;
        syncFpsBackgroundUI();
        showToast("Setting not saved: " + errText(e), { type: "error" });
    }
}

// Automatic Launch: opt-in registration of Bunny Fast Flag Manager as the Play handler.
// Default off => Bunny Fast Flag Manager never seizes the roblox-player:// handler on its
// own. Turning it on/off registers/restores the handler immediately.
// The backend answers {enabled, state, message}; state is one of
// enabled | disabled | conflict_no_fix | error. On error the switch goes
// back to where it was.
let _autoLaunchBusy = false;
async function toggleAutoLaunch(enabled) {
    const toggle = document.getElementById("settings-auto-launch");
    if (!hasApi("set_auto_launch")) return;
    if (_autoLaunchBusy) {
        if (toggle) toggle.checked = !enabled;
        return;
    }
    _autoLaunchBusy = true;
    if (toggle) toggle.disabled = true;
    try {
        const r = await studioBridge.api.set_auto_launch(!!enabled);
        const state = r && r.state;
        const msg = (r && r.message) || "";
        if (state === "error") {
            if (toggle) toggle.checked = !enabled;
            showToast(msg || "Automatic Launch could not be changed.", { type: "error", duration: 8000 });
        } else if (state === "conflict_no_fix") {
            if (toggle && r && typeof r.enabled === "boolean") toggle.checked = r.enabled;
            showToast(msg || "Another launcher is handling Roblox.", { type: "warn", duration: 8000 });
        } else {
            if (toggle && r && typeof r.enabled === "boolean") toggle.checked = r.enabled;
            if (msg) showToast(msg, { type: "success" });
        }
    } catch (e) {
        console.error(e);
        if (toggle) toggle.checked = !enabled;
        showToast("Automatic Launch could not be changed: " + errText(e), { type: "error" });
    } finally {
        _autoLaunchBusy = false;
        if (toggle) toggle.disabled = false;
    }
}
