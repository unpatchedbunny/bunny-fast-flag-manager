// Bunny Fast Flag Manager UI: Roblox version checker and Fix Roblox flow.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// === Version Checker ===
let initialFlagsLoaded = false;
let dotAnimateTimer = null;
let dotCount = 1;
let versionReady = false;

function animateDots() {
    if (versionReady) return;
    dotCount = (dotCount % 3) + 1;
    const dotsEl = document.getElementById("vc-dots");
    if (dotsEl) dotsEl.textContent = ".".repeat(dotCount);
}

async function checkVersionStatus() {
    if (!isReady) return;
    try {
        const status = await studioBridge.api.get_loading_status();
        const vcText = document.getElementById("vc-text");
        const vcDot = document.getElementById("vc-dot");

        const flagCount =
            status && typeof status.count === "number"
                ? status.count
                : 0;

        // Fill the sidebar the first time the flag database is ready.
        if (flagCount > 0 && !initialFlagsLoaded) {
            initialFlagsLoaded = true;
            loadInitialFlags();
        }

        if (status.ready && !status.loading) {
            versionReady = true;
            vcText.textContent = "Up-to-Date";
            vcText.style.color = "var(--success)";
            vcText.classList.remove("vc-actionable");
            vcText.onclick = null;
            vcDot.className = "vc-dot up-to-date";
            vcDot.style.background = ""; // Reset background to use class styling
            if (dotAnimateTimer) {
                clearInterval(dotAnimateTimer);
                dotAnimateTimer = null;
            }
        } else {
            versionReady = false;
            vcText.innerHTML =
                'Waiting for Update<span id="vc-dots">.</span>';
            vcText.style.color = "var(--warning)";
            vcText.classList.remove("vc-actionable");
            vcText.onclick = null;
            vcDot.className = "vc-dot";
            vcDot.style.background = ""; // Reset background to use class styling
            if (!dotAnimateTimer) {
                dotAnimateTimer = setInterval(animateDots, 500);
            }
        }

        // Title-bar chip follows version_card, not the raw
        // install-vs-dump boolean. offsets_lagging means the
        // client is already current; do not paint that as
        // "your Roblox is old".
        var versionCard = (status && status.version_card) || "";
        var clientBehind =
            versionCard === "needs_roblox_update"
            || versionCard === "mismatch_offline";

        var rv = document.getElementById("rbx-version");
        var rvText = document.getElementById("rbx-version-text");
        if (rv && rvText) {
            if (status.roblox_version && versionCard !== "no_roblox") {
                rvText.textContent =
                    "Version: " + status.roblox_version;
                if (clientBehind) {
                    rv.className = "rbx-version mismatch";
                    rv.title = status.roblox_version;
                } else if (versionCard === "offsets_lagging") {
                    rv.className = "rbx-version match";
                    rv.title =
                        "Roblox is up to date. Bunny Fast Flag Manager reads its flags once it runs.";
                } else if (
                    versionCard === "aligned"
                    || versionCard === "aligned_update_available"
                ) {
                    rv.className = "rbx-version match";
                    rv.title =
                        versionCard === "aligned_update_available"
                            ? ("A newer Roblox is available. "
                                + status.roblox_version)
                            : status.roblox_version;
                } else if (status.ready) {
                    rv.className = "rbx-version match";
                    rv.title = status.roblox_version;
                } else {
                    rv.className = "rbx-version";
                    rv.title = status.roblox_version;
                }
            } else {
                rvText.textContent = "Version: Not found";
                rv.title = "Roblox not detected";
                rv.className = "rbx-version";
            }
        }

        // Settings ping: user action needed (client behind), not dump lag.
        var sPing = document.getElementById("settings-ping");
        if (sPing) sPing.style.display = clientBehind ? "" : "none";

        // Keep the latest real verdict available to the checker and,
        // when it is sitting on a settled result (not mid-animation),
        // quietly keep that result in sync with the 1s poll.
        if (typeof rvcSyncVerdict === "function") {
            rvcSyncVerdict(status, clientBehind);
        }
    } catch (e) {}
}

