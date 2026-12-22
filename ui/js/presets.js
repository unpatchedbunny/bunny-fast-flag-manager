// Bunny Fast Flag Manager UI: Presets: grid, editor, import / apply / merge / export.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// === Presets ===
let currentPreviewPreset = null;
let _loadPresetsSeq = 0;

const PRESET_GEAR_SVG = '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"></circle><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z"></path></svg>';

const PRESET_ADD_CARD_HTML = `
          <div class="preset-card preset-add-card" role="button" tabindex="0" aria-haspopup="menu" onclick="showPresetOptions(event)">
<div class="preset-add-icon">+</div>
<div class="preset-add-text">New preset</div>
<div class="preset-add-hint">Save your flags, or import one</div>
          </div>
        `;

// A click synthesized from the keyboard has no pointer position: anchor
// the popup to the element instead of the window's top-left corner.
function _popupAnchor(e, el) {
    if (e && (e.clientX || e.clientY)) return e;
    const r = el ? el.getBoundingClientRect() : { left: 16, bottom: 16 };
    return { clientX: r.left + 12, clientY: r.bottom - 4 };
}

function _buildPresetCard(p) {
    const flags = Array.isArray(p.flags) ? p.flags : [];
    let unapplyCount = 0;
    let cycleCount = 0;
    const binds = new Set();
    for (const f of flags) {
        if (f.bind) {
            cycleCount++;
            binds.add(f.bind);
        }
        if (f.unapply_bind) {
            unapplyCount++;
            binds.add(f.unapply_bind);
        }
    }

    const added = Number(p.added_at);
    const dateStr = added > 0 ? new Date(added * 1000).toLocaleDateString() : "";
    const bindsArr = Array.from(binds).map(prettyBind);
    const bindsStr =
        bindsArr.length > 0
            ? bindsArr.slice(0, 3).join(", ") + (bindsArr.length > 3 ? "..." : "")
            : "None";

    const card = document.createElement("div");
    card.className = "preset-card";
    card.setAttribute("data-id", p.id);
    card.setAttribute("role", "button");
    card.tabIndex = 0;
    card.setAttribute(
        "aria-label",
        `Preset ${p.name}, ${flags.length} flags. Enter opens it, the menu key shows its settings.`,
    );

    // Only a hex colour may reach a style attribute.
    const displayColor = safeColor(p.color);
    card.style.setProperty("--preset-color", displayColor);
    const rgb = hexToRgb(displayColor) || { r: 136, g: 136, b: 136 };
    card.style.setProperty("--preset-color-rgb", `${rgb.r}, ${rgb.g}, ${rgb.b}`);

    card.innerHTML = `
  <div class="preset-header">
    <div style="flex:1; min-width:0;">
      <div class="preset-color-strip" style="background:${displayColor}"></div>
      <div class="preset-title" title="${escHtml(p.name)}">${escHtml(p.name)}</div>
    </div>
    <button type="button" class="preset-settings-btn" title="Preset settings" aria-label="Settings for ${escHtml(p.name)}" aria-haspopup="menu">
      ${PRESET_GEAR_SVG}
    </button>
  </div>
  <div class="preset-stats">
    <div class="preset-stat-item"><i style="color:${displayColor}">⚐</i><strong>${flags.length}</strong><span class="preset-stat-label">FFlags Total</span></div>
    <div class="preset-stat-item"><i style="color:var(--text-dim)">⎌</i><strong>${unapplyCount}</strong><span class="preset-stat-label">Toggle Binds</span></div>
    <div class="preset-stat-item"><i style="color:var(--text-dim)">↻</i><strong>${cycleCount}</strong><span class="preset-stat-label">Cycle States</span></div>
    <div class="preset-stat-item"><i style="color:var(--text-dim-extra)">⌨</i><strong></strong><span class="preset-stat-label">Active Keys: <span style="color:var(--text-dim)">${escHtml(bindsStr)}</span></span></div>
  </div>
  <div class="preset-card-footer">
    <div class="preset-date">${dateStr ? "Created " + escHtml(dateStr) : ""}</div>
    <button type="button" class="preset-btn-select">Apply This Preset</button>
  </div>
`;

    // Handlers are attached here (not inline) so nothing in the preset's
    // name or colour is ever parsed as code.
    card.addEventListener("click", () => showPresetPreview(p));
    // Right-click opens the same settings menu as the gear button,
    // positioned at the cursor.
    card.addEventListener("contextmenu", (ev) => {
        ev.preventDefault();
        openPresetSettings(p, ev);
    });
    card.querySelector(".preset-settings-btn").addEventListener("click", (ev) => {
        ev.stopPropagation();
        openPresetSettings(p, ev);
    });
    card.querySelector(".preset-btn-select").addEventListener("click", (ev) => {
        ev.stopPropagation();
        applyPreset(p.id);
    });
    return card;
}

async function loadPresets() {
    if (!isReady) return;
    const grid = document.getElementById("presets-grid");
    const seq = ++_loadPresetsSeq;

    let presets;
    try {
        presets = await studioBridge.api.get_presets();
    } catch (e) {
        console.error(e);
        if (seq === _loadPresetsSeq)
            showToast("Could not load presets: " + errText(e), { type: "error" });
        return;
    }
    if (seq !== _loadPresetsSeq) return; // a newer load is on its way
    if (!Array.isArray(presets)) presets = [];

    // Keep keyboard focus on the same card across the rebuild.
    const a = document.activeElement;
    const focusCard = a && grid.contains(a) ? a.closest(".preset-card") : null;
    const focusId = focusCard ? focusCard.getAttribute("data-id") : null;
    const focusAdd = !!(focusCard && focusCard.classList.contains("preset-add-card"));

    // Rebuild only AFTER the data is in hand, in one synchronous
    // pass: the existing cards stay on screen during the fetch
    // and swap to the new ones in a single paint — no empty-grid
    // flash when opening the Presets tab. (If the fetch throws,
    // the old grid is left intact rather than blanked.)
    grid.innerHTML = PRESET_ADD_CARD_HTML;
    for (const p of presets) {
        try {
            grid.appendChild(_buildPresetCard(p));
        } catch (e) {
            console.error("Preset card failed to render:", e);
        }
    }

    if (focusAdd) {
        const add = grid.querySelector(".preset-add-card");
        if (add) add.focus({ preventScroll: true });
    } else if (focusId) {
        const again = Array.from(grid.querySelectorAll(".preset-card")).find(
            (c) => c.getAttribute("data-id") === focusId,
        );
        if (again) again.focus({ preventScroll: true });
    }

    // (Discord CTA lives as a permanent footer outside the
    // grid.)

    // Init Sortable for presets
    if (!window.presetSortable) {
        window.presetSortable = new Sortable(grid, {
            animation: 150,
            filter: ".preset-add-card",
            // Auto-scroll the presets panel while dragging a card
            // near its top/bottom edge. The scroll container is the
            // parent (.presets-scroll), not the grid, and the
            // forced fallback makes auto-scroll fire reliably inside
            // the WebView2 host (native drag-scroll doesn't kick in).
            scroll: document.getElementById("presets-scroll"),
            scrollSensitivity: 80,
            scrollSpeed: 12,
            bubbleScroll: true,
            forceAutoScrollFallback: true,
            onEnd: function () {
                const items = grid.querySelectorAll(".preset-card:not(.preset-add-card)");
                const ids = Array.from(items).map((el) => el.getAttribute("data-id"));
                Promise.resolve(studioBridge.api.reorder_presets(ids)).catch((e) => {
                    console.error(e);
                    showToast("Could not save the new preset order: " + errText(e), { type: "error" });
                    loadPresets();
                });
            },
        });
    }
}

