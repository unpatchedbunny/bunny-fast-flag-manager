// Bunny Fast Flag Manager UI: Flag context menu, binds and sequences.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// === Context Menu & Binds ===

function positionPopup(el, e) {
    // Show temporarily to measure
    const originalDisplay = el.style.display;
    el.style.visibility = "hidden";
    el.style.display = "flex";

    // Layout size, not getBoundingClientRect(): the open animation scales
    // the menu, which would under-measure it near the window edge.
    const w = el.offsetWidth || 280;
    const h = el.offsetHeight || 160;

    el.style.display = originalDisplay;
    el.style.visibility = "visible";

    let x = e.clientX;
    let y = e.clientY;

    // Keep a visible gap between the popup and the window
    // edges so it doesn't hug the wall.
    const pad = window.innerWidth < 900 ? 12 : 16;
    if (x + w > window.innerWidth - pad)
        x = window.innerWidth - w - pad;
    if (y + h > window.innerHeight - pad)
        y = window.innerHeight - h - pad;
    if (x < pad) x = pad;
    if (y < pad) y = pad;

    el.style.left = x + "px";
    el.style.top = y + "px";
    if (typeof uxMenuOrigin === "function") uxMenuOrigin(el, e.clientX - x, e.clientY - y);
}

// Focus the first item of a just-opened menu (keyboard users land inside).
function focusFirstMenuItem(menu) {
    setTimeout(() => {
        if (!menu || menu.style.display === "none") return;
        const first = menu.querySelector('[role="menuitem"], button:not([disabled])');
        if (first) first.focus({ preventScroll: true });
    }, 30);
}

let currentContextMenuTarget = null;
// Where focus goes back to when a menu closes.
let _menuReturnFocus = null;

// target: "server" | "original" (null = the "Reset flags to" setting).
async function revertFlagToOriginal(fname, target) {
    try {
        closeContextMenu();
        await studioBridge.api.revert_flag_to_original(fname, target || null);
        await refreshConfig();
    } catch (e) {
        console.error(e);
        showToast("Reset failed: " + errText(e), { type: "error" });
    }
}

// Marks the entry the "Reset flags to" setting uses for every other reset.
function resetDefaultTag(target) {
    const cur = typeof flagResetTarget === "string" ? flagResetTarget : "server";
    return cur === target
        ? `<span style="font-size:10px; color:var(--text-dark);" title="Settings › Reset flags to">default</span>`
        : "";
}

async function removeUnavailableFlags() {
    showConfirmModal(
        "Remove unavailable flags",
        "Remove every flag that didn't apply in the last Apply: flags that only work after a Roblox restart and flags that couldn't be applied at all. You can undo this from History.",
        async () => {
            try {
                const r = await studioBridge.api.remove_unavailable_flags();
                await refreshConfig();
                // Only failures get a toast; a removal shows in the list itself.
                if (r && r.ok === false) showToast("Remove failed: " + apiErr(r), { type: "error" });
            } catch (e) {
                console.error(e);
                showToast("Remove failed: " + errText(e), { type: "error" });
            }
        },
        { okLabel: "Remove" },
    );
}

