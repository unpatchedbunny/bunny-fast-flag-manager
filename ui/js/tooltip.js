// Hover tooltips. WebView2 draws `title` text as a plain Windows tooltip
// that CSS cannot style, so on the first hover an element's title (and its
// ancestors') moves to data-tip and this one small box shows it instead.
// Screen readers keep the text through aria-description.
// Settings > Appearance > Tooltips: off by default. Off still moves the
// titles, so no Windows tooltip appears either.
(function () {
    const SHOW_DELAY = 420;     // ms of hover before it appears
    const REHOVER_DELAY = 80;   // moving between tips while one is visible
    const GAP = 6;              // px between the element and the box
    const EDGE = 8;             // px kept from the window edges

    let box = null;
    let current = null;         // element whose tip is shown or pending
    let timer = 0;
    let visibleUntil = 0;       // recently visible: the next one shows fast
    let watcher = null;         // follows title changes on `current`
    let enabled = false;        // settings.tooltips_enabled

    function ensureBox() {
        if (box) return box;
        box = document.createElement("div");
        box.id = "ui-tooltip";
        box.className = "ui-tooltip";
        box.setAttribute("role", "tooltip");
        box.hidden = true;
        document.body.appendChild(box);
        return box;
    }

    // title -> data-tip on `el` and every ancestor, so no native tooltip
    // from an outer element shows up once the inner one is converted.
    function adopt(el) {
        for (let n = el; n && n.nodeType === 1; n = n.parentElement) {
            if (!n.hasAttribute("title")) continue;
            const t = n.getAttribute("title");
            n.removeAttribute("title");
            if (!t || !t.trim()) {
                n.removeAttribute("data-tip");
                continue;
            }
            n.setAttribute("data-tip", t);
            if (n.getAttribute("aria-label") !== t) n.setAttribute("aria-description", t);
        }
    }

    function tipHost(target) {
        if (!target || target.nodeType !== 1) return null;
        adopt(target);
        return target.closest("[data-tip]");
    }

    function place(el) {
        const b = ensureBox();
        const r = el.getBoundingClientRect();
        const vw = window.innerWidth;
        const vh = window.innerHeight;
        b.style.left = "0px";
        b.style.top = "0px";
        const bw = b.offsetWidth;
        const bh = b.offsetHeight;
        let below = r.bottom + GAP + bh <= vh - EDGE || r.top - GAP - bh < EDGE;
        let top = below ? r.bottom + GAP : r.top - GAP - bh;
        top = Math.max(EDGE, Math.min(top, vh - EDGE - bh));
        const cx = r.left + r.width / 2;
        let left = Math.max(EDGE, Math.min(cx - bw / 2, vw - EDGE - bw));
        b.style.left = Math.round(left) + "px";
        b.style.top = Math.round(top) + "px";
        b.dataset.side = below ? "bottom" : "top";
    }

    function show(el) {
        const text = el.getAttribute("data-tip");
        if (!text || !el.isConnected) return hide();
        const b = ensureBox();
        b.textContent = text;
        b.hidden = false;
        b.classList.remove("in");
        place(el);
        void b.offsetWidth;
        b.classList.add("in");
        watch(el);
    }

    function hide() {
        clearTimeout(timer);
        timer = 0;
        if (box && !box.hidden) {
            visibleUntil = Date.now() + 300;
            box.classList.remove("in");
            box.hidden = true;
        }
        current = null;
        unwatch();
    }

    function schedule(el) {
        if (!enabled) return;
        if (el === current) return;
        clearTimeout(timer);
        current = el;
        const quick = box && !box.hidden || Date.now() < visibleUntil;
        if (box && !box.hidden) {
            box.classList.remove("in");
            box.hidden = true;
        }
        timer = setTimeout(() => {
            timer = 0;
            if (current === el) show(el);
        }, quick ? REHOVER_DELAY : SHOW_DELAY);
    }

    // Code that sets el.title while the pointer is on it: follow the change.
    function watch(el) {
        unwatch();
        if (typeof MutationObserver !== "function") return;
        watcher = new MutationObserver(() => {
            if (el.hasAttribute("title")) adopt(el);
            if (current !== el || !box || box.hidden) return;
            const t = el.getAttribute("data-tip");
            if (!t) return hide();
            if (box.textContent !== t) {
                box.textContent = t;
                place(el);
            }
        });
        watcher.observe(el, { attributes: true, attributeFilter: ["title", "data-tip"] });
    }

    function unwatch() {
        if (watcher) watcher.disconnect();
        watcher = null;
    }

    document.addEventListener("pointerover", (e) => {
        if (e.pointerType === "touch") return;
        const el = tipHost(e.target);
        if (!el) {
            if (current) hide();
            return;
        }
        schedule(el);
    }, true);

    document.addEventListener("pointerout", (e) => {
        if (!current) return;
        const to = e.relatedTarget;
        if (to && current.contains(to)) return;
        hide();
    }, true);

    // Keyboard users get it on focus too.
    document.addEventListener("focusin", (e) => {
        const el = tipHost(e.target);
        if (el && el.matches(":focus-visible")) schedule(el);
    });
    document.addEventListener("focusout", () => {
        if (current) hide();
    });

    for (const ev of ["pointerdown", "wheel", "keydown", "dragstart"]) {
        document.addEventListener(ev, hide, true);
    }
    window.addEventListener("scroll", hide, true);
    window.addEventListener("blur", hide);
    window.addEventListener("resize", hide);

    window.uiTooltipHide = hide;
    window.setTooltipsEnabled = (on) => {
        enabled = !!on;
        if (!enabled) hide();
    };
})();