// === A2: editable preset editor state ===
// _editValues[name] = new value (only when it differs from original)
// _editDeleted[name] = true when staged for deletion
let _editValues = {};
let _editDeleted = {};

function _origValue(name) {
    if (!currentPreviewPreset) return "";
    const f = currentPreviewPreset.flags.find((x) => x.name === name);
    return f ? f.value : "";
}

function _previewFlag(name) {
    if (!currentPreviewPreset) return null;
    return currentPreviewPreset.flags.find((x) => x.name === name) || null;
}

function _setPreviewError(msg) {
    const el = document.getElementById("preview-edit-error");
    if (el) el.textContent = msg || "";
}

function showPresetPreview(p) {
    if (!Array.isArray(p.flags)) p.flags = [];
    currentPreviewPreset = p;
    _editValues = {};
    _editDeleted = {};
    const modal = document.getElementById("preview-modal");
    const title = document.getElementById("preview-title");
    const dot = document.getElementById("preview-color-dot");
    const applyBtn = document.getElementById("preview-apply-btn");
    const searchInput = document.getElementById("preview-search");

    title.textContent = p.name;
    title.title = p.name;
    dot.style.background = safeColor(p.color);
    applyBtn.onclick = onPreviewApply;

    if (searchInput) searchInput.value = "";
    _setPreviewError(null);

    renderPreviewList(p.flags);
    updateEditUI();
    modal.style.display = "flex";
    uxModalOpened(modal, closePreview, searchInput);
}

// Apply from the preview: unsaved edits are saved first (or the apply is
// cancelled) — never applied with a dialog still pending behind it.
async function onPreviewApply() {
    const preset = currentPreviewPreset;
    if (!preset) return;
    if (_isPresetDirty()) {
        const go = await askConfirm(
            "Unsaved changes",
            "This preset has edits that aren't saved yet. Save them and then apply the preset?",
            { okLabel: "Save & Apply", danger: false },
        );
        if (!go || currentPreviewPreset !== preset) return;
        const saved = await savePresetEdits();
        if (!saved || currentPreviewPreset !== preset) return; // the error shows in the editor
    }
    await applyPreset(preset.id, {
        onApplied: () => {
            if (currentPreviewPreset === preset) _doClosePreview();
        },
    });
}

function renderPreviewList(flags) {
    const list = document.getElementById("preview-list");

    if (flags.length === 0) {
        const empty = currentPreviewPreset && currentPreviewPreset.flags.length > 0
            ? "No flags found matching your search."
            : "This preset has no flags.";
        list.innerHTML = `<div class="config-empty">${empty}</div>`;
        return;
    }

    let html = "";
    for (const f of flags) {
        const name = String(f.name);
        const deleted = !!_editDeleted[name];
        const changed = _editValues[name] !== undefined;
        const curVal = changed ? _editValues[name] : f.value;
        const err = deleted ? null : validateFlagValueForType(f.type, curVal);
        const errAttrs = err ? ` title="${escHtml(err)}" aria-invalid="true"` : "";
        html += `
<div class="preview-item ${deleted ? "preview-deleted" : ""}" data-name="${escHtml(name)}">
  <span class="preview-edit-marker" style="${changed ? "" : "display:none"}">*</span>
  <span class="preview-flag-name">${escHtml(name)}</span>
  <input class="preview-edit-input${err ? " input-invalid" : ""}" value="${escHtml(String(curVal == null ? "" : curVal))}" aria-label="Value for ${escHtml(name)}"${errAttrs} ${deleted ? "disabled" : ""} />
  <span class="flag-type" style="margin-left:8px;">${escHtml(f.type || "")}</span>
  <button type="button" class="preview-del-btn" title="${deleted ? "Restore" : "Delete"}" aria-label="${deleted ? "Restore" : "Delete"} ${escHtml(name)}">${deleted ? "↺" : "✕"}</button>
</div>
          `;
    }
    list.innerHTML = html;
}

// Rows carry their flag name in data-name; one listener per event type.
(function wirePreviewList() {
    const list = document.getElementById("preview-list");
    if (!list) return;
    list.addEventListener("input", (e) => {
        const inp = e.target.closest && e.target.closest(".preview-edit-input");
        const row = inp && inp.closest(".preview-item");
        if (row) onEditValue(row.dataset.name, inp);
    });
    list.addEventListener("click", (e) => {
        const btn = e.target.closest && e.target.closest(".preview-del-btn");
        const row = btn && btn.closest(".preview-item");
        if (row) toggleDeleteFlag(row.dataset.name);
    });
})();

function _previewRow(name) {
    const list = document.getElementById("preview-list");
    if (!list) return null;
    return Array.from(list.querySelectorAll(".preview-item")).find(
        (r) => r.dataset.name === name,
    ) || null;
}

function _markPreviewInput(el, err) {
    el.classList.toggle("input-invalid", !!err);
    if (err) {
        el.title = err;
        el.setAttribute("aria-invalid", "true");
    } else {
        el.removeAttribute("title");
        el.removeAttribute("aria-invalid");
    }
}

function onEditValue(name, el) {
    if (!currentPreviewPreset) return;
    const val = el.value;
    if (String(val) === String(_origValue(name))) {
        delete _editValues[name];
    } else {
        _editValues[name] = val;
    }
    const f = _previewFlag(name);
    _markPreviewInput(el, validateFlagValueForType(f && f.type, val));
    _setPreviewError(null);
    // Toggle the unsaved-change marker on this row without re-rendering
    // (so the input keeps focus).
    const row = el.closest(".preview-item");
    if (row) {
        const marker = row.querySelector(".preview-edit-marker");
        if (marker) marker.style.display = _editValues[name] !== undefined ? "" : "none";
    }
    updateEditUI();
}

