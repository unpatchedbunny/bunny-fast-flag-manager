// Bunny Fast Flag Manager UI: Apply / launch actions, status, console, utilities.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// === Actions ===

async function applyFlags() {
    const btn = document.getElementById("inject-btn");
    if (btn && btn.disabled) return; // already applying
    try {
        document.getElementById("inject-btn").disabled = true;
        document.getElementById("inject-btn").textContent =
            "Applying...";
        // inject_user => backend plays the apply sound on success
        // (manual trigger). Plain inject() stays silent.
        await studioBridge.api.inject_user();
    } catch (e) {
        console.error(e);
        showToast("Apply failed: " + errText(e), { type: "error" });
        // Backend should handle it, but fallback just in case
        document.getElementById("inject-btn").disabled = false;
        document.getElementById("inject-btn").textContent =
            "Apply Flags";
    }
}

async function launchRoblox() {
    try {
        document.getElementById("launch-btn").disabled = true;
        document.getElementById("launch-btn").textContent =
            "Launching...";
        await studioBridge.api.launch_and_apply();
        setTimeout(() => {
            document.getElementById("launch-btn").disabled = false;
            document.getElementById("launch-btn").textContent =
                "Launch Roblox";
        }, 4000);
    } catch (e) {
        console.error(e);
        showToast("Launch failed: " + errText(e), { type: "error" });
        document.getElementById("launch-btn").disabled = false;
        document.getElementById("launch-btn").textContent =
            "Launch Roblox";
    }
}

async function killAndReapply() {
    try {
        document.getElementById("reapply-btn").disabled = true;
        document.getElementById("reapply-btn").textContent =
            "Restarting...";
        await studioBridge.api.reapply_flags();
        setTimeout(() => {
            document.getElementById("reapply-btn").disabled = false;
            document.getElementById("reapply-btn").textContent =
                "Kill & Relaunch";
        }, 4000);
    } catch (e) {
        console.error(e);
        showToast("Relaunch failed: " + errText(e), { type: "error" });
        document.getElementById("reapply-btn").disabled = false;
        document.getElementById("reapply-btn").textContent =
            "Kill & Relaunch";
    }
}

// "Imported 12, skipped 3" from an import result.
function importSummary(res) {
    const added = res && typeof res.added === "number" ? res.added : null;
    const skipped = res && typeof res.skipped === "number" ? res.skipped : 0;
    if (added === null) return "Flags imported";
    let t = `Imported ${added} flag${added === 1 ? "" : "s"}`;
    if (skipped) t += `, skipped ${skipped} already in your list`;
    return t;
}

async function importFlags() {
    await runOnce("import-flags", async () => {
        const result = await showLargeInputModal(
            "Import FastFlags",
            "Paste JSON or Base64 export here (Bloxstrap dict, FFlag list, full preset, or base64 payload)...",
        );
        if (result === null || result === undefined) return; // cancelled
        if (result === "") {
            showToast("Nothing to import — paste a payload or choose a file.", { type: "warn" });
            return;
        }

        let res;
        if (result === "__FILE__") {
            // User chose to import from file
            res = await studioBridge.api.import_flags();
            if (res === false || res == null) return; // older backend: cancel or logged error
            if (res === true) res = { ok: true };
            if (res.cancelled) return;
        } else {
            // User pasted text — route through the backend parser
            // which accepts every export format except plain text.
            // Strip trailing commas (lenient JSON) before sending.
            const cleaned = result.replace(/,\s*([\]}])/g, "$1");
            res = await studioBridge.api.import_flags_from_text(cleaned);
        }
        if (!apiOk(res)) {
            showToast(
                "Import failed: " + apiErr(res, "payload was not recognized as JSON or Base64."),
                { type: "error" },
            );
            return;
        }
        await refreshConfig();
        if (typeof refreshSidebarFlags === "function") refreshSidebarFlags();
        const added = typeof res.added === "number" ? res.added : null;
        showToast(importSummary(res), { type: added === 0 ? "warn" : "success" });
        if (added !== 0) await promptSaveImportedAsPreset();
    }, "Import failed");
}