function closeContextMenu() {
    // A bind capture started from the menu ends with it.
    if (isBinding) cancelKeyCapture("menu-closed");

    const menu = document.getElementById("context-menu");
    const wasOpen =
        !!(menu && menu.classList.contains("visible") && menu.style.display !== "none");
    const pcm = document.getElementById("preset-cm");
    const presetWasOpen = !!(pcm && pcm.style.display && pcm.style.display !== "none");
    const focusInside =
        (menu && menu.contains(document.activeElement)) ||
        (pcm && pcm.contains(document.activeElement));
    // Fade a copy out; the real menus still hide right now.
    if (typeof uxGhostOut === "function") {
        if (wasOpen) uxGhostOut(menu, "menu");
        if (presetWasOpen) uxGhostOut(pcm, "menu");
    }
    if (menu) {
        menu.classList.remove("visible");
        menu.style.display = "none";
    }
    if (pcm) pcm.style.display = "none";

    // Clear the settings-open glow from any preset card.
    document
        .querySelectorAll(".preset-card.settings-open")
        .forEach((n) => n.classList.remove("settings-open"));

    const catcher = document.getElementById("cm-click-catcher");
    if (catcher) catcher.style.display = "none";

    // Remove editing background from active flag
    document
        .querySelectorAll(".config-item.editing-flag")
        .forEach((n) => n.classList.remove("editing-flag"));

    // Resume hotkeys
    if (window.studioBridge && studioBridge.api) {
        studioBridge.api.set_hotkeys_inhibited(false);
    }

    // Give focus back to whatever opened the menu.
    if ((wasOpen || presetWasOpen) && _menuReturnFocus) {
        const ret = _menuReturnFocus;
        _menuReturnFocus = null;
        const a = document.activeElement;
        if ((focusInside || !a || a === document.body) && ret.isConnected && ret.offsetParent !== null) {
            try {
                ret.focus({ preventScroll: true });
            } catch (_) {}
        }
    }
}
let isDraggingCM = false;
let cmDragOffsetX = 0;
let cmDragOffsetY = 0;

// Pointer capture keeps the drag attached even when the button is
// released outside the window.
function startDragContextMenu(e) {
    if (e.button !== 0) return; // Only left click
    if (e.target.closest && e.target.closest(".cm-copy-btn")) return;
    isDraggingCM = true;
    const menu = document.getElementById("context-menu");
    const handle = document.getElementById("cm-drag-handle");
    cmDragOffsetX = e.clientX - menu.offsetLeft;
    cmDragOffsetY = e.clientY - menu.offsetTop;
    if (handle && e.pointerId !== undefined && handle.setPointerCapture) {
        try {
            handle.setPointerCapture(e.pointerId);
        } catch (_) {}
    }
    window.addEventListener("pointermove", dragContextMenu);
    window.addEventListener("pointerup", stopDragContextMenu);
    window.addEventListener("pointercancel", stopDragContextMenu);
    window.addEventListener("blur", stopDragContextMenu);
    if (handle) handle.style.cursor = "grabbing";
}

function dragContextMenu(e) {
    if (!isDraggingCM) return;
    if (e.buttons === 0) {
        // The release happened where we couldn't see it.
        stopDragContextMenu();
        return;
    }
    e.preventDefault();
    const menu = document.getElementById("context-menu");

    let newX = e.clientX - cmDragOffsetX;
    let newY = e.clientY - cmDragOffsetY;

    if (newX < 0) newX = 0;
    if (newY < 0) newY = 0;
    if (newX + menu.offsetWidth > window.innerWidth)
        newX = window.innerWidth - menu.offsetWidth;
    if (newY + menu.offsetHeight > window.innerHeight)
        newY = window.innerHeight - menu.offsetHeight;

    menu.style.left = newX + "px";
    menu.style.top = newY + "px";
}

function stopDragContextMenu() {
    if (!isDraggingCM) return;
    isDraggingCM = false;
    window.removeEventListener("pointermove", dragContextMenu);
    window.removeEventListener("pointerup", stopDragContextMenu);
    window.removeEventListener("pointercancel", stopDragContextMenu);
    window.removeEventListener("blur", stopDragContextMenu);
    const handle = document.getElementById("cm-drag-handle");
    if (handle) handle.style.cursor = "grab";
}

async function copyFlagName(ev) {
    if (ev) {
        ev.preventDefault();
        ev.stopPropagation();
    }
    const btn = ev && ev.currentTarget;
    const name = btn
        ? btn.getAttribute("data-fname") || ""
        : "";
    if (!name) return;
    try {
        await navigator.clipboard.writeText(name);
    } catch (_) {
        const ta = document.createElement("textarea");
        ta.value = name;
        document.body.appendChild(ta);
        ta.select();
        document.execCommand("copy");
        document.body.removeChild(ta);
    }
    if (!btn) return;
    btn.classList.add("copied");
    btn.title = "Copied";
    setTimeout(() => {
        btn.classList.remove("copied");
        btn.title = "Copy flag name";
    }, 1200);
}

