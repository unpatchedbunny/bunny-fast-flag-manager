// Bunny Fast Flag Manager UI: Window controls, resize bridge, layout persistence and sidebar/console resizing.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// === Window Controls ===
function minimizeWindow() {
    studioBridge.api.minimize_window();
}

async function toggleMaximize() {
    try {
        const isMax = await studioBridge.api.toggle_maximize();
        updateMaximizeButton(!!isMax);
    } catch (e) {
        console.error(e);
    }
}

function updateMaximizeButton(isMax) {
    const btn = document.getElementById("maximize-btn");
    if (!btn) return;
    btn.classList.toggle("is-max", isMax);
    btn.title = isMax ? "Restore" : "Maximize";
}

// === Resizing (JS Bridge) ===
// WebView2 intercepts the WndProc messages the native SC_SIZE resize
// needs, so we drive the resize from JS.
//
// We compute an ABSOLUTE target rect in physical pixels from
// the start rect (captured once at mousedown) plus the cursor delta,
// and apply it in a single SetWindowPos. Because every frame derives
// from the fixed start rect there is no accumulation, and once a
// dimension clamps at its minimum the corresponding edge position is
// constant — so the window holds perfectly still.
// Directions: 1=L 2=R 3=T 4=TL 5=TR 6=B 7=BL 8=BR.
let isResizing = false;
let currentDir = 0;
let startScreenX = 0,
    startScreenY = 0;
let startRect = null; // physical px {left,top,right,bottom}
let dpr = 1; // CSS px -> physical px
let pendingRect = null;
let resizeRaf = 0;
// Bumped on every start/stop so a late get_window_rect answer from an
// earlier drag is ignored.
let _resizeToken = 0;
let _resizeCapture = null; // { el, id, onLost }
let _resizeLastPos = null; // newest pointer position, kept until startRect arrives

// Pointer events + pointer capture, and every listener is attached
// synchronously in the pointerdown: a fast press-and-release can no
// longer finish before the listeners exist (which left the edge stuck
// to the cursor).
function initResize(e, dir) {
    if (typeof e.button === "number" && e.button !== 0) return;
    e.preventDefault();
    stopResize();
    const token = ++_resizeToken;
    const el = e.currentTarget || e.target;
    isResizing = true;
    currentDir = dir;
    // screenX/Y are CSS pixels; the window rect is physical px.
    dpr = window.devicePixelRatio || 1;
    startScreenX = e.screenX;
    startScreenY = e.screenY;
    startRect = null;
    _resizeLastPos = null;

    if (el && el.setPointerCapture && typeof e.pointerId === "number") {
        try {
            el.setPointerCapture(e.pointerId);
            const onLost = () => stopResize();
            el.addEventListener("lostpointercapture", onLost);
            _resizeCapture = { el, id: e.pointerId, onLost };
        } catch (_) {}
    }
    window.addEventListener("pointermove", handleResizeMove);
    window.addEventListener("pointerup", stopResize);
    window.addEventListener("pointercancel", stopResize);
    window.addEventListener("blur", stopResize);
    document.body.style.cursor = el ? window.getComputedStyle(el).cursor : "";

    Promise.resolve(studioBridge.api.get_window_rect())
        .then((rect) => {
            if (token !== _resizeToken || !isResizing) return;
            if (!rect) {
                stopResize();
                return;
            }
            startRect = rect;
            // Catch up with any movement made while the rect was loading.
            if (_resizeLastPos) handleResizeMove(_resizeLastPos);
        })
        .catch((err) => {
            console.error(err);
            if (token === _resizeToken) stopResize();
        });
}

