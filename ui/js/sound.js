// Bunny Fast Flag Manager UI: Apply sound.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// ===== Apply sound (A3) =====
// Plays apply.mp3 on a successful manual apply or the first auto-apply
// at launch. The backend calls playApplySound() only for those two
// triggers (and only when >=1 flag applied); this function is the
// single gate for the on/off + volume settings.
let applySoundEnabled = false;
let applySoundVolume = 100;
const applyAudio = new Audio("apply.mp3");

function playApplySound() {
    // Same success moment, shown too: a ring around Apply Flags (even with
    // the sound off; skipped for the volume preview, Apply isn't on screen).
    if (typeof uxPulseApplied === "function") uxPulseApplied();
    if (!applySoundEnabled) return;
    try {
        applyAudio.volume = Math.max(
            0,
            Math.min(applySoundVolume / 100, 1),
        );
        applyAudio.currentTime = 0; // allow rapid replays
        applyAudio.play().catch(() => {});
    } catch (e) {}
}

function updateApplySoundVolumeUI(val) {
    const el = document.getElementById("apply-sound-volume-val");
    if (el) el.textContent = val;
    applySoundVolume = parseInt(val);
}

function saveApplySoundVolume(val) {
    applySoundVolume = parseInt(val);
    if (window.studioBridge && studioBridge.api) {
        studioBridge.api.save_setting(
            "apply_sound_volume",
            parseInt(val),
        );
    }
    // Preview the new level (the slider only shows while on).
    playApplySound();
}

function toggleApplySound(enabled) {
    applySoundEnabled = !!enabled;
    const volRow = document.getElementById(
        "apply-sound-volume-row",
    );
    if (volRow)
        volRow.style.display = enabled ? "flex" : "none";
    if (window.studioBridge && studioBridge.api) {
        studioBridge.api.save_setting(
            "apply_sound_enabled",
            applySoundEnabled,
        );
    }
    if (enabled) playApplySound(); // confirmation chime
}