async function toggleFlagApply(fname) {
    try {
        await studioBridge.api.toggle_flag_apply(fname);
        await refreshConfig();
        // Optional: small delay to let user see the status change before menu closes
        setTimeout(closeContextMenu, 150);
    } catch (e) {
        showToast("Could not change the flag: " + errText(e), { type: "error" });
    }
}

function _seqItemHtml(fname, value) {
    return `
  <div class="seq-item-wrapper">
    <div class="seq-val" contenteditable="true" role="textbox" aria-label="Cycle value" onblur="saveSequence(${jsArg(fname)})" onkeydown="handleSeqKey(event, ${jsArg(fname)})" oninput="this.classList.remove('input-invalid')">${escHtml(value)}</div>
    <div class="delete-val" role="button" tabindex="0" aria-label="Remove this value" onclick="deleteSeqItem(this, ${jsArg(fname)})"></div>
  </div>
`;
}

function showContextMenu(ev, el) {
    ev.preventDefault();
    if (isBinding) cancelKeyCapture("menu-reopened");
    currentContextMenuTarget = el;
    const menu = document.getElementById("context-menu");
    _menuReturnFocus = el;

    // Pause hotkeys while menu is open
    if (window.studioBridge && studioBridge.api) {
        studioBridge.api.set_hotkeys_inhibited(true);
    }

    document
        .querySelectorAll(".config-item.editing-flag")
        .forEach((n) => n.classList.remove("editing-flag"));
    if (el) el.classList.add("editing-flag");

    const fname = el.getAttribute("data-fname");
    const f = (typeof configFlagsByName !== "undefined" && configFlagsByName.get(fname)) || {};
    const ftype = el.getAttribute("data-ftype");
    const fbind = el.getAttribute("data-fbind");
    const funapplybind = el.getAttribute("data-funapplybind");
    const fcycle = Array.isArray(f.cycle_states) ? f.cycle_states.map(String) : [];
    const fenabled = el.getAttribute("data-fenabled") === "true";

    const isLive = el.querySelector(".flag-dot.success") !== null;
    const isJsonOnly =
        el.querySelector(".flag-dot.json-only") !== null;
    const isString = ftype === "string";

    // Every flag name below goes through jsArg (a JSON string literal),
    // never '${...}' quoting, so quotes/backslashes in names can't break out.
    let html = `
          <!-- Header Bar -->
          <div id="cm-drag-handle" style="cursor: grab; font-size: 10px; color: var(--accent); padding: 2px 4px 6px; text-align: center; border-bottom: 1px dashed var(--border-light); font-weight: 600; font-family: var(--font-mono); margin-bottom: 2px;" onpointerdown="startDragContextMenu(event)">
<span class="cm-flag-name">${escHtml(fname)}</span><button type="button" class="cm-copy-btn" title="Copy flag name" aria-label="Copy flag name" data-fname="${escHtml(fname)}" onclick="copyFlagName(event)" onpointerdown="event.stopPropagation()" onmousedown="event.stopPropagation()"><svg viewBox="0 0 16 16" aria-hidden="true"><path fill="currentColor" d="M6 1.5h4a1 1 0 0 1 1 1V4h1.5A1.5 1.5 0 0 1 14 5.5v8A1.5 1.5 0 0 1 12.5 15h-9A1.5 1.5 0 0 1 2 13.5v-8A1.5 1.5 0 0 1 3.5 4H5V2.5a1 1 0 0 1 1-1zm1 1v1.5h2V2.5H7zM3.5 5.5v8h9v-8h-9z"/></svg></button>
          </div>
          <!-- Enable/Disable Card -->
          <div class="cm-card">
<div class="cm-row cm-unapply-action" role="menuitem" tabindex="0" onclick="toggleFlagApply(${jsArg(fname)})">
  <div style="display:flex; align-items:center; gap:10px;">
    <span class="cm-icon-x">✕</span>
    <span>${fenabled ? "Disable" : "Enable"} Flag</span>
  </div>
  <div style="display:flex; gap:4px; align-items:center;">
    ${isLive ? '<span class="cm-status-badge status-live">LIVE</span>' : ""}
    <span class="cm-status-badge ${fenabled ? "status-active" : "status-inactive"}">${fenabled ? "ENABLED" : "DISABLED"}</span>
  </div>
</div>
          </div>
        `;

    // String flags or lacking active live memory patch
    if (isString || isJsonOnly) {
        html += `
<div class="cm-card" style="padding: 8px; border-style: dashed; background: transparent; opacity: 0.6;">
  <div class="cm-label" style="display:flex; gap:6px; align-items:center;">
    <span style="font-size:14px;">⚠️</span> Restart Required (JSON Only)
  </div>
</div>
          `;
    } else {
        const bindText = fbind ? escHtml(prettyBind(fbind)) : "Add Bind";
        const unapplyBindText = funapplybind
            ? escHtml(prettyBind(funapplybind))
            : "Add Bind";

        html += `
<!-- Reset to Server / Original -->
<div class="cm-card">
  <div class="cm-row" role="menuitem" tabindex="0" onclick="revertFlagToOriginal(${jsArg(fname)}, 'server')" title="Set this flag to the value Roblox's servers use">
    <div style="display:flex; align-items:center; gap:10px;">
      <span class="cm-icon-x">↺</span>
      <span>Reset to Server</span>
    </div>
    ${resetDefaultTag("server")}
  </div>
  <div class="cm-row" role="menuitem" tabindex="0" onclick="revertFlagToOriginal(${jsArg(fname)}, 'original')" title="Set this flag to Roblox's built-in value">
    <div style="display:flex; align-items:center; gap:10px;">
      <span class="cm-icon-x">↺</span>
      <span>Reset to Original</span>
    </div>
    ${resetDefaultTag("original")}
  </div>
</div>

<!-- Toggle Bind Card (on/off) -->
<div class="cm-card">
  <div class="cm-row-static">
    <span class="cm-label" style="color:var(--accent);" title="In-game key: flag on/off">Toggle Button</span>
    <div class="cm-hotkey-ctrl">
      <button class="btn-inline" id="cm-unapply-btn" title="${escHtml(funapplybind || "Click, then press a key")}" onclick="startInlineBinding(event, ${jsArg(fname)}, 'unapply_bind')">${unapplyBindText}</button>
      ${funapplybind ? `<button class="btn-inline-remove" aria-label="Remove the toggle bind" onclick="removeInlineBinding(event, ${jsArg(fname)}, 'unapply_bind')">&times;</button>` : ""}
    </div>
  </div>
</div>

<!-- Cycle Bind & Sequence Card -->
<div class="cm-card">
  <div class="cm-row-static" style="border-bottom: 1px dashed var(--border-light); padding-bottom: 10px; margin-bottom: 10px;">
    <span class="cm-label">Cycle Bind & Values</span>
    <div class="cm-hotkey-ctrl">
      <button class="btn-inline" id="cm-bind-btn" title="${escHtml(fbind || "Click, then press a key")}" onclick="startInlineBinding(event, ${jsArg(fname)}, 'bind')">${bindText}</button>
      ${fbind ? `<button class="btn-inline-remove" aria-label="Remove the cycle bind" onclick="removeInlineBinding(event, ${jsArg(fname)}, 'bind')">&times;</button>` : ""}
    </div>
  </div>
  <div class="seq-row" id="sequence-container" data-ftype="${escHtml(ftype || "")}">
        `;

        const states = fcycle.length > 0 ? fcycle : ["", ""];
        states.forEach((state, i) => {
            html += _seqItemHtml(fname, state);
            if (i < states.length - 1)
                html += '<div class="seq-arrow"></div>';
        });
        html += `
  <div class="seq-add" role="button" tabindex="0" aria-label="Add a cycle value" onclick="addNewSeqVal(${jsArg(fname)})"></div>
</div>
  <div class="seq-error" id="seq-error" role="alert"></div>
          </div>
        `;
    }

    menu.innerHTML = html;
    menu.setAttribute("role", "menu");
    menu.setAttribute("aria-label", "Flag options: " + fname);
    menu.style.display = "flex";
    // Layout size (the open animation scales the menu).
    const w = menu.offsetWidth;
    const h = menu.offsetHeight;
    let x = ev.clientX;
    let y = ev.clientY;
    if (x + w > window.innerWidth) x -= w;
    if (y + h > window.innerHeight) y -= h;
    if (x < 0) x = 0;
    if (y < 0) y = 0;
    menu.style.left = x + "px";
    menu.style.top = y + "px";
    if (typeof uxMenuOrigin === "function") uxMenuOrigin(menu, ev.clientX - x, ev.clientY - y);

    const catcher = document.getElementById("cm-click-catcher");
    if (catcher) catcher.style.display = "block";

    menu.classList.add("visible");
    focusFirstMenuItem(menu);
}