// ─────────────────────────────────────────────────────────────
//  Animated Roblox version checker (Settings → Advanced)
//  • Phase-1 "checks" are cosmetic pacing; the VERDICT is real
//    (studioBridge.api.get_loading_status()).
//  • The check replays on app open (first Advanced view) + Refresh.
// ─────────────────────────────────────────────────────────────
const RVC_CHECKS = [
    { key: "api",     label: "Getting the latest Roblox version" },
    { key: "cs",      label: "Finding your Roblox install" },
    { key: "local",   label: "Checking the installed version" },
    { key: "compare", label: "Flag list matches this Roblox" },
    { key: "feed",    label: "Flag list is for the latest Roblox" },
    { key: "source",  label: "Where the flag list comes from" },
];
// Readable name for the offset source id. Offsets come only from the
// local read of the running Roblox (local_dumper.SRC_LOCAL).
const RVC_SOURCE_LABEL = {
    local_dump: { text: "read from Roblox on this PC", healthy: true },
    builtin: { text: "built-in list", healthy: true },
};
const RVC_SPRING = "cubic-bezier(0.34, 1.56, 0.64, 1)";
const rvcSleep = (ms) => new Promise((r) => setTimeout(r, ms));
const rvcEl = (id) => document.getElementById(id);

let rvcToken = 0; // bumps on every run; stale runs abort
let rvcPhase = "idle"; // idle | scan | result
let rvcRanThisLaunch = false;
let rvcLastVerdict = null; // {mismatch, robloxVersion} from poll

function rvcCancelAnims() {
    ["rvc-card", "rvc-scan", "rvc-result"].forEach((id) => {
        const el = rvcEl(id);
        if (el) el.getAnimations().forEach((a) => a.cancel());
    });
}

// Rebuild the check view from a clean slate — wipes every inline
// style the animations may have left behind.
function rvcBuildScan() {
    rvcCancelAnims();
    const card = rvcEl("rvc-card"), scan = rvcEl("rvc-scan"),
        result = rvcEl("rvc-result");
    if (!card) return;
    // Force-remove any `fill: "forwards"` effect that survived on
    // these four elements (a natural-finish Web Animation keeps
    // its end value applied ON TOP of inline styles until
    // explicitly cancelled — `getAnimations()` + cancel here is
    // load-bearing, without it the previous collapse's H2 stayed
    // baked in and clipped the fresh scan phase to ~60px).
    [card, scan, result].forEach((el) => {
        if (!el) return;
        try { el.getAnimations().forEach((a) => a.cancel()); }
        catch (e) {}
    });
    card.style.cssText = ""; scan.style.cssText = "";
    result.style.cssText = "";
    // Explicit, order-independent reset so a re-check ALWAYS
    // shows the scan animation from scratch (this was the "stuck
    // empty then jumps to result" bug: a collapsed run left the
    // scan hidden + a fixed card height that survived rebuild).
    scan.style.display = "flex";
    card.style.height = "";
    card.className = "rvc-card";
    result.classList.remove("visible");
    rvcEl("rvc-spinner").style.display = "";
    rvcEl("rvc-scan-label").textContent = "Checking version…";
    rvcEl("rvc-progress").style.width = "0%";
    rvcEl("rvc-checks").innerHTML = RVC_CHECKS.map((c) => `
        <div class="rvc-row" id="rvc-row-${c.key}">
            <div class="rvc-ico pending" id="rvc-ico-${c.key}"></div>
            <span class="rvc-label">${c.label}</span>
            <span class="rvc-value" id="rvc-val-${c.key}"></span>
        </div>`).join("");
    RVC_CHECKS.forEach((c, i) => setTimeout(() => {
        const r = rvcEl("rvc-row-" + c.key);
        if (r) r.classList.add("visible");
    }, i * 70));
}

function rvcSetRow(key, state, value) {
    const ico = rvcEl("rvc-ico-" + key), row = rvcEl("rvc-row-" + key),
        val = rvcEl("rvc-val-" + key);
    if (!ico) return;
    ico.className = "rvc-ico " + state;
    row.className = "rvc-row visible " + state;
    if (state === "ok")        { ico.textContent = "✓"; if (val) val.textContent = value || ""; }
    else if (state === "fail") { ico.textContent = "✗"; if (val) val.textContent = value || ""; }
    else if (state === "warn") { ico.textContent = "!"; if (val) val.textContent = value || ""; }
    else                       { ico.textContent = ""; }
}

// Record the settled phase. The re-check button (pinned to the
// card) is CSS-gated on .settled, so it only appears once a real
// result is showing — never mid-scan/mid-download.
function rvcSettle(phase) {
    rvcPhase = phase;
    const card = rvcEl("rvc-card");
    if (card) card.classList.toggle("settled", phase === "result");
    const btn = rvcEl("rvc-refresh");
    if (btn) { btn.disabled = false; btn.classList.remove("spinning"); }
}