function toggleDeleteFlag(name) {
    if (_editDeleted[name]) delete _editDeleted[name];
    else _editDeleted[name] = true;
    applyPreviewFilter(); // re-render to update row style + button
    updateEditUI();
    // The re-render replaced the button: keep focus on the same row.
    const row = _previewRow(name);
    const btn = row && row.querySelector(".preview-del-btn");
    if (btn) btn.focus({ preventScroll: true });
}

function applyPreviewFilter() {
    const si = document.getElementById("preview-search");
    filterPreview(si ? si.value : "");
}

function updateEditUI() {
    if (!currentPreviewPreset) return;
    const changeN = Object.keys(_editValues).length;
    const deleteN = Object.keys(_editDeleted).length;

    const changeEl = document.getElementById("preview-change-counter");
    const deleteEl = document.getElementById("preview-delete-counter");
    const saveEl = document.getElementById("preview-save-btn");
    const countEl = document.getElementById("preview-count");

    if (changeEl) {
        changeEl.textContent = changeN;
        changeEl.style.display = changeN > 0 ? "" : "none";
    }
    if (deleteEl) {
        deleteEl.textContent = deleteN;
        deleteEl.style.display = deleteN > 0 ? "" : "none";
    }
    if (saveEl) {
        saveEl.style.display = changeN > 0 || deleteN > 0 ? "" : "none";
    }
    if (countEl) {
        const total = currentPreviewPreset.flags.length - deleteN;
        countEl.textContent = total + " Flags";
    }
}

function _isPresetDirty() {
    return Object.keys(_editValues).length > 0 || Object.keys(_editDeleted).length > 0;
}

// Bring a row into view (clearing the search if it hides it) and focus it.
function _focusPreviewRow(name) {
    let row = _previewRow(name);
    if (!row) {
        const si = document.getElementById("preview-search");
        if (si) si.value = "";
        applyPreviewFilter();
        row = _previewRow(name);
    }
    const inp = row && row.querySelector(".preview-edit-input");
    if (inp) {
        inp.scrollIntoView({ block: "nearest" });
        inp.focus({ preventScroll: true });
    }
}

// Returns true once the edits are stored (false: invalid value / error).
async function savePresetEdits() {
    if (!currentPreviewPreset) return false;
    const result = await runOnce("preset-save", async () => {
        const preset = currentPreviewPreset;
        // Build the final flag list: drop staged-deleted, apply edits.
        const finalFlags = preset.flags
            .filter((f) => !_editDeleted[f.name])
            .map((f) => {
                const nf = { ...f };
                if (_editValues[f.name] !== undefined) nf.value = _editValues[f.name];
                return nf;
            });

        const bad = [];
        for (const f of finalFlags) {
            const err = validateFlagValueForType(f.type, f.value);
            if (err) bad.push({ name: f.name, err });
        }
        if (bad.length) {
            _setPreviewError(
                bad.length === 1
                    ? `${bad[0].name}: ${bad[0].err}`
                    : `${bad.length} values don't match their flag type. Fix the highlighted rows.`,
            );
            _focusPreviewRow(bad[0].name);
            return false;
        }
        _setPreviewError(null);

        const saveBtn = document.getElementById("preview-save-btn");
        if (saveBtn) saveBtn.disabled = true;
        let res;
        try {
            res = await studioBridge.api.update_preset_flags(preset.id, finalFlags);
        } finally {
            if (saveBtn) saveBtn.disabled = false;
        }
        if (!apiOk(res)) {
            const msg = apiErr(res, "Could not save the preset.");
            if (currentPreviewPreset === preset) _setPreviewError(msg);
            else showToast("Could not save the preset: " + msg, { type: "error" });
            return false;
        }

        // Reflect saved state locally, clear dirty, re-render.
        preset.flags = finalFlags;
        if (currentPreviewPreset === preset) {
            _editValues = {};
            _editDeleted = {};
            applyPreviewFilter();
            updateEditUI();
        }
        loadPresets();
        showToast("Preset saved", { type: "success" });
        return true;
    }, "Could not save the preset");
    return result === true;
}

function filterPreview(term) {
    if (!currentPreviewPreset) return;
    const query = (term || "").toLowerCase();
    const filtered = currentPreviewPreset.flags.filter(
        (f) =>
            String(f.name).toLowerCase().includes(query) ||
            String(_editValues[f.name] !== undefined ? _editValues[f.name] : f.value)
                .toLowerCase()
                .includes(query),
    );
    renderPreviewList(filtered);
}

function _doClosePreview() {
    const modal = document.getElementById("preview-modal");
    if (typeof uxGhostOut === "function") uxGhostOut(modal, "dialog");
    modal.style.display = "none";
    currentPreviewPreset = null;
    _editValues = {};
    _editDeleted = {};
    _setPreviewError(null);
    uxModalClosed(modal);
}

function closePreview() {
    if (_isPresetDirty()) {
        // Use the app's styled confirm modal instead of the native
        // confirm() (which shows the 127.0.0.1 URL and looks off).
        showConfirmModal(
            "Discard changes?",
            "You have unsaved changes to this preset. Discard them and close?",
            _doClosePreview,
            { okLabel: "Discard" },
        );
        return;
    }
    _doClosePreview();
}

// === Preset menus (Import card + per-preset settings) ===
// Items are built as DOM nodes with listeners, so names/colours never
// pass through an inline handler.
function _presetMenuItem(o) {
    const el = document.createElement("div");
    el.className = "preset-menu-item" + (o.danger ? " danger" : "");
    el.setAttribute("role", "menuitem");
    el.tabIndex = 0;
    el.innerHTML =
        `<div class="popup-icon" style="${o.iconStyle}">${o.icon}</div>` +
        `<div class="popup-label"><span class="popup-label-title"${o.titleStyle ? ` style="${o.titleStyle}"` : ""}>${escHtml(o.title)}</span>` +
        (o.desc ? `<span class="popup-label-desc">${escHtml(o.desc)}</span>` : "") +
        `</div>`;
    el.addEventListener("click", (ev) => {
        ev.stopPropagation();
        o.onClick();
    });
    return el;
}

function _presetMenuDivider() {
    const d = document.createElement("div");
    d.className = "preset-menu-divider";
    d.setAttribute("role", "separator");
    return d;
}

function _openPresetMenu(items, e, anchorEl, label) {
    const cm = document.getElementById("preset-cm");
    const a = document.activeElement;
    _menuReturnFocus = a && a !== document.body ? a : anchorEl || null;
    cm.innerHTML = "";
    cm.setAttribute("role", "menu");
    cm.setAttribute("aria-label", label);
    for (const it of items) cm.appendChild(it);
    cm.style.display = "flex";
    positionPopup(cm, _popupAnchor(e, anchorEl));
    document.getElementById("cm-click-catcher").style.display = "block";
    focusFirstMenuItem(cm);
}

