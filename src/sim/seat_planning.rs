//! The seat's Planning Mode input state and plan-edit policy.
//!
//! Moved from `app/input/planning_mode.rs` (RFC 0002 E10, phase 5, section 10
//! "Order modes"). The simulation already owns the synchronized plan
//! (`sim::world::planning`: shared nodes and each actor's path); this module
//! owns the local editing state and the rule that turns selected orders into
//! planned records. The windowed client keeps the key capture, the hover
//! search, the cursor art, the help/refusal messages and the sounds.
//!
//! Native addresses: `PlanningModeCommandClass::Execute @ 0x00536750`,
//! `Planning__EndMode @ 0x00637A10`, `Planning__ResetState @ 0x006370B0`
//! (`0x00637212` clears the help counters), the append `0x00638120`, the
//! connect `0x0063AD50`, the node delete `0x00637D00` (`0x00731A10`) and the
//! frame pass `0x00637270`.
//!
//! ## Dependency rules
//! - Part of sim/; no window, GPU or audio.

use crate::sim::command::CommandEnvelope;
use crate::sim::world::PlanningAppendMessage;
use crate::sim::world::Simulation;

/// One seat's Planning Mode editing state. The plan itself is the shared
/// simulation state; a highlight, its help counters and the per-frame refusal
/// latch are this player's alone and are never hashed or replayed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SeatPlanningMode {
    active: bool,
    /// `AC4C08`: one refusal message and ScoldSound per frame pass.
    refusal_latched: bool,
    /// `AC4BF0`: the node a click with nothing selected retains
    /// (`0x0063B02F`) for Delete (`0x00731A10`). Local interface state; a
    /// destroyed node's id no longer resolves.
    highlighted_node: Option<u64>,
    /// `AC4C90`: the append's message for the next frame pass (`0x006383BF`).
    frame_pass_message: Option<PlanningAppendMessage>,
    /// `AC4BF4..AC4C04`: the help counters `0x0063A120` (0 Intro1Button,
    /// 1 Intro1Key, 2 Intro3) and `0x0063A1B0` (3 LoopHelp, 4 DeleteHelp)
    /// index. `Planning__ResetState` clears them (`0x00637212`).
    help_shown: [i32; 5],
    /// `AC4C68/AC4C6C`: the right press point `0x0063AAC0` keeps for the
    /// highlight's release test, `[-1, -1]` when it keeps none.
    right_press: [i32; 2],
    /// `AC4CB0` set by the right press `0x0063AAC0`, holding the hover
    /// `AC4CCC` that `0x00638E60` then stops updating until the release
    /// `0x0063AB00`.
    right_hover: Option<Option<u64>>,
}

impl SeatPlanningMode {
    pub const fn active(&self) -> bool {
        self.active
    }

    pub const fn highlighted_node(&self) -> Option<u64> {
        self.highlighted_node
    }

    pub const fn right_hover(&self) -> Option<Option<u64>> {
        self.right_hover
    }

    pub const fn frame_pass_message(&self) -> Option<PlanningAppendMessage> {
        self.frame_pass_message
    }

    /// `Planning__ExecuteEvent`'s delete hands the highlight to the deleted
    /// node's first member successor (`0x006380EE`); the node's destructor
    /// clears a highlight on the node itself.
    pub fn node_deleted(&mut self, node_id: u64, next_node: Option<u64>) {
        if next_node.is_some() {
            self.highlighted_node = next_node;
        } else if self.highlighted_node == Some(node_id) {
            self.highlighted_node = None;
        }
    }

    /// `Planning__ResetState`/a new world.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The single `PlanMgr6379C0`/`637A10` transition, also reached by
    /// `House4FC1EE`. Returns whether the mode changed; the caller owns the
    /// defeat guard, the PLANCOMMIT, the selection drag cancel and the sounds.
    /// Leaving clears `AC4CCC` and `AC4BF0` (`0x00637A52..0x00637A5E`).
    pub fn set_active(&mut self, active: bool) -> bool {
        if self.active == active {
            return false;
        }
        if !active {
            self.highlighted_node = None;
            if let Some(held) = self.right_hover.as_mut() {
                *held = None;
            }
        }
        self.active = active;
        true
    }