// After an editor import, offer to save the imported flags as a
// preset (name + color). Cancel = leave them in the editor to try out.
async function promptSaveImportedAsPreset() {
    try {
        const result = await showInputModal(
            "You imported a preset, would you like to save it for future use?",
            [
                {
                    key: "name",
                    label: "Preset Name",
                    type: "text",
                    placeholder: "My Custom Config",
                    value: "Imported Preset",
                },
                {
                    key: "color",
                    label: "Color",
                    type: "color",
                    value: "#888888",
                },
            ],
        );
        // Cancel / empty name → don't save; flags stay in the editor.
        if (!result || !result.name) return;
        const res = await studioBridge.api.import_preset_from_config(
            result.name,
            result.color || "#888888",
        );
        if (res && res.ok) {
            if (typeof loadPresets === "function") loadPresets();
            bumpPresetsPing();
            showToast(`Saved preset \u201c${result.name}\u201d`, { type: "success" });
        } else {
            showToast("Could not save the preset: " + apiErr(res), { type: "error" });
        }
    } catch (e) {
        console.error(e);
        showToast("Could not save the preset: " + errText(e), { type: "error" });
    }
}

// Discord-style unread ping on the Presets tab.
let _presetsUnread = 0;
function bumpPresetsPing(n) {
    _presetsUnread += n || 1;
    const ping = document.getElementById("presets-ping");
    if (ping) {
        ping.textContent =
            _presetsUnread > 99 ? "99+" : String(_presetsUnread);
        ping.classList.add("show");
    }
}
function clearPresetsPing() {
    _presetsUnread = 0;
    const ping = document.getElementById("presets-ping");
    if (ping) ping.classList.remove("show");
}

async function exportFlags() {
    await runOnce("export-flags", async () => {
        if (!configFlagsByName.size) {
            showToast("No flags to export.", { type: "warn" });
            return;
        }
        const r = await studioBridge.api.export_flags();
        // false = dialog cancelled (or an error the console already shows).
        if (apiOk(r)) showToast("Flags exported", { type: "success" });
    }, "Export failed");
}

async function clearAll() {
    await runOnce("clear-all", async () => {
        const r = await studioBridge.api.clear_all();
        if (r && r.ok === false) {
            showToast("Clear All failed: " + apiErr(r), { type: "error" });
            return;
        }
        selectedConfigFlags = [];
        editorSelectionVersion++;
        await refreshConfig();
        if (typeof updateEditorPanel === "function") updateEditorPanel(false);
        showUndoToast("Cleared all flags", r && r.undo_id);
    }, "Clear All failed");
}

// === Integrity stop ===
// The build failed its integrity check. Stop with a clear notice that can't
// be dismissed; the backend refuses Apply too. User data is never touched.
const OFFICIAL_RELEASES_URL = "https://github.com/unpatchedbunny/bunny-fast-flag-manager/releases";

