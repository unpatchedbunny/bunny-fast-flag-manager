// Bunny Fast Flag Manager UI: shared UX helpers — toasts + undo, dialog focus/Escape
// handling, hotkey capture, keyboard shortcuts and per-type value checks.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// ===== API result helpers =====
// Backend calls answer either a bare bool (older methods) or {ok, error}.
function apiOk(r) {
    return r === true || !!(r && typeof r === "object" && r.ok);
}

function apiErr(r, fallback) {
    if (r && typeof r === "object" && r.error) return String(r.error);
    return fallback || "Something went wrong.";
}

function errText(e) {
    return e && e.message ? e.message : String(e);
}

function hasApi(name) {
    return !!(window.studioBridge && studioBridge.api &&
        (!name || typeof studioBridge.api[name] === "function"));
}

// Run an async action at most once at a time per key (double-click guard).
// Errors surface as a toast instead of disappearing into the console.
const _uxInflight = new Set();
async function runOnce(key, fn, errPrefix) {
    if (_uxInflight.has(key)) return undefined;
    _uxInflight.add(key);
    try {
        return await fn();
    } catch (e) {
        console.error(e);
        showToast((errPrefix || "Action failed") + ": " + errText(e), { type: "error" });
        return undefined;
    } finally {
        _uxInflight.delete(key);
    }
}

// ===== Notices -> Console =====
// There are no pop-up toasts: every notice is written to the Console (the
// backend log), and error lines light the Console tab's red badge.
// opts: { type: "info"|"success"|"warn"|"error" } (other old options such
// as duration/action are ignored). Returns a no-op handle for old callers.
const _NOTICE_TYPES = { info: 1, success: 1, warn: 1, warning: 1, error: 1 };

function showToast(message, opts) {
    opts = opts || {};
    let type = String(opts.type || "info");
    if (type === "warning") type = "warn";
    if (!_NOTICE_TYPES[type]) type = "info";
    const text = String(message == null ? "" : message).trim();
    if (text) consoleNotice(text, type);
    return { dismiss() {} };
}

function consoleNotice(text, type) {
    if (!hasApi("ui_log")) {
        (type === "error" ? console.error : console.log)("[notice] " + text);
        return;
    }
    Promise.resolve(studioBridge.api.ui_log(text, type))
        .then((wrote) => {
            // Show it now rather than on the next poll tick.
            if (wrote && typeof pollLogs === "function") pollLogs();
        })
        .catch((e) => console.error("ui_log failed", e));
}

// Changes History can undo (the backend snapshots first); same notice.
function showUndoToast(message) {
    showToast(message, { type: "success" });
}

// The whole flag list was swapped (undo, history restore, preset apply):
// refresh every view that shows it.
async function afterConfigReplaced() {
    if (typeof refreshConfig === "function") await refreshConfig();
    if (typeof refreshSidebarFlags === "function") refreshSidebarFlags();
    if (currentTab === "browser" && typeof browserRender === "function") browserRender(true);
}

// ===== Dialogs: role/focus management + Escape =====
const _uxModals = []; // [{ el, close, ret }]
const UX_FOCUSABLE =
    'button:not([disabled]), [href], input:not([disabled]):not([type="hidden"]), ' +
    'select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"]), ' +
    '[contenteditable="true"]';

function uxFocusables(root) {
    return Array.from(root.querySelectorAll(UX_FOCUSABLE)).filter(
        (el) => el.offsetParent !== null || el === document.activeElement,
    );
}

function _uxIsShown(el) {
    return !!(el && el.isConnected && getComputedStyle(el).display !== "none");
}

// Call after a dialog becomes visible. `close` is what Escape runs;
// `initial` (element or selector) gets focus, else the first control.
function uxModalOpened(el, close, initial) {
    if (!el) return;
    const i = _uxModals.findIndex((m) => m.el === el);
    let entry;
    if (i >= 0) {
        entry = _uxModals.splice(i, 1)[0];
        entry.close = close;
    } else {
        const a = document.activeElement;
        entry = { el, close, ret: a && a !== document.body ? a : null };
    }
    _uxModals.push(entry);
    setTimeout(() => {
        const top = _uxModals[_uxModals.length - 1];
        if (!top || top.el !== el || !_uxIsShown(el)) return;
        if (el.contains(document.activeElement)) return; // already focused inside
        let target = typeof initial === "string" ? el.querySelector(initial) : initial;
        if (!target || target.offsetParent === null) target = uxFocusables(el)[0];
        if (!target) {
            const dlg = el.querySelector('[role="dialog"], [role="alertdialog"]') || el;
            if (!dlg.hasAttribute("tabindex")) dlg.setAttribute("tabindex", "-1");
            target = dlg;
        }
        try {
            target.focus();
        } catch (_) {}
    }, 40);
}

