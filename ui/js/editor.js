// Bunny Fast Flag Manager UI: Editor: My Configuration list, value editor and bulk edit.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// Latest get_user_flags() rows by name: the edit box, search, bulk edit and
// the context menu read values/types from here (never from stale markup).
let configFlagsByName = new Map();
// Bumped on every selection change so late timers / answers can tell.
let editorSelectionVersion = 0;
// The user typed in the edit box since it was last loaded for this selection.
let editBoxDirty = false;
let editBoxSig = "";
let configSelectAnchor = null;
let editErrorTimer = null;

// === Config List ===
// Grey out / restore Available Flags rows the moment the user's
// flag list changes (add, remove, Browser edit, preset switch) —
// no re-fetch, no waiting for a scroll.
function syncSidebarAdded(flags) {
    const added = new Set(
        (flags || []).map((f) => f.display_name || f.name),
    );
    document
        .querySelectorAll("#sidebar-list .sidebar-flag")
        .forEach((row) => {
            const isAdded = added.has(row.dataset.fclean || row.dataset.fname);
            row.classList.toggle("added", isAdded);
            row.classList.toggle(
                "selected",
                !isAdded && row.dataset.fname === selectedSidebarFlag,
            );
        });
}

let _refreshConfigSeq = 0;

async function refreshConfig() {
    if (!isReady) return;
    const seq = ++_refreshConfigSeq;
    let flags;
    try {
        flags = await studioBridge.api.get_user_flags();
    } catch (e) {
        console.error(e);
        return;
    }
    if (seq !== _refreshConfigSeq) return; // a newer refresh is on its way
    if (!Array.isArray(flags)) flags = [];
    try {
        configFlagsByName = new Map(flags.map((f) => [f.name, f]));
        syncSidebarAdded(flags);
        const list = document.getElementById("config-list");
        document.getElementById("config-count").textContent =
            flags.length + " flags";

        // Selected flags that no longer exist are dropped from the selection.
        const before = selectedConfigFlags.length;
        selectedConfigFlags = selectedConfigFlags.filter((n) =>
            configFlagsByName.has(n),
        );
        if (selectedConfigFlags.length !== before) editorSelectionVersion++;

        const a = document.activeElement;
        const focusName =
            a && a.classList && a.classList.contains("config-item") && list.contains(a)
                ? a.dataset.fname
                : null;

        if (flags.length === 0) {
            list.innerHTML =
                '<div class="config-empty">No flags configured.<br>Search and add flags from the sidebar.</div>';
        } else {
            if (currentSortMode === "a-z") {
                flags.sort((a, b) => a.name.localeCompare(b.name));
            } else if (currentSortMode === "z-a") {
                flags.sort((a, b) => b.name.localeCompare(a.name));
            } else if (currentSortMode === "priority") {
                flags.sort((a, b) => {
                    const aHasBind = a.bind || a.unapply_bind;
                    const bHasBind = b.bind || b.unapply_bind;
                    if (aHasBind && !bHasBind) return -1;
                    if (!aHasBind && bHasBind) return 1;
                    return a.name.localeCompare(b.name);
                });
            }

            let activeHtml = "";
            let unavailHtml = "";
            let unavailCount = 0;
            for (const f of flags) {
                const isUnavail =
                    f.status === "unavailable" ||
                    f.status === "json_only" ||
                    f.status === "failed";
                // A renamed flag stays in view: it only needs its new name.
                if (isUnavail && !f.renamed_to) {
                    unavailHtml += configRowHtml(f);
                    unavailCount++;
                } else {
                    activeHtml += configRowHtml(f);
                }
            }

            // Flags are added from the search sidebar — no inline "Add
            // New Flag" row in the editor list.
            let html = activeHtml;
            if (unavailCount > 0) {
                html += `
<details class="unavailable-group">
  <summary style="display:flex; align-items:center; justify-content:space-between; gap:8px;">
    <span>&gt; Unavailable (${unavailCount})</span>
    <button
      class="btn-icon"
      title="Remove every flag that didn't apply"
      aria-label="Remove all flags in the Unavailable list"
      style="font-size: 16px; line-height: 1; padding: 4px 10px; flex: 0 0 auto; border: 1px solid rgba(248,113,113,0.4); border-radius: 6px; background: rgba(248,113,113,0.10);"
      onclick="event.stopPropagation(); event.preventDefault(); removeUnavailableFlags();"
    >🗑️</button>
  </summary>
  <div class="unavailable-list">
    ${unavailHtml}
  </div>
</details>`;
            }
            list.innerHTML = html;
        }

        if (focusName) {
            const row = list.querySelector(
                `.config-item[data-fname="${CSS.escape(focusName)}"]`,
            );
            if (row) row.focus({ preventScroll: true });
        }
    } catch (e) {
        console.error(e);
    }
    // Sync any active search filter, then the value editor.
    filterConfig();
    updateEditorPanel(true);
}

