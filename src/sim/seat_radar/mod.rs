//! The seat interface's radar projection, per-viewer visibility and event
//! admission (RFC 0002 E10, phase 5).
//!
//! Moved from `render/radar/{geometry, visibility, events}.rs`: the radar's
//! cell ↔ pixel projection, the `RenderCellPixel`/registration predicate for
//! a named viewer, and the per-viewer `CreateRadarEvent` array now have one
//! owner that the windowed client and the machine API share. Drawing, colours,
//! sounds and the retained tracker cache stay in the client.
//!
//! The shared simulation publishes [`crate::sim::radar::RadarEventRequest`]s;
//! admission, dedupe, lifetime and the review ring are this module's
//! [`events::RadarEvents`]. Nothing here is hashed, exchanged or replayed as
//! state, and no function here issues a command.
//!
//! ## Dependency rules
//! - Part of sim/; depends on map/, rules/ and util/ only.
//! - NEVER depends on render/, ui/, audio/, net/.

pub mod action;
pub mod events;
pub mod facts;
pub mod geometry;
pub mod pick;
pub mod seat;
pub mod tracker;
pub mod visibility;

pub use facts::RadarFacts;
pub use events::{RadarEvent, RadarEventSource, RadarEvents, SavedRadarEventsError};
#[cfg(any(test, feature = "test-support"))]
pub use events::saved_radar_fixture;
pub use geometry::{
    NativeRadarSurfaceGeometry, RADAR_APERTURE_HEIGHT, RADAR_APERTURE_WIDTH, compute_aspect_fit,
    native_event_initial_radius, world_to_minimap_pixel,
};
pub use visibility::{
    RadarBuildingVisibilityFacts, RadarMobileVisibilityFacts, RadarObjectUpdate,
    RadarProjectionFacts, RadarRegistrationVisibilityFacts, RadarSubject, RadarSurfaceEdge,
    RadarVisibilityResult, build_radar_object_update, radar_building_registration_visibility,
    radar_cell_shrouded, radar_mobile_registration_visibility, radar_object_update_is_dummy_free,
    radar_pixel_candidate_eligible,
};