function showIntegrityStop() {
    if (document.getElementById("integrity-stop")) return;
    const overlay = document.createElement("div");
    overlay.id = "integrity-stop";
    overlay.setAttribute("role", "alertdialog");
    overlay.setAttribute("aria-modal", "true");
    overlay.setAttribute("aria-labelledby", "integrity-stop-title");
    overlay.setAttribute("aria-describedby", "integrity-stop-body");
    overlay.style.cssText =
        "position:fixed; inset:0; z-index:100000; display:flex; align-items:center; justify-content:center;" +
        "background:rgba(0,0,0,0.72); -webkit-app-region:no-drag;";
    overlay.innerHTML = `
<div style="max-width:440px; margin:16px; padding:20px 22px; border-radius:10px; background:var(--bg-panel, #15151b); border:1px solid rgba(248,113,113,0.45); color:var(--text, #eee); font-size:13px; line-height:1.5;">
  <div id="integrity-stop-title" style="font-size:15px; font-weight:700; color:var(--error, #f87171); margin-bottom:8px;">Bunny Fast Flag Manager stopped</div>
  <div id="integrity-stop-body">
    <p style="margin:0 0 8px;">This copy of Bunny Fast Flag Manager failed its integrity check: some of its bundled files don't match the official release.</p>
    <p style="margin:0 0 8px;">Bunny Fast Flag Manager won't apply flags. <b>Your flags, presets and settings were not changed.</b></p>
    <p style="margin:0;">Reinstall Bunny Fast Flag Manager from the official release page. If this is already the official release, please report it.</p>
  </div>
  <div style="display:flex; justify-content:flex-end; gap:8px; margin-top:16px;">
    <button class="btn btn-subtle" style="padding:6px 16px;" id="integrity-stop-download">Open release page</button>
    <button class="btn btn-subtle" style="padding:6px 16px;" id="integrity-stop-quit">Quit</button>
  </div>
</div>`;
    // Swallow keys so shortcuts (Apply, etc.) can't act behind the notice.
    overlay.addEventListener("keydown", (e) => {
        if (e.key !== "Tab") e.stopPropagation();
        if (e.key === "Escape") e.preventDefault();
    }, true);
    document.body.appendChild(overlay);
    document.getElementById("integrity-stop-download").addEventListener("click", () => {
        Promise.resolve(studioBridge.api.open_url(OFFICIAL_RELEASES_URL)).catch(console.error);
    });
    document.getElementById("integrity-stop-quit").addEventListener("click", () => {
        Promise.resolve(studioBridge.api.exit_app()).catch(console.error);
    });
    document.getElementById("integrity-stop-download").focus();
}

// === Status ===
async function updateStatus() {
    if (!isReady) return;
    try {
        const s = await studioBridge.api.get_status();
        const dot = document.getElementById("status-dot");
        const label = document.getElementById("status-label");
        const info = document.getElementById("status-info");

        if (s.attached) {
            dot.className = "status-dot connected";
            label.textContent = "Connected";
            label.style.color = "var(--accent)";
            info.textContent = "PID: " + s.pid;
        } else {
            dot.className = "status-dot";
            label.textContent = "Roblox not running";
            label.style.color = "var(--text-dim)";
            info.textContent = "";
        }

        // Keep the maximize/restore button in sync with the
        // actual window state (incl. launching maximized).
        updateMaximizeButton(!!s.maximized);

        if (s.integrity_failed) showIntegrityStop();

        // Also refresh config if apply happened
        if (s.needs_refresh) {
            await refreshConfig();
        }
    } catch (e) {
        console.error(e);
    }
}

// === Console ===
// First-call heartbeat marker. Set by pollLogs the moment its
// very first invocation reaches the DOM append path — proof
// that isReady flipped true, studioBridge.api resolved, and the
// #console-output element accepts children. If this line
// never shows on screen the render pipeline itself is
// broken; if it shows but nothing else does, the poll is
// reaching an empty deque (unlikely — verified in a headless
// smoke test that Api.__init__ leaves >=2 entries there
// within milliseconds).
let pollLogsHeartbeatFired = false;
let pollLogsInFlight = false;
// The console keeps at most this many lines (oldest are dropped).
const CONSOLE_MAX_LINES = 2000;

function consoleAtBottom(output) {
    return output.scrollHeight - output.scrollTop - output.clientHeight < 24;
}

function consoleLineMatches(line, term) {
    return !term || line.textContent.toLowerCase().includes(term);
}

function consoleFilterTerm() {
    const f = document.getElementById("console-filter");
    return f ? f.value.trim().toLowerCase() : "";
}