function showPresetOptions(e) {
    e.stopPropagation();
    const accentIcon = "background:rgba(var(--accent-rgb),0.12); color:var(--accent);";
    const anchor = e.currentTarget && e.currentTarget.nodeType === 1
        ? e.currentTarget
        : (e.target && e.target.closest ? e.target.closest(".preset-add-card") : null);
    _openPresetMenu([
        _presetMenuItem({
            icon: "&#x2B50;", iconStyle: accentIcon, titleStyle: "color:var(--accent);",
            title: "Save my flags as a preset", desc: "Your current flags and keybinds",
            onClick: importFromConfig,
        }),
        _presetMenuItem({
            icon: "&#128193;", iconStyle: accentIcon,
            title: "Import from a file", desc: "A .json or .txt preset",
            onClick: importFromFile,
        }),
        _presetMenuItem({
            icon: "&#x1F4CB;", iconStyle: accentIcon,
            title: "Paste from clipboard", desc: "Preset text someone shared, or JSON",
            onClick: importFromClipboard,
        }),
    ], e, anchor, "New preset");
}

function openPresetSettings(p, e) {
    e.stopPropagation();
    // Highlight the card whose settings menu is open.
    document
        .querySelectorAll(".preset-card.settings-open")
        .forEach((n) => n.classList.remove("settings-open"));
    const cardEl = e.target && e.target.closest ? e.target.closest(".preset-card") : null;
    if (cardEl) cardEl.classList.add("settings-open");
    const anchor = (e.target && e.target.closest && e.target.closest(".preset-settings-btn")) || cardEl;

    const accentIcon = "background:rgba(var(--accent-rgb), 0.1); color:var(--accent);";
    _openPresetMenu([
        _presetMenuItem({
            icon: "&#x21BB;", iconStyle: accentIcon,
            title: "Update Flags", desc: "Replace with current configuration",
            onClick: () => updatePresetFlags(p.id, p.name),
        }),
        _presetMenuItem({
            icon: "&#x271A;", iconStyle: accentIcon,
            title: "Merge with Current", desc: "Add these flags to your active config",
            onClick: () => mergePreset(p.id, p.name),
        }),
        _presetMenuItem({
            icon: "&#x270F;&#xFE0E;", iconStyle: accentIcon,
            title: "Rename",
            onClick: () => renamePreset(p.id, p.name),
        }),
        _presetMenuItem({
            icon: "&#x25CF;", iconStyle: "background:rgba(255,255,255,0.05); color:#fff;",
            title: "Change Color",
            onClick: () => changePresetColor(p.id, p.color),
        }),
        _presetMenuDivider(),
        _presetMenuItem({
            icon: "&#x21AA;", iconStyle: accentIcon,
            title: "Export…",
            onClick: () => openExportModal(p.id, p.name),
        }),
        _presetMenuItem({
            icon: "&#x1F4C1;", iconStyle: accentIcon,
            title: "Show in folder", desc: "Reveal presets.json in Explorer",
            onClick: showPresetsInFolder,
        }),
        _presetMenuDivider(),
        _presetMenuItem({
            icon: "&#x2715;", iconStyle: "background:rgba(248,113,113,0.1); color:var(--error);",
            title: "Delete", danger: true,
            onClick: () => deletePreset(p.id, p.name),
        }),
    ], e, anchor, `Settings for ${p.name}`);
}

async function showPresetsInFolder() {
    closeContextMenu();
    try {
        await studioBridge.api.open_presets_folder();
    } catch (e) {
        console.error("open_presets_folder failed:", e);
        showToast("Could not open the presets folder: " + errText(e), { type: "error" });
    }
}

// === Input Modal Helpers ===
// Each prompt resolves exactly once: the values on Save, null on cancel.
// The resolver is taken synchronously, so a prompt opened right after
// another one closes can't be resolved or hidden by the old fade-out.
let _inputModalResolve = null;
let _inputModalToken = 0;

function _settleInputModal(value) {
    const r = _inputModalResolve;
    _inputModalResolve = null;
    if (r) r(value);
}

