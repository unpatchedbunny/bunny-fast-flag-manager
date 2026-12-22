// Bunny Fast Flag Manager UI: Browser tab: search and edit every flag.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// ===== Browser tab: search every flag, edit it in place =====
const BROWSER_ROW_H = 32;
const browserState = {
    term: "",
    addedOnly: false,
    hideServer: browserHideServerSaved(),
    first: -1,
    reqId: 0,
    timer: null,
    poll: null,
    bound: false,
    rerendering: false, // rows are being replaced: their blur isn't the user's
    menuReturn: null,   // focus goes back here when the copy menu closes
};

// Values typed into a row's box but not committed yet, by flag name. A
// re-render (scroll, refresh, live poll) puts them back instead of
// wiping what the user is typing.
const browserDrafts = new Map();

function browserDraft(el) {
    const row = el.closest(".browser-row");
    if (!row) return;
    const name = row.dataset.name;
    if (el.value === el.defaultValue) browserDrafts.delete(name);
    else browserDrafts.set(name, el.value);
    if (browserDrafts.size > 200) browserDrafts.delete(browserDrafts.keys().next().value);
    row.classList.remove("err");
}

// Which editor has focus (and where the caret is) before rows are rebuilt.
function browserCaptureFocus(content) {
    const a = document.activeElement;
    if (!a || !content.contains(a) || !a.matches("[data-edit]")) return null;
    const row = a.closest(".browser-row");
    if (!row) return null;
    const keep = { name: row.dataset.name, start: null, end: null, dir: null };
    if (a.tagName === "INPUT") {
        keep.start = a.selectionStart;
        keep.end = a.selectionEnd;
        keep.dir = a.selectionDirection;
    }
    return keep;
}

function browserRestoreEdits(content, keep) {
    if (browserDrafts.size) {
        content.querySelectorAll(".browser-row").forEach((row) => {
            const d = browserDrafts.get(row.dataset.name);
            const inp = d !== undefined ? row.querySelector("input[data-edit]") : null;
            if (inp) inp.value = d;
        });
    }
    if (!keep) return;
    const row = Array.from(content.querySelectorAll(".browser-row")).find(
        (r) => r.dataset.name === keep.name,
    );
    const ed = row && row.querySelector("[data-edit]");
    if (!ed) return; // scrolled out of view: the draft waits for it
    ed.focus({ preventScroll: true });
    if (ed.tagName === "INPUT" && keep.start != null) {
        try {
            ed.setSelectionRange(keep.start, keep.end, keep.dir || "none");
        } catch (_) {}
    }
}

function browserLiveEnabled() {
    try {
        return localStorage.getItem("ffm_browser_live") !== "0";
    } catch (e) {
        return true;
    }
}

function browserToggleLive(on) {
    try {
        localStorage.setItem("ffm_browser_live", on ? "1" : "0");
    } catch (e) {}
}

function browserHideServerSaved() {
    try {
        return localStorage.getItem("ffm_browser_hide_server") !== "0";
    } catch (e) {
        return true;
    }
}

function browserToggleServer(hide) {
    browserState.hideServer = !!hide;
    try {
        localStorage.setItem("ffm_browser_hide_server", hide ? "1" : "0");
    } catch (e) {}
    const vp = document.getElementById("browser-viewport");
    if (vp) vp.scrollTop = 0;
    browserRender(true);
}

function browserToggleAdded(on) {
    browserState.addedOnly = !!on;
    const vp = document.getElementById("browser-viewport");
    if (vp) vp.scrollTop = 0;
    browserRender(true);
}

function browserOnSearch(v) {
    clearTimeout(browserState.timer);
    browserState.timer = setTimeout(() => {
        browserState.term = (v || "").trim();
        const vp = document.getElementById("browser-viewport");
        if (vp) vp.scrollTop = 0;
        browserRender(true);
    }, 120);
}

function browserOpen() {
    const vp = document.getElementById("browser-viewport");
    if (vp && !browserState.bound) {
        browserState.bound = true;
        vp.addEventListener("scroll", () => {
            browserCloseCopyMenu();
            browserRender(false);
        }, { passive: true });
        window.addEventListener("resize", () => {
            if (currentTab === "browser") browserRender(true);
        });
    }
    const live = document.getElementById("browser-live");
    if (live) live.checked = browserLiveEnabled();
    const srvOnly = document.getElementById("browser-hide-server");
    if (srvOnly) srvOnly.checked = browserState.hideServer;
    browserRender(true);
    if (!browserState.poll) browserState.poll = setInterval(browserPoll, 2000);
    setTimeout(() => {
        const sEl = document.getElementById("browser-search");
        if (sEl && !browserEditing()) sEl.focus();
    }, 60);
}

