//! What became of a seat's actions (RFC 0002 sections 5 and 9): staged until
//! the seat's next step seals them, then in flight until the game's command
//! receiver has executed every command they became, then reported once in
//! the next observation.
//!
//! The receiver's verdict comes from the frame itself
//! (`FrameEffects::with_command_outcome`, E4): this ledger matches each
//! dispatched command to the action it came from and keeps nothing else.

use prost::Message;
use vera20k_core::sim::command::{CommandEnvelope, CommandRefusal};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::replay::ReplayInterfaceEntry;

use super::act::{CheckedAction, command_unit, refusal_code};
use crate::proto;

/// A paid two-click Super command: what the seat's pointer reconcile and its
/// source clicks' ticket sequences project past the game's queue.
pub(crate) fn is_paid_super_weapon_command(command: &vera20k_core::sim::command::Command) -> bool {
    use vera20k_core::sim::command::Command;
    matches!(
        command,
        Command::BeginPaidSuperWeapon { .. }
            | Command::CancelPaidSuperWeapon { .. }
            | Command::CompletePaidSuperWeapon { .. }
    )
}

/// One sealed action whose commands are not all executed yet.
#[derive(Clone)]
struct InFlight {
    action: proto::Action,
    /// The seat's objects the order named, as checked at issue.
    units: Vec<u64>,
    /// Commands still waiting for the receiver.
    pending: usize,
    /// The objects of the commands the receiver applied.
    applied_units: Vec<u64>,
    applied: bool,
    track_index: Option<usize>,
}

/// One command sent to the game, waiting for its verdict. `action` is `None`
/// for a command the seat's own interface commits beside the action (an
/// OFFLINE `raw_affects_selection`'s Select): its verdict never decides
/// whether the action executed.
#[derive(Clone)]
struct SentCommand {
    envelope: CommandEnvelope,
    action: Option<usize>,
}

/// One entry of a seat's staged queue, in issue order.
#[derive(Clone)]
enum Staged {
    /// An admitted action and its interface-track entry.
    Action(CheckedAction, Option<usize>),
    /// A command the seat's interface issues on its own (a dropped paid
    /// Super pointer's cancellation, the offline Planning unselect, a ferry
    /// route's order), untracked like an action's selection command.
    Interface(vera20k_core::sim::command::Command),
}

#[derive(Default, Clone)]
pub(crate) struct ActionLedger {
    /// Everything the seat issued since its last step, actions and its
    /// interface's own commands in one queue: the step seals them in the
    /// order they were issued, as a client's input queue sends them.
    staged: Vec<Staged>,
    in_flight: Vec<Option<InFlight>>,
    sent: Vec<SentCommand>,
    pending_clicks: Vec<(u64, proto::Action, Option<usize>)>,
    executed: Vec<proto::ExecutedAction>,
    errors: Vec<proto::ActionError>,
    track: Vec<ReplayInterfaceEntry>,
}

impl ActionLedger {
    /// Whether actions wait for the seat's next step.
    pub(crate) fn has_staged(&self) -> bool {
        !self.staged.is_empty()
    }

    /// The staged actions, in issue order.
    fn staged_actions(&self) -> impl Iterator<Item = &CheckedAction> {
        self.staged.iter().filter_map(|entry| match entry {
            Staged::Action(action, _) => Some(action),
            Staged::Interface(_) => None,
        })
    }

    /// Every staged command, the actions' and the interface's, in issue
    /// order.
    pub(crate) fn staged_commands(
        &self,
    ) -> impl Iterator<Item = &vera20k_core::sim::command::Command> {
        self.staged.iter().flat_map(|entry| match entry {
            Staged::Action(action, _) => action.commands.as_slice(),
            Staged::Interface(command) => std::slice::from_ref(command),
        })
    }
    /// Native records already reserved by batches staged for the next step.
    pub(crate) fn staged_command_count(&self) -> usize {
        self.staged
            .iter()
            .map(|entry| match entry {
                Staged::Action(action, _) => action.native_records(),
                Staged::Interface(_) => 1,
            })
            .sum::<usize>()
    }

