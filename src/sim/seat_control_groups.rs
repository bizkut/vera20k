//! Seat-facing control-group policy: the four team-key bindings, the
//! command bar's Team buttons, the double-tap centre test, the member walk
//! and the selection a recall/centre/add produces. A seat interface also
//! owns ten group lists, for a seat that has no window (an API seat).
//!
//! Moved from `app/input/dispatch/control_groups.rs` (RFC 0002 E10, phase 5).
//! Native addresses: `TeamAssign @ 0x00731060`, `TeamClear @ 0x007310D0`,
//! `Team__CountMembers @ 0x00730A10`, `Team__AllMembersSelected @ 0x00730990`,
//! recall `0x007311C0`, centre `0x007313A0`, add `0x007314C0`, command bar
//! release `0x006D0680` (`0x006D07EC..0x006D0822`).
//!
//! The windowed client keeps input capture, camera centring, sounds, the
//! action-line timer and the native `Command::AssignControlGroup` commit; it
//! calls these decisions and supplies its own group and selection ledgers.
//! The client always reads the native viewer's control (`ControlProjection`);
//! an API seat passes its own named-seat projection and keeps the lists here.
//!
//! ## Dependency rules
//! - Part of sim/; no window, GPU or audio.

use crate::map::entities::EntityCategory;
use crate::sim::world::{ControlProjection, Simulation};
use std::collections::HashSet;
use std::time::Duration;

/// Double-tap window for the centre-on-group shortcut, in milliseconds.
/// The engine compares `timeGetTime()` against the last recall stamp, so this
/// is wall clock and never sim state.
pub const GROUP_DOUBLE_TAP_MS: u128 = 800;

/// The native raw group a keyboard slot writes. `CreateTeamCommand535CC0`
/// passes its one-based parameter to `TeamAssign 0x00731060`, which stores
/// parameter-1, and registered digit0 is parameter10: slot0 writes raw9 and
/// slots1..9 write raw0..8. The client's scheduling and the simulation's
/// keyboard projection both call this, so a slot means one native value.
pub const fn raw_group_for_slot(slot: usize) -> Option<i32> {
    if slot < 10 {
        Some(((slot + 9) % 10) as i32)
    } else {
        None
    }
}

/// The keyboard slot a raw Techno+214 group belongs to: the inverse of
/// [`raw_group_for_slot`], and what `Simulation::projected_control_groups`
/// indexes.
pub const fn slot_for_raw_group(group: i32) -> Option<usize> {
    if group >= 0 && group < 10 {
        Some((group as usize + 1) % 10)
    } else {
        None
    }
}

/// What a digit press resolves to before any state is touched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupPressAction {
    /// Ctrl+digit — replace the slot's membership with the current selection.
    Assign,
    /// Shift+digit — add the slot's members to the current selection.
    AddToSelection,
    /// Alt+digit, or a bare double-tap — put the camera on the group.
    Center,
    /// Bare digit — clear the selection and select the slot's members.
    Recall,
}

/// The modifier bits a key binding carries. The engine packs Shift, Ctrl and
/// Alt into the key value separately and the dispatcher matches the whole
/// value, so every binding names an exact modifier set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GroupModifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl GroupModifiers {
    /// No modifier held — the only state in which a bare-key binding fires.
    pub fn none(self) -> bool {
        !self.shift && !self.ctrl && !self.alt
    }

    pub fn any(self) -> bool {
        !self.none()
    }

    pub fn only_shift(self) -> bool {
        self.shift && !self.ctrl && !self.alt
    }

    pub fn only_ctrl(self) -> bool {
        self.ctrl && !self.shift && !self.alt
    }

    pub fn only_alt(self) -> bool {
        self.alt && !self.shift && !self.ctrl
    }
}