    /// `AC4C08`: the first refusal of a frame pass posts; the latch resets at
    /// the pass's tail.
    pub fn admit_refusal(&mut self) -> bool {
        !std::mem::replace(&mut self.refusal_latched, true)
    }

    /// One key walk's `calls` to `639FD0` (`ClickedEvent6FFE00` in Planning
    /// Mode). Each call posts the message with a ScoldSound when `AC4C08` is
    /// clear (`0x00639FD6..0x0063A09E`), then plays ScoldSound again whatever
    /// the latch (`0x0063A0A3..0x0063A0BB`). Returns whether the message posts
    /// and how many ScoldSounds start.
    pub fn clicked_event_refusal(&mut self, calls: usize) -> (bool, usize) {
        let posts = calls > 0 && self.admit_refusal();
        (posts, calls + usize::from(posts))
    }

    /// The help counter test of `0x0063A1B0` (`threshold` 1) and `0x0063A120`,
    /// which counts every attempt it shows.
    pub fn admit_help(&mut self, index: usize, threshold: i32) -> bool {
        let Some(shown) = self.help_shown.get_mut(index) else {
            return false;
        };
        if *shown >= threshold {
            return false;
        }
        *shown += 1;
        true
    }

    /// `FUN_0063A120` after `PlanningModeCommand__OnPress 0x00731A50` (DL=1)
    /// or `__OnRelease 0x00731A70` (DL=0): the message to show, if any. The
    /// keyboard's (CL=0) show once per scenario; the button's (CL=1) compare
    /// against count+1 and so show every time, still counting.
    pub fn intro(&mut self, button: bool, press: bool) -> Option<&'static str> {
        let (index, csf_key) = match (press, button) {
            (true, true) => (0, "MSG:PlanningModeIntro1Button"),
            (true, false) => (1, "MSG:PlanningModeIntro1Key"),
            (false, _) => (2, "MSG:PlanningModeIntro3"),
        };
        let threshold = if button {
            self.help_shown[index] + 1
        } else {
            1
        };
        self.admit_help(index, threshold).then_some(csf_key)
    }

    /// `Planning__ConnectSelectionToNode 0x0063AD50` with nothing selected
    /// (`0x0063AD79 -> 0x0063B02F`): retain the node as `AC4BF0`, then
    /// `0x0063A1B0(4)` answers DeleteHelp once.
    pub fn retain_clicked_node(&mut self, node: u64) -> Option<&'static str> {
        self.highlighted_node = Some(node);
        self.admit_help(4, 1)
            .then_some("MSG:PlanningModeDeleteHelp")
    }

    /// `FUN_0063AAC0`: hold the current hover (`AC4CB0`) and keep `point`
    /// only while planning with nothing selected, else `[-1, -1]`.
    pub fn right_press(&mut self, hover: Option<u64>, empty_selection: bool, point: [i32; 2]) {
        self.right_hover = Some(hover);
        self.right_press = if self.active && empty_selection {
            point
        } else {
            [-1, -1]
        };
    }

    /// `Game__PlanningManager_WM_RBUTTONUP 0x0063AB00`: release the hover; a
    /// release within 3 pixels of the press, planning with nothing selected,
    /// drops the retained highlight.
    pub fn right_release(&mut self, empty_selection: bool, point: [i32; 2]) {
        self.right_hover = None;
        if self.active
            && empty_selection
            && self.highlighted_node.is_some()
            && (point[0] - self.right_press[0]).abs() <= 3
            && (point[1] - self.right_press[1]).abs() <= 3
        {
            self.highlighted_node = None;
        }
    }

    /// `PlanMgr_Process_Frame`'s input head: a selection drops the retained
    /// highlight (`0x0063727B..0x0063728F`); answers the queued `AC4C90`
    /// message (`0x0063744E`), consumed (`0x00637524`).
    pub fn begin_frame_pass(&mut self, empty_selection: bool) -> Option<PlanningAppendMessage> {
        if !empty_selection {
            self.highlighted_node = None;
        }
        self.frame_pass_message.take()
    }

    /// `PlanMgr_Process_Frame`'s input tail: `AC4C08` resets (`0x0063753F`).
    pub fn end_frame_pass(&mut self) {
        self.refusal_latched = false;
    }

    /// `AC4C90` from a sim lifecycle output, once per frame pass.
    pub fn queue_frame_pass_message(&mut self, message: PlanningAppendMessage) {
        self.frame_pass_message = Some(message);
    }
}