// Race-safety cleanup for the async runners. Called from .finally()
// by the public entry points below. Only releases the button when
// the finishing run is STILL the current owner — a newer run (or
// an rvcCancelActive) that superseded us has already re-owned or
// released the button, and we must not clobber that state.
function rvcSafeSettle(myToken) {
    if (myToken !== rvcToken) return;
    // Winner run has completed (successfully OR via early return).
    // Ensure the button is released and we're not stuck busy.
    const btn = rvcEl("rvc-refresh");
    if (btn) { btn.disabled = false; btn.classList.remove("spinning"); }
    if (rvcPhase !== "result") rvcPhase = "idle";
}

// Intentionally a NO-OP. Leaving/returning to Advanced must NOT
// disturb the checker: the check runs once per launch, then its
// result stays put ("show the last operation only"). A run in
// flight simply keeps going in the background and settles on its
// own — the re-check button is CSS-gated on .settled so it can
// never get wedged spinning. Cancelling here (old behaviour) was
// what tore down the settled result's animations and left the card
// empty/reset on the next visit. The only thing that re-runs the
// check is the user pressing the re-check button.
function rvcCancelActive() {}

function rvcGuidDetail(ver, off, latest) {
    const parts = [];
    if (ver) parts.push("Roblox: " + ver);
    if (off) parts.push("Flag list: " + off);
    if (latest) parts.push("Latest Roblox: " + latest);
    return parts.join(" | ");
}

function rvcCopyForStatus(status) {
    const ver = (status && status.roblox_version) || "";
    const off = (status && status.offsets_version) || "";
    const latest = (status && status.latest_production) || "";
    const guids = rvcGuidDetail(ver, off, latest);
    let card = status && status.version_card;
    if (!card) {
        const mismatch = !!(status && status.version_mismatch);
        const latestOk = !!(status && status.roblox_is_latest);
        if (!ver) card = "no_roblox";
        else if (status && typeof status.offsets_ready === "boolean" && !status.offsets_ready) card = "offsets_pending";
        else if (mismatch && latestOk) card = "offsets_lagging";
        else if (mismatch) card = "needs_roblox_update";
        else if (latest && ver && ver !== latest) card = "aligned_update_available";
        else card = "aligned";
    }
    switch (card) {
        case "no_roblox":
            return { card: card, kind: "warn",
                title: "Roblox not detected",
                detail: guids || "Install or launch Roblox, then Refresh." };
        case "offsets_pending":
            return { card: card, kind: "warn",
                title: "Checking the flag list…",
                detail: guids };
        case "offsets_lagging":
            return { card: card, kind: "warn",
                title: "Roblox is up to date — open it once so Bunny Fast Flag Manager can read its flags",
                detail: guids };
        case "needs_roblox_update":
            return { card: card, kind: "warn",
                title: "Roblox is behind — open Roblox and it updates itself",
                detail: guids };
        case "aligned_update_available":
            return { card: card, kind: "warn",
                title: "Ready to apply — a newer Roblox is out; it updates the next time you open it",
                detail: guids };
        case "mismatch_offline":
            return { card: card, kind: "warn",
                title: "The flag list is for a different Roblox version",
                detail: guids };
        default:
            return { card: "aligned", kind: "ok",
                title: "Roblox version matches — ready to apply flags",
                detail: guids || "Ready to apply flags." };
    }
}

