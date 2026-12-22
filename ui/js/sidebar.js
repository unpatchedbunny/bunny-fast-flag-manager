// Bunny Fast Flag Manager UI: Available Flags sidebar: virtual list, search, quick add / drag & drop.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// === Virtual Scroll Engine for Sidebar ===
class VirtualFlagList {
    constructor(containerId) {
        this.container = document.getElementById(containerId);
        this.viewport = document.createElement("div");
        this.viewport.className = "virtual-scroll-viewport";
        this.spacer = document.createElement("div");
        this.spacer.className = "virtual-scroll-spacer";
        this.content = document.createElement("div");
        this.content.className = "virtual-scroll-content";

        this.viewport.appendChild(this.spacer);
        this.viewport.appendChild(this.content);
        this.container.innerHTML = "";
        this.container.appendChild(this.viewport);

        this.itemHeight = 28; // height of .sidebar-flag
        this.visibleCount = 0;
        this.startIndex = -1;
        this.totalCount = 0;
        this.searchTerm = "";
        this.items = []; // Cache for current visible slice
        // Every request gets a number; an answer that arrives after a
        // newer request was made is dropped (no out-of-order paints).
        this.reqId = 0;
        this.resizeRaf = 0;

        this.container.addEventListener("scroll", () =>
            this.render(),
        );
        window.addEventListener("resize", () => {
            if (this.resizeRaf) return;
            this.resizeRaf = requestAnimationFrame(() => {
                this.resizeRaf = 0;
                this.updateViewport();
                this.render(true);
            });
        });
        // Clicks are delegated (rows are rebuilt on every scroll).
        this.content.addEventListener("click", (e) => {
            const row = e.target.closest(".sidebar-flag");
            if (row && this.content.contains(row))
                selectSidebarFlag(row.dataset.fname, row.dataset.ftype || "");
        });
        this.content.addEventListener("dblclick", (e) => {
            const row = e.target.closest(".sidebar-flag");
            if (row && this.content.contains(row)) quickAddFromRow(row);
        });
    }

    // New search: count again and go back to the top.
    async reset(searchTerm = "") {
        this.searchTerm = searchTerm;
        await this.recount(true);
    }

    // Same search, fresh data (after an add / undo): keeps the scroll position.
    async refresh() {
        await this.recount(false);
    }

    async recount(toTop) {
        const id = ++this.reqId;
        let total;
        try {
            total = await studioBridge.api.get_fflag_count(this.searchTerm);
        } catch (e) {
            console.error(e);
            return;
        }
        if (id !== this.reqId) return; // a newer search/render won
        this.totalCount = total || 0;
        this.spacer.style.height =
            this.totalCount * this.itemHeight + "px";
        if (toTop) this.container.scrollTop = 0;
        this.startIndex = -1;
        this.items = [];

        if (this.totalCount === 0) {
            this.content.style.transform = "";
            this.content.innerHTML =
                '<div class="sidebar-hint">No flags found</div>';
            return;
        }

        this.updateViewport();
        await this.render(true);
    }

    updateViewport() {
        this.visibleCount =
            Math.ceil(
                this.container.clientHeight / this.itemHeight,
            ) + 5;
    }

    async render(force = false) {
        if (this.totalCount === 0) return;

        const scrollTop = this.container.scrollTop;
        const newStartIndex = Math.max(
            0,
            Math.floor(scrollTop / this.itemHeight) - 2,
        );

        if (newStartIndex === this.startIndex && !force) return;

        this.startIndex = newStartIndex;
        const offset = this.startIndex;
        const limit = this.visibleCount;

        const id = ++this.reqId;
        try {
            const flags = await studioBridge.api.get_available_flags(
                this.searchTerm,
                offset,
                limit,
            );
            if (id !== this.reqId) return; // stale answer: a newer one is coming
            // Move the content block to the correct scroll position
            this.content.style.transform = `translateY(${offset * this.itemHeight}px)`;

            let html = "";
            for (const f of flags) {
                const isSelected = f.name === selectedSidebarFlag;
                const cls = f.added
                    ? "sidebar-flag added"
                    : isSelected
                      ? "sidebar-flag selected"
                      : "sidebar-flag";
                const displayType = f.expected_type || "unknown";
                const typeBadge =
                    displayType !== "unknown"
                        ? `<span class="flag-type">${escHtml(displayType)}</span>`
                        : "";
                // Prefix + the server's value (what Roblox's servers set),
                // or the original (compiled-in) value while that is unknown.
                const pfx = f.prefix || "";
                const bare = pfx && f.name.startsWith(pfx)
                    ? f.name.slice(pfx.length)
                    : f.name;
                const hasServer = f.server !== undefined && f.server !== null;
                const shown = hasServer ? f.server : f.original;
                const hasOrig = shown !== undefined && shown !== null;
                const origText = hasOrig
                    ? (shown === "" ? '""' : String(shown))
                    : "";
                const nameHtml = pfx
                    ? `<span class="flag-prefix">${escHtml(pfx)}</span>${escHtml(bare)}`
                    : escHtml(f.name);
                const origHtml = hasOrig
                    ? `<span class="flag-original">${escHtml(origText)}</span>`
                    : "";
                const rowCls = cls + (pfx || hasOrig ? " has-meta" : "");

                html += `<div class="${rowCls}" role="button" tabindex="0" data-fname="${escHtml(f.name)}" data-fclean="${escHtml(bare)}" data-ftype="${escHtml(f.expected_type || "")}" data-forig="${hasOrig ? escHtml(String(shown)) : ""}" data-hasorig="${hasOrig ? 1 : 0}" draggable="true" ondragstart="sidebarFlagDragStart(event, this)" title="Double-click to add">
    <span class="flag-name-text">${nameHtml}</span>${origHtml}${typeBadge}
  </div>`;
            }
            if (id !== this.reqId) return;
            this.content.innerHTML = html;
        } catch (e) {
            if (id === this.reqId) this.startIndex = -1; // retry on next scroll
            console.error("VirtualScroll Render Error:", e);
        }
    }
}