// Call after a dialog is hidden: focus goes back where it came from.
function uxModalClosed(el) {
    const i = _uxModals.findIndex((m) => m.el === el);
    if (i < 0) return;
    const m = _uxModals.splice(i, 1)[0];
    const a = document.activeElement;
    const focusLost = !a || a === document.body || el.contains(a);
    if (focusLost && m.ret && m.ret.isConnected && m.ret.offsetParent !== null) {
        try {
            m.ret.focus({ preventScroll: true });
        } catch (_) {}
    }
}

function uxTopModal() {
    while (_uxModals.length) {
        const m = _uxModals[_uxModals.length - 1];
        if (_uxIsShown(m.el)) return m;
        _uxModals.pop();
    }
    return null;
}

function uxMenuOpen() {
    const cm = document.getElementById("context-menu");
    const pcm = document.getElementById("preset-cm");
    const bcm = document.getElementById("browser-copy-menu");
    return !!(
        (cm && cm.classList.contains("visible") && cm.style.display !== "none") ||
        (pcm && pcm.style.display && pcm.style.display !== "none") ||
        (bcm && bcm.classList.contains("visible"))
    );
}

// Escape: menus first, then the top-most dialog.
function uxCloseTopLayer() {
    const bcm = document.getElementById("browser-copy-menu");
    if (bcm && bcm.classList.contains("visible") && typeof browserCloseCopyMenu === "function") {
        browserCloseCopyMenu();
        return true;
    }
    const cm = document.getElementById("context-menu");
    const pcm = document.getElementById("preset-cm");
    if ((cm && cm.classList.contains("visible") && cm.style.display !== "none") ||
        (pcm && pcm.style.display && pcm.style.display !== "none")) {
        if (typeof closeContextMenu === "function") closeContextMenu();
        return true;
    }
    const top = uxTopModal();
    if (top) {
        try {
            top.close();
        } catch (e) {
            console.error(e);
        }
        return true;
    }
    return false;
}

function uxTrapTab(e) {
    const top = uxTopModal();
    if (!top) return;
    const items = uxFocusables(top.el);
    if (!items.length) {
        e.preventDefault();
        return;
    }
    const first = items[0];
    const last = items[items.length - 1];
    const a = document.activeElement;
    if (!top.el.contains(a)) {
        e.preventDefault();
        first.focus();
    } else if (e.shiftKey && a === first) {
        e.preventDefault();
        last.focus();
    } else if (!e.shiftKey && a === last) {
        e.preventDefault();
        first.focus();
    }
}

// ===== Swallowing the event that follows a capture =====
// e.g. the contextmenu after a right-click bind, or the click after a
// mousedown that cancelled the capture on its own button.
const _uxSuppress = { click: 0, contextmenu: 0, keyup: 0, auxclick: 0 };
function uxSuppressNext(type, ms) {
    _uxSuppress[type] = Date.now() + (ms || 700);
}
Object.keys(_uxSuppress).forEach((type) => {
    window.addEventListener(type, (e) => {
        if (_uxSuppress[type] && Date.now() < _uxSuppress[type]) {
            _uxSuppress[type] = 0;
            e.preventDefault();
            e.stopPropagation();
            e.stopImmediatePropagation();
        }
    }, true);
});

// ===== Hotkey capture (kill switch + per-flag binds) =====
// Bind format: "Ctrl+Shift+Alt+<KeyboardEvent.code>" (modifiers optional,
// always in that order). Lone modifiers never bind; Escape cancels.
const BIND_MODIFIER_CODES = new Set([
    "ShiftLeft", "ShiftRight", "ControlLeft", "ControlRight",
    "AltLeft", "AltRight", "MetaLeft", "MetaRight", "OSLeft", "OSRight",
]);
const BIND_MOUSE_CODES = { 1: "MouseMiddle", 2: "MouseRight", 3: "MouseX1", 4: "MouseX2" };