// --- Sequence Helpers ---
async function saveSequence(fname) {
    const container = document.getElementById("sequence-container");
    if (!container) return;
    const ftype = container.dataset.ftype || "";
    const cells = Array.from(container.querySelectorAll(".seq-val"));
    const errEl = document.getElementById("seq-error");
    // Check every value against the flag's type first (backend checks too).
    let firstErr = null;
    cells.forEach((el) => {
        const v = el.textContent.trim();
        const err = v === "" ? null : validateFlagValueForType(ftype, v);
        el.classList.toggle("input-invalid", !!err);
        if (err && !firstErr) firstErr = `"${v}": ${err}`;
    });
    if (firstErr) {
        if (errEl) errEl.textContent = firstErr + " — not saved.";
        return;
    }
    if (errEl) errEl.textContent = "";
    const vals = cells
        .map((el) => el.textContent.trim())
        .filter((v) => v !== "");

    try {
        const r = await studioBridge.api.set_advanced_bind(fname, {
            cycle_states: vals,
        });
        if (r && r.ok === false) {
            if (errEl && errEl.isConnected) errEl.textContent = apiErr(r) + " — not saved.";
            else showToast("Cycle values not saved: " + apiErr(r), { type: "error" });
            return;
        }
        // Keep the cached row in step so the next open shows the new list.
        const f = configFlagsByName.get(fname);
        if (f) f.cycle_states = vals;
    } catch (e) {
        showToast("Cycle values not saved: " + errText(e), { type: "error" });
    }
}