    /// Stage a command the seat's interface issues on its own, untracked
    /// like an action's selection command: its verdict decides no action.
    pub(crate) fn stage_interface_command(&mut self, command: vera20k_core::sim::command::Command) {
        self.staged.push(Staged::Interface(command));
    }

    /// The paid two-click Super commands this seat issued that the game has
    /// not executed yet, in issue order: what `SeatTargeting::
    /// paid_cursor_cancellation` projects past the game's own queue.
    pub(crate) fn unexecuted_paid_super_weapon_commands(
        &self,
    ) -> Vec<vera20k_core::sim::command::Command> {
        self.sent
            .iter()
            .map(|sent| &sent.envelope.payload)
            .chain(self.staged_commands())
            .filter(|command| is_paid_super_weapon_command(command))
            .cloned()
            .collect()
    }

    /// Keep a batch checked at issue until the seat's next step.
    pub(crate) fn stage(&mut self, actions: Vec<CheckedAction>, frame: u64, record: bool) {
        for action in actions {
            let track_index = record.then(|| {
                let index = self.track.len();
                self.track.push(ReplayInterfaceEntry {
                    decided_game_loop: frame,
                    sealed_game_loop: None,
                    sealed_step_count: None,
                    action: action.action.encode_to_vec(),
                    executed: Vec::new(),
                    refused: Vec::new(),
                });
                index
            });
            self.staged.push(Staged::Action(action, track_index));
        }
    }

    /// The control-group assignments this seat staged for its next step, in
    /// order: an offline action is a `Command::AssignControlGroup`, and a
    /// later batch's recall must see it before the step seals the ledger.
    pub(crate) fn staged_control_groups(&self) -> Vec<(usize, Vec<u64>)> {
        self.staged_actions()
            .flat_map(|action| &action.commands)
            .filter_map(|command| match command {
                vera20k_core::sim::command::Command::AssignControlGroup { group, entity_ids } => {
                    vera20k_core::sim::seat_control_groups::slot_for_raw_group(*group)
                        .map(|slot| (slot, entity_ids.clone()))
                }
                _ => None,
            })
            .collect()
    }

    pub(crate) fn track(&self) -> &[ReplayInterfaceEntry] {
        &self.track
    }

    /// Every planned command this seat has staged or sent but the game has
    /// not necessarily executed yet, so the next batch's plan limits count
    /// it whole (RFC 0002 section 9, "Plan").
    pub(crate) fn plan_commands(&self) -> Vec<vera20k_core::sim::command::Command> {
        // Issue order: the sent records were issued before the staged ones,
        // so a later append's fan-out sees the tails they created.
        self.sent
            .iter()
            .map(|sent| &sent.envelope.payload)
            .chain(self.staged_commands())
            .filter(|command| {
                matches!(
                    command,
                    vera20k_core::sim::command::Command::PlanningRecord { .. }
                )
            })
            .cloned()
            .collect()
    }