/// Why a seat's planned order was refused before it became records. The
/// windowed client maps these to its own messages and sounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanRefusal {
    /// `MSG:PlanningModeHeteroSel`.
    Heterogeneous,
    /// No selected Techno: refused without a message.
    Silent,
    /// `MSG:PlannerMaximum`: the 128-unit accounting (`0x00639130`).
    Capacity,
    /// A path already holds 16 nodes (`PlanMgr6379C0`).
    NodeLimit,
    /// A node names no order this engine can plan.
    Unsupported,
}

/// What this seat's not-yet-executed plan records already reserved: the
/// nodes an append added to each actor and the units it charged. A batch's
/// limit check counts its own earlier plan actions, the ledger's staged plan
/// actions and the frame-ingress commands still waiting for their tick, so a
/// plan over a limit is refused whole before any record is staged.
/// One node earlier staged records created: `planning_append_shared_node`'s
/// reuse test (frame, coordinates and the group house) and the actors riding
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReservedAppend {
    frame: i32,
    coord: crate::sim::components::DriveCoord,
    group: crate::sim::intern::InternedId,
    members: Vec<u64>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PlanReservation {
    nodes: std::collections::BTreeMap<u64, u32>,
    units: Vec<u64>,
    /// The appends earlier staged records already created. A later record
    /// whose source is on one adds nothing (`0x00638208`'s Joined); one in
    /// another group house starts its own node, as `planning_append`'s
    /// group-scoped reuse does.
    appended: Vec<ReservedAppend>,
    /// Each unit's newest reserved node, an index into `appended`: a later
    /// append in the same batch fans out over that node's members, not the
    /// pre-batch tail `planning_append_growth` read.
    newest: std::collections::BTreeMap<u64, usize>,
}

impl PlanReservation {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.units.is_empty()
    }

    /// Add one planned record to the reservation as `planning_append` will
    /// fan it out: its node lands on every live member of the source's tail
    /// (`0x00639A50`), or on the source alone, and a same-frame,
    /// same-coordinate node (`0x0063819C`) an earlier record started takes
    /// nothing more from a source already on it. A tail an earlier staged
    /// record created replaces the pre-batch one, so a unit that joined it
    /// rides this append too.
    pub fn record(
        &mut self,
        sim: &Simulation,
        owner: crate::sim::intern::InternedId,
        command: &crate::sim::command::Command,
    ) {
        let crate::sim::command::Command::PlanningRecord { record } = command else {
            return;
        };
        let Some(growth) = sim.planning_append_growth(owner, record) else {
            return;
        };
        let existing = self.appended.iter().position(|node| {
            node.frame == growth.frame && node.coord == growth.coord && node.group == growth.group
        });
        if let Some(index) = existing
            && self.appended[index].members.contains(&growth.source)
        {
            // Joined (0x00638208): planning_append returns before touching
            // any path, so the source keeps the tail it had, not this node.
            return;
        }
        let members = self
            .newest
            .get(&growth.source)
            .and_then(|&index| self.appended.get(index))
            .map(|node| node.members.clone())
            .unwrap_or(growth.members);
        for &member in &members {
            *self.nodes.entry(member).or_default() += 1;
        }
        if !self.units.contains(&growth.source) {
            self.units.push(growth.source);
        }
        let index = match existing {
            Some(index) => index,
            None => {
                self.appended.push(ReservedAppend {
                    frame: growth.frame,
                    coord: growth.coord,
                    group: growth.group,
                    members: Vec::new(),
                });
                self.appended.len() - 1
            }
        };
        let node = &mut self.appended[index].members;
        for member in members {
            if !node.contains(&member) {
                node.push(member);
            }
            self.newest.insert(member, index);
        }
    }

    pub fn extend(
        &mut self,
        sim: &Simulation,
        owner: crate::sim::intern::InternedId,
        commands: impl IntoIterator<Item = crate::sim::command::Command>,
    ) {
        for command in commands {
            self.record(sim, owner, &command);
        }
    }

    fn added_nodes(&self, actor: u64) -> usize {
        self.nodes.get(&actor).copied().unwrap_or(0) as usize
    }
}