/// Resolve a control-group digit press.
///
/// The four team commands are separate bindings — bare digit, Shift+digit,
/// Ctrl+digit, Alt+digit — and the dispatcher matches the modifier bits
/// exactly, so a two-modifier chord matches no binding and does nothing.
///
/// The double-tap arm is the subtle one: the recall routine only centres when
/// the current selection is *exactly* the group. It bails out on the first
/// group member that is unselected and on the first selected object outside the
/// group — two distinct tests, not "at least one member selected". After a
/// plain recall that condition holds, which is why the familiar double-tap
/// works; shift-clicking one extra unit between the taps makes the second tap
/// recall instead of centre. Only a plain recall stamps the timer.
pub fn control_group_press_action(
    modifiers: GroupModifiers,
    slot: usize,
    group: &[u64],
    selected: &[u64],
    last_press: Option<(usize, Duration)>,
) -> Option<GroupPressAction> {
    if modifiers.only_ctrl() {
        return Some(GroupPressAction::Assign);
    }
    if modifiers.only_shift() {
        return Some(GroupPressAction::AddToSelection);
    }
    if modifiers.only_alt() {
        return Some(GroupPressAction::Center);
    }
    if modifiers.any() {
        // Two modifiers at once: no binding carries that key value.
        return None;
    }
    let within_window = last_press.is_some_and(|(last_slot, elapsed)| {
        last_slot == slot && elapsed.as_millis() < GROUP_DOUBLE_TAP_MS
    });
    let selection_is_exactly_the_group = !group.is_empty()
        && group.iter().all(|id| selected.contains(id))
        && selected.iter().all(|id| group.contains(id));
    if within_window && selection_is_exactly_the_group {
        return Some(GroupPressAction::Center);
    }
    Some(GroupPressAction::Recall)
}

/// A Team button's left release (`TabClass::Action @ 0x006D0680`,
/// 0x006D07EC..0x006D0822): `Team__CountMembers @ 0x00730A10` zero assigns
/// the selection (`TeamAssign 0x00731060`); else
/// `Team__AllMembersSelected @ 0x00730990` centres (`0x007313A0`) and anything
/// less recalls (`0x007311C0`). Both predicates skip what the team walks skip,
/// so `group` and `selected` arrive already filtered by `team_walk_members`.
pub fn command_bar_team_press_action(group: &[u64], selected: &[u64]) -> GroupPressAction {
    if group.is_empty() {
        GroupPressAction::Assign
    } else if group.iter().all(|id| selected.contains(id)) {
        GroupPressAction::Center
    } else {
        GroupPressAction::Recall
    }
}

/// Resolve a bare digit press through the member walks the native routine
/// runs first. Recall's double-tap test (`0x0073123B..0x0073129D`) walks only
/// non-limbo objects of eligible owners, as the team walks do.
pub fn control_group_action_for_input(
    sim: &Simulation,
    control: &ControlProjection<'_>,
    modifiers: GroupModifiers,
    slot: usize,
    group: &[u64],
    selected: &[u64],
    last_press: Option<(usize, Duration)>,
) -> Option<GroupPressAction> {
    control_group_press_action(
        modifiers,
        slot,
        &team_walk_members(sim, control, group),
        &team_walk_members(sim, control, selected),
        last_press,
    )
}

/// The members a team walk Selects, in its order. Recall `0x007311C0`,
/// AddTeam `0x007314C0` and CenterCamera `0x007313A0` walk the Techno array
/// from index 0 (construction order, which ascending stable ids keep; see
/// `Simulation`'s threat rebuild) and skip limbo (`+0x81`) before calling
/// Select; members already selected (`+0x83`) are skipped by the ledger.
/// Each Select runs the ledger's gate and Unselect_All, so a lone selected
/// enemy is drained by the first member.
pub fn team_walk_members(
    sim: &Simulation,
    control: &ControlProjection<'_>,
    group: &[u64],
) -> Vec<u64> {
    let mut members: Vec<u64> = live_group_members(sim, control, group)
        .into_iter()
        .filter(|id| {
            sim.entities()
                .get(*id)
                .is_some_and(|entity| !entity.in_limbo())
        })
        .collect();
    members.sort_unstable();
    members
}

/// Existing eligible members in retained membership order. The House owner
/// decides the mode-zero PlayerControl/nonzero current-House predicate. Limbo
/// policy is left to the selection consumer; assignment and clear use the
/// simulation owner.
pub fn live_group_members(
    sim: &Simulation,
    control: &ControlProjection<'_>,
    group: &[u64],
) -> Vec<u64> {
    group
        .iter()
        .copied()
        .filter(|id| {
            sim.entities()
                .get(*id)
                .is_some_and(|entity| control.can_select(entity.owner()))
        })
        .collect()
}

