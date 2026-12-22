//! Roblox's allowlist for `ClientAppSettings.json`.
//!
//! Since 2025-09-29 the Roblox client reads only these flags from the JSON
//! file and ignores every other one without an error. A flag outside the list
//! applies only while Bunny Fast Flag Manager writes it into the running client.
//!
//! Source: the Roblox DevForum post "Allowlist for local client configuration
//! via Fast Flags" (last edited 2025-10-16). Roblox matches the full key,
//! prefix included, so `DFIntFoo` is not allowlisted because `FIntFoo` is.

pub const ALLOWLIST: &[&str] = &[
    // Geometry
    "DFIntCSGLevelOfDetailSwitchingDistance",
    "DFIntCSGLevelOfDetailSwitchingDistanceL12",
    "DFIntCSGLevelOfDetailSwitchingDistanceL23",
    "DFIntCSGLevelOfDetailSwitchingDistanceL34",
    // Rendering
    "FFlagHandleAltEnterFullscreenManually",
    "DFFlagTextureQualityOverrideEnabled",
    "DFIntTextureQualityOverride",
    "FIntDebugForceMSAASamples",
    "DFFlagDisableDPIScale",
    "FFlagDebugGraphicsPreferD3D11",
    "FFlagDebugSkyGray",
    "DFFlagDebugPauseVoxelizer",
    "DFIntDebugFRMQualityLevelOverride",
    "FIntFRMMaxGrassDistance",
    "FIntFRMMinGrassDistance",
    "FFlagDebugGraphicsPreferVulkan",
    "FFlagDebugGraphicsPreferOpenGL",
    // User interface
    "FIntGrassMovementReducedMotionFactor",
];

/// True if Roblox reads `json_key` (exact key, prefix included) from the JSON.
pub fn is_allowlisted(json_key: &str) -> bool {
    ALLOWLIST.contains(&json_key)
}