function configRowHtml(f) {
    const selected = selectedConfigFlags.includes(f.name);
    const isUnavail =
        f.status === "unavailable" ||
        f.status === "json_only" ||
        f.status === "failed";
    const isEnabled = f.enabled !== false;
    const isJsonOnly = f.status === "json_only";
    const isBlocked = f.status === "blocked";
    const dotCls =
        f.status === "success"
            ? "flag-dot success"
            : isJsonOnly
              ? "flag-dot json-only"
              : isBlocked
                ? "flag-dot blocked"
                : f.status === "failed" || isUnavail
                  ? "flag-dot error"
                  : "flag-dot";

    // Roblox reads only allowlisted flags from ClientAppSettings.json; the
    // rest apply only while Bunny Fast Flag Manager writes them into the running game.
    const notAllowlisted = f.allowlisted === false;

    // is_known === false  -> we have a scanned cache and this name is NOT in it
    //                        (Roblox renamed/removed the flag)
    // is_known === true   -> name IS in scanned cache (suppress the "?")
    // is_known === null   -> no cache yet, fall back to preset-based heuristic
    const showUnrecognized =
        f.is_known === false ||
        (f.is_known === null && f.is_unrecognized);
    // Roblox often only raises the number at the end of a flag's name;
    // one click moves the value and binds to the new name.
    const newName = f.renamed_to
        ? "…" + f.renamed_to.slice(-5) // the end is what changed
        : "";
    const unrecHtml = f.renamed_to
        ? `<button type="button" class="rename-badge" title="${escHtml(
              (f.renamed_sure
                  ? "Roblox renamed this flag to "
                  : "Not in this Roblox version. The closest flag is ") +
                  f.renamed_to +
                  ". Check that your value still makes sense for it.",
          )}" aria-label="Switch to ${escHtml(f.renamed_to)}">Use ${escHtml(newName)}${f.renamed_sure ? "" : "?"}</button>`
        : showUnrecognized
        ? `<span class="unrecognized-badge" title="${f.is_known === false ? "Not in this Roblox version" : "Not found in the flag list"}">?</span>`
        : "";

    // FPS-cap flags are disabled while the FPS Unlocker is on
    // (it handles FPS via Roblox's settings file). Show a yellow
    // "?" and grey the row so it's clear why it isn't applied.
    const isFpsLocked = fpsUnlockerEnabled && isFpsFlag(f.name);
    const fpsHtml = isFpsLocked
        ? `<span class="unrecognized-badge" title="Not used: FPS Unlocker is on and sets the FPS cap instead">?</span>`
        : "";

    let bindHtml = "";
    if (f.bind) {
        bindHtml += `<span class="bind-badge" style="border-color: rgba(var(--accent-rgb), 0.4);">CYCLE: ${escHtml(prettyBind(f.bind))}</span>`;
    }
    if (f.unapply_bind) {
        bindHtml += `<span class="bind-badge" style="background: rgba(var(--accent-rgb), 0.12); border-color: rgba(var(--accent-rgb), 0.45); color: var(--accent);">TOGGLE: ${escHtml(prettyBind(f.unapply_bind))}</span>`;
    }

    const tooltipText = isJsonOnly
        ? ' title="Saved to Roblox\'s settings file: restart Roblox to apply"'
        : isBlocked
          ? ' title="Applied to the running game only; it resets when Roblox closes"'
          : notAllowlisted && isUnavail
            ? ' title="Not applied: Roblox doesn\'t allow this flag"'
            : "";
    const cls =
        "config-item" +
        (selected ? " selected" : "") +
        (!isEnabled ? " disabled-flag" : "") +
        (isFpsLocked ? " fps-locked" : "");
    // No inline handlers with data in them: clicks / right-clicks are
    // delegated from #config-list and read data-fname.
    return `<div class="${cls}" role="option" tabindex="-1" aria-selected="${selected}" data-fname="${escHtml(f.name)}" data-fprefix="${escHtml(f.prefix || "")}" data-ftype="${escHtml(f.type)}" data-fbind="${escHtml(f.bind || "")}" data-funapplybind="${escHtml(f.unapply_bind || "")}" data-fenabled="${isEnabled}">
    <div class="${dotCls}"${tooltipText}></div>
    <div style="display:flex; align-items:center; gap:6px; flex:1; min-width:0;">
      ${f.prefix ? `<span class="flag-prefix">${escHtml(f.prefix)}</span>` : ""}
      <span class="flag-name" style="flex:0 1 auto;">${escHtml(f.display_name || f.name)}</span>
      ${unrecHtml}
      ${fpsHtml}
      ${bindHtml}
    </div>
    <span class="flag-value">${escHtml(f.value)}</span>
    <span class="flag-type">${escHtml(f.type)}</span>
</div>`;
}