/// The selection-wide admission of `0x004ABF7F` (`PlanningSelectionCheck`)
/// and `PlanMgr639130` (`planning_selection_has_capacity`), in that order:
/// both checks run before either is tested, so with a mixed selection the
/// heterogeneity message wins. `owner` is the seat's house; the accounting is
/// the seat's, never the session's one local house (finding 12).
pub fn admit_plan_selection(
    sim: &Simulation,
    owner: crate::sim::intern::InternedId,
    selected: &[u64],
) -> Result<(), PlanRefusal> {
    admit_plan_selection_reserved(sim, owner, selected, &PlanReservation::default())
}

/// [`admit_plan_selection`] counting a previous batch's reserved units.
pub fn admit_plan_selection_reserved(
    sim: &Simulation,
    owner: crate::sim::intern::InternedId,
    selected: &[u64],
    reserved: &PlanReservation,
) -> Result<(), PlanRefusal> {
    let check = sim.planning_selection_check(selected);
    let capacity =
        sim.planning_selection_has_capacity_with_reserved(owner, selected, &reserved.units);
    match check {
        crate::sim::world::PlanningSelectionCheck::Admit => {}
        crate::sim::world::PlanningSelectionCheck::Heterogeneous => {
            return Err(PlanRefusal::Heterogeneous);
        }
        crate::sim::world::PlanningSelectionCheck::Refuse if capacity => {
            return Err(PlanRefusal::Silent);
        }
        crate::sim::world::PlanningSelectionCheck::Refuse => {}
    }
    if !capacity {
        return Err(PlanRefusal::Capacity);
    }
    Ok(())
}

/// The selection a Planning Mode node click acts for: with custom control
/// grants, only the actors the seat may order
/// ([`crate::sim::seat_interface::projected_actor_can_order`]).
pub fn planning_actors(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    mut selected: Vec<u64>,
) -> Vec<u64> {
    if sim.session().has_custom_control_grants() {
        selected
            .retain(|&id| crate::sim::seat_interface::projected_actor_can_order(sim, control, id));
    }
    selected
}

/// The 16-node path bound over the appends `reserved` holds: every actor an
/// append touches (the selected actors and every live member of the tail
/// nodes they extend, plus every actor a reserved record fans out to) must
/// have room for the nodes counted for it. The append itself merges
/// same-frame nodes and may refuse for a loop; those receiver refusals stay
/// execution results, but a plan over the path bound is refused whole at
/// issue (RFC 0002 section 9, "Plan").
pub fn admit_plan_node_bound(
    sim: &Simulation,
    selected: &[u64],
    reserved: &PlanReservation,
) -> Result<(), PlanRefusal> {
    let mut actors = sim.planning_connect_actors(selected);
    for &actor in reserved.nodes.keys() {
        if !actors.contains(&actor) {
            actors.push(actor);
        }
    }
    for actor in actors {
        let total = sim.planning_path_node_count(actor) + reserved.added_nodes(actor);
        if total > 16 {
            return Err(PlanRefusal::NodeLimit);
        }
    }
    Ok(())
}

