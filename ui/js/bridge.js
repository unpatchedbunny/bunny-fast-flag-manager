// Tauri bridge: keeps the UI's `studioBridge.api.<method>(...args)` calls and
// `bridgeready` event working on top of Tauri's invoke/events.
(function () {
    const T = window.__TAURI__;
    if (!T || !T.core) return; // plain browser (preview harness): leave the mock in charge

    const call = (method, args) => T.core.invoke("api", { method, args });
    window.studioBridge = {
        api: new Proxy({}, {
            get: (_, method) => typeof method === "string" && method !== "then"
                ? (...args) => call(method, args.map((a) => (a === undefined ? null : a)))
                : undefined,
            has: () => true,
        }),
    };

    const fn = (name) => (typeof window[name] === "function" ? window[name] : null);
    T.event.listen("fs-ui", ({ payload }) => {
        const p = payload || {};
        if (p.kind === "apply_done") {
            const btn = document.getElementById("inject-btn");
            if (btn) {
                btn.disabled = false;
                btn.textContent = "Apply Flags";
            }
            if (p.sound && fn("playApplySound")) fn("playApplySound")();
        }
        if (fn("refreshConfig")) fn("refreshConfig")();
        if (p.kind === "killswitch" && fn("refreshKillswitchUI")) fn("refreshKillswitchUI")();
        if (p.kind === "settings" && fn("loadSettings")) fn("loadSettings")();
    });

    // Frameless window: drag by the title bar, double-click to maximize.
    // Parts marked `-webkit-app-region: no-drag` and controls stay clickable.
    const INTERACTIVE = "button,input,select,textarea,a,[contenteditable],[role=button]";
    function dragRegionFor(target) {
        const region = target.closest && target.closest(".bridge-drag-region");
        if (!region || target.closest(INTERACTIVE)) return null;
        for (let el = target; el && el !== region.parentElement; el = el.parentElement) {
            const r = getComputedStyle(el).getPropertyValue("-webkit-app-region") || getComputedStyle(el).getPropertyValue("app-region");
            if (r && r.trim() === "no-drag") return null;
        }
        return region;
    }
    document.addEventListener("mousedown", (e) => {
        if (e.button !== 0 || !dragRegionFor(e.target)) return;
        if (e.detail === 2) {
            call("toggle_maximize", []);
            return;
        }
        T.window.getCurrentWindow().startDragging();
    });

    const ready = () => window.dispatchEvent(new Event("bridgeready"));
    if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", ready);
    else setTimeout(ready, 0);
})();