// Clicks and right-clicks on rows (delegated; rows are re-rendered often).
(function initConfigListEvents() {
    const list = document.getElementById("config-list");
    if (!list) return;
    list.addEventListener("click", (e) => {
        const row = e.target.closest(".config-item");
        if (!row || !list.contains(row)) return;
        if (e.target.closest(".rename-badge")) {
            useNewName(row.dataset.fname);
            return;
        }
        selectConfigFlag(e, row.dataset.fname);
    });
    list.addEventListener("contextmenu", (e) => {
        const row = e.target.closest(".config-item");
        if (!row || !list.contains(row)) return;
        showContextMenu(e, row);
    });
})();

// The search matches flag names (with or without prefix) and values.
function filterConfig() {
    const input = document.getElementById("config-search");
    const raw = input ? input.value.trim() : "";
    const term = raw.toLowerCase();
    const list = document.getElementById("config-list");
    if (!list) return;
    const items = list.querySelectorAll(".config-item");
    let shown = 0;
    let unavailShown = 0;
    items.forEach((el) => {
        let match = true;
        if (term) {
            const f = configFlagsByName.get(el.dataset.fname);
            const hay = [
                el.dataset.fname,
                f && f.display_name,
                f && f.value,
            ]
                .join("\n")
                .toLowerCase();
            match = hay.includes(term);
        }
        el.style.display = match ? "" : "none";
        if (match) {
            shown++;
            if (el.closest(".unavailable-group")) unavailShown++;
        }
    });
    const group = list.querySelector(".unavailable-group");
    if (group) group.style.display = term && !unavailShown ? "none" : "";

    let empty = list.querySelector(".config-no-match");
    if (term && items.length && shown === 0) {
        if (!empty) {
            empty = document.createElement("div");
            empty.className = "config-no-match";
            list.appendChild(empty);
        }
        empty.textContent = `No flags match “${raw}”`;
    } else if (empty) {
        empty.remove();
    }
    syncConfigRovingTab();
}

function visibleConfigRows() {
    return Array.from(
        document.querySelectorAll("#config-list .config-item"),
    ).filter((el) => el.style.display !== "none" && el.offsetParent !== null);
}

// One row is in the Tab order (the selection anchor, else the first);
// the arrow keys move between rows.
function syncConfigRovingTab() {
    const rows = visibleConfigRows();
    const anchorName = selectedConfigFlags.length
        ? selectedConfigFlags[selectedConfigFlags.length - 1]
        : null;
    let anchor = anchorName
        ? rows.find((r) => r.dataset.fname === anchorName)
        : null;
    if (!anchor) anchor = rows[0];
    document.querySelectorAll("#config-list .config-item").forEach((el) => {
        el.tabIndex = el === anchor ? 0 : -1;
    });
}