// PUBLIC: entry point — Refresh button + on-open trigger.
function rvcRun() {
    const btn = rvcEl("rvc-refresh");
    if (btn) { btn.disabled = true; btn.classList.add("spinning"); }
    const myToken = ++rvcToken;
    const alive = () => myToken === rvcToken;
    // Kick off the check; the .finally() safety net catches every
    // exit path (natural completion, early !alive return, thrown
    // error) so the button never stays wedged.
    Promise.resolve()
        .then(() => rvcRunCheck(alive))
        .catch(() => {})
        .finally(() => rvcSafeSettle(myToken));
}
// PHASE 1 — cosmetic checks, real verdict.
// `alive` is owned by the caller (rvcRun). Every await checkpoint short-circuits
// if a newer run or a cancel has bumped rvcToken.
async function rvcRunCheck(alive) {
    rvcPhase = "scan";
    rvcBuildScan();
    await rvcSleep(120); if (!alive()) return;

    // Pull the REAL verdict up front (revealed at the compare step).
    let status = null;
    try {
        if (window.studioBridge && studioBridge.api) {
            status = await studioBridge.api.get_loading_status();
        }
    } catch (e) { status = null; }
    if (!alive()) return;

    const robloxVersion = status && status.roblox_version ? status.roblox_version : null;
    const mismatch = !!(status && status.version_mismatch);
    const detected = !!robloxVersion;
    // `offsets_ready` is TRUE only once the loader knows which
    // Roblox build the current offsets were dumped against. Before
    // that, "no mismatch" is a NULL result, not a green light — so
    // we must NOT claim "matches" yet. Older builds of Bunny Fast Flag Manager shipped
    // without this field, so fall back to the legacy behaviour (ready
    // implies verdict is real) when the key is absent.
    const offsetsReady = status
        ? (typeof status.offsets_ready === "boolean"
            ? status.offsets_ready
            : !!status.ready)
        : false;
    const verdictKnown = detected && offsetsReady;
    const latest = status && status.latest_production ? status.latest_production : null;
    // Two informational (soft-warn) signals. Missing => unknown, not
    // healthy — the frontend gates warn on TRUTHY known bad rather
    // than falsy unknown so a transient no-data tick doesn't paint
    // the row amber.
    const feedBehind = !!(status && latest && status.offsets_version
        && typeof status.offsets_current === "boolean" && !status.offsets_current);
    const sourceInfo = (status && status.offset_source && RVC_SOURCE_LABEL[status.offset_source])
        || null;
    const sourceUnhealthy = !!(status && status.offset_source
        && ((typeof status.source_healthy === "boolean" && !status.source_healthy)
            || (sourceInfo && sourceInfo.healthy === false)));

    const compareValue = !detected
        ? "no build"
        : (!offsetsReady ? "checking…" : (
            (status && status.version_card) === "offsets_lagging" ? "Not read yet"
            : (mismatch ? "Mismatch" : "Match")));
    const compareState = !detected
        ? "fail"
        : (!offsetsReady ? "running" : (
            (status && status.version_card) === "offsets_lagging" ? "warn"
            : (mismatch ? "fail" : "ok")));
    const feedValue = !offsetsReady
        ? "checking…"
        : (feedBehind
            ? "Behind: " + (latest ? latest.slice(0, 14) + "…" : "roblox latest")
            : "Current");
    const feedState = !offsetsReady
        ? "running"
        : (feedBehind ? "warn" : "ok");
    const sourceValue = sourceInfo ? sourceInfo.text
        : (status && status.offset_source ? status.offset_source : "resolving…");
    const sourceState = sourceUnhealthy ? "warn"
        : (sourceInfo && sourceInfo.healthy === true ? "ok"
            : (!status || !status.offset_source ? "running" : "ok"));

    const steps = [
        { key: "api",     run: 380, value: "ok",                                                  state: "ok" },
        { key: "cs",      run: 300, value: "ClientSettings OK",                                   state: "ok" },
        { key: "local",   run: 300,
          value: detected ? (robloxVersion.slice(0, 18) + "…") : "not found",
          state: detected ? "ok" : "fail" },
        { key: "compare", run: 340, value: compareValue, state: compareState },
        { key: "feed",    run: 320, value: feedValue,    state: feedState    },
        { key: "source",  run: 300, value: sourceValue,  state: sourceState  },
    ];
    const pcts = [16, 32, 50, 68, 84, 100];
    for (let i = 0; i < steps.length; i++) {
        rvcSetRow(steps[i].key, "running");
        await rvcSleep(steps[i].run); if (!alive()) return;
        rvcSetRow(steps[i].key, steps[i].state, steps[i].value);
        rvcEl("rvc-progress").style.width = pcts[i] + "%";
        await rvcSleep(110); if (!alive()) return;
    }
    rvcEl("rvc-scan-label").textContent = "Done";
    rvcEl("rvc-spinner").style.display = "none";
    await rvcSleep(420); if (!alive()) return;

    if (!detected) {
        await rvcCollapse(rvcEl("rvc-scan"), "warn",
            "Roblox not detected",
            "Install or launch Roblox, then Refresh.", alive);
        rvcSettle("result");
        return;
    }
    if (!verdictKnown) {
        await rvcCollapse(rvcEl("rvc-scan"), "warn",
            "Checking the flag list…",
            rvcGuidDetail(robloxVersion,
                status && status.offsets_version,
                latest), alive);
        rvcSettle("result");
        return;
    }

    let copy = rvcCopyForStatus(status);
    if (copy.card === "offsets_lagging") {
        try {
            if (window.studioBridge && studioBridge.api
                    && studioBridge.api.start_roblox_fix) {
                const res = await studioBridge.api.start_roblox_fix();
                if (res && res.state === "resolved") {
                    status = await studioBridge.api.get_loading_status();
                    copy = rvcCopyForStatus(status);
                }
            }
        } catch (e) {}
        if (!alive()) return;
    }
    await rvcCollapse(rvcEl("rvc-scan"), copy.kind,
        copy.title, copy.detail, alive);
    if (!alive()) return;
    rvcSettle("result");
}