// Used only if the backend list can't be fetched.
const BIND_FALLBACK_KEYS = (() => {
    const out = [];
    for (let c = 65; c <= 90; c++) out.push("Key" + String.fromCharCode(c));
    for (let d = 0; d <= 9; d++) out.push("Digit" + d, "Numpad" + d);
    for (let f = 1; f <= 24; f++) out.push("F" + f);
    out.push(
        "NumpadAdd", "NumpadSubtract", "NumpadMultiply", "NumpadDivide",
        "NumpadDecimal", "NumpadEnter",
        "Space", "Tab", "Enter", "Backspace", "Insert", "Delete", "Home", "End",
        "PageUp", "PageDown", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight",
        "Minus", "Equal", "BracketLeft", "BracketRight", "Backslash", "Semicolon",
        "Quote", "Backquote", "Comma", "Period", "Slash", "CapsLock",
        "MouseRight", "MouseMiddle", "MouseX1", "MouseX2",
    );
    return out;
})();

let _supportedBindKeys = null;
let _supportedBindKeysLoading = null;

function getSupportedBindKeys() {
    if (_supportedBindKeys) return Promise.resolve(_supportedBindKeys);
    if (_supportedBindKeysLoading) return _supportedBindKeysLoading;
    _supportedBindKeysLoading = (async () => {
        let list = null;
        try {
            if (hasApi("get_supported_bind_keys")) {
                list = await studioBridge.api.get_supported_bind_keys();
            }
        } catch (e) {
            list = null;
        }
        if (Array.isArray(list) && list.length) {
            _supportedBindKeys = new Set(list.map(String));
        }
        _supportedBindKeysLoading = null;
        return _supportedBindKeys || new Set(BIND_FALLBACK_KEYS);
    })();
    return _supportedBindKeysLoading;
}

// "Ctrl+Shift+KeyK" -> "Ctrl+Shift+K" (display only; the stored bind keeps codes).
function prettyBind(bind) {
    if (!bind) return "";
    return String(bind)
        .split("+")
        .map((p) => p.replace(/^Key([A-Z])$/, "$1").replace(/^Digit(\d)$/, "$1"))
        .join("+");
}

let _keyCapture = null;

function keyCaptureActive() {
    return !!_keyCapture;
}

function cancelKeyCapture(reason) {
    if (_keyCapture) _keyCapture.finish(null, reason || "cancel");
}