function browserClose() {
    if (browserState.poll) clearInterval(browserState.poll);
    browserState.poll = null;
}

function browserPoll() {
    if (currentTab !== "browser") {
        browserClose();
        return;
    }
    browserRender(true, true);
}

function browserEditing() {
    const a = document.activeElement;
    return !!(a && a.closest && a.closest("#browser-content") &&
        (a.tagName === "INPUT" || a.tagName === "SELECT"));
}

function browserShow(v) {
    if (v === null || v === undefined) return "—";
    if (v === "") return '""';
    return String(v);
}

// Light theme = dark body text. Decides how "changed" values are highlighted.
function browserThemeIsLight() {
    const m = /rgba?\((\d+),\s*(\d+),\s*(\d+)/.exec(getComputedStyle(document.body).color || "");
    if (!m) return false;
    const lum = (0.299 * +m[1] + 0.587 * +m[2] + 0.114 * +m[3]) / 255;
    return lum < 0.5;
}

// Where the Server value came from, for its tooltip.
function browserServerTip(r) {
    if (r.server_src === "live")
        return "Server value, read live";
    if (r.server_src === "saved") {
        const when = r.server_seen ? new Date(r.server_seen * 1000).toLocaleString() : "earlier";
        return `Server value, read ${when}`;
    }
    if (r.added)
        return "Unknown while your value is set";
    return "Read when Roblox runs";
}

// When a flag's value reaches Roblox: badge text,
// what the coverage line calls it, and the explanation.
const BROWSER_ROUTES = {
    start: ["Start", "from start", "Written just before Roblox starts (Settings › Write flags before Roblox starts)"],
    live: ["Live", "live", "Changes the running game right away (rejoin a server if you don't see a difference)"],
    restart: ["Restart", "at restart", "Applies the next time Roblox starts"],
    ignored: ["Ignored", "ignored", "Roblox doesn't let Bunny Fast Flag Manager change this flag"],
    missing: ["Missing", "not in this build", "This flag doesn't exist in your Roblox version"],
    fps: ["FPS", "FPS unlocker", "FPS Unlocker sets the frame rate instead (Settings › Performance)"],
};
const BROWSER_TEXT_NOTE = " · text longer than 15 characters applies only after a Roblox restart";

function browserRouteTip(r) {
    const d = BROWSER_ROUTES[r.route];
    if (!d) return "";
    return d[2] + (r.text && r.route !== "missing" && r.route !== "fps" ? BROWSER_TEXT_NOTE : "");
}

function browserRouteHtml(r) {
    const d = BROWSER_ROUTES[r.route];
    if (!d) return "";
    return `<span class="b-route r-${r.route}" title="${escHtml(browserRouteTip(r))}">${d[0]}</span>`;
}

// "35,141 live · 1,039 ignored · Yours: 111 live", from {route: count}.
function browserRouteCounts(counts) {
    return Object.keys(BROWSER_ROUTES)
        .filter((k) => counts && counts[k] > 0)
        .map((k) => `${counts[k].toLocaleString()} ${BROWSER_ROUTES[k][1]}`)
        .join(", ");
}

function browserSetCoverage(c) {
    const el = document.getElementById("browser-cover");
    if (!el) return;
    if (!c || !c.routes) {
        el.textContent = "";
        el.title = "";
        return;
    }
    let t = "All flags: " + browserRouteCounts(c.routes);
    const mine = browserRouteCounts(c.mine);
    if (mine) t += " · Your enabled flags: " + mine;
    // One chip per route that has flags, then one for the user's own.
    const chip = (k, n) =>
        `<span class="b-chip b-chip-route r-${k}" title="${escHtml(BROWSER_ROUTES[k][0] + ": " + BROWSER_ROUTES[k][2])}">` +
        `${escHtml(BROWSER_ROUTES[k][0])} <b>${n.toLocaleString()}</b></span>`;
    let html = Object.keys(BROWSER_ROUTES)
        .filter((k) => c.routes[k] > 0)
        .map((k) => chip(k, c.routes[k]))
        .join("");
    const mineTotal = Object.keys(BROWSER_ROUTES)
        .reduce((s, k) => s + ((c.mine && c.mine[k]) || 0), 0);
    if (mineTotal > 0) {
        html += `<span class="b-chip b-chip-mine" title="${escHtml("Your enabled flags: " + mine)}">Yours <b>${mineTotal.toLocaleString()}</b></span>`;
    }
    el.innerHTML = html;
    el.title = `${(c.total || 0).toLocaleString()} flags in this Roblox version`;
}

function browserRowHtml(r) {
    let editor;
    if (r.type === "bool") {
        const v = (r.value || "").toLowerCase();
        editor = `<select data-edit aria-label="Value for ${escHtml(r.name)}" onchange="browserCommit(this)">` +
            `<option value=""${r.added ? "" : " selected"}>—</option>` +
            `<option value="true"${v === "true" ? " selected" : ""}>True</option>` +
            `<option value="false"${v === "false" ? " selected" : ""}>False</option></select>`;
    } else {
        const ph = r.current != null ? r.current : (r.original != null ? r.original : "");
        editor = `<input data-edit type="text" spellcheck="false" autocomplete="off"` +
            ` value="${escHtml(r.value != null ? r.value : "")}" placeholder="${escHtml(ph)}"` +
            ` aria-label="New value for ${escHtml(r.name)}"` +
            ` oninput="browserDraft(this)" onkeydown="browserKey(event, this)" onblur="browserBlur(this)">`;
    }
    const cls = "browser-row browser-grid" + (r.added ? " added" : "") +
        (r.added && !r.enabled ? " disabled" : "");
    const tip = `${r.name} · ${r.type}`;
    const resetTip = (typeof flagResetTarget === "string" && flagResetTarget === "original")
        ? "Reset to original"
        : "Reset to server value";
    const reset = r.added
        ? `<button class="b-reset" onclick="browserReset(this)" title="${resetTip}">Reset</button>`
        : "";
    const copy = `<button class="b-copy" title="Copy or reset" aria-label="Copy or reset ${escHtml(r.name)}" aria-haspopup="menu" onclick="browserOpenCopyMenu(event, this.closest('.browser-row').dataset.name)">` +
        `<svg viewBox="0 0 16 16" aria-hidden="true"><path fill="currentColor" d="M6 1.5h4a1 1 0 0 1 1 1V4h1.5A1.5 1.5 0 0 1 14 5.5v8A1.5 1.5 0 0 1 12.5 15h-9A1.5 1.5 0 0 1 2 13.5v-8A1.5 1.5 0 0 1 3.5 4H5V2.5a1 1 0 0 1 1-1zm1 1v1.5h2V2.5H7zM3.5 5.5v8h9v-8h-9z"/></svg></button>`;
    return `<div class="${cls}" data-name="${escHtml(r.name)}" title="${escHtml(tip)}" oncontextmenu="browserOpenCopyMenu(event, this.dataset.name)">` +
        `<span class="b-prefix">${escHtml(r.prefix || "")}</span>` +
        `<span class="b-name">${browserRouteHtml(r)}${escHtml(r.bare)}</span>` +
        `<span class="b-orig"${r.runtime ? ' title="No built-in value"' : ""}>${escHtml(browserShow(r.original))}</span>` +
        `<span class="b-srv${r.server_src === "saved" ? " saved" : ""}" data-srv title="${escHtml(browserServerTip(r))}">${escHtml(browserShow(r.server))}</span>` +
        `<span class="b-cur${r.changed ? " changed" : ""}" data-cur>${escHtml(browserShow(r.current))}</span>` +
        `<span class="b-edit">${editor}</span>` +
        `<span class="b-act">${copy}${reset}</span></div>`;
}

function browserSetLiveStatus(live) {
    const el = document.getElementById("browser-live-state");
    if (!el || !live) return;
    // A short label on the chip; the full explanation in its tooltip.
    let label;
    let t;
    let c = "off";
    if (!live.attached) {
        label = "Roblox not running";
        t = "Edits apply when Roblox starts";
    } else if (live.json_only) {
        label = "Applies on restart";
        t = live.reason || "Edits apply when Roblox restarts";
    } else if (live.gated) {
        label = "Reading Roblox…";
        t = "Bunny Fast Flag Manager is reading this Roblox version; edits are saved until then";
        c = "warn";
    } else if (live.paused) {
        label = "Flags off";
        t = "Flags are off: edits are saved and apply when you turn flags on";
        c = "warn";
    } else if (live.readable) {
        label = "Live";
        t = "Edits apply instantly";
        c = "ok";
    } else {
        label = "Preparing live values";
        t = live.reason || "Preparing…";
        c = "busy";
    }
    el.innerHTML = `<i class="b-chip-dot"></i>${escHtml(label)}`;
    el.title = t;
    el.className = "b-chip browser-live-state " + c;
}

function browserMsg(text, cls) {
    const el = document.getElementById("browser-msg");
    if (!el) return;
    el.textContent = text || "";
    el.title = text || "";
    el.className = "b-chip browser-msg" + (cls ? " " + cls : "");
}

async function browserRender(force, pollOnly) {
    if (!(window.studioBridge && studioBridge.api && studioBridge.api.browser_query)) return;
    const vp = document.getElementById("browser-viewport");
    const content = document.getElementById("browser-content");
    const spacer = document.getElementById("browser-spacer");
    if (!vp || !content || !spacer) return;
    const first = Math.max(0, Math.floor(vp.scrollTop / BROWSER_ROW_H) - 4);
    const count = Math.ceil((vp.clientHeight || 600) / BROWSER_ROW_H) + 8;
    if (!force && first === browserState.first) return;
    browserState.first = first;
    const id = ++browserState.reqId;
    let res;
    try {
        res = await studioBridge.api.browser_query(
            browserState.term, first, count, browserState.addedOnly, browserState.hideServer);
    } catch (e) {
        return;
    }
    if (id !== browserState.reqId || !res) return;   // a newer request won
    spacer.style.height = res.total * BROWSER_ROW_H + "px";
    content.style.transform = `translateY(${first * BROWSER_ROW_H}px)`;
    if (pollOnly && browserEditing()) {
        // Keep the field being typed in: refresh only live values.
        for (const r of res.rows) {
            const row = content.querySelector(`.browser-row[data-name="${CSS.escape(r.name)}"]`);
            const cur = row && row.querySelector("[data-cur]");
            if (cur) {
                cur.textContent = browserShow(r.current);
                cur.classList.toggle("changed", !!r.changed);
            }
            const srv = row && row.querySelector("[data-srv]");
            if (srv) {
                srv.textContent = browserShow(r.server);
                srv.title = browserServerTip(r);
                srv.classList.toggle("saved", r.server_src === "saved");
            }
        }
    } else {
        // Rebuild the rows, then put back typed-but-unsaved values and
        // the caret of the box being edited.
        const keep = browserCaptureFocus(content);
        browserState.rerendering = true;
        try {
            content.innerHTML = res.rows.map(browserRowHtml).join("");
        } finally {
            browserState.rerendering = false;
        }
        browserRestoreEdits(content, keep);
    }
    content.classList.toggle("is-light", browserThemeIsLight());
    for (const r of res.rows) {
        const prev = browserRows.get(r.name);
        browserRows.set(r.name, prev && pollOnly && browserEditing() ? Object.assign(prev, { current: r.current, server: r.server }) : r);
    }
    if (browserRows.size > 2000) browserRows = new Map(res.rows.map((r) => [r.name, r]));
    const countEl = document.getElementById("browser-count");
    if (countEl) {
        countEl.textContent = res.total === res.all
            ? `${(res.all || 0).toLocaleString()} flags`
            : `${res.total.toLocaleString()} / ${(res.all || 0).toLocaleString()}`;
    }
    const empty = document.getElementById("browser-empty");
    if (empty) empty.style.display = res.all ? "none" : "";
    browserSetLiveStatus(res.live);
    browserSetCoverage(res.coverage);
}

function browserKey(ev, el) {
    if (ev.key === "Enter" && !ev.isComposing) {
        ev.preventDefault();
        browserCommit(el);
    } else if (ev.key === "Escape") {
        ev.preventDefault();
        ev.stopPropagation();
        const row = el.closest(".browser-row");
        if (row) browserDrafts.delete(row.dataset.name);
        el.value = el.defaultValue;
        el.blur();
    }
}

function browserBlur(el) {
    // A blur caused by the row being rebuilt is not the user leaving it.
    if (browserState.rerendering || !el.isConnected) return;
    const v = el.value.trim();
    if (v !== "" && v !== el.defaultValue.trim()) browserCommit(el);
}

// allowlisted === false: Roblox ignores the flag in ClientAppSettings.json, so
// "restart Roblox" never applies it; only a live write does.
function browserLiveText(name, value, live, allowlisted) {
    const head = `${name} = ${value}`;
    const ignored = allowlisted === false;
    if (!live) return `${head} saved.` + (ignored ? " Roblox won't load this flag from its settings file; it only works while Bunny Fast Flag Manager writes it into the running game." : "");
    switch (live.reason) {
        case "written":
            return `${head} applied to the running game` + (live.verified ? " ✓" : " (could not confirm)") +
                (ignored ? ". Roblox won't load it from its settings file, so it lasts until Roblox closes." : "");
        case "auto_apply":
            return `${head} saved; Auto Apply is applying it.`;
        case "not_attached":
            return ignored
                ? `${head} saved, not applied: Roblox won't load this flag from its settings file. Apply it while Roblox runs, or turn on Auto Apply.`
                : `${head} saved; applies when Roblox starts.`;
        case "json_only_type":
            return ignored
                ? `${head} saved, not applied: it can't be changed while Roblox runs, and Roblox won't load it from its settings file.`
                : `${head} saved; Roblox reads this flag only at startup, so restart Roblox.`;
        case "gated":
            return `${head} saved; not applied yet — Bunny Fast Flag Manager is still reading this Roblox version.`;
        case "paused":
            return `${head} saved; flags are off.`;
        case "busy":
            return `${head} saved; an apply is running and will include it.`;
        case "no_address":
            return ignored
                ? `${head} saved, not applied yet: Roblox hasn't loaded this flag. Wait a few seconds and set it again.`
                : `${head} saved; Roblox hasn't loaded this flag yet, so it applies the next time Roblox starts.`;
        default:
            return `${head} saved; live write failed (${live.reason}).`;
    }
}

async function browserCommit(el) {
    const row = el.closest(".browser-row");
    if (!row || el.dataset.busy) return;
    const name = row.dataset.name;
    const value = el.value.trim();
    if (value === "") return;
    if (el.tagName === "INPUT" && value === el.defaultValue.trim()) return;
    el.dataset.busy = "1";
    row.classList.remove("ok", "err");
    row.classList.add("saving");
    let res;
    try {
        res = await studioBridge.api.browser_set(name, value, browserLiveEnabled());
    } catch (e) {
        res = { ok: false, error: String(e) };
    }
    delete el.dataset.busy;
    row.classList.remove("saving");
    if (!res || !res.ok) {
        row.classList.add("err");
        browserMsg((res && res.error) || "Could not set the flag.", "err");
        return;
    }
    browserDrafts.delete(name);
    if (el.tagName === "INPUT") el.defaultValue = value;
    row.classList.add("ok");
    browserMsg(browserLiveText(name, value, res.live, res.allowlisted),
        res.live && res.live.ok ? "ok" : "");
    if (typeof refreshConfig === "function") refreshConfig();
    el.blur();
    browserRender(true);
}

// ----- Browser: copy menu -----
let browserRows = new Map();   // name -> last row data on screen

async function browserCopyText(text) {
    try {
        await navigator.clipboard.writeText(text);
    } catch (_) {
        const ta = document.createElement("textarea");
        ta.value = text;
        ta.style.position = "fixed";
        ta.style.opacity = "0";
        document.body.appendChild(ta);
        ta.select();
        document.execCommand("copy");
        document.body.removeChild(ta);
    }
}

function browserOpenCopyMenu(ev, name) {
    if (ev && ev.type === "contextmenu" && ev.target.closest("input, select")) return;
    if (ev) {
        ev.preventDefault();
        ev.stopPropagation();
    }
    const r = browserRows.get(name);
    const menu = document.getElementById("browser-copy-menu");
    if (!r || !menu) return;
    const cur = r.current != null ? String(r.current) : null;
    const org = r.original != null ? String(r.original) : null;
    const srv = r.server != null ? String(r.server) : null;
    const items = [
        ["Name", r.bare],
        ["Prefix + Name", r.name],
        ["Prefix + Name + Current", cur != null ? JSON.stringify(r.name) + ": " + JSON.stringify(cur) : null],
        ["Original", org],
        ["Server", srv],
        ["Current", cur],
    ];
    // Added flags can also be reset from here, to either value (each falls
    // back to the other while it is unknown).
    const resets = r.added ? [
        ["Reset to Server", srv != null ? srv : org, "server"],
        ["Reset to Original", org != null ? org : srv, "original"],
    ] : [];
    const show = (val) => escHtml(val == null ? "—" : (val === "" ? '""' : val));
    menu.innerHTML = `<div class="bcm-title">${escHtml(r.name)}</div>` +
        items.map(([label, val], i) =>
            `<div class="bcm-item${val == null ? " disabled" : ""}" data-i="${i}" role="menuitem"` +
            (val == null ? ` aria-disabled="true" tabindex="-1">` : ` tabindex="0">`) +
            `<span>${label}</span><span class="bcm-val">${show(val)}</span></div>`,
        ).join("") +
        (resets.length ? `<div class="bcm-sep" role="separator"></div>` : "") +
        resets.map(([label, val], i) =>
            `<div class="bcm-item" data-r="${i}" role="menuitem" tabindex="0" title="Put back and remove from your flags">` +
            `<span>${label}</span><span class="bcm-val">${show(val)}</span></div>`,
        ).join("");
    menu.onclick = async (e) => {
        const it = e.target.closest(".bcm-item");
        if (!it || it.classList.contains("disabled")) return;
        if (it.dataset.r !== undefined) {
            browserCloseCopyMenu();
            await browserResetName(r.name, resets[+it.dataset.r][2]);
            return;
        }
        const [label, val] = items[+it.dataset.i];
        await browserCopyText(String(val));
        browserMsg(`Copied ${label}: ${val}`, "ok");
        browserCloseCopyMenu();
    };
    const a = document.activeElement;
    browserState.menuReturn = a && a !== document.body && !menu.contains(a) ? a : null;
    menu.classList.add("visible");
    let x = ev ? ev.clientX : 100;
    let y = ev ? ev.clientY : 100;
    // Opened from the keyboard (no pointer position): sit under the button.
    if (ev && !ev.clientX && !ev.clientY && ev.currentTarget && ev.currentTarget.getBoundingClientRect) {
        const rb = ev.currentTarget.getBoundingClientRect();
        x = rb.left;
        y = rb.bottom + 2;
    }
    const w = menu.offsetWidth;
    const h = menu.offsetHeight;
    const left = Math.max(4, Math.min(x, window.innerWidth - w - 8));
    const top = Math.max(4, Math.min(y, window.innerHeight - h - 8));
    menu.style.left = left + "px";
    menu.style.top = top + "px";
    if (typeof uxMenuOrigin === "function") uxMenuOrigin(menu, x - left, y - top);
    const first = menu.querySelector('.bcm-item[tabindex="0"]');
    if (first) setTimeout(() => {
        if (menu.classList.contains("visible")) first.focus({ preventScroll: true });
    }, 20);
}

function browserCloseCopyMenu() {
    const menu = document.getElementById("browser-copy-menu");
    if (!menu) return;
    const wasOpen = menu.classList.contains("visible");
    const focusInside = menu.contains(document.activeElement);
    if (wasOpen && typeof uxGhostOut === "function") uxGhostOut(menu, "menu");
    menu.classList.remove("visible");
    const ret = browserState.menuReturn;
    browserState.menuReturn = null;
    if (wasOpen && focusInside && ret && ret.isConnected && ret.offsetParent !== null) {
        try {
            ret.focus({ preventScroll: true });
        } catch (_) {}
    }
}

document.addEventListener("mousedown", (e) => {
    const menu = document.getElementById("browser-copy-menu");
    if (menu && menu.classList.contains("visible") && !menu.contains(e.target)) {
        browserCloseCopyMenu();
    }
});

async function browserReset(btn) {
    const row = btn.closest(".browser-row");
    if (!row) return;
    btn.disabled = true;
    await browserResetName(row.dataset.name, null);
}

// target: "server" | "original" (null = the "Reset flags to" setting).
async function browserResetName(name, target) {
    try {
        const r = await studioBridge.api.browser_reset(name, target || null);
        const what = r && r.source === "server" ? "server value" : "original value";
        browserMsg(r && r.reverted
            ? `${name} reset to its ${what} (${browserShow(r.value)}) and removed.`
            : `${name} removed from your flags.`, "ok");
    } catch (e) {
        browserMsg(String(e), "err");
        showToast("Reset failed: " + errText(e), { type: "error" });
    }
    browserDrafts.delete(name);
    if (typeof refreshConfig === "function") refreshConfig();
    browserRender(true);
}
