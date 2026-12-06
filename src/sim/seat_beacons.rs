//! Multiplayer beacons: `BeaconManagerClass` (the `0x0089C3B0` singleton,
//! `Beacon.CPP`) and its `BeaconClass` records, the seat interface's owner.
//!
//! Beacons are client-local and out of band, like chat. Each client keeps its
//! own manager; peers hear of a placement or deletion through the 61-byte
//! global records `0x20`/`0x21`, read by `Network__ProcessGlobalPackets
//! 0x0048D1E0`. Nothing reaches the EventClass queue, the lockstep frame or a
//! saved game: no save or load routine references the manager, and
//! Clear_Scene resets it (`0x006851F0 -> 0x00534450 -> Reset 0x00430980` at
//! `0x0053499B`). The windowed client holds one manager and sends and speaks
//! for it (`app::match_runtime::beacons`); a headless seat holds one in its
//! book and relays the same records to the other seats' managers.
//!
//! The manager holds three beacons for each of the first eight Houses
//! (`this + 0x0C * house`), indexed by House array index. A record keeps its
//! leptons coordinate, flag `+0x0C` (bit 0 active, bit 1 selected), its text
//! `+0x0E` and its House `+0x110` (always its row here).
//!
//! Each record also keeps a label of up to 127 UTF-16 units (`+0x0E`), which
//! `EditBeaconMessage 0x00431450` writes ([`BeaconManager::set_text`]).

use crate::sim::intern::InternedId;
use crate::sim::world::Simulation;

/// Beacons per House (`CanPlaceBeacon 0x00430F30`).
pub const BEACONS_PER_HOUSE: usize = 3;

/// The label field `+0x0E`: 128 UTF-16 units, cleared by the constructor
/// (`0x00430C18..0x00430C22`) and by every edit (`0x004314CA..0x004314D7`).
pub const BEACON_TEXT_UNITS: usize = 0x80;

/// One `BeaconClass` record (`0x114` bytes, constructor `0x00430210`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Beacon {
    /// Leptons: the cell centre and the cell's level height.
    pub coord: [i32; 3],
    /// Flag bit 0: set with the House (`0x00430CC4`), cleared with bit 1
    /// when Delete finds another House's beacon selected (`0x00431254`).
    pub active: bool,
    /// Flag bit 1 (`SelectBeacon 0x00431049`).
    pub selected: bool,
    /// The label, NUL-terminated; unit 127 always stays 0.
    pub text: [u16; BEACON_TEXT_UNITS],
}

impl Beacon {
    /// A placed record: PlaceBeacon always allocates a new one
    /// (`0x00430BE2`), so a replaced slot loses its label.
    pub fn placed(coord: [i32; 3]) -> Self {
        Self {
            coord,
            active: true,
            selected: false,
            text: [0; BEACON_TEXT_UNITS],
        }
    }

    /// The label up to its terminator.
    pub fn label(&self) -> &[u16] {
        let end = self.text.iter().position(|unit| *unit == 0);
        &self.text[..end.unwrap_or(BEACON_TEXT_UNITS)]
    }
}

/// Which beacon `DeleteBeacon 0x004311C0` acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeaconTarget {
    /// `(-1, -1)`: the first selected beacon, House-major.
    Selected,
    /// An explicit House and slot.
    Slot { house: usize, slot: usize },
}

/// What [`BeaconManager::delete`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deletion {
    None,
    /// The search found another House's beacon: its flags are cleared and
    /// it stays in its slot (`0x00431237..0x00431254`).
    Hidden,
    Removed {
        house: usize,
        slot: usize,
        /// Found by the `(-1, -1)` search, the only kind that is sent.
        searched: bool,
    },
}

/// What `PlaceBeacon` presents once its record is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacementFeedback {
    None,
    /// The local House's own beacon (`0x00430CEA..0x00430E87`): the help
    /// lines, `EVA_BeaconPlaced`, `PlaceBeaconSound` and the record `0x20`
    /// sent to every other node.
    Local,
    /// An allied House's beacon reaches the radar (`0x00430E87..0x00430F20`):
    /// radar event `0xB` and, once admitted, `EVA_BeaconDetected`.
    Detected,
}

/// A stored placement: the record and what `PlaceBeacon` presents for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub house: usize,
    pub slot: usize,
    pub coord: [i32; 3],
    pub feedback: PlacementFeedback,
}