    /// Seal the staged actions for `execute_tick`: the commands to pass to the
    /// frame, owned by the seat's house, in the order the actions were sent.
    pub(crate) fn seal(
        &mut self,
        house: InternedId,
        execute_tick: u64,
        frame: u64,
        step_count: u64,
    ) -> Vec<CommandEnvelope> {
        let mut envelopes = Vec::new();
        for entry in self.staged.drain(..) {
            let (checked, track_index) = match entry {
                Staged::Action(checked, track_index) => (checked, track_index),
                Staged::Interface(command) => {
                    let envelope = CommandEnvelope::new(house, execute_tick, command);
                    envelopes.push(envelope.clone());
                    self.sent.push(SentCommand {
                        envelope,
                        action: None,
                    });
                    continue;
                }
            };
            if let Some(entry) = track_index.and_then(|index| self.track.get_mut(index)) {
                entry.sealed_step_count = Some(step_count);
                entry.sealed_game_loop = Some(frame);
            }
            // A context click can be consumed without producing an order.
            // Other commandless actions are refused rather than kept in flight.
            if checked.commands.is_empty() && checked.selection_command.is_none() {
                if checked.no_commands_ok {
                    continue;
                }
                if matches!(checked.action.action, Some(proto::action::Action::Smart(_))) {
                    self.pending_clicks
                        .push((execute_tick, checked.action, track_index));
                    continue;
                }
                let error = proto::ActionError {
                    action_id: checked.action.action_id,
                    game_loop: execute_tick,
                    result: proto::ActionResultCode::ActionResultOther as i32,
                    unit_tag: None,
                    command: order_row(&checked.action),
                    sequence: 0,
                };
                if let Some(entry) = track_index.and_then(|index| self.track.get_mut(index)) {
                    entry.refused.push(error.encode_to_vec());
                }
                self.errors.push(error);
                continue;
            }
            let index = self.in_flight.len();
            self.in_flight.push(Some(InFlight {
                action: checked.action,
                units: checked.units,
                pending: checked.commands.len(),
                applied_units: Vec::new(),
                applied: false,
                track_index,
            }));
            for command in checked.commands {
                let envelope = CommandEnvelope::new(house, execute_tick, command);
                envelopes.push(envelope.clone());
                self.sent.push(SentCommand {
                    envelope,
                    action: Some(index),
                });
            }
            if let Some(command) = checked.selection_command {
                let envelope = CommandEnvelope::new(house, execute_tick, command);
                envelopes.push(envelope.clone());
                self.sent.push(SentCommand {
                    envelope,
                    action: None,
                });
            }
        }
        envelopes
    }

    /// The receiver executed `envelope` on frame `game_loop`. Commands that
    /// are not the seat's (the computers', a module's) are none of the
    /// ledger's business.
    pub(crate) fn outcome(
        &mut self,
        envelope: &CommandEnvelope,
        from_player: bool,
        outcome: Result<(), CommandRefusal>,
        game_loop: u64,
    ) {
        if !from_player {
            return;
        }
        let Some(position) = self
            .sent
            .iter()
            .position(|sent| same_command(&sent.envelope, envelope))
        else {
            return;
        };
        let sent = self.sent.remove(position);
        self.resolve(sent, Some(outcome), game_loop);
    }

    /// After frame `game_loop`: a command due by now that the receiver never
    /// reached (the frame's admission dropped it) is reported refused, so no
    /// action stays in flight for ever.
    pub(crate) fn after_frame(&mut self, game_loop: u64) {
        let mut index = 0;
        while index < self.pending_clicks.len() {
            if self.pending_clicks[index].0 > game_loop {
                index += 1;
                continue;
            }
            let (_, action, track_index) = self.pending_clicks.remove(index);
            let executed = proto::ExecutedAction {
                action_id: action.action_id,
                game_loop,
                action: Some(action),
                unit_tags: Vec::new(),
                sequence: 0,
                ..Default::default()
            };
            if let Some(entry) = track_index.and_then(|index| self.track.get_mut(index)) {
                entry.executed.push(executed.encode_to_vec());
            }
            self.executed.push(executed);
        }
        let mut index = 0;
        while index < self.sent.len() {
            if self.sent[index].envelope.execute_tick <= game_loop {
                let sent = self.sent.remove(index);
                self.resolve(sent, None, game_loop);
            } else {
                index += 1;
            }
        }
    }