function handleResizeMove(e) {
    if (!isResizing) return;
    // Button already up (release happened outside our sight): end here.
    if (typeof e.buttons === "number" && e.buttons === 0) {
        stopResize();
        return;
    }
    _resizeLastPos = { screenX: e.screenX, screenY: e.screenY };
    if (!startRect) return;

    // Cursor delta in physical pixels.
    const dx = (e.screenX - startScreenX) * dpr;
    const dy = (e.screenY - startScreenY) * dpr;
    const d = currentDir;
    const onLeft = d === 1 || d === 4 || d === 7;
    const onRight = d === 2 || d === 5 || d === 8;
    const onTop = d === 3 || d === 4 || d === 5;
    const onBottom = d === 6 || d === 7 || d === 8;

    let left = startRect.left;
    let top = startRect.top;
    let right = startRect.right;
    let bottom = startRect.bottom;
    if (onRight) right = startRect.right + dx;
    if (onLeft) left = startRect.left + dx;
    if (onBottom) bottom = startRect.bottom + dy;
    if (onTop) top = startRect.top + dy;

    // Enforce the 800x600 logical minimum, in physical pixels,
    // by pushing the dragged edge back so the opposite edge stays
    // pinned. This is what makes the window stop instead of move.
    const minW = 800 * dpr;
    const minH = 600 * dpr;
    if (right - left < minW) {
        if (onLeft) left = right - minW;
        else right = left + minW;
    }
    if (bottom - top < minH) {
        if (onTop) top = bottom - minH;
        else bottom = top + minH;
    }

    pendingRect = {
        x: Math.round(left),
        y: Math.round(top),
        w: Math.round(right - left),
        h: Math.round(bottom - top),
    };

    // Coalesce rapid pointermoves into one SetWindowPos per frame.
    if (resizeRaf) return;
    resizeRaf = requestAnimationFrame(() => {
        resizeRaf = 0;
        if (!pendingRect || !isResizing) return;
        studioBridge.api.set_window_rect(
            pendingRect.x,
            pendingRect.y,
            pendingRect.w,
            pendingRect.h,
        );
    });
}

function stopResize() {
    if (!isResizing) return;
    isResizing = false;
    _resizeToken++;
    startRect = null;
    pendingRect = null;
    _resizeLastPos = null;
    if (resizeRaf) {
        cancelAnimationFrame(resizeRaf);
        resizeRaf = 0;
    }
    window.removeEventListener("pointermove", handleResizeMove);
    window.removeEventListener("pointerup", stopResize);
    window.removeEventListener("pointercancel", stopResize);
    window.removeEventListener("blur", stopResize);
    const cap = _resizeCapture;
    _resizeCapture = null;
    if (cap) {
        cap.el.removeEventListener("lostpointercapture", cap.onLost);
        try {
            if (cap.el.hasPointerCapture && cap.el.hasPointerCapture(cap.id))
                cap.el.releasePointerCapture(cap.id);
        } catch (_) {}
    }
    document.body.style.cursor = "";
}
function closeWindow() {
    studioBridge.api.close_window();
}

// === Layout & Resizing ===
// Apply the sidebar's collapsed/expanded look (class + chevron).
function applySidebarVisual(collapsed) {
    const sidebar = document.querySelector(".sidebar");
    const toggleBtn = document.getElementById("sidebar-toggle");
    if (!sidebar || !toggleBtn) return;
    if (collapsed) {
        sidebar.classList.add("collapsed");
        toggleBtn.innerHTML = "&#x276F;"; // Chevron Right
    } else {
        sidebar.classList.remove("collapsed");
        toggleBtn.innerHTML = "&#x276E;"; // Chevron Left
    }
}

// A6: in the Editor the toggle persists the user's collapse
// preference. On any other tab the sidebar is hidden by default and
// the toggle is a *temporary peek* that is cleared on the next tab
// switch (see applySidebarForTab) — it never lingers.
function toggleSidebar() {
    // Available Flags exists only in the Editor.
    if (currentTab !== "editor") return;
    isSidebarCollapsed = !isSidebarCollapsed;
    if (typeof uxBeginLayoutAnim === "function")
        uxBeginLayoutAnim(document.querySelector(".sidebar"));
    applySidebarVisual(isSidebarCollapsed);
    saveLayout();
}

// Show the flag sidebar only in the Editor (restoring the user's
// saved collapse preference); force-hide it on every other tab and
// clear any peek so switching tabs always re-hides it.
function applySidebarForTab(tab) {
    sidebarPeeked = false;
    const inEditor = tab === "editor";
    applySidebarVisual(inEditor ? isSidebarCollapsed : true);
    // Hide the sidebar toggle outside the Editor (keeps its slot so
    // the tabs don't shift when switching).
    const toggleBtn = document.getElementById("sidebar-toggle");
    if (toggleBtn) {
        toggleBtn.style.visibility = inEditor ? "" : "hidden";
        toggleBtn.style.pointerEvents = inEditor ? "" : "none";
    }
}

