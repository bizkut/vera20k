//! The sidebar radar (`RadarClass`): the generated terrain surface, the
//! retained object tracker, the minimap renderer that draws them, the event
//! outlines and VERA's optional HD radar.
//!
//! The seat interface's radar projection, per-viewer visibility predicate and
//! event admission live in [`crate::sim::seat_radar`] (RFC 0002 E10, phase 5);
//! this module keeps drawing, colours, hit testing and the retained tracker
//! cache.

pub mod anim;
pub(super) mod compose;
mod current_cell;
mod events;
mod facts;
pub(crate) use facts::RadarFacts;
mod hd;
mod helpers;
mod interaction;
pub(crate) use interaction::{NativeRadarCameraTarget, NativeRadarInputTarget};
pub mod minimap;
pub(super) mod projection;
mod terrain;
mod terrain_updates;
pub use terrain_updates::RadarTerrainBacklog;
mod tracker;
mod viewport;