    fn resolve(
        &mut self,
        sent: SentCommand,
        outcome: Option<Result<(), CommandRefusal>>,
        game_loop: u64,
    ) {
        let Some(index) = sent.action else {
            return;
        };
        let Some(Some(action)) = self.in_flight.get_mut(index) else {
            return;
        };
        let unit = command_unit(&sent.envelope.payload);
        match outcome {
            Some(Ok(())) => {
                action.applied = true;
                action.applied_units.extend(unit);
            }
            refused => {
                let result = match refused {
                    Some(Err(refusal)) => refusal_code(refusal),
                    _ => proto::ActionResultCode::ActionResultOther,
                };
                let error = proto::ActionError {
                    action_id: action.action.action_id,
                    game_loop,
                    result: result as i32,
                    unit_tag: unit,
                    command: order_row(&action.action),
                    sequence: 0,
                };
                if let Some(entry) = action
                    .track_index
                    .and_then(|index| self.track.get_mut(index))
                {
                    entry.refused.push(error.encode_to_vec());
                }
                self.errors.push(error);
            }
        }
        action.pending = action.pending.saturating_sub(1);
        if action.pending == 0
            && let Some(done) = self.in_flight[index].take()
        {
            if done.applied {
                let mut unit_tags = if done.applied_units.is_empty() {
                    done.units
                } else {
                    done.applied_units
                };
                unit_tags.sort_unstable();
                unit_tags.dedup();
                let executed = proto::ExecutedAction {
                    action_id: done.action.action_id,
                    game_loop,
                    action: Some(done.action),
                    unit_tags,
                    sequence: 0,
                    ..Default::default()
                };
                if let Some(entry) = done.track_index.and_then(|index| self.track.get_mut(index)) {
                    entry.executed.push(executed.encode_to_vec());
                }
                self.executed.push(executed);
            }
            if self.in_flight.iter().all(Option::is_none) {
                self.in_flight.clear();
            }
        }
    }

    /// What happened since the last observation, once.
    pub(crate) fn take_report(&mut self) -> (Vec<proto::ExecutedAction>, Vec<proto::ActionError>) {
        (
            std::mem::take(&mut self.executed),
            std::mem::take(&mut self.errors),
        )
    }
}

/// The command row an action is, for `ActionError.command`; 0 for the
/// actions that are not orders.
fn order_row(action: &proto::Action) -> u32 {
    match &action.action {
        Some(proto::action::Action::Order(order)) => order.command,
        Some(proto::action::Action::UnitCommand(command)) => command.command,
        _ => 0,
    }
}

/// Whether the receiver's `dispatched` command is the ledger's `sent` one.
///
/// A unit's order is matched by house, frame, kind and unit, not by its
/// payload: the game rewrites a group Move's or attack-move's destination
/// cell per member before the receiver runs it (the formation spread,
/// `0x0064CDA0`). Commands that name no single unit must be the same.
fn same_command(sent: &CommandEnvelope, dispatched: &CommandEnvelope) -> bool {
    if sent.owner != dispatched.owner || sent.execute_tick != dispatched.execute_tick {
        return false;
    }
    match command_unit(&sent.payload) {
        Some(unit) => {
            std::mem::discriminant(&sent.payload) == std::mem::discriminant(&dispatched.payload)
                && command_unit(&dispatched.payload) == Some(unit)
        }
        None => sent.payload == dispatched.payload,
    }
}

#[cfg(test)]
mod tests {
    use vera20k_core::sim::command::{Command, CommandEnvelope};
    use vera20k_core::sim::intern::InternedId;

    use super::{ActionLedger, CheckedAction};
    use crate::proto;

    fn move_to(entity_id: u64, target_rx: u16) -> Command {
        Command::Move {
            entity_id,
            target_rx,
            target_ry: 40,
        }
    }

    #[test]
    fn a_commandless_no_op_selection_seals_without_an_error() {
        let house = InternedId::from_index(3);
        let mut ledger = ActionLedger::default();
        ledger.stage(
            vec![CheckedAction {
                action: proto::Action {
                    action_id: 9,
                    camera_revision: 0,
                    action: Some(proto::action::Action::Selection(proto::ActionSelection {
                        kind: proto::action_selection::Kind::Next as i32,
                        ..Default::default()
                    })),
                },
                units: Vec::new(),
                commands: Vec::new(),
                no_commands_ok: true,
                selection_command: None,
            }],
            0,
            false,
        );
        assert!(ledger.seal(house, 9, 0, 1).is_empty());
        ledger.after_frame(9);
        let (executed, errors) = ledger.take_report();
        assert!(errors.is_empty(), "a navigation no-op reports no refusal");
        assert!(executed.is_empty());
    }