function showInputModal(title, fields) {
    _settleInputModal(null); // a prompt still open counts as cancelled
    const token = ++_inputModalToken;
    const modal = document.getElementById("input-modal");
    modal.style.transition = "";
    modal.style.opacity = "1";
    modal.style.pointerEvents = "";

    return new Promise((resolve) => {
        _inputModalResolve = resolve;
        document.getElementById("input-modal-title").textContent = title;
        const body = document.getElementById("input-modal-body");
        body.innerHTML = "";
        const okBtn = document.getElementById("input-modal-ok");
        const onEnter = (e) => {
            if (e.key === "Enter" && !e.isComposing) {
                e.preventDefault();
                okBtn.click();
            }
        };
        let firstText = null;
        for (const f of fields) {
            const container = document.createElement("div");
            container.style.display = "flex";
            container.style.flexDirection = "column";
            container.style.gap = "6px";

            const lbl = document.createElement("label");
            lbl.textContent = f.label;
            container.appendChild(lbl);

            if (f.type === "color") {
                const start = safeColor(f.value);
                const row = document.createElement("div");
                row.className = "input-modal-color-row";
                const picker = document.createElement("input");
                picker.type = "color";
                // <input type=color> only takes #rrggbb.
                picker.value = /^#[0-9a-f]{6}$/i.test(start) ? start : "#888888";
                picker.id = "im-" + f.key;
                picker.setAttribute("aria-label", f.label);
                const txt = document.createElement("input");
                txt.type = "text";
                txt.value = start;
                txt.id = "im-" + f.key + "-text";
                txt.setAttribute("aria-label", f.label + " (hex)");
                lbl.htmlFor = txt.id;
                picker.addEventListener("input", () => {
                    txt.value = picker.value;
                    _markPreviewInput(txt, null);
                });
                txt.addEventListener("input", () => {
                    if (/^#[0-9a-fA-F]{6}$/.test(txt.value)) picker.value = txt.value;
                    _markPreviewInput(txt, null);
                });
                txt.addEventListener("keydown", onEnter);
                row.appendChild(picker);
                row.appendChild(txt);
                container.appendChild(row);
            } else {
                const inp = document.createElement("input");
                inp.type = "text";
                inp.value = f.value || "";
                inp.placeholder = f.placeholder || "";
                inp.id = "im-" + f.key;
                inp.autocomplete = "off";
                lbl.htmlFor = inp.id;
                container.appendChild(inp);
                inp.addEventListener("keydown", onEnter);
                if (!firstText) firstText = inp;
            }
            body.appendChild(container);
        }
        okBtn.onclick = () => {
            if (token !== _inputModalToken || !_inputModalResolve) return;
            const result = {};
            for (const f of fields) {
                if (f.type === "color") {
                    const txt = document.getElementById("im-" + f.key + "-text");
                    const v = txt ? txt.value.trim() : f.value;
                    if (!/^#(?:[0-9a-f]{3}|[0-9a-f]{6})$/i.test(v)) {
                        if (txt) {
                            _markPreviewInput(txt, "Use a hex colour like #33AAFF");
                            txt.focus();
                        }
                        return;
                    }
                    result[f.key] = v;
                } else {
                    const inp = document.getElementById("im-" + f.key);
                    result[f.key] = inp ? inp.value : "";
                }
            }
            _settleInputModal(result);
            closeInputModal();
        };
        modal.style.display = "flex";
        uxModalOpened(modal, closeInputModal, firstText);
        if (firstText) {
            setTimeout(() => {
                if (document.activeElement === firstText) firstText.select();
            }, 80);
        }
    });
}

// Cancel / backdrop / Escape (and the tail end of Save).
function closeInputModal() {
    _settleInputModal(null);
    const modal = document.getElementById("input-modal");
    const token = _inputModalToken;
    uxModalClosed(modal);
    modal.style.pointerEvents = "none";
    modal.style.transition = "opacity 0.2s";
    modal.style.opacity = "0";
    setTimeout(() => {
        if (token !== _inputModalToken) return; // a new prompt owns the modal now
        modal.style.display = "none";
        modal.style.opacity = "1";
        modal.style.pointerEvents = "";
    }, 200);
}

// Resolves with the trimmed text, "__FILE__" (Choose File) or null (cancel).
let _largeInputResolve = null;

function _settleLargeInput(value) {
    const r = _largeInputResolve;
    _largeInputResolve = null;
    if (r) r(value);
}

function _hideLargeInputModal() {
    const modal = document.getElementById("large-input-modal");
    if (typeof uxGhostOut === "function") uxGhostOut(modal, "dialog");
    modal.style.display = "none";
    uxModalClosed(modal);
}

function showLargeInputModal(title, placeholder) {
    _settleLargeInput(null);
    return new Promise((resolve) => {
        _largeInputResolve = resolve;
        document.getElementById("large-input-modal-title").textContent = title;
        const textarea = document.getElementById("large-input-textarea");
        textarea.placeholder = placeholder;
        textarea.value = "";

        const okBtn = document.getElementById("large-input-modal-ok");
        document.getElementById("large-input-modal-file").onclick = () => {
            _settleLargeInput("__FILE__");
            _hideLargeInputModal();
        };
        okBtn.onclick = () => {
            const val = textarea.value.trim();
            _settleLargeInput(val);
            _hideLargeInputModal();
        };
        // Ctrl+Enter imports straight from the text box.
        textarea.onkeydown = (e) => {
            if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && !e.isComposing) {
                e.preventDefault();
                okBtn.click();
            }
        };
        const modal = document.getElementById("large-input-modal");
        modal.style.display = "flex";
        uxModalOpened(modal, closeLargeInputModal, textarea);
    });
}

function closeLargeInputModal() {
    _settleLargeInput(null);
    _hideLargeInputModal();
}

// === Preset Import / Apply / Settings ===

async function importFromConfig() {
    closeContextMenu();
    await runOnce("preset-import", async () => {
        const result = await showInputModal("Save Current Config as Preset", [
            {
                key: "name",
                label: "Preset Name",
                type: "text",
                placeholder: "My Custom Config",
                value: "",
            },
            {
                key: "color",
                label: "Color",
                type: "color",
                value: "#888888",
            },
        ]);
        const name = result && result.name ? result.name.trim() : "";
        if (!name) return;
        const res = await studioBridge.api.import_preset_from_config(name, safeColor(result.color));
        if (apiOk(res)) {
            loadPresets();
            showToast(`Saved preset “${name}”`, { type: "success" });
        } else {
            showToast("Could not save the preset: " + apiErr(res), { type: "error" });
        }
    }, "Could not save the preset");
}

async function _importPresetFile() {
    const res = await studioBridge.api.import_preset_from_file();
    if (apiOk(res)) {
        loadPresets();
        const n = res && res.preset && res.preset.name;
        showToast(n ? `Imported preset “${n}”` : "Preset imported", { type: "success" });
        return;
    }
    const err = apiErr(res, "");
    if (/^cancel/i.test(err)) return; // closed the file picker
    showToast("Import failed: " + (err || "the file could not be read."), { type: "error" });
}

async function importFromFile() {
    closeContextMenu();
    await runOnce("preset-import", _importPresetFile, "Import failed");
}

// C: what an Apply would do to the current flag list.
function _presetApplyDiff(analysis) {
    const toAdd = Array.isArray(analysis.to_add) ? analysis.to_add : [];
    const conflicts = Array.isArray(analysis.conflicts) ? analysis.conflicts : [];
    const removed = Array.isArray(analysis.to_remove) ? analysis.to_remove : [];
    return { toAdd, conflicts, removed, total: toAdd.length + conflicts.length + removed.length };
}

function _diffValue(v) {
    if (v === null || v === undefined || v === "") return "—";
    return String(v);
}

function _presetDiffNode(diff) {
    const LIMIT = 40;
    const wrap = document.createElement("div");
    wrap.className = "diff-preview";
    const group = (title, mark, rows) => {
        if (!rows.length) return;
        const g = document.createElement("div");
        const t = document.createElement("div");
        t.className = "diff-group-title";
        t.textContent = `${title} (${rows.length})`;
        g.appendChild(t);
        const ul = document.createElement("ul");
        ul.className = "diff-list";
        for (const [name, val] of rows.slice(0, LIMIT)) {
            const li = document.createElement("li");
            li.title = val ? `${name} = ${val}` : name;
            const m = document.createElement("span");
            m.className = "diff-mark";
            m.textContent = mark;
            const n = document.createElement("span");
            n.className = "diff-name";
            n.textContent = name;
            li.append(m, n);
            if (val) {
                const v = document.createElement("span");
                v.className = "diff-val";
                v.textContent = val;
                li.appendChild(v);
            }
            ul.appendChild(li);
        }
        g.appendChild(ul);
        if (rows.length > LIMIT) {
            const more = document.createElement("div");
            more.className = "diff-more";
            more.textContent = `…and ${rows.length - LIMIT} more`;
            g.appendChild(more);
        }
        wrap.appendChild(g);
    };
    group("Added", "+", diff.toAdd.map((f) => [String(f.name), _diffValue(f.value)]));
    group("Changed", "~", diff.conflicts.map((c) => {
        const cur = c.current || {};
        const nxt = c.preset || {};
        const fields = Array.isArray(c.diff_fields) ? c.diff_fields : [];
        const val = fields.includes("value") || cur.value !== nxt.value
            ? `${_diffValue(cur.value)} → ${_diffValue(nxt.value)}`
            : fields.join(", ") + " changed";
        return [String(c.name), val];
    }));
    group("Removed", "−", diff.removed.map((n) => {
        const f = configFlagsByName.get(n);
        return [String(n), f ? _diffValue(f.value) : ""];
    }));
    return wrap;
}