function applyConsoleFilter() {
    const output = document.getElementById("console-output");
    if (!output) return;
    const term = consoleFilterTerm();
    for (const line of output.children) {
        line.classList.toggle("filtered-out", !consoleLineMatches(line, term));
    }
    output.scrollTop = output.scrollHeight;
    setConsoleJump(false);
}

function setConsoleJump(show) {
    const b = document.getElementById("console-jump");
    if (b) b.style.display = show ? "" : "none";
}

// The jump button doubles as the "paused" state: shown = the reader
// scrolled up and new lines don't pull the view down.
function consoleJumpShown() {
    const b = document.getElementById("console-jump");
    return !!b && b.style.display !== "none";
}

function consoleJumpToLatest() {
    const output = document.getElementById("console-output");
    if (output) output.scrollTop = output.scrollHeight;
    setConsoleJump(false);
}

// The output lives in its own tab, so it is often hidden (no size, no
// scroll position) while lines arrive.
function consoleVisible(output) {
    return !!output && output.offsetParent !== null;
}

(function initConsoleScroll() {
    const output = document.getElementById("console-output");
    if (!output) return;
    output.addEventListener("scroll", () => {
        if (!consoleVisible(output)) return;
        output._readTop = output.scrollTop;
        // Scrolling back to the bottom resumes auto-scroll.
        if (consoleAtBottom(output)) setConsoleJump(false);
    }, { passive: true });
})();

// Console tab opened: clear its error badge, then show the newest lines,
// or the spot the reader left off at when auto-scroll was paused.
function consoleShown() {
    clearConsolePing();
    const output = document.getElementById("console-output");
    if (!output) return;
    if (consoleJumpShown() && typeof output._readTop === "number") output.scrollTop = output._readTop;
    else output.scrollTop = output.scrollHeight;
}

// Unread error lines while another tab is open (red ping on the tab).
let _consoleUnreadErrors = 0;
function bumpConsolePing(n) {
    _consoleUnreadErrors += n || 1;
    const ping = document.getElementById("console-ping");
    if (ping) {
        ping.textContent = _consoleUnreadErrors > 99 ? "99+" : String(_consoleUnreadErrors);
        ping.classList.add("show");
    }
}
function clearConsolePing() {
    _consoleUnreadErrors = 0;
    const ping = document.getElementById("console-ping");
    if (ping) ping.classList.remove("show");
}

function appendConsoleLine(output, text, cls, term) {
    const line = document.createElement("div");
    // log-new: fades in once (css/motion.css), only when the reader can see
    // it arrive; lines that came in on another tab are simply there.
    line.className = "log-line " + (consoleVisible(output) ? "log-new " : "") + cls;
    line.textContent = text;
    if (!consoleLineMatches(line, term)) line.classList.add("filtered-out");
    output.appendChild(line);
    return line;
}