/// A team key's change to the selection.
#[derive(Debug, PartialEq, Eq)]
pub struct TeamSelection {
    pub clear: bool,
    pub select: Vec<u64>,
}

/// CenterCamera's Unselect_All gate (`0x007313E3..0x00731419`): a non-empty
/// selection whose first object is not a Foot (AbstractFlags bit 4,
/// `0x007313F8..0x00731404`) of this team (`+0x214`, `0x0073140B`). A team
/// building first in the selection deselects everything.
fn center_team_deselects(sim: &Simulation, selected: &[u64], group: &[u64]) -> bool {
    selected.first().is_some_and(|first| {
        let foot = sim
            .entities()
            .get(*first)
            .is_some_and(|entity| entity.category() != EntityCategory::Structure);
        !(foot && group.contains(first))
    })
}

/// What CenterCamera `0x007313A0`, AddTeam `0x007314C0` or Recall
/// `0x007311C0` does to the selection. `None` when the key clears nothing
/// and finds no unselected member to Select, so nothing is queued.
pub fn team_selection(
    sim: &Simulation,
    control: &ControlProjection<'_>,
    action: GroupPressAction,
    group: &[u64],
    selected: &[u64],
) -> Option<TeamSelection> {
    let select = team_walk_members(sim, control, group);
    let clear = match action {
        GroupPressAction::Recall => {
            return Some(TeamSelection {
                clear: true,
                select,
            });
        }
        GroupPressAction::Center => center_team_deselects(sim, selected, group),
        GroupPressAction::AddToSelection => false,
        GroupPressAction::Assign => return None,
    };
    (clear || select.iter().any(|id| !selected.contains(id)))
        .then_some(TeamSelection { clear, select })
}

/// One seat's ten control-group lists, owned by the seat interface rather
/// than the shared simulation. In a lockstep match an API seat holds this and
/// never writes the shared local group slot, so two seats of one simulation
/// keep separate groups. In an offline match the simulation's Techno+214 is
/// the authority (`Command::AssignControlGroup`, read back through
/// `Simulation::projected_control_groups`); the list is a mirror that
/// [`Self::sync_from_projection`] refreshes before each batch and after each
/// replacement, so a batch's earlier assignment is visible to its later
/// recall.
///
/// One object has one group, as native `+214` does: assigning or adding an id
/// removes it from every other slot. A lifecycle replacement carries the id
/// to its successor ([`Self::replace_member`]) exactly as `Deploy 0x007397CC`
/// and `Mission_Selling 0x0044A052` copy `+214`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SeatControlGroups {
    groups: [Vec<u64>; 10],
}

impl SeatControlGroups {
    pub fn groups(&self) -> &[Vec<u64>; 10] {
        &self.groups
    }

    pub fn group(&self, slot: usize) -> &[u64] {
        self.groups.get(slot).map_or(&[], Vec::as_slice)
    }

    /// Replace all ten slots with the simulation's keyboard projection, then
    /// replay assignments this seat staged for its next step (the ledger's
    /// commands, whose `entity_ids` are the slot's selection).
    pub fn sync_from_projection(
        &mut self,
        projection: &[Vec<u64>; 10],
        staged: &[(usize, Vec<u64>)],
    ) {
        self.groups.clone_from(projection);
        for (slot, entity_ids) in staged {
            self.assign(*slot, entity_ids.iter().copied());
        }
    }

    /// TeamAssign: the slot becomes exactly `selection`, de-duplicated in
    /// order, and each id leaves every other slot. An empty selection clears
    /// the slot.
    pub fn assign(&mut self, slot: usize, selection: impl IntoIterator<Item = u64>) {
        if slot >= self.groups.len() {
            return;
        }
        let mut seen = HashSet::new();
        let ids: Vec<u64> = selection
            .into_iter()
            .filter(|id| seen.insert(*id))
            .collect();
        self.detach_except(&seen, slot);
        self.groups[slot] = ids;
    }