// PHASE 3 — spring-collapse to the compact result row.
async function rvcCollapse(fromEl, kind, title, detail, alive) {
    const card = rvcEl("rvc-card"), result = rvcEl("rvc-result");
    rvcEl("rvc-result-title").textContent = title;
    rvcEl("rvc-result-detail").textContent = detail;

    // If the Advanced settings sub-tab is hidden (`.cat-hidden`
    // applies `display:none !important` on the wrapper), Web
    // Animations on the card get PAUSED by Chromium and the
    // inline `card.style.height = H1 + "px"` we set below would
    // stay stuck at the pre-collapse height forever. Detect the
    // hidden state via `offsetParent` and skip the animation
    // entirely — set the final visible state directly so the
    // card sizes to its natural height as soon as the user
    // comes back to Advanced.
    const hidden = (card.offsetParent === null);
    if (hidden) {
        fromEl.style.display = "none";
        card.classList.remove("busy", "done-ok", "done-warn");
        card.classList.add(kind === "ok" ? "done-ok" : "done-warn");
        result.classList.add("visible");
        card.style.height = "";
        result.style.opacity = "";
        result.style.transform = "";
        return;
    }

    const H1 = card.getBoundingClientRect().height;
    // NOTE: no `fill: "forwards"` here. If we filled, the animation's
    // end value (opacity:0, transform:scale(0.96)) would stay applied
    // ON TOP of any inline style on rvc-scan even after finish —
    // WebView2's `getAnimations()` doesn't reliably enumerate
    // naturally-finished animations, so a later `.cancel()` from
    // rvcBuildScan silently no-ops. Result on Refresh: rvc-scan is
    // set display:flex but its content is stuck invisible (opacity:0
    // from the phantom fill effect). We set display:none immediately
    // after the animation, so the snap back to opacity:1 isn't seen.
    await fromEl.animate(
        [{ opacity: 1, transform: "scale(1)" }, { opacity: 0, transform: "scale(0.96)" }],
        { duration: 200, easing: "ease" }
    ).finished;
    if (!alive()) return;
    fromEl.style.display = "none";
    card.classList.remove("busy", "done-ok", "done-warn");
    card.classList.add(kind === "ok" ? "done-ok" : "done-warn");
    result.classList.add("visible");
    result.style.opacity = "0";
    const H2 = card.getBoundingClientRect().height;
    card.style.height = H1 + "px";
    void card.offsetHeight;
    const heightAnim = card.animate(
        [{ height: H1 + "px" }, { height: H2 + "px" }],
        { duration: 640, easing: RVC_SPRING, fill: "forwards" }
    );
    result.animate(
        [{ opacity: 0, transform: "translateX(-4px) scale(0.96)" },
         { opacity: 1, transform: "none" }],
        { duration: 480, delay: 100, easing: RVC_SPRING, fill: "forwards" }
    );
    try {
        await heightAnim.finished;
    } catch (e) {
        // Animation was cancelled (rvcCancelAnims via a new run).
        // Fall through to the cleanup so we don't leave the
        // pre-collapse inline height stuck on the card.
    }
    // Cleanup runs unconditionally even if the run is now stale —
    // otherwise a cancelled collapse leaves `card.style.height` set
    // to H1 (~180px), which leaves the card oversized.
    //
    // `.cancel()` explicitly removes the `fill: "forwards"` effect.
    // Without this, the animation's end value (H2) stays applied on
    // top of the inline style, so a subsequent Refresh's
    // rvcBuildScan sees the card clamped at ~60px (result-phase
    // height) with `overflow: hidden`. Result: the fresh scan
    // renders inside the clipped card → looks blank / same size.
    try { heightAnim.cancel(); } catch (e) {}
    card.style.height = "";
    result.style.opacity = "";
    result.style.transform = "";
}

// Quiet sync from the 1s poll: only when sitting on a settled result
// (never mid-animation), keep the verdict text/colors current. Never
// re-runs the check from here — use Refresh for that.
function rvcSyncVerdict(status, mismatch) {
    rvcLastVerdict = {
        mismatch: !!mismatch,
        robloxVersion: (status && status.roblox_version) || null,
    };
    if (rvcPhase !== "result") return;
    const card = rvcEl("rvc-card");
    if (!card || card.getAnimations().length) return;
    const titleEl = rvcEl("rvc-result-title");
    const detailEl = rvcEl("rvc-result-detail");
    if (!titleEl || !detailEl) return;
    const copy = rvcCopyForStatus(status);
    card.classList.remove("done-ok", "done-warn");
    card.classList.add(copy.kind === "ok" ? "done-ok" : "done-warn");
    titleEl.textContent = copy.title;
    detailEl.textContent = copy.detail;
}