/// Encode one planned record per `(command, clicked cell)`, in order, as the
/// windowed client's `queue_orders` does: a command the game's planning
/// producer cannot carry (a house-wide row, `Stop`, `Harvest`, an order the
/// type cannot take) refuses the plan whole.
pub fn plan_records(
    sim: &Simulation,
    owner: crate::sim::intern::InternedId,
    orders: &[(crate::sim::command::Command, Option<(u16, u16)>)],
) -> Result<Vec<crate::sim::command::CommandRecord>, PlanRefusal> {
    let mut records = Vec::with_capacity(orders.len());
    for (command, clicked_cell) in orders {
        let Some(record) = sim.encode_planning_order_record(owner, command, *clicked_cell) else {
            return Err(PlanRefusal::Unsupported);
        };
        records.push(record);
    }
    Ok(records)
}

/// The windowed client's `queue_orders_in_sim` policy, shared so an API seat
/// plans the same way: selection-wide admission, capacity, then each resolved
/// order is either a direct native record (the click paths that never use
/// `Player_Send_Command 0x006FFBE0`: primary, archive, rally, sell, undeploy
/// and the MoveFlash) or a planned MegaMission record. Returns whether any
/// record was issued.
pub fn queue_planning_orders(
    sim: &mut Simulation,
    owner: crate::sim::intern::InternedId,
    selected: &[u64],
    orders: Vec<CommandEnvelope>,
    clicked_cell: Option<(u16, u16)>,
) -> Result<bool, PlanRefusal> {
    admit_plan_selection(sim, owner, selected)?;
    let mut added = false;
    for order in orders {
        let execute_tick = order.execute_tick;
        match plan_order(sim, order, clicked_cell) {
            PlanningOrder::Direct(order) => {
                sim.issue_local_command(order);
                added = true;
            }
            PlanningOrder::Planned(record) => {
                sim.issue_local_command(CommandEnvelope::synchronized(record, execute_tick));
                added = true;
            }
            PlanningOrder::Skipped => {}
        }
    }
    Ok(added)
}

/// One resolved click order as the planning path sends it: a direct native
/// record (the click paths that never use `Player_Send_Command 0x006FFBE0`)
/// or a planned MegaMission record. `Skipped` is an order the producer
/// cannot carry, which the client consumes, never downgrades.
pub enum PlanningOrder {
    Direct(CommandEnvelope),
    Planned(crate::sim::command::CommandRecord),
    Skipped,
}

/// The windowed client's per-order split, shared with an API seat. No
/// issuing and no selection admission: the caller owns both.
pub fn plan_order(
    sim: &Simulation,
    order: CommandEnvelope,
    clicked_cell: Option<(u16, u16)>,
) -> PlanningOrder {
    if planning_direct_issue(&order.payload) {
        // Selection4AE750 -> Building443410/4436F0 sends direct PRIMARY17 /
        // ARCHIVE1E / SELL16. These do not use Player_Send_Command6FFBE0. The
        // deploy key is separately refused as DEPLOY9; a mobile self-click is
        // Unload16. ClickedAction_Cell builds the MoveFlash (`0x004D7EB5`)
        // before its Move reaches Player_Send_Command.
        return match sim.encode_local_command(order) {
            Some(order) => PlanningOrder::Direct(order),
            None => PlanningOrder::Skipped,
        };
    }
    match sim.encode_planning_order_record(order.owner, &order.payload, clicked_cell) {
        Some(record) => PlanningOrder::Planned(record),
        None => PlanningOrder::Skipped,
    }
}

