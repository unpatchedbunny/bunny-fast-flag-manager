// Bunny Fast Flag Manager UI: Global UI state.
// Classic script: shares globals with the other js/ files. Load order is defined in index.html.

// === State ===
let selectedSidebarFlag = null;
let selectedConfigFlags = [];
let logIndex = 0;
// Tail-mutation cursor. Bumps when the backend collapses
// a consecutive-duplicate log line (e.g. "x13"). Paired with
// logIndex in every get_logs poll so the backend can send us
// JUST the mutated tail without re-emitting entries we already
// rendered — that re-emission was a real bug that duplicated
// console lines whenever ≥ 2 dedups fired between polls.
let logTailEpoch = 0;
let isReady = false;

// Layout State
let sidebarWidth = 270;
let isSidebarCollapsed = false;
// A6: which tab is active. The flag-search sidebar is Editor-only;
// this gates the sidebar show/hide + peek behaviour (see switchTab).
let currentTab = "editor";
let sidebarPeeked = false;
// A5: the currently selected Settings category pill.
let currentSettingsCat = "flags";