async function pollLogs() {
    if (!isReady || pollLogsInFlight) return;
    const output = document.getElementById("console-output");
    if (!output) return;   // DOM not ready yet — try again next tick
    const term = consoleFilterTerm();
    if (!pollLogsHeartbeatFired) {
        pollLogsHeartbeatFired = true;
        appendConsoleLine(output, "[*] Console attached.", "info", term);
    }
    pollLogsInFlight = true;
    try {
        const result = await studioBridge.api.get_logs(
            logIndex, logTailEpoch);
        if (result && result.logs && result.logs.length > 0) {
            // Only follow new output when the reader is already at the
            // bottom; scrolled up = paused until they scroll back down.
            // Hidden (another tab): keep whatever state the reader left.
            const follow = consoleVisible(output) ? consoleAtBottom(output) : !consoleJumpShown();
            for (const log of result.logs) {
                // Consecutive-duplicate collapse: when the server
                // marks a line as `replace`, drop the previously
                // rendered last line so this one takes its place.
                // Result: one line with an "xN" counter that keeps
                // its timestamp updated, instead of the log
                // flooding with identical repeats.
                const replaced = log.replace && output.lastElementChild;
                if (replaced) {
                    output.removeChild(output.lastElementChild);
                }
                const line = appendConsoleLine(output, log.msg, getLogClass(log.color), term);
                // An updated "xN" repeat isn't a new line: no fade, or it
                // would blink on every poll, and no new error on the badge.
                if (replaced) line.classList.remove("log-new");
                else if (line.classList.contains("error") && currentTab !== "console") bumpConsolePing();
            }
            while (output.childElementCount > CONSOLE_MAX_LINES) {
                output.removeChild(output.firstElementChild);
            }
            logIndex = result.total;
            if (follow) {
                output.scrollTop = output.scrollHeight;
                setConsoleJump(false);
            } else {
                setConsoleJump(true);
            }
        }
        if (result && typeof result.tail_epoch === "number") {
            logTailEpoch = result.tail_epoch;
        }
    } catch (e) {
        console.error(e);
        // Surface the error inside the pane itself so it's
        // visible without DevTools. Guarded so we don't spam
        // the same message every 800 ms.
        if (!output.dataset.pollErrLogged) {
            output.dataset.pollErrLogged = "1";
            appendConsoleLine(output, "[!] Console poll failed: " + String(e), "error", "");
            if (currentTab !== "console") bumpConsolePing();
        }
    } finally {
        pollLogsInFlight = false;
    }
}

function getLogClass(color) {
    if (!color || !Array.isArray(color)) return "default";
    const [r, g, b] = color;
    if (r > 200 && g < 130 && b < 130) return "error";
    if (g > 200 && r < 130) return "success";
    if (r > 200 && g > 150 && b < 130) return "warning";
    if (b > 200 || (g > 200 && b > 200)) return "info";
    return "default";
}

function copyConsole() {
    const text =
        document.getElementById("console-output").innerText;
    navigator.clipboard
        .writeText(text)
        .then(() => showToast("Output copied", { type: "success", duration: 1800 }))
        .catch(() => showToast("Could not copy the output", { type: "error" }));
}

function clearConsole() {
    document.getElementById("console-output").innerHTML = "";
    setConsoleJump(false);
    clearConsolePing();
    // We set logIndex to current total count to skip existing logs
    // instead of resetting to 0 which causes re-fetching.
    studioBridge.api.get_logs().then((res) => {
        if (res) {
            logIndex = res.total;
            if (typeof res.tail_epoch === "number") {
                logTailEpoch = res.tail_epoch;
            }
        }
    });
}

// === Utilities ===
function escHtml(s) {
    if (s === null || s === undefined) return "";
    return String(s)
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;")
        .replace(/"/g, "&quot;")
        .replace(/'/g, "&#039;");
}

// Safe argument for an inline on*="" handler: a JSON string literal,
// HTML-escaped for the attribute. Use WITHOUT surrounding quotes:
//   onclick="f(${jsArg(name)})"
// (escHtml alone is not enough there: the parser turns &#039; back into
// a quote before the JavaScript runs.)
function jsArg(v) {
    return escHtml(JSON.stringify(String(v == null ? "" : v)));
}

function getLuminance(hex) {
    const rgb = hexToRgb(hex);
    if (!rgb) return 0.5;
    const [r, g, b] = [rgb.r / 255, rgb.g / 255, rgb.b / 255].map(
        (v) => {
            return v <= 0.03928
                ? v / 12.92
                : Math.pow((v + 0.055) / 1.055, 2.4);
        },
    );
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function getContrastColor(hex) {
    return getLuminance(hex) > 0.179 ? "#000000" : "#ffffff";
}

function hexToRgb(hex) {
    const result = /^#?([a-f\d]{2})([a-f\d]{2})([a-f\d]{2})$/i.exec(
        hex,
    );
    return result
        ? {
              r: parseInt(result[1], 16),
              g: parseInt(result[2], 16),
              b: parseInt(result[3], 16),
          }
        : null;
}
