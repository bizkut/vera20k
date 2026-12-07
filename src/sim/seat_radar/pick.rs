//! The radar's pick: `RadarClass::GetObjectAtRadarPixel @ 0x00656750`
//! (RFC 0002 section 11, phase 6).
//!
//! Moved from `render/radar/interaction.rs`: the windowed client resolves its
//! window pixel onto the generated surface and calls this owner with the
//! words its presentation frame captured; a headless seat resolves a minimap
//! layer pixel ([`crate::sim::seat_spatial`]) and calls it with the live
//! simulation's.
//!
//! ## Dependency rules
//! - Part of sim/; depends on map/, rules/ and util/ only.
//! - NEVER depends on render/, ui/, audio/, net/.

use super::geometry::NativeRadarSurfaceGeometry;
use super::tracker::RetainedRadarTracker;

/// `GetObjectAtRadarPixel @ 0x00656750`, before RadarClass applies its
/// viewport-size clamp. Orders use this cell and retained object identity;
/// only camera centering clamps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadarInputTarget {
    pub cell: (u16, u16),
    pub tracker_hit: Option<u64>,
}

/// The pick at one generated-surface point: the tracker's reverse hit at
/// `object_pixel`, whose cell is its navigation words (`nav_words`), else the
/// exact x87 inverse of `cell_pixel` through `inverse`
/// (`0x00655CB8..0x00655D03`). Native reads one generated pixel for both; the
/// client's HD radar reads objects on the native grid and terrain on its own.
///
/// `nav_words` is `0x006567EF..0x00656828`: virtual+4C with a null
/// requester, the signed XY truncated toward zero and each low word packed
/// (`Simulation::navigation_target_coordinate`). A moving Foot's navigation
/// head can precede its physical Object+48 cell. No Map lookup happens here:
/// the handler clamps these words first.
pub fn radar_pick(
    tracker: &RetainedRadarTracker,
    inverse: NativeRadarSurfaceGeometry,
    object_pixel: (i32, i32),
    cell_pixel: (i32, i32),
    nav_words: impl FnOnce(u64) -> Option<(i16, i16)>,
) -> RadarInputTarget {
    radar_target(
        tracker.object_at_pixel(object_pixel.0, object_pixel.1),
        inverse,
        cell_pixel,
        nav_words,
    )
}

/// The pick's target for its `hit` object: the hit and its navigation words
/// (see [`radar_pick`]), or without a hit (or its words) the inverse of
/// `cell_pixel`.
pub fn radar_target(
    hit: Option<u64>,
    inverse: NativeRadarSurfaceGeometry,
    cell_pixel: (i32, i32),
    nav_words: impl FnOnce(u64) -> Option<(i16, i16)>,
) -> RadarInputTarget {
    let hit = hit.and_then(|stable_id| Some((stable_id, nav_words(stable_id)?)));
    let signed = hit.map_or_else(
        || inverse.surface_pixel_to_signed_cell(cell_pixel),
        |(_, cell)| cell,
    );
    RadarInputTarget {
        cell: (signed.0 as u16, signed.1 as u16),
        tracker_hit: hit.map(|(id, _)| id),
    }
}