// opts: {
//   allowMouse: bool        — right/middle/X1/X2 may bind (left click always cancels)
//   anyKey: bool            — any key binds (in-app shortcuts), not only the
//                             ones the global hotkey loop can watch
//   owner: Element          — the "Set key" button (a click on it cancels, never restarts)
//   onCapture(bind), onCancel(reason), onHint(text)
//   keepInhibited: () => bool — leave hotkeys paused afterwards (e.g. a menu is still open)
//   timeoutMs: number (default 10 s)
// }
function startKeyCapture(opts) {
    cancelKeyCapture("replaced");
    opts = opts || {};
    const cap = { timer: null, finish: null };
    _keyCapture = cap;
    if (!_supportedBindKeys) getSupportedBindKeys();
    try {
        studioBridge.api.set_hotkeys_inhibited(true);
    } catch (_) {}

    const supported = () => _supportedBindKeys || new Set(BIND_FALLBACK_KEYS);
    const mods = (e) =>
        (e.ctrlKey ? "Ctrl+" : "") + (e.shiftKey ? "Shift+" : "") + (e.altKey ? "Alt+" : "");
    const hint = (t) => {
        if (opts.onHint) {
            try {
                opts.onHint(t);
            } catch (_) {}
        }
    };
    const arm = () => {
        clearTimeout(cap.timer);
        cap.timer = setTimeout(() => finish(null, "timeout"), opts.timeoutMs || 10000);
    };
    const swallow = (e) => {
        e.preventDefault();
        e.stopPropagation();
        e.stopImmediatePropagation();
    };

    function onKeyDown(e) {
        swallow(e);
        if (e.repeat) return;
        if (e.code === "Escape" || e.key === "Escape") {
            finish(null, "escape");
            return;
        }
        if (!e.code || BIND_MODIFIER_CODES.has(e.code)) {
            const m = mods(e);
            hint(m ? m + "…" : "Press a key…");
            arm();
            return;
        }
        if (!opts.anyKey && !supported().has(e.code)) {
            hint("Unsupported key");
            arm();
            return;
        }
        finish(mods(e) + e.code, null);
    }
    function onKeyUp(e) {
        swallow(e);
    }
    function onMouseDown(e) {
        const t = e.target;
        const inOwner = !!(opts.owner && t && opts.owner.contains(t));
        const onCatcher = !!(t && t.id === "cm-click-catcher");
        if (opts.allowMouse && e.button !== 0) {
            swallow(e);
            uxSuppressNext("contextmenu");
            uxSuppressNext("auxclick");
            uxSuppressNext("click");
            const code = BIND_MOUSE_CODES[e.button];
            if (!code || !supported().has(code)) {
                hint("Unsupported button");
                arm();
                return;
            }
            finish(mods(e) + code, null);
            return;
        }
        // A left click (or any click when mouse binds are off) cancels.
        // On the capture's own button or the menu's click-catcher it does
        // nothing else; anywhere else the click goes through as usual.
        if (inOwner || onCatcher) {
            swallow(e);
            uxSuppressNext("click");
            if (e.button === 2) uxSuppressNext("contextmenu");
        }
        finish(null, "click");
    }
    function onBlur() {
        finish(null, "blur");
    }

    function finish(bind, reason) {
        if (_keyCapture !== cap) return;
        _keyCapture = null;
        clearTimeout(cap.timer);
        window.removeEventListener("keydown", onKeyDown, true);
        window.removeEventListener("keyup", onKeyUp, true);
        window.removeEventListener("mousedown", onMouseDown, true);
        window.removeEventListener("blur", onBlur);
        // The key that finished the capture may still produce a keyup
        // (Space would "click" the focused button and restart it).
        uxSuppressNext("keyup", 600);
        let keep = false;
        try {
            keep = opts.keepInhibited ? !!opts.keepInhibited() : false;
        } catch (_) {}
        try {
            studioBridge.api.set_hotkeys_inhibited(keep);
        } catch (_) {}
        try {
            if (bind) {
                if (opts.onCapture) opts.onCapture(bind);
            } else if (opts.onCancel) {
                opts.onCancel(reason);
            }
        } catch (e) {
            console.error(e);
        }
    }
    cap.finish = finish;

    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    window.addEventListener("mousedown", onMouseDown, true);
    window.addEventListener("blur", onBlur);
    arm();
    hint(opts.allowMouse ? "Press a key or mouse button…" : "Press a key…");
}

// ===== In-app keyboard shortcuts (Settings › Keyboard shortcuts) =====
// Same bind format as the hotkeys; matched on KeyboardEvent.code, so they
// work whatever the keyboard layout. "" = off. Only the
// differences from these defaults are saved (settings "shortcuts").
const UX_SHORTCUT_DEFAULTS = {
    search: "Ctrl+KeyF",
    apply: "Ctrl+Enter",
    select_all: "Ctrl+KeyA",
    edit_value: "Enter",
    remove: "Delete",
};
const UX_SHORTCUT_LABELS = {
    search: "Search",
    apply: "Apply flags",
    select_all: "Select all",
    edit_value: "Edit value",
    remove: "Remove",
};
// Keys the app itself needs: Tab moves focus, Esc closes and cancels.
const UX_SHORTCUT_RESERVED = new Set(["Tab", "Shift+Tab", "Escape"]);
let uxShortcutMap = { ...UX_SHORTCUT_DEFAULTS };
let _uxShortcutBinding = null;

function uxSetShortcuts(saved) {
    uxShortcutMap = { ...UX_SHORTCUT_DEFAULTS };
    for (const k in UX_SHORTCUT_DEFAULTS) {
        if (saved && typeof saved[k] === "string") uxShortcutMap[k] = saved[k];
    }
    uxRenderShortcuts();
}

function uxEventBind(e) {
    return (e.ctrlKey || e.metaKey ? "Ctrl+" : "") + (e.shiftKey ? "Shift+" : "") +
        (e.altKey ? "Alt+" : "") + (e.code || "");
}