let flagVirtualList = null;
let searchTimeout = null;

async function loadInitialFlags() {
    if (!isReady) return;
    if (!flagVirtualList)
        flagVirtualList = new VirtualFlagList("sidebar-list");
    await flagVirtualList.reset("");
}

// Re-read the visible rows without jumping back to the top.
function refreshSidebarFlags() {
    if (flagVirtualList) flagVirtualList.refresh();
}

function onSearch(term) {
    clearTimeout(searchTimeout);
    searchTimeout = setTimeout(() => doSearch(term), 200);

    // A new search hides the row that was selected, so Add must not
    // keep adding it: forget the selection and its bool dropdown.
    if (selectedSidebarFlag !== null) {
        selectedSidebarFlag = null;
        selectedSidebarType = "";
        document.getElementById("add-value-bool").style.display = "none";
        const addInput = document.getElementById("add-value");
        addInput.style.display = "";
        addInput.placeholder = "Value...";
        document
            .querySelectorAll("#sidebar-list .sidebar-flag.selected")
            .forEach((el) => el.classList.remove("selected"));
    }
    // Blind add by name: the typed search text is the flag name.
    const hasText = term.trim().length > 0;
    document.getElementById("add-value").disabled = !hasText;
    document.getElementById("add-btn").disabled = !hasText;
}

async function doSearch(term) {
    if (!isReady) return;
    if (!flagVirtualList)
        flagVirtualList = new VirtualFlagList("sidebar-list");
    await flagVirtualList.reset(term);
}

let selectedSidebarType = "";

function selectSidebarFlag(name, expectedType) {
    selectedSidebarFlag = name;
    selectedSidebarType = expectedType || "";
    const addInput = document.getElementById("add-value");
    const addBool = document.getElementById("add-value-bool");
    document.getElementById("add-btn").disabled = false;

    if (expectedType === "bool") {
        // Show dropdown, hide text input
        addInput.style.display = "none";
        addInput.disabled = true;
        addBool.style.display = "";
        addBool.focus();
    } else {
        // Show text input, hide dropdown
        addBool.style.display = "none";
        addInput.style.display = "";
        addInput.disabled = false;
        const hints = {
            int: "whole number (e.g. 0, 60, 9999)",
            float: "number (e.g. 0.5)",
            string: "text value",
        };
        addInput.placeholder = hints[expectedType] || "Value...";
        addInput.focus();
    }

    // Highlight
    document.querySelectorAll(".sidebar-flag").forEach((el) => {
        el.classList.toggle(
            "selected",
            el.getAttribute("data-fname") === name,
        );
    });
}

// ===== Quick add: double-click or drag an Available Flag into the editor =====
const FLAG_DRAG_MIME = "application/x-ffm-flag";

function sidebarFlagDragStart(ev, el) {
    const payload = {
        name: el.dataset.fname,
        type: el.dataset.ftype || "",
        orig: el.dataset.hasorig === "1" ? el.dataset.forig : null,
    };
    ev.dataTransfer.setData(FLAG_DRAG_MIME, JSON.stringify(payload));
    ev.dataTransfer.setData("text/plain", payload.name);
    ev.dataTransfer.effectAllowed = "copy";
}

function quickAddFromRow(el) {
    quickAddFlag(el.dataset.fname, el.dataset.ftype || "",
        el.dataset.hasorig === "1" ? el.dataset.forig : null);
}

function flashAddMessage(text) {
    const addInput = document.getElementById("add-value");
    if (!addInput) return;
    addInput.style.display = "";
    document.getElementById("add-value-bool").style.display = "none";
    addInput.value = "";
    addInput.placeholder = text;
    addInput.style.borderColor = "var(--error)";
    setTimeout(() => {
        addInput.style.borderColor = "";
        addInput.placeholder = "Value...";
    }, 3000);
}