// opts.onApplied: run after a successful apply (the preview closes itself).
async function applyPreset(id, opts) {
    opts = opts || {};
    await runOnce("preset-apply", async () => {
        let name = "";
        let analysis = null;
        if (hasApi("merge_preset_analyze")) {
            try {
                analysis = await studioBridge.api.merge_preset_analyze(id);
            } catch (e) {
                console.warn("Preset diff unavailable:", e);
            }
        }
        if (analysis && analysis.ok) {
            name = analysis.preset_name || "";
            const diff = _presetApplyDiff(analysis);
            // Nothing would change: skip the preview and just apply.
            if (diff.total > 0) {
                const go = await askConfirm(
                    `Apply “${name || "preset"}”?`,
                    "Your flag list will be replaced with this preset. You can undo it afterwards.",
                    { okLabel: "Apply", danger: false, wide: true, bodyNode: _presetDiffNode(diff) },
                );
                if (!go) return;
            }
        }

        const res = await studioBridge.api.apply_preset(id);
        if (!apiOk(res)) {
            showToast("Could not apply the preset: " + apiErr(res), { type: "error" });
            return;
        }
        if (opts.onApplied) {
            try {
                opts.onApplied();
            } catch (e) {
                console.error(e);
            }
        }
        switchTab("editor");
        await afterConfigReplaced();
        showUndoToast(name ? `Applied “${name}”` : "Preset applied", res && res.undo_id);
    }, "Could not apply the preset");
}

// === Merge Preset (analyze → conflict-picker → apply) ===
let _mergeState = null;
let _mergeApplying = false;
let _mergeApplyWatchdog = null;

function _mergeSummary(res, presetName) {
    const parts = [];
    if (res && typeof res.added === "number" && res.added) parts.push(`added ${res.added}`);
    if (res && typeof res.replaced === "number" && res.replaced) parts.push(`updated ${res.replaced}`);
    const what = parts.length ? ": " + parts.join(", ") : "";
    return `Merged “${presetName}”${what}`;
}

async function mergePreset(id, name) {
    closeContextMenu();
    await runOnce("preset-merge", async () => {
        const analysis = await studioBridge.api.merge_preset_analyze(id);
        if (!apiOk(analysis)) {
            showToast("Merge failed: " + apiErr(analysis, "unknown error"), { type: "error" });
            return;
        }

        const conflicts = analysis.conflicts || [];
        const toAdd = analysis.to_add || [];
        const identical = analysis.identical || [];
        const presetName = analysis.preset_name || name || "preset";

        if (conflicts.length === 0 && toAdd.length === 0) {
            showToast(`Nothing to merge — every flag in “${presetName}” is already in your list.`, {
                type: "info",
            });
            return;
        }
        if (conflicts.length === 0) {
            // No conflicts: apply straight away.
            const res = await studioBridge.api.merge_preset_apply(id, {});
            if (!apiOk(res)) {
                showToast("Merge failed: " + apiErr(res, "unknown error"), { type: "error" });
                return;
            }
            switchTab("editor");
            await afterConfigReplaced();
            showUndoToast(_mergeSummary(res, presetName), res && res.undo_id);
            return;
        }

        _mergeState = {
            presetId: id,
            presetName,
            conflicts,
            decisions: {},
            idx: 0,
            addCount: toAdd.length,
            identicalCount: identical.length,
        };
        openMergeModal();
    }, "Merge failed");
}

function openMergeModal() {
    const modal = document.getElementById("merge-modal");
    document.getElementById("merge-preset-name").textContent = _mergeState.presetName;
    document.getElementById("merge-summary").textContent =
        `${_mergeState.addCount} new flag(s) will be added · ${_mergeState.identicalCount} identical · ${_mergeState.conflicts.length} conflict(s) need your decision.`;
    _setMergeError(null);
    renderConflict(0);
    modal.classList.add("active");
    uxModalOpened(modal, closeMergeModal);
}

function closeMergeModal() {
    const modal = document.getElementById("merge-modal");
    if (typeof uxGhostOut === "function") uxGhostOut(modal, "dialog");
    modal.classList.remove("active");
    _mergeState = null;
    _setMergeError(null);
    _setMergeApplying(false);
    uxModalClosed(modal);
}

function _formatVal(v) {
    if (v === null || v === undefined || v === "") return "—";
    return String(v);
}

function _renderCycleChips(cycle) {
    if (!Array.isArray(cycle) || cycle.length === 0)
        return '<span style="color: var(--text-dim);">—</span>';
    return (
        '<div class="merge-cycle-chips">' +
        cycle.map(c => `<span class="merge-cycle-chip" title="${escHtml(String(c))}">${escHtml(String(c))}</span>`).join("") +
        "</div>"
    );
}

function _renderSide(label, side, isPicked, diffFields, sideKey) {
    side = side || {};
    const rows = [
        { k: "value", label: "value", val: _formatVal(side.value) },
        { k: "type", label: "type", val: _formatVal(side.type) },
        { k: "bind", label: "bind", val: side.bind ? prettyBind(side.bind) : _formatVal(side.bind) },
        { k: "unapply_bind", label: "toggle", val: side.unapply_bind ? prettyBind(side.unapply_bind) : _formatVal(side.unapply_bind) },
        { k: "cycle_states", label: "cycle", val: _renderCycleChips(side.cycle_states), html: true },
        { k: "enabled", label: "enabled", val: side.enabled ? "yes" : "no" },
    ];
    const rowHtml = rows.map(r => {
        const cls = diffFields.includes(r.k) ? "merge-side-row diff" : "merge-side-row";
        const valHtml = r.html ? r.val : escHtml(r.val);
        return `<div class="${cls}"><div class="merge-side-key">${r.label}:</div><div class="merge-side-val">${valHtml}</div></div>`;
    }).join("");
    // sideKey is one of two fixed literals ("current" / "preset").
    return `
        <div class="merge-side" data-picked="${isPicked ? "1" : "0"}">
          <div class="merge-side-title">${label}</div>
          ${rowHtml}
          <button type="button" class="merge-pick-btn" aria-pressed="${isPicked ? "true" : "false"}" onclick="pickSide('${sideKey === "preset" ? "preset" : "current"}')">${isPicked ? "✓ Picked" : (sideKey === "current" ? "Keep current" : "Use preset")}</button>
        </div>
    `;
}