// Drag helper for the sidebar splitter: pointer capture,
// listeners attached up front, and the drag ends on release, cancel,
// window blur or a move with no button held.
function _startSplitterDrag(e, handle, cursor, onMove) {
    if (typeof e.button === "number" && e.button !== 0) return;
    e.preventDefault();
    let done = false;
    const move = (ev) => {
        if (typeof ev.buttons === "number" && ev.buttons === 0) {
            stop();
            return;
        }
        onMove(ev);
    };
    const stop = () => {
        if (done) return;
        done = true;
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", stop);
        window.removeEventListener("pointercancel", stop);
        window.removeEventListener("blur", stop);
        handle.removeEventListener("lostpointercapture", stop);
        try {
            if (handle.hasPointerCapture && handle.hasPointerCapture(e.pointerId))
                handle.releasePointerCapture(e.pointerId);
        } catch (_) {}
        handle.classList.remove("active");
        document.body.style.cursor = "";
        saveLayout();
    };
    try {
        handle.setPointerCapture(e.pointerId);
        handle.addEventListener("lostpointercapture", stop);
    } catch (_) {}
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", stop);
    window.addEventListener("pointercancel", stop);
    window.addEventListener("blur", stop);
    handle.classList.add("active");
    document.body.style.cursor = cursor;
}

function initResizers() {
    const sidebar = document.querySelector(".sidebar");
    const sidebarResizer =
        document.getElementById("sidebar-resizer");

    // Sidebar Resizing
    sidebarResizer.addEventListener("pointerdown", (e) => {
        _startSplitterDrag(e, sidebarResizer, "col-resize", (ev) => {
            if (isSidebarCollapsed) return;
            const newWidth = ev.clientX;
            // Leave the main area at least 460px (css/theme.css caps it too).
            const maxW = Math.min(500, window.innerWidth - 460);
            if (newWidth > 150 && newWidth < maxW) {
                sidebarWidth = newWidth;
                sidebar.style.width = newWidth + "px";
            }
        });
    });
}

function saveLayout() {
    const layout = {
        sidebarWidth,
        isSidebarCollapsed,
    };
    try {
        localStorage.setItem("ffm_layout", JSON.stringify(layout));
    } catch (_) {}

    // Save through the backend too
    if (window.studioBridge && studioBridge.api) {
        Promise.resolve(studioBridge.api.save_ui_layout(layout)).catch((e) =>
            console.error("save_ui_layout failed", e),
        );
    }
}

function _localLayout() {
    try {
        const saved = localStorage.getItem("ffm_layout");
        return saved ? JSON.parse(saved) || null : null;
    } catch (_) {
        return null;
    }
}

function loadLayout(s = null) {
    const local = _localLayout();
    // 1. Try the saved settings first if provided
    if (s) {
        sidebarWidth = s.sidebar_width || 270;
        isSidebarCollapsed = s.sidebar_collapsed || false;
    } else if (local) {
        // 2. Fallback to localStorage
        sidebarWidth = local.sidebarWidth || 270;
        isSidebarCollapsed = local.isSidebarCollapsed || false;
    }

    // Apply to DOM
    document.querySelector(".sidebar").style.width =
        sidebarWidth + "px";

    if (isSidebarCollapsed) {
        document
            .querySelector(".sidebar")
            .classList.add("collapsed");
        document.getElementById("sidebar-toggle").innerHTML =
            "&#x276F;";
    } else {
        document
            .querySelector(".sidebar")
            .classList.remove("collapsed");
        document.getElementById("sidebar-toggle").innerHTML =
            "&#x276E;";
    }
}

function setEnforcementMode(mode) {
    Promise.resolve(studioBridge.api.set_enforcement_mode(mode)).catch((e) => {
        console.error("setEnforcementMode failed", e);
        showToast("Enforcement mode not saved: " + errText(e), { type: "error" });
    });
}