function uxShortcutIs(e, action) {
    const bind = uxShortcutMap[action];
    if (!bind) return false;
    const got = uxEventBind(e);
    // The keypad's Enter counts as Enter, as it always did.
    return got === bind || got.replace(/NumpadEnter$/, "Enter") === bind;
}

function uxShortcutText(action) {
    const bind = uxShortcutMap[action];
    return bind ? prettyBind(bind) : "";
}

// Tooltips that name a shortcut follow its current keys.
function uxShortcutHints() {
    const set = (id, attr, text, action) => {
        const el = document.getElementById(id);
        if (!el) return;
        const keys = uxShortcutText(action);
        el.setAttribute(attr, keys ? `${text} (${keys})` : text);
    };
    set("config-search", "aria-label", "Search my flags by name or value", "search");
    set("config-search", "title", "Search names and values", "search");
    set("browser-search", "aria-label", "Search all flags", "search");
    set("inject-btn", "title", "Apply flags", "apply");
}

function uxRenderShortcuts() {
    document.querySelectorAll(".shortcut-ctrl[data-shortcut]").forEach((host) => {
        const action = host.dataset.shortcut;
        if (_uxShortcutBinding === action) return; // the capture owns its button
        const bind = uxShortcutMap[action] || "";
        const label = UX_SHORTCUT_LABELS[action] || action;
        host.textContent = "";

        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "shortcut-key" + (bind ? "" : " off");
        btn.title = "Click, then press keys";
        btn.setAttribute("aria-label", `${label}: ${bind ? prettyBind(bind) : "off"}. Click to change.`);
        if (bind) {
            prettyBind(bind).split("+").forEach((part, i) => {
                if (i) btn.append(" + ");
                const k = document.createElement("kbd");
                k.textContent = part;
                btn.append(k);
            });
        } else {
            btn.textContent = "Off";
        }
        btn.addEventListener("click", (ev) => uxStartShortcutBinding(ev, action, btn));

        // ↺ and × sit left of the keys (hidden ones keep their place), so the
        // keys line up on the right with the fixed shortcuts below.
        const mini = (text, title, onClick, show) => {
            const b = document.createElement("button");
            b.type = "button";
            b.className = "shortcut-mini";
            b.textContent = text;
            b.title = title;
            b.setAttribute("aria-label", `${title}: ${label}`);
            b.style.visibility = show ? "" : "hidden";
            b.addEventListener("click", (ev) => {
                ev.stopPropagation();
                onClick();
            });
            host.append(b);
        };
        mini("↺", "Default: " + prettyBind(UX_SHORTCUT_DEFAULTS[action]),
            () => uxSaveShortcut(action, UX_SHORTCUT_DEFAULTS[action]),
            bind !== UX_SHORTCUT_DEFAULTS[action]);
        mini("×", "Turn off", () => uxSaveShortcut(action, ""), !!bind);
        host.append(btn);
    });
    uxShortcutHints();
}

function uxStartShortcutBinding(ev, action, btn) {
    ev.stopPropagation();
    if (_uxShortcutBinding === action) {
        cancelKeyCapture("toggle"); // a second click on the button cancels
        return;
    }
    if (_uxShortcutBinding) cancelKeyCapture("replaced");
    _uxShortcutBinding = action;
    btn.classList.add("listening");
    const done = () => {
        _uxShortcutBinding = null;
        uxRenderShortcuts();
    };
    startKeyCapture({
        allowMouse: false,
        anyKey: true,
        owner: btn,
        keepInhibited: () => false,
        onHint: (t) => {
            btn.textContent = t;
        },
        onCapture: (bind) => {
            done();
            if (UX_SHORTCUT_RESERVED.has(bind)) {
                showToast(prettyBind(bind) + " is kept for moving around the app: pick another key.",
                    { type: "warn" });
                return;
            }
            uxSaveShortcut(action, bind);
        },
        onCancel: (reason) => {
            done();
            if (reason === "timeout") showToast("Shortcut capture timed out.", { type: "info", duration: 2500 });
        },
    });
}