function renderConflict(idx) {
    if (!_mergeState) return;
    const total = _mergeState.conflicts.length;
    if (idx < 0) idx = 0;
    if (idx > total - 1) idx = total - 1;
    _mergeState.idx = idx;

    const c = _mergeState.conflicts[idx];
    const decision = _mergeState.decisions[c.name];
    const diff = c.diff_fields || [];

    const body = document.getElementById("merge-body");
    body.innerHTML = `
        <div class="merge-conflict-card">
          <div class="merge-conflict-name" title="${escHtml(c.name)}">${escHtml(c.name)}</div>
          <div class="merge-sides">
            ${_renderSide("Current", c.current, decision === "current", diff, "current")}
            ${_renderSide("Preset (incoming)", c.preset, decision === "preset", diff, "preset")}
          </div>
        </div>
    `;

    document.getElementById("merge-progress").textContent =
        `Conflict ${idx + 1} of ${total} · ${Object.keys(_mergeState.decisions).length}/${total} decided`;
    document.getElementById("merge-prev-btn").disabled = (idx === 0);
    document.getElementById("merge-next-btn").disabled = (idx === total - 1);

    const allDecided = _mergeState.conflicts.every(c => _mergeState.decisions[c.name]);
    const applyBtn = document.getElementById("merge-apply-btn");
    applyBtn.disabled = !allDecided || !!_mergeApplying;
    applyBtn.classList.toggle("ready", allDecided && !_mergeApplying);
}

function navConflict(delta) {
    if (!_mergeState) return;
    renderConflict(_mergeState.idx + delta);
}

function pickSide(side) {
    if (!_mergeState) return;
    const c = _mergeState.conflicts[_mergeState.idx];
    _mergeState.decisions[c.name] = side;
    const total = _mergeState.conflicts.length;
    let next = _mergeState.idx + 1;
    while (next < total && _mergeState.decisions[_mergeState.conflicts[next].name]) next++;
    renderConflict(next < total ? next : _mergeState.idx);
}

function bulkPick(side) {
    if (!_mergeState) return;
    _mergeState.conflicts.forEach(c => { _mergeState.decisions[c.name] = side; });
    renderConflict(_mergeState.idx);
}

function _setMergeError(msg) {
    const banner = document.getElementById("merge-error-banner");
    if (!banner) return;
    if (msg) {
        banner.textContent = msg;
        banner.hidden = false;
    } else {
        banner.textContent = "";
        banner.hidden = true;
    }
}

function _setMergeApplying(state) {
    _mergeApplying = !!state;
    const btn = document.getElementById("merge-apply-btn");
    if (!btn) return;
    if (_mergeApplying) {
        btn.disabled = true;
        btn.classList.remove("ready");
        btn.dataset._origLabel = btn.dataset._origLabel || btn.textContent;
        btn.textContent = "Merging…";
    } else {
        btn.textContent = btn.dataset._origLabel || "Merge";
        if (_mergeState) {
            const allDecided = _mergeState.conflicts.every(c => _mergeState.decisions[c.name]);
            btn.disabled = !allDecided;
            btn.classList.toggle("ready", allDecided);
        }
    }
}

function _sanitizeDecisions(raw) {
    const out = {};
    if (!raw || typeof raw !== "object") return out;
    for (const k of Object.keys(raw)) {
        if (typeof k !== "string") continue;
        const v = raw[k];
        if (v === "preset" || v === "current") out[k] = v;
    }
    return out;
}

async function applyMerge() {
    if (!_mergeState) return;
    if (_mergeApplying) return;
    _setMergeError(null);

    const allDecided = _mergeState.conflicts.every(c => _mergeState.decisions[c.name]);
    if (!allDecided) {
        _setMergeError("Decide every conflict first (or use a bulk button).");
        return;
    }

    const presetId = _mergeState.presetId;
    const presetName = _mergeState.presetName;
    const decisions = _sanitizeDecisions(_mergeState.decisions);

    _setMergeApplying(true);
    if (_mergeApplyWatchdog) clearTimeout(_mergeApplyWatchdog);
    _mergeApplyWatchdog = setTimeout(() => {
        _setMergeApplying(false);
        _setMergeError("Merge is taking longer than expected. You can try again.");
    }, 30000);

    try {
        const res = await studioBridge.api.merge_preset_apply(presetId, decisions);
        if (res && res.ok) {
            closeMergeModal();
            try { switchTab("editor"); } catch (_) {}
            try { await afterConfigReplaced(); } catch (_) {}
            showUndoToast(_mergeSummary(res, presetName), res.undo_id);
        } else {
            _setMergeError("Merge failed: " + (res && res.error ? res.error : "unknown"));
        }
    } catch (e) {
        _setMergeError("Merge failed: " + (e && e.message ? e.message : String(e)));
    } finally {
        if (_mergeApplyWatchdog) { clearTimeout(_mergeApplyWatchdog); _mergeApplyWatchdog = null; }
        _setMergeApplying(false);
    }
}

// Keyboard shortcuts inside the merge modal (Escape is handled globally
// with every other dialog).
document.addEventListener("keydown", (e) => {
    const modal = document.getElementById("merge-modal");
    if (!modal || !modal.classList.contains("active")) return;
    const top = uxTopModal();
    if (top && top.el !== modal) return; // a dialog above it owns the keys
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const btn = document.getElementById("merge-apply-btn");
    if (e.key === "ArrowLeft") { e.preventDefault(); navConflict(-1); }
    else if (e.key === "ArrowRight") { e.preventDefault(); navConflict(1); }
    else if (e.key === "1") { e.preventDefault(); pickSide("current"); }
    else if (e.key === "2") { e.preventDefault(); pickSide("preset"); }
    else if (e.key === "Enter") {
        // Enter on another focused button (Cancel, Prev...) means that button.
        const a = document.activeElement;
        if (a && a.tagName === "BUTTON" && a !== btn) return;
        if (btn && !btn.disabled) { e.preventDefault(); applyMerge(); }
    }
});

// === Export Modal ===
const EXPORT_FORMATS = ["base64", "json-flags-only", "json-with-binds", "txt"];
let _exportTargetId = null;
let _exportTargetName = null;

