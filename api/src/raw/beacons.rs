//! A seat's multiplayer beacons (RFC 0002 section 11, phase 6): the seat's
//! own `BeaconManagerClass` (`0x0089C3B0`), the core owner
//! [`vera20k_core::sim::seat_beacons`] the windowed client also holds.
//!
//! Beacons are out of band: each client keeps its own manager and tells its
//! peers of its own placements and deletions with the global records
//! `0x20`/`0x21`. A seat's actions write its own manager in the batch draft
//! and queue those records; once the batch is admitted the session hands them
//! to every other seat's manager as received records (`0x0048D798..
//! 0x0048D7EF`), with the radar event and alerts each seat's own client would
//! raise. Nothing reaches a command, the frame, the hash or a replay.

use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::seat_beacons::{BeaconManager, BeaconRelay, radar_cell};
use vera20k_core::sim::world::Simulation;

use crate::proto;

/// One seat's beacon manager and the records its admitted actions send.
#[derive(Debug, Default, Clone)]
pub(crate) struct SeatBeacons {
    pub(crate) store: BeaconManager,
    /// Records this seat's actions sent, delivered by the session to the
    /// other seats once the batch is admitted.
    pub(crate) outbox: Vec<BeaconRelay>,
}

/// GameMode outside 0 and 5 (`0x00430CD4`, `0x00431331`, `0x005370A0`): a
/// network match, which for a seat is a lockstep match.
pub(crate) fn network(sim: &Simulation) -> bool {
    sim.session().execution_topology().is_lockstep()
}

/// `ObservationRaw.beacons`: the records `house` sees, House-major.
pub(crate) fn observed(
    store: &BeaconManager,
    sim: &Simulation,
    house: InternedId,
) -> Vec<proto::BeaconMarker> {
    store
        .visible(sim, house)
        .filter_map(|(owner, slot, beacon)| {
            let (x, y) = radar_cell(beacon.coord)?;
            Some(proto::BeaconMarker {
                player_id: u32::try_from(owner).ok()?,
                slot: u32::try_from(slot).ok()?,
                cell: Some(proto::CellPoint {
                    x: u32::from(x),
                    y: u32::from(y),
                }),
                selected: beacon.selected,
            })
        })
        .collect()
}