async function uxSaveShortcut(action, bind) {
    const prev = { ...uxShortcutMap };
    const next = { ...uxShortcutMap, [action]: bind };
    const freed = [];
    if (bind) {
        for (const k in next) {
            if (k !== action && next[k] === bind) {
                next[k] = "";
                freed.push(UX_SHORTCUT_LABELS[k] || k);
            }
        }
    }
    uxShortcutMap = next;
    uxRenderShortcuts();
    const diff = {};
    for (const k in next) if (next[k] !== UX_SHORTCUT_DEFAULTS[k]) diff[k] = next[k];
    let ok = false;
    try {
        ok = (await studioBridge.api.save_setting("shortcuts", diff)) === true;
    } catch (e) {
        console.error(e);
    }
    if (!ok) {
        uxShortcutMap = prev;
        uxRenderShortcuts();
        showToast("Shortcut not saved.", { type: "error" });
        return;
    }
    const label = UX_SHORTCUT_LABELS[action] || action;
    let msg = bind ? `${label}: ${prettyBind(bind)}` : `${label}: shortcut off`;
    if (freed.length) msg += ` (taken from ${freed.join(", ")}, now off)`;
    showToast(msg, { type: "success", duration: 2500 });
}

// ===== Per-type value checks (backend validates too) =====
const INT32_MIN = -2147483648;
const INT32_MAX = 2147483647;
const FLOAT32_MAX = 3.4028234663852886e38; // same limit the backend uses
const FLOAT_SPECIALS = new Set(["nan", "inf", "+inf", "-inf", "infinity", "-infinity"]);

// Returns null when `raw` is valid for a flag of `type`, else a message.
function validateFlagValueForType(type, raw) {
    const v = String(raw == null ? "" : raw).trim();
    const t = String(type || "").toLowerCase();
    if (t === "int") {
        if (!/^[+-]?\d+$/.test(v)) return "INT flag: enter a whole number (e.g. 0, 60, 9999)";
        const n = Number(v);
        if (n < INT32_MIN || n > INT32_MAX)
            return "INT flag: must be between -2147483648 and 2147483647";
        return null;
    }
    if (t === "float") {
        if (FLOAT_SPECIALS.has(v.toLowerCase())) return null; // deliberate overrides
        if (!/^[+-]?(\d+\.?\d*|\.\d+)(e[+-]?\d+)?$/i.test(v))
            return "FLOAT flag: enter a number (e.g. 0.5)";
        const f = Number(v);
        if (!isFinite(f) || Math.abs(f) > FLOAT32_MAX)
            return "FLOAT flag: must be within ±3.4e38";
        return null;
    }
    if (t === "bool") {
        const b = v.toLowerCase();
        if (b !== "true" && b !== "false") return "BOOL flag: value must be true or false";
        return null;
    }
    return null;
}

// "1"/"true" -> "true", "0"/"false" -> "false", else null.
function boolChoiceFor(v) {
    const s = String(v == null ? "" : v).trim().toLowerCase();
    if (s === "true" || s === "1") return "true";
    if (s === "false" || s === "0") return "false";
    return null;
}

// Only #rgb / #rrggbb / #rrggbbaa may reach a style attribute.
function safeColor(c, fallback) {
    const s = String(c == null ? "" : c).trim();
    return /^#(?:[0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(s) ? s : (fallback || "#888888");
}

// ===== Keyboard: activation, shortcuts, Escape =====
function uxIsTyping(el) {
    if (!el) return false;
    if (el.isContentEditable) return true;
    const tag = el.tagName;
    if (tag === "TEXTAREA" || tag === "SELECT") return true;
    if (tag === "INPUT") {
        const t = (el.type || "text").toLowerCase();
        return !["checkbox", "radio", "range", "button", "submit", "reset", "color", "file"].includes(t);
    }
    return false;
}

const UX_ACTIVATE_ROLES = new Set(["button", "menuitem", "option", "tab", "link", "menuitemcheckbox"]);