/// One out-of-band beacon record a manager sends its peers: kind `0x20`
/// (`0x00430D9F..0x00430E41`) or `0x21` (`0x00431367..0x004313E9`). The
/// windowed client encodes it (`net::lan_messages::ingame::BeaconRecord`);
/// a headless seat hands it to the other seats' managers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeaconRelay {
    Placed {
        house: usize,
        slot: usize,
        coord: [i32; 3],
    },
    Deleted {
        house: usize,
        slot: usize,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BeaconManager {
    /// Native keeps a count beside the slots (`+0x60`); every writer moves it
    /// with a slot, so emptiness is read from the slots.
    // VERA extends the native eight rows to actual House registry indices.
    // BTreeMap preserves the native House-major visit order without a cap.
    slots: std::collections::BTreeMap<usize, [Option<Beacon>; BEACONS_PER_HOUSE]>,
}

impl BeaconManager {
    fn row(&self, house: usize) -> Option<&[Option<Beacon>; BEACONS_PER_HOUSE]> {
        self.slots.get(&house)
    }

    /// `CanPlaceBeacon 0x00430F30`: the House has an empty slot.
    pub fn can_place(&self, house: usize) -> bool {
        self.row(house)
            .is_none_or(|row| row.iter().any(Option::is_none))
    }

    /// The slot half of `PlaceBeacon 0x00430BA0` (`0x00430BA0..0x00430CD1`):
    /// with no slot the first empty one, refused when the House has none;
    /// a given slot replaces whatever it holds. Returns the slot filled.
    pub fn store(&mut self, house: usize, coord: [i32; 3], slot: Option<usize>) -> Option<usize> {
        let row = self.slots.entry(house).or_default();
        let slot = match slot {
            None => row.iter().position(Option::is_none)?,
            Some(slot) if slot < BEACONS_PER_HOUSE => slot,
            Some(_) => return None,
        };
        row[slot] = Some(Beacon::placed(coord));
        Some(slot)
    }

    /// `BeaconManagerClass::PlaceBeacon 0x00430BA0`, shared by the placement
    /// click (`0x004AC09D`, no slot) and a received record (`0x0048D7CB`,
    /// its slot): the record, then the presentation gate. `viewer` is
    /// PlayerPtr's House; `network` is GameMode outside 0 and 5. The registry,
    /// rather than the native eight-row array, bounds VERA's admitted House
    /// indices, so an invalid received index creates no row.
    pub fn place(
        &mut self,
        sim: &Simulation,
        viewer: Option<InternedId>,
        network: bool,
        house: usize,
        coord: [i32; 3],
        slot: Option<usize>,
    ) -> Option<Placement> {
        sim.houses().order().get(house)?;
        let received = slot.is_some();
        let slot = self.store(house, coord, slot)?;
        let visible = viewer
            .is_some_and(|viewer| visible_to_player(sim, viewer, house, &Beacon::placed(coord)));
        let local = viewer.and_then(|viewer| sim.houses().index_of(viewer));
        Some(Placement {
            house,
            slot,
            coord,
            feedback: placement_feedback(network, house, local, visible, received),
        })
    }

    /// The record half of `EditBeaconMessage 0x00431450`
    /// (`0x00431450..0x004314F3`): `Selected` finds the first selected
    /// beacon of any House, a slot names its record directly. The label is
    /// cleared and, with text, takes at most 127 units of it (`wcsncpy(..,
    /// 0x7F)`). Returns the record's House, slot and new state.
    pub fn set_text(
        &mut self,
        target: BeaconTarget,
        text: Option<&[u16]>,
    ) -> Option<(usize, usize, Beacon)> {
        let (house, slot) = match target {
            BeaconTarget::Selected => self.selected()?,
            BeaconTarget::Slot { house, slot } => (house, slot),
        };
        let beacon = self.slots.get_mut(&house)?.get_mut(slot)?.as_mut()?;
        beacon.text = [0; BEACON_TEXT_UNITS];
        if let Some(text) = text {
            let units = text.iter().take_while(|unit| **unit != 0);
            for (to, unit) in beacon
                .text
                .iter_mut()
                .zip(units)
                .take(BEACON_TEXT_UNITS - 1)
            {
                *to = *unit;
            }
        }
        Some((house, slot, *beacon))
    }

    /// `0x00431170`: the first selected beacon whose House (`+0x110`) is
    /// `house`, House-major. Its slot.
    pub fn selected_of(&self, house: usize) -> Option<usize> {
        self.iter()
            .find_map(|(row, slot, beacon)| (row == house && beacon.selected).then_some(slot))
    }

    /// The record half of `DeleteBeacon 0x004311C0`. `local` is PlayerPtr's
    /// House index.
    pub fn delete(&mut self, target: BeaconTarget, local: Option<usize>) -> Deletion {
        let (house, slot, searched) = match target {
            BeaconTarget::Selected => match self.selected() {
                Some((house, slot)) => (house, slot, true),
                None => return Deletion::None,
            },
            BeaconTarget::Slot { house, slot } => (house, slot, false),
        };
        let Some(record) = self.slots.get_mut(&house).and_then(|row| row.get_mut(slot)) else {
            return Deletion::None;
        };
        let Some(beacon) = record.as_mut() else {
            return Deletion::None;
        };
        if searched && Some(house) != local {
            beacon.active = false;
            beacon.selected = false;
            return Deletion::Hidden;
        }
        *record = None;
        Deletion::Removed {
            house,
            slot,
            searched,
        }
    }

    /// `BeaconManagerClass::DeleteBeacon 0x004311C0`: the Delete command's
    /// selected beacon (`0x00731A24`), a received record (`0x0048D7EA`) or one
    /// of DeleteAllBeacons'. Only the search's own beacon is sent, outside
    /// GameMode 0 and 5 (`0x00431331..0x004313F5`): the record returned. The
    /// visible record's radar redraw (`0x00431269..0x004312E6`) has no VERA
    /// counterpart: the radar recomposes its beacons every pass.
    pub fn delete_beacon(
        &mut self,
        target: BeaconTarget,
        local: Option<usize>,
        network: bool,
    ) -> Option<BeaconRelay> {
        match self.delete(target, local) {
            Deletion::Removed {
                house,
                slot,
                searched: true,
            } if Some(house) == local && network => Some(BeaconRelay::Deleted { house, slot }),
            _ => None,
        }
    }

    /// `DeleteAllBeacons 0x00431410`: DeleteBeacon for each occupied slot of
    /// `house`, by slot, so none is sent. MPlayer_Defeated's local branch
    /// runs it for PlayerPtr (`0x004FC1BD..0x004FC1C6`).
    pub fn delete_all(&mut self, house: usize) {
        for slot in self.occupied(house) {
            self.delete(BeaconTarget::Slot { house, slot }, Some(house));
        }
    }

    /// The `(-1, -1)` search of `DeleteBeacon` (`0x004311EF..0x0043121F`),
    /// `0x00431170`'s for any House: the first selected beacon.
    fn selected(&self) -> Option<(usize, usize)> {
        self.iter()
            .find_map(|(house, slot, beacon)| beacon.selected.then_some((house, slot)))
    }

    /// The search `0x00431090` (DetermineAction's beacon test) and
    /// `SelectBeacon 0x00430F70` share: the first beacon, House-major, whose
    /// distance from `coord` truncates below 128 leptons. Both take
    /// `Sqrt_Approx @ 0x004CAC40` of the squared sum and `ftol` the result.
    /// RESIDUAL: this compares the exact squared sum with 128², which can
    /// answer differently only at the 128-lepton edge.
    pub fn find_at(&self, coord: [i32; 3]) -> Option<(usize, usize)> {
        self.iter().find_map(|(house, slot, beacon)| {
            let squared: i64 = (0..3)
                .map(|axis| i64::from(coord[axis]) - i64::from(beacon.coord[axis]))
                .map(|delta| delta * delta)
                .sum();
            (squared < 128 * 128).then_some((house, slot))
        })
    }

    /// `SelectBeacon 0x00430F70` at `coord` (BandBox_LeftUp's action 0x3D,
    /// `0x004ABE88..0x004ABED7`): with a beacon there, Unselect_All
    /// (`0x00431045`, whose tail clears every beacon's selection) and the
    /// flag write (`0x0043104E`). Returns whether a beacon was found; the
    /// caller clears its object selection.
    pub fn select_at(&mut self, coord: [i32; 3]) -> bool {
        let Some((house, slot)) = self.find_at(coord) else {
            return false;
        };
        self.clear_selection();
        self.set_selected(house, slot);
        true
    }

    /// `SelectBeacon 0x00430F70`'s flag write (`0x0043104E`), after its
    /// Unselect_All (`0x00431045`).
    pub fn set_selected(&mut self, house: usize, slot: usize) {
        if let Some(Some(beacon)) = self.slots.get_mut(&house).and_then(|row| row.get_mut(slot)) {
            beacon.selected = true;
        }
    }

    /// `0x00431060`, the tail of `Unselect_All_With_Mode_Reset 0x0048DC90`.
    pub fn clear_selection(&mut self) {
        for beacon in self.slots.values_mut().flatten().flatten() {
            beacon.selected = false;
        }
    }

    /// The House's occupied slots, for `DeleteAllBeacons 0x00431410`.
    fn occupied(&self, house: usize) -> Vec<usize> {
        self.row(house).map_or_else(Vec::new, |row| {
            (0..BEACONS_PER_HOUSE)
                .filter(|slot| row[*slot].is_some())
                .collect()
        })
    }

    /// Every record, House-major as the native loops visit them.
    pub fn iter(&self) -> impl Iterator<Item = (usize, usize, &Beacon)> {
        self.slots.iter().flat_map(|(&house, row)| {
            row.iter().enumerate().filter_map(move |(slot, beacon)| {
                beacon.as_ref().map(|beacon| (house, slot, beacon))
            })
        })
    }

    /// The records `viewer` sees: the tactical (`0x00430AC0`) and radar
    /// (`0x00431700`) loops' inline [`visible_to_player`] copies
    /// (`0x00430AF2..0x00430B43`, `0x0043174B..0x0043179C`), House-major.
    pub fn visible<'a>(
        &'a self,
        sim: &'a Simulation,
        viewer: InternedId,
    ) -> impl Iterator<Item = (usize, usize, &'a Beacon)> + 'a {
        self.iter()
            .filter(move |(house, _, beacon)| visible_to_player(sim, viewer, *house, beacon))
    }
}

/// `PlaceBeacon`'s presentation gate (`0x00430CD4..0x00430CF3`): GameMode
/// 0 and 5 (`network` false) present nothing; the local House's beacon
/// answers locally and any other House's only when the player may see it.
/// VERA shared control: a received record is never the local placement,
/// though a teammate's names the local House; answering it locally would
/// send it back.
pub fn placement_feedback(
    network: bool,
    house: usize,
    local: Option<usize>,
    visible: bool,
    received: bool,
) -> PlacementFeedback {
    if !network {
        PlacementFeedback::None
    } else if Some(house) == local && !received {
        PlacementFeedback::Local
    } else if visible {
        PlacementFeedback::Detected
    } else {
        PlacementFeedback::None
    }
}

/// The cell `CreateRadarEvent` gets: each axis divided by 256 toward zero
/// (`0x00430ED8..0x00430EF9`).
pub fn radar_cell(coord: [i32; 3]) -> Option<(u16, u16)> {
    Some((
        u16::try_from(coord[0] / 256).ok()?,
        u16::try_from(coord[1] / 256).ok()?,
    ))
}

/// The coordinate both beacon clicks and DetermineAction build from the
/// clicked Cell: its centre and level (`Level * 104`,
/// `0x004AC05A..0x004AC09A`).
pub fn cell_coord(sim: &Simulation, cell: (u16, u16)) -> [i32; 3] {
    let level = sim
        .resolved_terrain()
        .and_then(|terrain| terrain.cell(cell.0, cell.1))
        .map_or(0, |cell| i32::from(cell.level as i8));
    [
        i32::from(cell.0 as i16) * 256 + 128,
        i32::from(cell.1 as i16) * 256 + 128,
        level * crate::util::lepton::GROUND_LEVEL_HEIGHT_LEPTONS,
    ]
}

/// `BeaconClass::VisibleToPlayer 0x004308B0`, the test Draw, the radar and
/// the receive arms share: an active record whose House and `viewer`
/// (PlayerPtr) are allied both ways (`0x004F9A10`, `0x004F9A50`, each true
/// for itself), and whose House is not defeated (`+0x1F5`).
pub fn visible_to_player(
    sim: &Simulation,
    viewer: InternedId,
    house: usize,
    beacon: &Beacon,
) -> bool {
    let Some(&owner) = sim.houses().order().get(house) else {
        return false;
    };
    let ally = |asker, other| {
        crate::sim::combat::combat_weapon::is_ally_by_object(
            Some(sim.house_alliances()),
            sim.interner(),
            asker,
            other,
        )
    };
    beacon.active
        && ally(viewer, owner)
        && ally(owner, viewer)
        && sim
            .houses()
            .get(&owner)
            .is_some_and(|house| !house.is_defeated())
}

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    use super::*;

    #[test]
    fn edits_reach_the_selected_or_named_record_and_keep_127_units() {
        let mut beacons = BeaconManager::default();
        beacons.store(1, [0; 3], None);
        beacons.store(4, [0; 3], None);
        let text: Vec<u16> = std::iter::repeat_n(u16::from(b'x'), 140).collect();
        assert_eq!(beacons.set_text(BeaconTarget::Selected, Some(&text)), None);
        assert_eq!(beacons.selected_of(4), None);
        beacons.set_selected(4, 0);
        assert_eq!(beacons.selected_of(1), None);
        assert_eq!(beacons.selected_of(4), Some(0));
        let (house, slot, edited) = beacons
            .set_text(BeaconTarget::Selected, Some(&text))
            .unwrap();
        assert_eq!((house, slot, edited.label().len()), (4, 0, 127));
        // A slot is named directly; no text clears the label.
        let (_, _, cleared) = beacons
            .set_text(BeaconTarget::Slot { house: 4, slot: 0 }, None)
            .unwrap();
        assert!(cleared.label().is_empty());
        let named = beacons
            .set_text(BeaconTarget::Slot { house: 1, slot: 0 }, Some(&text[..3]))
            .unwrap();
        assert_eq!(named.2.label().len(), 3);
        assert_eq!(
            beacons.set_text(BeaconTarget::Slot { house: 1, slot: 1 }, None),
            None
        );
        // A received placement allocates a new record without the label.
        beacons.store(1, [9; 3], Some(0));
        assert!(
            beacons
                .iter()
                .all(|(_, _, beacon)| beacon.label().is_empty())
        );
    }

    #[test]
    fn three_slots_per_house_a_free_slot_or_the_received_one_is_filled() {
        let mut beacons = BeaconManager::default();
        for expected in 0..3 {
            assert!(beacons.can_place(1));
            assert_eq!(
                beacons.store(1, [expected, 0, 0], None),
                Some(expected as usize)
            );
        }
        assert!(!beacons.can_place(1), "CanPlaceBeacon: every slot held");
        assert_eq!(
            beacons.store(1, [9, 0, 0], None),
            None,
            "a placement is refused"
        );
        // A received record names its slot and replaces that one.
        assert_eq!(beacons.store(1, [7, 7, 7], Some(1)), Some(1));
        let coords: Vec<_> = beacons.iter().map(|(_, _, beacon)| beacon.coord).collect();
        assert_eq!(coords, [[0, 0, 0], [7, 7, 7], [2, 0, 0]]);
        // A freed slot is reused first.
        assert_eq!(
            beacons.delete(BeaconTarget::Slot { house: 1, slot: 0 }, Some(1)),
            Deletion::Removed {
                house: 1,
                slot: 0,
                searched: false
            }
        );
        assert_eq!(beacons.store(1, [5, 0, 0], None), Some(0));
        assert!(beacons.can_place(0) && beacons.can_place(31));
        // DeleteAllBeacons empties the House's row and sends nothing.
        beacons.delete_all(1);
        assert!(beacons.iter().next().is_none());
    }

    #[test]
    fn delete_removes_the_own_selected_beacon_and_hides_an_allys() {
        let mut beacons = BeaconManager::default();
        let cell = [10 * 256 + 128, 4 * 256 + 128, 104];
        beacons.store(2, cell, None);
        beacons.store(0, [128, 128, 0], None);
        // One level below still truncates under 128 leptons.
        let (house, slot) = beacons.find_at([cell[0], cell[1], 0]).unwrap();
        assert_eq!((house, slot), (2, 0));
        assert_eq!(beacons.find_at([cell[0] + 256, cell[1], 104]), None);
        assert!(beacons.select_at([cell[0], cell[1], 0]));
        assert_eq!(beacons.selected_of(2), Some(0));
        assert_eq!(
            beacons.delete_beacon(BeaconTarget::Selected, Some(0), true),
            None,
            "another House's beacon is hidden, never sent"
        );
        let hidden = beacons.iter().find(|(house, _, _)| *house == 2).unwrap().2;
        assert!(!hidden.active && !hidden.selected, "flags & 0xFC");
        assert!(beacons.select_at([128, 128, 0]));
        assert_eq!(
            beacons.delete_beacon(BeaconTarget::Selected, Some(0), true),
            Some(BeaconRelay::Deleted { house: 0, slot: 0 })
        );
        assert_eq!(
            beacons.delete(BeaconTarget::Selected, Some(0)),
            Deletion::None
        );
    }

    #[test]
    fn placement_feedback_is_local_or_allied_and_never_offline() {
        assert_eq!(
            placement_feedback(true, 1, Some(1), false, false),
            PlacementFeedback::Local
        );
        assert_eq!(
            placement_feedback(true, 2, Some(1), true, false),
            PlacementFeedback::Detected
        );
        assert_eq!(
            placement_feedback(true, 2, Some(1), false, false),
            PlacementFeedback::None
        );
        assert_eq!(
            placement_feedback(false, 1, Some(1), true, false),
            PlacementFeedback::None
        );
        // VERA shared control: a teammate's beacon on the shared House.
        assert_eq!(
            placement_feedback(true, 1, Some(1), true, true),
            PlacementFeedback::Detected
        );
        assert_eq!(radar_cell([10 * 256 + 128, 255, 0]), Some((10, 0)));
    }
}