/// Commands a planning input click sends through the ordinary native sender
/// instead of the planning producer.
pub fn planning_direct_issue(command: &crate::sim::command::Command) -> bool {
    use crate::sim::command::Command;
    matches!(
        command,
        Command::TogglePrimaryFactory { .. }
            | Command::SetRally { .. }
            | Command::ArchiveObject { .. }
            | Command::SellBuilding { .. }
            | Command::UndeployBuilding { .. }
            | Command::MoveFlash { .. }
    )
}

#[cfg(all(test, tests_sim_p_s))]
mod plan_order_tests {
    use super::{PlanningOrder, plan_order};
    use crate::sim::command::{Command, CommandEnvelope};
    use crate::sim::intern::InternedId;
    use crate::sim::world::Simulation;

    /// The client's split: a MoveFlash is an ordinary command, and an order
    /// the planning producer cannot carry is skipped, never refused.
    #[test]
    fn a_move_flash_is_direct_and_an_unsupported_order_is_skipped() {
        let sim = Simulation::new();
        let owner = InternedId::from_index(0);
        let flash = CommandEnvelope::new(owner, 1, Command::MoveFlash { rx: 3, ry: 4 });
        assert!(matches!(
            plan_order(&sim, flash, None),
            PlanningOrder::Direct(_)
        ));
        let stop = CommandEnvelope::new(owner, 1, Command::Stop { entity_id: 1 });
        assert!(matches!(
            plan_order(&sim, stop, None),
            PlanningOrder::Skipped
        ));
    }
}

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    use super::*;

    #[test]
    fn leaving_planning_clears_the_highlight_and_held_hover() {
        let mut mode = SeatPlanningMode::default();
        assert!(mode.set_active(true));
        assert!(!mode.set_active(true));
        mode.retain_clicked_node(7);
        mode.right_press(Some(7), true, [10, 20]);
        assert!(mode.set_active(false));
        assert_eq!(mode.highlighted_node(), None);
        assert_eq!(
            mode.right_hover(),
            Some(None),
            "AC4CB0 keeps the empty hold"
        );
    }

    #[test]
    fn the_refusal_latch_posts_once_per_frame_pass() {
        let mut mode = SeatPlanningMode::default();
        assert!(mode.admit_refusal());
        assert!(!mode.admit_refusal());
        assert_eq!(mode.clicked_event_refusal(2), (false, 2));
        mode.end_frame_pass();
        assert_eq!(mode.clicked_event_refusal(2), (true, 3));
    }

    #[test]
    fn delete_help_shows_once_and_the_highlight_follows_a_successor() {
        let mut mode = SeatPlanningMode::default();
        assert_eq!(
            mode.retain_clicked_node(4),
            Some("MSG:PlanningModeDeleteHelp")
        );
        assert_eq!(mode.highlighted_node(), Some(4));
        assert_eq!(mode.retain_clicked_node(5), None);
        mode.node_deleted(5, Some(4));
        assert_eq!(mode.highlighted_node(), Some(4));
        mode.node_deleted(4, None);
        assert_eq!(mode.highlighted_node(), None);
    }

    #[test]
    fn a_right_release_within_three_pixels_drops_the_highlight() {
        let mut mode = SeatPlanningMode::default();
        mode.set_active(true);
        mode.retain_clicked_node(9);
        mode.right_press(None, true, [100, 100]);
        mode.right_release(true, [103, 97]);
        assert_eq!(mode.highlighted_node(), None);
        mode.retain_clicked_node(9);
        mode.right_press(None, true, [100, 100]);
        mode.right_release(true, [104, 100]);
        assert_eq!(mode.highlighted_node(), Some(9));
    }

    #[test]
    fn the_keyboard_intro_shows_once_and_the_button_every_time() {
        let mut mode = SeatPlanningMode::default();
        assert_eq!(mode.intro(false, true), Some("MSG:PlanningModeIntro1Key"));
        assert_eq!(mode.intro(false, true), None);
        assert_eq!(mode.intro(true, true), Some("MSG:PlanningModeIntro1Button"));
        assert_eq!(mode.intro(true, true), Some("MSG:PlanningModeIntro1Button"));
    }
}