// Enter / Space on a focusable non-native control behaves like a click.
function uxActivate(e) {
    const t = e.target;
    if (!t || !t.getAttribute || t === document.body) return false;
    const tag = t.tagName;
    if (["BUTTON", "A", "INPUT", "SELECT", "TEXTAREA", "SUMMARY", "LABEL"].includes(tag)) return false;
    if (t.isContentEditable) return false;
    const role = t.getAttribute("role");
    if (!role || !UX_ACTIVATE_ROLES.has(role)) return false;
    if (e.altKey || e.metaKey) return false;
    e.preventDefault();
    if (t.classList.contains("config-item") && typeof selectConfigFlag === "function") {
        // Space selects (Ctrl+Space toggles); Enter selects and edits.
        if (e.key === " ") {
            selectConfigFlag({ ctrlKey: e.ctrlKey }, t.dataset.fname);
        } else {
            if (!selectedConfigFlags.includes(t.dataset.fname) || selectedConfigFlags.length !== 1)
                selectConfigFlag({ ctrlKey: false }, t.dataset.fname);
            if (typeof focusValueEditor === "function") focusValueEditor();
        }
        return true;
    }
    if (e.ctrlKey) return false;
    t.click();
    return true;
}

function focusTabSearch() {
    const id = { editor: "config-search", browser: "browser-search", console: "console-filter" }[currentTab];
    const el = id && document.getElementById(id);
    if (!el || el.offsetParent === null) return false;
    el.focus();
    if (el.select) el.select();
    return true;
}

document.addEventListener("keydown", (e) => {
    if (keyCaptureActive()) return; // the capture owns the keyboard
    // An open dropdown list (focus is on one of its options) owns the
    // keyboard, as the native list did: arrows, Enter and Esc stay with it.
    if (e.target && e.target.tagName === "OPTION") return;
    if (e.key === "Escape") {
        if (uxCloseTopLayer()) e.preventDefault();
        return;
    }
    if (e.key === "Tab") {
        uxTrapTab(e);
        return;
    }
    const target = e.target;

    // Keyboard equivalent of right-click on a focused flag row.
    if ((e.key === "ContextMenu" || (e.shiftKey && e.key === "F10")) &&
        target && target.classList && target.classList.contains("config-item") &&
        typeof showContextMenu === "function") {
        e.preventDefault();
        const r = target.getBoundingClientRect();
        showContextMenu({
            preventDefault() {},
            clientX: r.left + 24,
            clientY: r.bottom - 4,
            fromKeyboard: true,
        }, target);
        return;
    }

    if ((e.key === "Enter" || e.key === " ") && uxActivate(e)) return;
    if (uxIsTyping(target)) return; // shortcuts never fire while typing (Esc excepted)

    // Up/Down walk the items of an open menu.
    if ((e.key === "ArrowDown" || e.key === "ArrowUp") && target && target.closest) {
        const menu = target.closest('[role="menu"]');
        if (menu) {
            const items = Array.from(menu.querySelectorAll('[role="menuitem"]')).filter(
                (el) => el.offsetParent !== null,
            );
            if (items.length) {
                e.preventDefault();
                const i = items.indexOf(target.closest('[role="menuitem"]'));
                const n = e.key === "ArrowDown"
                    ? (i + 1) % items.length
                    : (i <= 0 ? items.length - 1 : i - 1);
                items[n].focus();
            }
            return;
        }
    }

    if (uxTopModal() || uxMenuOpen()) return;

    const ctrl = e.ctrlKey || e.metaKey;
    const k = e.key;
    // Settings › Keyboard shortcuts decides the keys (uxShortcutMap).
    if (uxShortcutIs(e, "search")) {
        if (focusTabSearch()) e.preventDefault();
        return;
    }
    if (uxShortcutIs(e, "apply")) {
        e.preventDefault();
        const btn = document.getElementById("inject-btn");
        if (btn && !btn.disabled && typeof applyFlags === "function") applyFlags();
        return;
    }
    if (currentTab !== "editor") return;
    if (target && target.closest && target.closest(".sidebar")) return;
    if (uxShortcutIs(e, "select_all")) {
        e.preventDefault();
        if (typeof selectAllVisibleConfigFlags === "function") selectAllVisibleConfigFlags();
        return;
    }
    if (uxShortcutIs(e, "remove")) {
        if (selectedConfigFlags.length && typeof removeFlags === "function") {
            e.preventDefault();
            removeFlags();
        }
        return;
    }
    if (uxShortcutIs(e, "edit_value")) {
        if (typeof focusValueEditor === "function" && focusValueEditor()) e.preventDefault();
        return;
    }
    if (ctrl || e.altKey) return;
    if (k === "ArrowDown" || k === "ArrowUp") {
        if (typeof moveConfigSelection === "function") {
            e.preventDefault();
            moveConfigSelection(k === "ArrowDown" ? 1 : -1);
        }
        return;
    }
});