function handleSeqKey(ev, fname) {
    if (ev.key === "Enter") {
        ev.preventDefault();
        ev.target.blur();
    }
}

function deleteSeqItem(btn, fname) {
    const wrapper = btn.parentElement;
    const arrow = wrapper.previousElementSibling;
    const nextArrow = wrapper.nextElementSibling;

    if (arrow && arrow.classList.contains("seq-arrow"))
        arrow.remove();
    else if (nextArrow && nextArrow.classList.contains("seq-arrow"))
        nextArrow.remove();

    wrapper.remove();
    saveSequence(fname);
}

function addNewSeqVal(fname) {
    const container = document.getElementById("sequence-container");
    const addButton = container.querySelector(".seq-add");

    // Add arrow if there are existing items
    if (
        container.querySelectorAll(".seq-item-wrapper").length > 0
    ) {
        const arrow = document.createElement("div");
        arrow.className = "seq-arrow";
        container.insertBefore(arrow, addButton);
    }

    const tmp = document.createElement("div");
    tmp.innerHTML = _seqItemHtml(fname, "");
    const wrapper = tmp.querySelector(".seq-item-wrapper");

    container.insertBefore(wrapper, addButton);
    wrapper.querySelector(".seq-val").focus();
}

// --- Per-flag bind capture ---
// Keys (with optional Ctrl/Shift/Alt) or a right / middle / side mouse
// button bind; a left click anywhere cancels instead of binding
// MouseLeft; Escape, window blur and a 10 s timeout cancel too.
let isBinding = false;
let bindingFlag = null;
let bindingType = null;