    /// The step seals in issue order across actions and interface
    /// commands: a ferry route's Move staged before an admitted Stop goes out
    /// before it, and an interface command staged after it follows it.
    #[test]
    fn interface_commands_seal_in_issue_order_with_the_actions() {
        let house = InternedId::from_index(3);
        let mut ledger = ActionLedger::default();
        ledger.stage_interface_command(move_to(11, 40));
        ledger.stage(
            vec![CheckedAction {
                action: proto::Action {
                    action_id: 5,
                    camera_revision: 0,
                    action: None,
                },
                units: vec![11],
                commands: vec![Command::Stop { entity_id: 11 }],
                no_commands_ok: false,
                selection_command: None,
            }],
            0,
            false,
        );
        ledger.stage_interface_command(move_to(12, 41));
        assert_eq!(ledger.staged_command_count(), 3);
        let sent: Vec<Command> = ledger
            .seal(house, 9, 0, 1)
            .into_iter()
            .map(|envelope| envelope.payload)
            .collect();
        assert_eq!(
            sent,
            vec![
                move_to(11, 40),
                Command::Stop { entity_id: 11 },
                move_to(12, 41)
            ]
        );
    }

    #[test]
    fn a_group_move_the_game_spreads_is_reported_executed_for_every_member() {
        let house = InternedId::from_index(3);
        let mut ledger = ActionLedger::default();
        ledger.stage(
            vec![CheckedAction {
                action: proto::Action {
                    action_id: 5,
                    camera_revision: 0,
                    action: None,
                },
                units: vec![11, 12],
                commands: vec![move_to(11, 40), move_to(12, 40)],
                no_commands_ok: false,
                selection_command: None,
            }],
            0,
            false,
        );
        let sent = ledger.seal(house, 9, 0, 1);
        assert_eq!(sent.len(), 2);
        // The formation spread gives the second member a cell of its own
        // before the receiver runs it.
        let spread = CommandEnvelope::new(house, 9, move_to(12, 41));
        ledger.outcome(&sent[0], true, Ok(()), 9);
        ledger.outcome(&spread, true, Ok(()), 9);
        ledger.after_frame(9);
        let (executed, errors) = ledger.take_report();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(executed.len(), 1);
        assert_eq!(executed[0].unit_tags, vec![11, 12]);
    }

    #[test]
    fn smart_click_without_commands_is_reported_once_without_an_error() {
        let house = InternedId::from_index(3);
        let mut ledger = ActionLedger::default();
        ledger.stage(
            vec![CheckedAction {
                action: proto::Action {
                    action_id: 7,
                    camera_revision: 0,
                    action: Some(proto::action::Action::Smart(proto::ActionSmart::default())),
                },
                units: vec![11],
                commands: Vec::new(),
                no_commands_ok: false,
                selection_command: None,
            }],
            0,
            true,
        );
        assert!(ledger.seal(house, 9, 0, 1).is_empty());
        ledger.after_frame(8);
        assert!(ledger.take_report().0.is_empty());
        ledger.after_frame(9);
        let (executed, errors) = ledger.take_report();
        assert!(errors.is_empty());
        assert_eq!(executed.len(), 1);
        assert_eq!(executed[0].action_id, 7);
        assert_eq!(executed[0].game_loop, 9);
        assert!(executed[0].unit_tags.is_empty());
    }

    /// A refused `unit_command` reports its command-table row, as a refused
    /// raw order does.
    #[test]
    fn a_refused_unit_command_reports_its_row() {
        let house = InternedId::from_index(3);
        let mut ledger = ActionLedger::default();
        ledger.stage(
            vec![CheckedAction {
                action: proto::Action {
                    action_id: 4,
                    camera_revision: 0,
                    action: Some(proto::action::Action::UnitCommand(
                        proto::ActionUnitCommand {
                            command: 3,
                            ..Default::default()
                        },
                    )),
                },
                units: vec![11],
                commands: vec![Command::Attack {
                    attacker_id: 11,
                    target_id: 20,
                }],
                no_commands_ok: false,
                selection_command: None,
            }],
            0,
            false,
        );
        let sent = ledger.seal(house, 9, 0, 1);
        ledger.outcome(
            &sent[0],
            true,
            Err(vera20k_core::sim::command::CommandRefusal::Gone),
            9,
        );
        ledger.after_frame(9);
        let (_, errors) = ledger.take_report();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].command, 3, "the refusal names row 3, Attack");
    }
}