// ===== Dropdowns: keep the native width =====
// A styled dropdown list (appearance: base-select, css/forms.css) sizes its
// box to the chosen option, so the box would jump each time the choice
// changes. The native box fits the longest option: measure that once per
// <select> into --ux-select-fit, which forms.css uses as its min-width.
function uxFitSelects(root) {
    try {
        if (!CSS.supports("appearance", "base-select")) return;
        const ctx = (uxFitSelects._ctx ||= document.createElement("canvas").getContext("2d"));
        (root || document).querySelectorAll("select").forEach((s) => {
            const cs = getComputedStyle(s);
            if (cs.appearance !== "base-select") return;
            ctx.font = `${cs.fontStyle} ${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
            let text = 0;
            for (const o of s.options) text = Math.max(text, ctx.measureText(o.label).width);
            const px = (v) => parseFloat(v) || 0;
            const w = Math.ceil(text + px(cs.paddingLeft) + px(cs.paddingRight) +
                px(cs.borderLeftWidth) + px(cs.borderRightWidth));
            s.style.setProperty("--ux-select-fit", w + "px");
        });
    } catch (_) {}
}
uxFitSelects();

// ===== Dropdowns: open on the side where the list fits =====
// Decided just before a list opens (css/forms.css reads .ux-dd-up): below
// its box when it fits there, above when it only fits above, and when it
// fits on neither side, the roomier one (the list then shrinks and
// scrolls). It never runs off the window, and it follows its box while
// the page scrolls.
function uxSelectOpen(s) {
    try {
        return s.matches(":open");
    } catch (_) {
        return false;
    }
}

function uxPlaceSelect(s) {
    if (!s || s.disabled || uxSelectOpen(s)) return;
    try {
        if (getComputedStyle(s).appearance !== "base-select") return;
    } catch (_) {
        return;
    }
    const r = s.getBoundingClientRect();
    const rows = Math.max(1, Array.from(s.options).filter((o) => !o.hidden).length);
    // The real height once it has been open; an estimate (30px a row plus
    // padding, border and the 4px gap) before that.
    const need = s._uxListH || rows * 30 + 16;
    const below = window.innerHeight - r.bottom - 6;
    const above = r.top - 6;
    s.classList.toggle("ux-dd-up", need > below && above > below);
    // Remember the list's real height for the next time it opens.
    requestAnimationFrame(() => requestAnimationFrame(() => {
        if (!uxSelectOpen(s)) return;
        const boxes = Array.from(s.options).map((o) => o.getBoundingClientRect()).filter((b) => b.height);
        if (!boxes.length) return;
        const h = Math.max(...boxes.map((b) => b.bottom)) - Math.min(...boxes.map((b) => b.top));
        // Only a list that was not squeezed shows its full height.
        const shown = s.querySelector("option") && s.options.length === boxes.length;
        if (shown && h > 0) s._uxListH = Math.max(s._uxListH || 0, Math.ceil(h + 16));
    }));
}

document.addEventListener("pointerdown", (e) => {
    const s = e.target && e.target.closest ? e.target.closest("select") : null;
    if (s) uxPlaceSelect(s);
}, true);
document.addEventListener("keydown", (e) => {
    if (e.target && e.target.tagName === "SELECT") uxPlaceSelect(e.target);
}, true);

// Shortcut buttons with the defaults until the saved settings arrive.
if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", () => uxRenderShortcuts());
} else {
    uxRenderShortcuts();
}
// Once more after load, in case a stylesheet arrived late (boot-theme.js retry).
window.addEventListener("load", () => uxFitSelects());

// One highlighted row in an open list, as in the native one: the focused
// row (css/forms.css), and the pointer moves the focus as the arrows do.
document.addEventListener("mousemove", (e) => {
    const o = e.target;
    if (!o || o.tagName !== "OPTION" || o.disabled || o === document.activeElement) return;
    try {
        if (o.closest("select").matches(":open")) o.focus({ preventScroll: true });
    } catch (_) {}
});