function _bindBtn(type) {
    return document.getElementById(type === "bind" ? "cm-bind-btn" : "cm-unapply-btn");
}

function _bindStoredValue(fname, type) {
    const f = configFlagsByName.get(fname);
    if (!f) return "";
    return (type === "bind" ? f.bind : f.unapply_bind) || "";
}

function startInlineBinding(ev, fname, type = "bind") {
    ev.stopPropagation();
    // End any capture in progress first (its onCancel resets its button).
    cancelKeyCapture("replaced");
    const btn = _bindBtn(type);
    isBinding = true;
    bindingFlag = fname;
    bindingType = type;
    if (btn) {
        btn.classList.add("listening");
        btn.textContent = "...";
    }
    startKeyCapture({
        allowMouse: true,
        owner: btn,
        keepInhibited: () => {
            const menu = document.getElementById("context-menu");
            return !!(menu && menu.classList.contains("visible") && menu.style.display !== "none");
        },
        onHint: (t) => {
            const b = _bindBtn(type);
            if (b) b.textContent = t;
        },
        onCapture: (bind) => {
            isBinding = false;
            applyInlineBinding(fname, type, bind);
        },
        onCancel: () => {
            isBinding = false;
            const b = _bindBtn(type);
            if (b) {
                b.classList.remove("listening");
                const cur = _bindStoredValue(fname, type);
                b.textContent = cur ? prettyBind(cur) : "Add Bind";
            }
        },
    });
}

async function applyInlineBinding(fname, type, bind) {
    const btn = _bindBtn(type);
    if (btn) {
        btn.classList.remove("listening");
        btn.textContent = prettyBind(bind);
        btn.title = bind;
        // nextElementSibling (not nextSibling) skips the whitespace
        // text node between the buttons, so an existing remove (x)
        // button is detected and we don't add a duplicate on re-bind.
        const removeBtn = btn.nextElementSibling;
        if (
            !removeBtn ||
            !removeBtn.classList ||
            !removeBtn.classList.contains("btn-inline-remove")
        ) {
            btn.insertAdjacentHTML(
                "afterend",
                `<button class="btn-inline-remove" aria-label="Remove this bind" onclick="removeInlineBinding(event, ${jsArg(fname)}, ${jsArg(type)})">&times;</button>`,
            );
        }
    }
    try {
        const r = type === "bind"
            ? await studioBridge.api.set_flag_bind(fname, bind)
            : await studioBridge.api.set_advanced_bind(fname, { unapply_bind: bind });
        if (r && r.ok === false) {
            showToast("Bind not saved: " + apiErr(r), { type: "error" });
        }
        await refreshConfig();
    } catch (e) {
        console.error(e);
        showToast("Bind not saved: " + errText(e), { type: "error" });
    }
    // Reflect what was actually stored.
    const b = _bindBtn(type);
    if (b && !isBinding) {
        const cur = _bindStoredValue(fname, type);
        b.textContent = cur ? prettyBind(cur) : "Add Bind";
    }
}

async function removeInlineBinding(ev, fname, type = "bind") {
    ev.stopPropagation();
    const target = ev.currentTarget || ev.target;
    try {
        const r = type === "bind"
            ? await studioBridge.api.set_flag_bind(fname, "")
            : await studioBridge.api.set_advanced_bind(fname, { unapply_bind: "" });
        if (r && r.ok === false) {
            showToast("Could not remove the bind: " + apiErr(r), { type: "error" });
            return;
        }
        const btn = _bindBtn(type);
        if (btn) btn.textContent = "Add Bind";
        if (target && target.remove) target.remove();
        await refreshConfig();
    } catch (e) {
        console.error(e);
        showToast("Could not remove the bind: " + errText(e), { type: "error" });
    }
}