function paintConfigSelection() {
    document.querySelectorAll("#config-list .config-item").forEach((el) => {
        const on = selectedConfigFlags.includes(el.getAttribute("data-fname"));
        el.classList.toggle("selected", on);
        el.setAttribute("aria-selected", on ? "true" : "false");
    });
    syncConfigRovingTab();
}

// ev: the click (Ctrl = add/remove one, Shift = range) or a plain object.
function selectConfigFlag(ev, name) {
    if (!name) return;
    const ctrl = !!(ev && (ev.ctrlKey || ev.metaKey));
    const shift = !!(ev && ev.shiftKey);
    if (ctrl) {
        const idx = selectedConfigFlags.indexOf(name);
        if (idx >= 0) selectedConfigFlags.splice(idx, 1);
        else selectedConfigFlags.push(name);
        configSelectAnchor = name;
    } else if (shift && configSelectAnchor) {
        const names = visibleConfigRows().map((r) => r.dataset.fname);
        const a = names.indexOf(configSelectAnchor);
        const b = names.indexOf(name);
        if (a >= 0 && b >= 0) {
            const range = a <= b ? names.slice(a, b + 1) : names.slice(b, a + 1).reverse();
            selectedConfigFlags = range;
        } else {
            selectedConfigFlags = [name];
            configSelectAnchor = name;
        }
    } else {
        selectedConfigFlags = [name];
        configSelectAnchor = name;
    }
    editorSelectionVersion++;
    paintConfigSelection();
    updateEditorPanel(false);
}

function selectAllVisibleConfigFlags() {
    const rows = visibleConfigRows();
    if (!rows.length) return;
    selectedConfigFlags = rows.map((r) => r.dataset.fname);
    configSelectAnchor = selectedConfigFlags[0];
    editorSelectionVersion++;
    paintConfigSelection();
    updateEditorPanel(false);
}

function moveConfigSelection(delta) {
    const rows = visibleConfigRows();
    if (!rows.length) return;
    const a = document.activeElement;
    let cur = a && a.classList && a.classList.contains("config-item") ? rows.indexOf(a) : -1;
    if (cur < 0 && selectedConfigFlags.length) {
        const last = selectedConfigFlags[selectedConfigFlags.length - 1];
        cur = rows.findIndex((r) => r.dataset.fname === last);
    }
    const next = cur < 0
        ? (delta > 0 ? 0 : rows.length - 1)
        : Math.max(0, Math.min(rows.length - 1, cur + delta));
    const row = rows[next];
    selectConfigFlag({}, row.dataset.fname);
    row.focus({ preventScroll: true });
    row.scrollIntoView({ block: "nearest" });
}

function focusValueEditor() {
    if (!selectedConfigFlags.length) return false;
    const bool = document.getElementById("edit-value-bool");
    const input = document.getElementById("edit-value");
    const el = bool.style.display !== "none" ? bool : input;
    if (!el || el.disabled) return false;
    el.focus();
    if (el.select) el.select();
    return true;
}

// === Value editor (single flag or bulk) ===
function readEditValue() {
    const editInput = document.getElementById("edit-value");
    const editBool = document.getElementById("edit-value-bool");
    return editBool.style.display !== "none"
        ? editBool.value
        : editInput.value.trim();
}

function setEditError(msg) {
    const el = document.getElementById("edit-error");
    if (el) {
        el.textContent = msg || "";
        el.title = msg || "";
    }
    ["edit-value", "edit-value-bool"].forEach((id) => {
        const inp = document.getElementById(id);
        if (inp && inp.style.display !== "none") {
            inp.classList.add("input-invalid");
            inp.setAttribute("aria-invalid", "true");
        }
    });
    // Clear the message later — but only if the selection is still the
    // same, and without ever touching the value that was typed.
    const version = editorSelectionVersion;
    clearTimeout(editErrorTimer);
    editErrorTimer = setTimeout(() => {
        if (version === editorSelectionVersion) clearEditError();
    }, 6000);
}

function clearEditError() {
    clearTimeout(editErrorTimer);
    const el = document.getElementById("edit-error");
    if (el) {
        el.textContent = "";
        el.title = "";
    }
    ["edit-value", "edit-value-bool"].forEach((id) => {
        const inp = document.getElementById(id);
        if (inp) {
            inp.classList.remove("input-invalid");
            inp.removeAttribute("aria-invalid");
        }
    });
}