function focusConfigFlag(name, type) {
    const row = document.querySelector(`.config-item[data-fname="${CSS.escape(name)}"]`);
    if (!row) return false;
    row.scrollIntoView({ block: "nearest" });
    selectConfigFlag({}, name);   // select it -> loads the edit box
    focusValueEditor();
    row.classList.add("just-added");
    setTimeout(() => row.classList.remove("just-added"), 1200);
    return true;
}

async function quickAddFlag(name, type, original) {
    if (!name || !(window.studioBridge && studioBridge.api)) return;
    // Value: what was typed for this flag, else its server value (or the
    // original while that is unknown), else a neutral default for its type.
    // Edit it right after.
    const addInput = document.getElementById("add-value");
    let val = null;
    if (selectedSidebarFlag === name && type !== "bool" &&
        addInput && addInput.value.trim() !== "") {
        val = addInput.value.trim();
    }
    if (val === null) {
        if (original !== null && original !== undefined && original !== "") val = String(original);
        else val = type === "bool" ? "false" : (type === "int" || type === "float") ? "0" : "";
    }
    try {
        const result = await studioBridge.api.add_flag(name, val);
        if (result && result.ok === false) {
            // Already in the list: just jump to it.
            if (!focusConfigFlag(name, type)) flashAddMessage(result.error || "Could not add flag");
            return;
        }
        if (addInput) {
            addInput.value = "";
            addInput.disabled = true;
        }
        document.getElementById("add-btn").disabled = true;
        selectedSidebarFlag = null;
        selectedSidebarType = "";
        await refreshConfig();
        refreshSidebarFlags(); // keeps the scroll position
        focusConfigFlag(name, type);
    } catch (e) {
        console.error(e);
        showToast("Could not add " + name + ": " + errText(e), { type: "error" });
    }
}

function initFlagDropZone() {
    const zone = document.getElementById("config-panel");
    if (!zone || zone._flagDrop) return;
    zone._flagDrop = true;
    let depth = 0;
    const isFlagDrag = (e) =>
        e.dataTransfer && Array.from(e.dataTransfer.types || []).includes(FLAG_DRAG_MIME);
    zone.addEventListener("dragenter", (e) => {
        if (!isFlagDrag(e)) return;
        e.preventDefault();
        depth++;
        zone.classList.add("flag-drop-active");
    });
    zone.addEventListener("dragover", (e) => {
        if (!isFlagDrag(e)) return;
        e.preventDefault();
        e.dataTransfer.dropEffect = "copy";
    });
    zone.addEventListener("dragleave", (e) => {
        if (!isFlagDrag(e)) return;
        depth = Math.max(0, depth - 1);
        if (!depth) zone.classList.remove("flag-drop-active");
    });
    zone.addEventListener("drop", (e) => {
        if (!isFlagDrag(e)) return;
        e.preventDefault();
        e.stopPropagation();
        depth = 0;
        zone.classList.remove("flag-drop-active");
        let d = {};
        try {
            d = JSON.parse(e.dataTransfer.getData(FLAG_DRAG_MIME) || "{}");
        } catch (_) {}
        if (d.name) quickAddFlag(d.name, d.type || "", d.orig);
    });
}
if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", initFlagDropZone);
} else {
    initFlagDropZone();
}

async function addFlag() {
    let flagName = selectedSidebarFlag;
    if (!flagName) {
        const customQuery = document
            .getElementById("search-input")
            .value.trim();
        if (customQuery.length > 0) {
            flagName = customQuery;
        } else {
            return;
        }
    }

    const addInput = document.getElementById("add-value");
    const addBool = document.getElementById("add-value-bool");
    // Read from whichever input is currently visible
    const val =
        addBool.style.display !== "none"
            ? addBool.value
            : addInput.value.trim();
    // Check the value against the flag's type before sending (the
    // backend validates too).
    const typeErr = flagName === selectedSidebarFlag
        ? validateFlagValueForType(selectedSidebarType, val)
        : null;
    if (typeErr) {
        showAddError(typeErr);
        return;
    }
    await runOnce("add-flag", async () => {
        const result = await studioBridge.api.add_flag(flagName, val);
        if (result && result.ok === false) {
            showAddError(result.error || "Invalid value!");
            return;
        }
        addInput.value = "";
        addInput.disabled = true;
        addInput.style.display = "";
        addBool.style.display = "none";
        document.getElementById("add-btn").disabled = true;
        selectedSidebarFlag = null;
        selectedSidebarType = "";
        await refreshConfig();
        refreshSidebarFlags(); // keeps the scroll position
    }, "Could not add the flag");
}

// Inline error on the add box; keeps what was typed so it can be fixed.
let _addErrTimer = null;
function showAddError(msg) {
    const addInput = document.getElementById("add-value");
    if (!addInput) return;
    addInput.classList.add("input-invalid");
    addInput.title = msg;
    showToast(msg, { type: "error" });
    clearTimeout(_addErrTimer);
    _addErrTimer = setTimeout(() => {
        addInput.classList.remove("input-invalid");
        addInput.title = "";
    }, 4000);
}