function openExportModal(id, name) {
    closeContextMenu();
    _exportTargetId = id;
    _exportTargetName = name;
    const modal = document.getElementById("export-modal");
    document.getElementById("export-target-name").textContent = name;
    try {
        const saved = localStorage.getItem("ffm.exportFormat");
        if (saved && EXPORT_FORMATS.includes(saved)) {
            const radio = modal.querySelector(`input[name="export-fmt"][value="${saved}"]`);
            if (radio) radio.checked = true;
        }
    } catch (_) {}
    modal.classList.add("active");
    uxModalOpened(modal, closeExportModal, 'input[name="export-fmt"]:checked');
}

function closeExportModal() {
    const modal = document.getElementById("export-modal");
    if (typeof uxGhostOut === "function") uxGhostOut(modal, "dialog");
    modal.classList.remove("active");
    _exportTargetId = null;
    _exportTargetName = null;
    uxModalClosed(modal);
}

function _getSelectedExportFormat() {
    const radio = document.querySelector('#export-fmt-list input[name="export-fmt"]:checked');
    const fmt = radio ? radio.value : "json-with-binds";
    try { localStorage.setItem("ffm.exportFormat", fmt); } catch (_) {}
    return fmt;
}

// Same file name the backend would pick, but from the preset's name
// (the backend only gets the id now).
function _exportFileName(name, fmt) {
    const safe = String(name || "preset").replace(/[^\p{L}\p{N}\-_ ]/gu, "_").trim() || "preset";
    const ext = fmt === "json-flags-only" || fmt === "json-with-binds" ? "json" : "txt";
    const suffix = { base64: "_base64", "json-flags-only": "_flags" }[fmt] || "";
    return `${safe}${suffix}.${ext}`;
}

async function _copyText(text) {
    try {
        await navigator.clipboard.writeText(text);
    } catch (_) {
        const ta = document.createElement("textarea");
        ta.value = text;
        document.body.appendChild(ta);
        ta.select();
        document.execCommand("copy");
        document.body.removeChild(ta);
    }
}

async function exportPresetTo(destination) {
    if (!_exportTargetId) return;
    const fmt = _getSelectedExportFormat();
    const id = _exportTargetId;
    const name = _exportTargetName;
    await runOnce("preset-export", async () => {
        if (destination === "clipboard") {
            const payload = await studioBridge.api.export_preset(id, fmt);
            if (!payload) {
                showToast("Export failed: preset not found.", { type: "error" });
                return;
            }
            await _copyText(payload);
            if (_exportTargetId === id) closeExportModal();
            showToast(`Copied “${name}” to the clipboard`, { type: "success" });
            return;
        }
        if (destination === "file") {
            const res = await studioBridge.api.export_preset_to_file(id, fmt, _exportFileName(name, fmt));
            if (res && res.ok) {
                if (_exportTargetId === id) closeExportModal();
                showToast(`Saved “${name}” to file`, { type: "success" });
            } else if (res && res.error === "cancelled") {
                // user cancelled the Save dialog — keep the modal open
            } else {
                showToast("Save failed: " + apiErr(res, "unknown error"), { type: "error" });
            }
        }
    }, "Export failed");
}

async function importFromClipboard() {
    closeContextMenu();
    await runOnce("preset-import", async () => {
        const text = await showLargeInputModal(
            "Paste a preset",
            "Paste Base64, JSON, or KEY=VALUE plain text here...",
        );
        if (text === null || text === undefined) return; // cancelled
        if (text === "__FILE__") return _importPresetFile();
        if (text === "") {
            showToast("Nothing to import — paste a preset first.", { type: "warn" });
            return;
        }
        const res = await studioBridge.api.import_preset_clipboard(text);
        // Answers [ok, preset | error].
        if (Array.isArray(res) && res[0]) {
            loadPresets();
            const n = res[1] && res[1].name;
            showToast(n ? `Imported preset “${n}”` : "Preset imported", { type: "success" });
        } else {
            const err = Array.isArray(res) ? res[1] : apiErr(res, "");
            showToast("Import failed: " + (err || "Unknown error"), { type: "error" });
        }
    }, "Import failed");
}

async function updatePresetFlags(id, name) {
    closeContextMenu();
    const go = await askConfirm(
        "Update Preset",
        `Replace the flags saved in “${name || "this preset"}” with your current configuration?`,
        { okLabel: "Replace" },
    );
    if (!go) return;
    await runOnce("preset-update:" + id, async () => {
        const res = await studioBridge.api.update_preset_from_config(id);
        if (apiOk(res)) {
            loadPresets();
            showToast("Preset updated from your current flags", { type: "success" });
        } else {
            showToast("Could not update the preset: " + apiErr(res), { type: "error" });
        }
    }, "Could not update the preset");
}

async function renamePreset(id, currentName) {
    closeContextMenu();
    await runOnce("preset-rename:" + id, async () => {
        const result = await showInputModal("Rename Preset", [
            {
                key: "name",
                label: "New Name",
                type: "text",
                placeholder: "Enter new name...",
                value: currentName,
            },
        ]);
        const name = result && result.name ? result.name.trim() : "";
        if (!name || name === currentName) return;
        const ok = await studioBridge.api.update_preset(id, name, null);
        if (!apiOk(ok)) {
            showToast("Could not rename the preset: " + apiErr(ok, "it may have been deleted."), {
                type: "error",
            });
        }
        loadPresets();
    }, "Could not rename the preset");
}

async function changePresetColor(id, currentColor) {
    closeContextMenu();
    await runOnce("preset-color:" + id, async () => {
        const result = await showInputModal("Change Preset Color", [
            {
                key: "color",
                label: "Pick a Color",
                type: "color",
                value: safeColor(currentColor),
            },
        ]);
        if (!result) return;
        const ok = await studioBridge.api.update_preset(id, null, safeColor(result.color));
        if (!apiOk(ok)) {
            showToast("Could not change the colour: " + apiErr(ok, "it may have been deleted."), {
                type: "error",
            });
        }
        loadPresets();
    }, "Could not change the colour");
}

async function deletePreset(id, name) {
    closeContextMenu();
    const go = await askConfirm(
        "Delete Preset",
        `Delete “${name || "this preset"}”? This can't be undone.`,
        { okLabel: "Delete" },
    );
    if (!go) return;
    await runOnce("preset-delete:" + id, async () => {
        const ok = await studioBridge.api.delete_preset(id);
        if (apiOk(ok)) {
            showToast(`Deleted “${name || "preset"}”`, { type: "success" });
        } else {
            showToast("Could not delete the preset: " + apiErr(ok, "it may already be gone."), {
                type: "error",
            });
        }
        loadPresets();
    }, "Could not delete the preset");
}
