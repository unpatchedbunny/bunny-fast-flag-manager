// Bunny Fast Flag Manager UI: Scheduled apply, history, confirm dialog.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// === Scheduled Apply (B2) ===
function updateSchedApplyUI(val) {
    const n = parseInt(val) || 0;
    const el = document.getElementById("sched-apply-val");
    if (el) el.textContent = n <= 0 ? "Off" : n + "s";
}

function saveSchedApply(val) {
    Promise.resolve(studioBridge.api.set_scheduled_apply_delay(parseInt(val) || 0)).catch((e) => {
        console.error(e);
        showToast("Could not save the delay: " + errText(e), { type: "error" });
    });
}

// === History ===
// Entries are kept here and rows refer to them by index, so nothing from
// an entry is ever put into an inline handler.
let _historyItems = [];
let _historySeq = 0;

async function showHistory() {
    const modal = document.getElementById("history-modal");
    const list = document.getElementById("history-list");
    const seq = ++_historySeq;
    _historyItems = [];
    list.innerHTML = "<div class='config-empty'>Loading...</div>";
    modal.style.display = "flex";
    uxModalOpened(modal, closeHistory);

    try {
        const history = await studioBridge.api.get_history();
        if (seq !== _historySeq) return;
        if (!history || history.length === 0) {
            list.innerHTML =
                "<div class='config-empty'>No history found. Save or edit a flag to start tracking.</div>";
            return;
        }
        _historyItems = history;

        let html = "";
        history.forEach((item, i) => {
            const ts = Number(item.timestamp);
            const timeStr = ts > 0 ? new Date(ts * 1000).toLocaleString() : "";
            const flagCount = Array.isArray(item.flags) ? item.flags.length : 0;
            html += `
  <div class="history-item">
    <div class="history-item-info">
      <span class="history-action">${escHtml(item.action || "Unknown Action")}</span>
      <span class="history-time">${escHtml(timeStr)} &bull; ${flagCount} flags tracked</span>
    </div>
    <button type="button" class="btn btn-subtle" onclick="restoreHistoryAt(${i})" style="padding: 4px 12px;">Restore</button>
  </div>
`;
        });
        list.innerHTML = html;
    } catch (e) {
        if (seq !== _historySeq) return;
        console.error(e);
        list.innerHTML =
            "<div class='config-empty' style='color:var(--error)'>Failed to load history</div>";
    }
}

function closeHistory() {
    const modal = document.getElementById("history-modal");
    if (typeof uxGhostOut === "function") uxGhostOut(modal, "dialog");
    modal.style.display = "none";
    _historySeq++;
    uxModalClosed(modal);
}

async function restoreHistoryAt(i) {
    const item = _historyItems[i];
    if (!item) return;
    const ts = Number(item.timestamp);
    const when = ts > 0 ? new Date(ts * 1000).toLocaleString() : "this snapshot";
    const n = Array.isArray(item.flags) ? item.flags.length : 0;
    const go = await askConfirm(
        "Restore snapshot?",
        `Replace your current flags with the ${n} flag${n === 1 ? "" : "s"} saved at ${when}` +
            (item.action ? ` (“${item.action}”)` : "") +
            ".\nYour current list is saved first, so you can undo this.",
        { okLabel: "Restore", danger: false },
    );
    if (!go) return;
    // Snapshots are addressed by id; very old ones only have a timestamp.
    await restoreHistory(item.id != null ? item.id : item.timestamp);
}

async function restoreHistory(key) {
    await runOnce("history-restore", async () => {
        const res = await studioBridge.api.restore_history(key);
        if (!apiOk(res)) {
            showToast("Restore failed: " + apiErr(res, "that snapshot is no longer in History."), {
                type: "error",
            });
            return;
        }
        closeHistory();
        await afterConfigReplaced();
        showUndoToast("Snapshot restored", res && res.undo_id);
    }, "Restore failed");
}

// === Confirm dialog ===
// showConfirmModal(title, message, onConfirm, opts)
// opts: { okLabel, cancelLabel, danger (default true), bodyNode, wide, onCancel }
let pendingConfirmAction = null;
let _confirmCancelAction = null;

function showConfirmModal(title, message, onConfirm, opts) {
    opts = opts || {};
    const modal = document.getElementById("confirm-modal");
    // One confirm at a time: one that's still open counts as cancelled.
    if (modal.style.display === "flex") closeConfirmModal();

    document.getElementById("confirm-title").textContent = title;
    const body = document.getElementById("confirm-message");
    body.textContent = message || "";
    if (opts.bodyNode) body.appendChild(opts.bodyNode);

    const ok = document.getElementById("confirm-ok-btn");
    const cancel = document.getElementById("confirm-cancel-btn");
    const danger = opts.danger !== false;
    ok.textContent = opts.okLabel || "Confirm";
    cancel.textContent = opts.cancelLabel || "Cancel";
    ok.classList.toggle("confirm-safe", !danger);
    modal.classList.toggle("confirm-wide", !!opts.wide);

    pendingConfirmAction = onConfirm || null;
    _confirmCancelAction = opts.onCancel || null;
    modal.style.display = "flex";
    // Destructive actions start on Cancel so a stray Enter is harmless.
    uxModalOpened(modal, closeConfirmModal, danger ? cancel : ok);
}

function _hideConfirmModal() {
    const modal = document.getElementById("confirm-modal");
    if (typeof uxGhostOut === "function") uxGhostOut(modal, "dialog");
    modal.style.display = "none";
    pendingConfirmAction = null;
    _confirmCancelAction = null;
    uxModalClosed(modal);
}

// Cancel button / backdrop / Escape.
function closeConfirmModal() {
    const onCancel = _confirmCancelAction;
    _hideConfirmModal();
    if (onCancel) {
        try {
            onCancel();
        } catch (e) {
            console.error(e);
        }
    }
}

document.getElementById("confirm-ok-btn").addEventListener("click", () => {
    const action = pendingConfirmAction;
    // Close first: the action may open the next dialog.
    _hideConfirmModal();
    if (!action) return;
    try {
        const r = action();
        if (r && typeof r.catch === "function") {
            r.catch((e) => {
                console.error(e);
                showToast("Action failed: " + errText(e), { type: "error" });
            });
        }
    } catch (e) {
        console.error(e);
        showToast("Action failed: " + errText(e), { type: "error" });
    }
});

// Promise form: true on OK, false on Cancel / Escape / backdrop.
function askConfirm(title, message, opts) {
    return new Promise((resolve) => {
        showConfirmModal(title, message, () => resolve(true), Object.assign({}, opts, {
            onCancel: () => resolve(false),
        }));
    });
}

async function performClearHistory() {
    try {
        const success = await studioBridge.api.clear_history();
        if (success) {
            closeHistory();
            showToast("History cleared", { type: "success" });
        } else {
            showToast("Could not clear the history.", { type: "error" });
        }
    } catch (e) {
        console.error(e);
        showToast("Could not clear the history: " + errText(e), { type: "error" });
    }
}