const EDIT_HINTS = {
    int: "Whole number (e.g. 0, 60, 9999)",
    float: "Number (e.g. 0.5)",
    string: "Text value",
};

// Load the edit box from the current selection. fromRefresh = called after
// the list was re-read; then a value the user is typing for the same
// selection is kept.
function updateEditorPanel(fromRefresh) {
    const editInput = document.getElementById("edit-value");
    const editBool = document.getElementById("edit-value-bool");
    const saveBtn = document.getElementById("save-btn");
    const removeBtn = document.getElementById("remove-btn");
    const bulkLabel = document.getElementById("bulk-label");
    const enBtn = document.getElementById("bulk-enable-btn");
    const disBtn = document.getElementById("bulk-disable-btn");
    if (!editInput || !editBool || !saveBtn || !removeBtn) return;

    const names = selectedConfigFlags.filter((n) => configFlagsByName.has(n));
    const n = names.length;
    const bulk = n >= 2;
    const sig = names.join("\u0000");

    removeBtn.disabled = n === 0;
    saveBtn.disabled = n === 0;
    saveBtn.textContent = bulk ? "Set all" : "Save";
    saveBtn.title = bulk
        ? "Set on all selected"
        : "Save (Enter)";
    if (bulkLabel) {
        bulkLabel.style.display = bulk ? "" : "none";
        bulkLabel.textContent = bulk ? `${n} flags selected` : "";
    }
    if (enBtn) enBtn.style.display = bulk ? "" : "none";
    if (disBtn) disBtn.style.display = bulk ? "" : "none";

    if (fromRefresh && editBoxDirty && sig === editBoxSig && n > 0) return;
    if (!fromRefresh || sig !== editBoxSig) clearEditError();
    editBoxSig = sig;
    editBoxDirty = false;

    const showText = (value, placeholder) => {
        editBool.style.display = "none";
        editInput.style.display = "";
        editInput.disabled = n === 0;
        editInput.value = value;
        editInput.placeholder = placeholder;
    };
    const showBool = (choice) => {
        editInput.style.display = "none";
        editInput.disabled = true;
        editBool.style.display = "";
        editBool.disabled = false;
        editBool.value = choice;
    };

    if (n === 0) {
        showText("", "Edit value...");
        return;
    }
    if (n === 1) {
        const f = configFlagsByName.get(names[0]);
        const choice = f.type === "bool" ? boolChoiceFor(f.value) : null;
        if (choice) showBool(choice);
        else showText(String(f.value == null ? "" : f.value), EDIT_HINTS[f.type] || "Edit value...");
        return;
    }
    // Bulk: a dropdown when every selected flag is a bool, else a text box
    // pre-filled only when every value is the same.
    const flags = names.map((x) => configFlagsByName.get(x));
    const allBool = flags.every((f) => f.type === "bool");
    if (allBool) {
        const choices = new Set(flags.map((f) => boolChoiceFor(f.value)));
        const only = choices.size === 1 ? Array.from(choices)[0] : null;
        showBool(only || "true");
        return;
    }
    const values = new Set(flags.map((f) => String(f.value)));
    showText(values.size === 1 ? Array.from(values)[0] : "", `Value for all ${n} flags...`);
}

(function initEditBoxEvents() {
    const editInput = document.getElementById("edit-value");
    const editBool = document.getElementById("edit-value-bool");
    const markDirty = () => {
        editBoxDirty = true;
        clearEditError();
    };
    if (editInput) editInput.addEventListener("input", markDirty);
    if (editBool) editBool.addEventListener("change", markDirty);
})();

async function saveFlag() {
    const names = selectedConfigFlags.filter((n) => configFlagsByName.has(n));
    if (!names.length) return;
    if (names.length > 1) return saveBulkValue(names);

    const name = names[0];
    const f = configFlagsByName.get(name);
    const val = readEditValue();
    const err = validateFlagValueForType(f.type, val);
    if (err) {
        setEditError(err);
        return;
    }
    const version = editorSelectionVersion;
    await runOnce("save:" + name, async () => {
        const result = await studioBridge.api.update_flag(name, val);
        if (result && result.ok === false) {
            if (version === editorSelectionVersion)
                setEditError(result.error || "Invalid value!");
            else showToast(result.error || "Invalid value!", { type: "error" });
            return;
        }
        if (version === editorSelectionVersion) editBoxDirty = false;
        await refreshConfig();
    }, "Save failed");
}

