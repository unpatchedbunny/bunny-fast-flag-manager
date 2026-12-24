// Bunny Fast Flag Manager UI: Check My Flags: what each flag does right now.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// state: [chip, how the summary line counts it]. Listed in this order.
const CHECK_STATES = {
    ignored: ["Can't work", "can't work"],
    missing: ["Not found", "not in this Roblox version"],
    changed: ["Overwritten", "overwritten"],
    waiting: ["Not yet", "not set yet"],
    restart: ["Restart", "after a Roblox restart"],
    same: ["No effect", "without effect"],
    works: ["Working", "working"],
    ready: ["Ready", "ready"],
    fps: ["FPS cap", "left to the FPS cap"],
    off: ["Off", "turned off"],
};
let _checkSeq = 0;

function openCheck() {
    const modal = document.getElementById("check-modal");
    modal.style.display = "flex";
    uxModalOpened(modal, closeCheck, "#check-again");
    runCheck();
}

function closeCheck() {
    const modal = document.getElementById("check-modal");
    if (typeof uxGhostOut === "function") uxGhostOut(modal, "dialog");
    modal.style.display = "none";
    _checkSeq++;
    uxModalClosed(modal);
}

async function runCheck() {
    const seq = ++_checkSeq;
    const list = document.getElementById("check-list");
    const summary = document.getElementById("check-summary");
    summary.textContent = "Checking...";
    list.innerHTML = "";
    let r = null;
    let error = "";
    try {
        r = await studioBridge.api.check_flags();
        if (!apiOk(r)) error = apiErr(r);
    } catch (e) {
        console.error(e);
        error = errText(e);
    }
    if (seq !== _checkSeq) return; // closed, or checked again meanwhile
    if (error) {
        summary.textContent = "";
        list.innerHTML = `<div class="config-empty">${escHtml(error)}</div>`;
        return;
    }
    const order = Object.keys(CHECK_STATES);
    const rows = r.rows.sort((a, b) => order.indexOf(a.state) - order.indexOf(b.state));
    if (!rows.length) {
        summary.textContent = "";
        list.innerHTML = `<div class="config-empty">You have no flags yet.</div>`;
        return;
    }
    summary.textContent = checkSummary(r, rows, order);
    list.innerHTML = rows.map(checkRowHtml).join("");
}

function checkSummary(r, rows, order) {
    const counts = order
        .map((s) => [rows.filter((x) => x.state === s).length, CHECK_STATES[s][1]])
        .filter(([n]) => n)
        .map(([n, text]) => `${n} ${text}`)
        .join(" \u00b7 ");
    let note = "";
    if (r.paused) note = "Flags are off, so none of them is set.";
    else if (!r.running) note = "Roblox isn't running. This is what happens when it starts.";
    else if (r.why) note = `The running game can't be read yet: ${r.why}.`;
    return note ? `${note} ${counts}` : counts;
}

function checkRowHtml(f) {
    const chip = CHECK_STATES[f.state] || [f.state];
    const now = f.state === "changed" && f.now ? ` (${f.now} now)` : "";
    return `<div class="history-item check-item">
    <span class="check-chip c-${escHtml(f.state)}">${escHtml(chip[0])}</span>
    <div class="history-item-info">
      <span class="history-action">${escHtml(f.name)} = ${escHtml(f.value)}</span>
      <span class="history-time">${escHtml(f.note + now)}</span>
    </div>
</div>`;
}
