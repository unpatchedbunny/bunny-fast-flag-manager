// Settings > Application > Updates: Bunny Fast Flag Manager self-update
// (backend: api.get_update_status & co.).

let _updPoll = null;      // fast poll while a download runs
let _updTimer = null;     // slow refresh (the backend checks every 10 min)
let _updLast = null;

function _updEl(id) {
    return document.getElementById(id);
}

function _updAgo(epoch) {
    if (!epoch) return "";
    const d = new Date(epoch * 1000);
    return d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

function renderUpdateStatus(st) {
    if (!st) return;
    _updLast = st;
    const cur = _updEl("upd-current");
    if (cur) cur.textContent = "v" + (st.current || "?");
    const auto = _updEl("settings-auto-update");
    if (auto && document.activeElement !== auto) auto.checked = !!st.auto_update;

    const status = _updEl("upd-status");
    const install = _updEl("upd-install");
    const bar = _updEl("upd-bar");
    const prog = _updEl("upd-progress");
    const downloading = typeof st.progress === "number" && st.progress >= 0 && st.progress < 100;

    let text, cls = "";
    if (downloading) {
        text = `Downloading v${st.version} ... ${st.progress}%`;
    } else if (st.progress === 100) {
        text = `Installing v${st.version} - Bunny Fast Flag Manager restarts when it is done`;
    } else if (st.error) {
        text = st.error;
        cls = "err";
    } else if (st.available && st.has_installer) {
        text = `Version ${st.version} is available`;
        cls = "new";
    } else if (st.available) {
        text = `Version ${st.version} is out, but its release has no installer`;
        cls = "warn";
    } else if (st.check_ok === false) {
        text = "Couldn't check for updates: " + (st.check_error || "unknown error");
        cls = "warn";
    } else if (st.check_ok) {
        text = "You're up to date" + (st.checked_at ? ` (checked ${_updAgo(st.checked_at)})` : "");
        cls = "ok";
    } else {
        text = "Not checked yet";
    }
    // The last launched install, reported once Bunny Fast Flag Manager started again.
    const r = st.result;
    if (r && r.state === "failed" && !downloading) {
        text += ` - the update to v${r.version} didn't install: ${r.reason}`;
        cls = "err";
    }
    if (st.auto_blocked && !downloading) {
        text += ". Auto Update gave up on this version; use Update now.";
    }
    if (status) {
        status.textContent = text;
        status.className = "settings-hint upd-status" + (cls ? " " + cls : "");
        status.title = text;
    }
    if (install) {
        install.hidden = !(st.available && st.has_installer);
        install.disabled = downloading || st.progress === 100;
        install.textContent = st.version ? `Update to v${st.version}` : "Update now";
    }
    if (prog) prog.hidden = !(downloading || st.progress === 100);
    if (bar) bar.style.width = (downloading ? st.progress : st.progress === 100 ? 100 : 0) + "%";

    // A dot on the Application pill while an update waits.
    const pill = document.querySelector('.settings-pill[data-cat="app"]');
    if (pill) pill.classList.toggle("has-update", !!(st.available && st.has_installer));

    if (downloading || st.progress === 100) _updStartPoll();
    else _updStopPoll();
}

async function refreshUpdateStatus() {
    if (!hasApi("get_update_status")) return;
    try {
        renderUpdateStatus(await studioBridge.api.get_update_status());
    } catch (e) {
        console.error("get_update_status failed", e);
    }
}

async function checkUpdatesNow() {
    if (!hasApi("check_updates_now")) return;
    const btn = _updEl("upd-check");
    const status = _updEl("upd-status");
    if (btn) {
        btn.disabled = true;
        btn.textContent = "Checking...";
    }
    if (status) {
        status.textContent = "Checking GitHub for a new version...";
        status.className = "settings-hint upd-status";
    }
    try {
        renderUpdateStatus(await studioBridge.api.check_updates_now());
    } catch (e) {
        showToast("Update check failed: " + errText(e), { type: "error" });
    } finally {
        if (btn) {
            btn.disabled = false;
            btn.textContent = "Check now";
        }
    }
}

async function installUpdateNow() {
    if (!hasApi("install_update_now")) return;
    const st = _updLast || {};
    const ok = await new Promise((resolve) => {
        if (typeof showConfirmModal !== "function") return resolve(true);
        showConfirmModal(
            `Update to v${st.version || "?"}`,
            "Bunny Fast Flag Manager downloads the new version, checks it, closes and installs it, " +
                "then starts again. Roblox keeps running.",
            () => resolve(true),
            { okLabel: "Update", danger: false, onCancel: () => resolve(false) },
        );
    });
    if (!ok) return;
    try {
        const started = await studioBridge.api.install_update_now();
        if (!started) showToast("No update to install right now", { type: "warn" });
    } catch (e) {
        showToast("Update failed: " + errText(e), { type: "error" });
    }
    refreshUpdateStatus();
}

async function setAutoUpdate(on) {
    if (!hasApi("set_auto_update")) return;
    try {
        await studioBridge.api.set_auto_update(!!on);
    } catch (e) {
        showToast("Auto Update not saved: " + errText(e), { type: "error" });
    }
    refreshUpdateStatus();
}

function _updStartPoll() {
    if (_updPoll) return;
    _updPoll = setInterval(refreshUpdateStatus, 400);
}

function _updStopPoll() {
    if (!_updPoll) return;
    clearInterval(_updPoll);
    _updPoll = null;
}

window.addEventListener("bridgeready", () => {
    // The backend's first check runs at startup; pick up its result.
    setTimeout(refreshUpdateStatus, 4000);
    if (!_updTimer) _updTimer = setInterval(refreshUpdateStatus, 60000);
});

// Settings > Application > Reset to default (backend: Api.reset_to_defaults).
function resetToDefaults() {
    if (!hasApi("reset_to_defaults")) return;
    showConfirmModal(
        "Reset Bunny Fast Flag Manager to default?",
        "This removes every setting, your flags, presets, custom flags, history " +
            "and caches, as on a fresh install. Flags written for Roblox are cleared " +
            "and Bunny Fast Flag Manager restarts. A backup .zip is saved first in " +
            "%USERPROFILE%\\.FFlagManager\\reset_backups.",
        async () => {
            const btn = document.getElementById("reset-all-btn");
            if (btn) {
                btn.disabled = true;
                btn.textContent = "Resetting...";
            }
            try {
                const r = await studioBridge.api.reset_to_defaults();
                if (!r || r.ok === false) {
                    showToast("Reset failed: " + apiErr(r), { type: "error" });
                    if (btn) {
                        btn.disabled = false;
                        btn.textContent = "Reset to default";
                    }
                    return;
                }
                if (btn) btn.textContent = "Restarting...";
            } catch (e) {
                showToast("Reset failed: " + errText(e), { type: "error" });
                if (btn) {
                    btn.disabled = false;
                    btn.textContent = "Reset to default";
                }
            }
        },
        { okLabel: "Reset everything" },
    );
}

// ---- Help: logs folder and the account-safety notice ----

async function openLogsFolder() {
    try {
        const r = await studioBridge.api.open_logs_folder();
        if (r && r.ok === false) showToast("Couldn't open the logs folder: " + (r.error || "unknown error"), { type: "error" });
    } catch (e) {
        console.error("open_logs_folder failed:", e);
    }
}

let riskNoticeAccepted = true; // set from settings by loadSettings()

function _riskNoticeBody() {
    const wrap = document.createElement("div");
    wrap.className = "risk-notice";
    const items = [
        ["What it does", "Bunny Fast Flag Manager writes Fast Flags to Roblox's ClientAppSettings.json and, while Roblox runs, into the running game's memory."],
        ["The risk", "Changing a running game this way may break Roblox's Terms of Use. Roblox can block flags or act on accounts. Use it at your own risk."],
        ["Going back", "Turn off Flags on, or use Settings › Reset to default, to put everything back."],
    ];
    for (const [title, text] of items) {
        const row = document.createElement("div");
        row.className = "risk-notice-item";
        const t = document.createElement("strong");
        t.textContent = title;
        const p = document.createElement("span");
        p.textContent = text;
        row.append(t, p);
        wrap.appendChild(row);
    }
    return wrap;
}

// First start: shown until "I understand" is pressed. From Settings it
// is shown again on request (force).
function showRiskNotice(force) {
    if (!force && riskNoticeAccepted) return;
    if (typeof showConfirmModal !== "function") return;
    showConfirmModal(
        "Before you start",
        "",
        async () => {
            if (riskNoticeAccepted) return;
            riskNoticeAccepted = true;
            try {
                await studioBridge.api.save_setting("risk_notice_accepted", true);
            } catch (e) {
                console.error(e);
            }
        },
        {
            okLabel: "I understand",
            cancelLabel: force ? "Close" : "Later",
            danger: false,
            bodyNode: _riskNoticeBody(),
        },
    );
}