async function saveBulkValue(names) {
    const val = readEditValue();
    if (val === "") {
        setEditError("Enter a value to set on the selected flags");
        return;
    }
    const bad = names.filter((n) =>
        validateFlagValueForType(configFlagsByName.get(n).type, val),
    );
    if (bad.length) {
        const f0 = configFlagsByName.get(bad[0]);
        setEditError(
            `"${val}" doesn't fit ${bad.length} of ${names.length} flags: ` +
                `${f0.display_name || f0.name} is ${String(f0.type).toUpperCase()}. ` +
                validateFlagValueForType(f0.type, val),
        );
        return;
    }
    const version = editorSelectionVersion;
    await runOnce("bulk-save", async () => {
        const r = await studioBridge.api.update_flags_bulk(names, val);
        const errors = (r && Array.isArray(r.errors)) ? r.errors : [];
        const updated = r && typeof r.updated === "number" ? r.updated : 0;
        if (version === editorSelectionVersion) editBoxDirty = false;
        await refreshConfig();
        if (!r || (r.ok === false && !errors.length)) {
            showToast("Bulk edit failed: " + apiErr(r), { type: "error" });
            return;
        }
        if (errors.length) {
            const detail = errors
                .slice(0, 3)
                .map((x) => `${x.name}: ${x.error}`)
                .join("; ");
            showToast(
                `Updated ${updated} of ${names.length} flags. ${errors.length} rejected — ${detail}` +
                    (errors.length > 3 ? " …" : ""),
                { type: "error", duration: 10000 },
            );
        } else {
            showToast(`Set ${updated} flag${updated === 1 ? "" : "s"} to ${val}`, { type: "success" });
        }
    }, "Bulk edit failed");
}

async function setSelectedEnabled(enabled) {
    const names = selectedConfigFlags.filter((n) => configFlagsByName.has(n));
    if (!names.length) return;
    await runOnce("bulk-enable", async () => {
        const r = await studioBridge.api.set_flags_enabled(names, !!enabled);
        if (!apiOk(r)) {
            showToast((enabled ? "Enable" : "Disable") + " failed: " + apiErr(r), { type: "error" });
            return;
        }
        await refreshConfig();
        const changed = typeof r.changed === "number" ? r.changed : names.length;
        showToast(
            changed
                ? `${enabled ? "Enabled" : "Disabled"} ${changed} flag${changed === 1 ? "" : "s"}`
                : `All selected flags were already ${enabled ? "enabled" : "disabled"}`,
            { type: "success" },
        );
    }, enabled ? "Enable failed" : "Disable failed");
}

// Move a flag Roblox renamed to its new name (undo: History).
async function useNewName(name) {
    await runOnce("rename", async () => {
        const r = await studioBridge.api.use_new_name(name);
        if (!apiOk(r)) {
            showToast("Rename failed: " + apiErr(r), { type: "error" });
            return;
        }
        const i = selectedConfigFlags.indexOf(name);
        if (i >= 0) {
            selectedConfigFlags[i] = r.name;
            editorSelectionVersion++;
        }
        await refreshConfig();
        if (typeof refreshSidebarFlags === "function") refreshSidebarFlags();
        showToast(`${name} is now ${r.name}`, { type: "success" });
    }, "Rename failed");
}

async function removeFlags() {
    const names = selectedConfigFlags.filter((n) => configFlagsByName.has(n));
    if (!names.length) return;
    await runOnce("remove", async () => {
        const r = await studioBridge.api.remove_flags(names);
        if (r && r.ok === false) {
            showToast("Remove failed: " + apiErr(r), { type: "error" });
            return;
        }
        // No toast: the row simply disappears. The change is still in
        // History (the backend snapshots before removing) if it was a mistake.
        selectedConfigFlags = [];
        editorSelectionVersion++;
        await refreshConfig();
        if (typeof refreshSidebarFlags === "function") refreshSidebarFlags();
    }, "Remove failed");
}