    /// Append the selection to the slot, keeping existing members and adding
    /// only ids the slot does not hold; an appended id leaves every other
    /// slot. VERA extension: no keyboard binding appends to a team; the API
    /// exposes it as the SC2 `add_to_control_group` counterpart.
    pub fn add(&mut self, slot: usize, selection: impl IntoIterator<Item = u64>) {
        if slot >= self.groups.len() {
            return;
        }
        let mut seen: HashSet<u64> = self.groups[slot].iter().copied().collect();
        let ids: Vec<u64> = selection
            .into_iter()
            .filter(|id| seen.insert(*id))
            .collect();
        self.detach_except(&seen, slot);
        self.groups[slot].extend(ids);
    }

    /// A lifecycle replacement carried native `+214` from `from` to `to`:
    /// the successor takes the old object's slot.
    pub fn replace_member(&mut self, from: u64, to: u64) {
        for group in &mut self.groups {
            if let Some(index) = group.iter().position(|id| *id == from) {
                if group.contains(&to) {
                    group.remove(index);
                } else {
                    group[index] = to;
                }
            }
        }
    }

    /// The slot's live, eligible members in the team walk's order.
    pub fn members(
        &self,
        sim: &Simulation,
        control: &ControlProjection<'_>,
        slot: usize,
    ) -> Vec<u64> {
        team_walk_members(sim, control, self.group(slot))
    }

    fn detach_except(&mut self, ids: &HashSet<u64>, keep: usize) {
        for (slot, group) in self.groups.iter_mut().enumerate() {
            if slot != keep {
                group.retain(|id| !ids.contains(id));
            }
        }
    }
}

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    use super::*;

    fn modifiers(shift: bool, ctrl: bool, alt: bool) -> GroupModifiers {
        GroupModifiers { shift, ctrl, alt }
    }

    #[test]
    fn ctrl_assigns_shift_adds_alt_centers_bare_recalls() {
        let group = [1u64, 2];
        assert_eq!(
            control_group_press_action(modifiers(false, true, false), 0, &group, &group, None),
            Some(GroupPressAction::Assign)
        );
        assert_eq!(
            control_group_press_action(modifiers(true, false, false), 0, &group, &group, None),
            Some(GroupPressAction::AddToSelection)
        );
        assert_eq!(
            control_group_press_action(modifiers(false, false, true), 0, &group, &group, None),
            Some(GroupPressAction::Center)
        );
        assert_eq!(
            control_group_press_action(GroupModifiers::default(), 0, &group, &group, None),
            Some(GroupPressAction::Recall)
        );
        assert_eq!(
            control_group_press_action(modifiers(true, true, false), 0, &group, &group, None),
            None
        );
    }

    #[test]
    fn a_seat_keeps_one_slot_per_object_and_drops_repeats() {
        let mut groups = SeatControlGroups::default();
        groups.assign(3, [9, 8, 9, 7]);
        assert_eq!(groups.group(3), [9, 8, 7]);
        groups.add(3, [7, 6, 6]);
        assert_eq!(groups.group(3), [9, 8, 7, 6]);
        // Native +214 holds one value: an object moves out of its old slot.
        groups.assign(5, [8]);
        assert_eq!(groups.group(3), [9, 7, 6]);
        assert_eq!(groups.group(5), [8]);
        groups.add(6, [8, 1]);
        assert!(
            groups.group(5).is_empty(),
            "an added object leaves its old slot"
        );
        assert_eq!(groups.group(6), [8, 1]);
        groups.assign(3, []);
        assert!(groups.group(3).is_empty());
        groups.assign(10, [1]);
        assert!(groups.group(10).is_empty(), "a tenth slot has no group");
    }

    #[test]
    fn a_replacement_carries_the_old_object_slot() {
        let mut groups = SeatControlGroups::default();
        groups.assign(4, [7, 9]);
        groups.replace_member(7, 12);
        assert_eq!(groups.group(4), [12, 9]);
        groups.replace_member(12, 9);
        assert_eq!(
            groups.group(4),
            [9],
            "a duplicate successor joins the slot once"
        );
        groups.replace_member(7, 3);
        assert_eq!(
            groups.group(4),
            [9],
            "a member no slot holds changes nothing"
        );
    }
}
