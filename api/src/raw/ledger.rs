//! What became of a seat's actions (RFC 0002 sections 5 and 9): staged until
//! the seat's next step seals them, then in flight until the game's command
//! receiver has executed every command they became, then reported once in
//! the next observation.
//!
//! The receiver's verdict comes from the frame itself
//! (`FrameEffects::with_command_outcome`, E4): this ledger matches each
//! dispatched command to the action it came from and keeps nothing else.

use vera20k_core::sim::command::{ArchiveRecord, Command, CommandEnvelope, CommandRefusal};
use vera20k_core::sim::intern::InternedId;

use super::act::{CheckedAction, command_unit, refusal_code};
use crate::proto;

/// One sealed action whose commands are not all executed yet.
struct InFlight {
    action: proto::Action,
    /// The seat's objects the order named, as checked at issue.
    units: Vec<u64>,
    /// Commands still waiting for the receiver.
    pending: usize,
    /// The objects of the commands the receiver applied.
    applied_units: Vec<u64>,
    applied: bool,
}

/// One command sent to the game, waiting for its verdict.
struct SentCommand {
    envelope: CommandEnvelope,
    action: usize,
}

#[derive(Default)]
pub(crate) struct ActionLedger {
    staged: Vec<CheckedAction>,
    in_flight: Vec<Option<InFlight>>,
    sent: Vec<SentCommand>,
    executed: Vec<proto::ExecutedAction>,
    errors: Vec<proto::ActionError>,
}

impl ActionLedger {
    /// Keep a batch checked at issue until the seat's next step.
    pub(crate) fn stage(&mut self, actions: Vec<CheckedAction>) {
        self.staged.extend(actions);
    }

    /// Seal the staged actions for `execute_tick`: the commands to pass to the
    /// frame, owned by the seat's house, in the order the actions were sent.
    pub(crate) fn seal(&mut self, house: InternedId, execute_tick: u64) -> Vec<CommandEnvelope> {
        let mut envelopes = Vec::new();
        for checked in self.staged.drain(..) {
            // Every admitted action is at least one command (`check_actions`
            // refuses the rest); one that is not would never resolve, so it is
            // reported now rather than kept in flight for ever.
            if checked.commands.is_empty() {
                self.errors.push(proto::ActionError {
                    action_id: checked.action.action_id,
                    game_loop: execute_tick,
                    result: proto::ActionResultCode::ActionResultOther as i32,
                    unit_tag: None,
                    command: order_row(&checked.action),
                    // Numbered by `Reports` when the frame's reports are kept.
                    sequence: 0,
                });
                continue;
            }
            let index = self.in_flight.len();
            self.in_flight.push(Some(InFlight {
                action: checked.action,
                units: checked.units,
                pending: checked.commands.len(),
                applied_units: Vec::new(),
                applied: false,
            }));
            for command in checked.commands {
                let envelope = CommandEnvelope::new(house, execute_tick, command);
                envelopes.push(envelope.clone());
                self.sent.push(SentCommand {
                    envelope,
                    action: index,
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
        let Some(Some(action)) = self.in_flight.get_mut(sent.action) else {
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
                self.errors.push(proto::ActionError {
                    action_id: action.action.action_id,
                    game_loop,
                    result: result as i32,
                    unit_tag: unit,
                    command: order_row(&action.action),
                    sequence: 0,
                });
            }
        }
        action.pending = action.pending.saturating_sub(1);
        if action.pending == 0
            && let Some(done) = self.in_flight[sent.action].take()
        {
            if done.applied {
                let mut unit_tags = if done.applied_units.is_empty() {
                    done.units
                } else {
                    done.applied_units
                };
                unit_tags.sort_unstable();
                unit_tags.dedup();
                self.executed.push(proto::ExecutedAction {
                    action_id: done.action.action_id,
                    game_loop,
                    action: Some(done.action),
                    unit_tags,
                    sequence: 0,
                });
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
        _ => 0,
    }
}

/// Whether the receiver's `dispatched` command is the ledger's `sent` one.
///
/// A unit's order is matched by house, frame, kind and unit, not by its
/// payload: the game rewrites a group Move's or attack-move's destination
/// cell per member before the receiver runs it (the formation spread,
/// `0x0064CDA0`). A rally point or a building's archived object goes to the
/// receiver as each producer's native ARCHIVE record (`ArchiveRecord`, the
/// event constructor's writes at `0x004C67AC..0x004C67D4`) under the record's
/// own header: matched by frame and producer, the first record answering for
/// the order. Commands that name no single unit must be the same.
fn same_command(sent: &CommandEnvelope, dispatched: &CommandEnvelope) -> bool {
    if sent.execute_tick != dispatched.execute_tick {
        return false;
    }
    if let Command::SynchronizedRecord { record } = &dispatched.payload {
        let Some(producer) =
            ArchiveRecord::decode(record).and_then(|archive| u64::try_from(archive.entity_id).ok())
        else {
            return false;
        };
        return match &sent.payload {
            Command::SetRally { producer_ids, .. } => producer_ids.contains(&producer),
            Command::ArchiveObject { entity_id, .. } => *entity_id == producer,
            _ => false,
        };
    }
    if sent.owner != dispatched.owner {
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
    use vera20k_core::sim::command::{
        ARCHIVE_OPCODE, ArchiveRecord, Command, CommandEnvelope, CommandRecord, MegaMissionTarget,
    };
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
    fn a_group_move_the_game_spreads_is_reported_executed_for_every_member() {
        let house = InternedId::from_index(3);
        let mut ledger = ActionLedger::default();
        ledger.stage(vec![CheckedAction {
            action: proto::Action {
                action_id: 5,
                action: None,
            },
            units: vec![11, 12],
            commands: vec![move_to(11, 40), move_to(12, 40)],
        }]);
        let sent = ledger.seal(house, 9);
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
    fn a_rally_point_dispatched_as_its_producers_archive_record_is_reported_executed() {
        let house = InternedId::from_index(3);
        let mut ledger = ActionLedger::default();
        ledger.stage(vec![CheckedAction {
            action: proto::Action {
                action_id: 7,
                action: None,
            },
            units: vec![21],
            commands: vec![Command::SetRally {
                rx: 40,
                ry: 41,
                producer_ids: vec![21],
            }],
        }]);
        ledger.seal(house, 9);
        // Admission turns the order into the producer's ARCHIVE record, whose
        // envelope carries no house of its own.
        let mut record = CommandRecord::encode(ARCHIVE_OPCODE, 0, 9, &[]).unwrap();
        ArchiveRecord {
            house_id: 0,
            frame: 9,
            entity_id: 21,
            target: MegaMissionTarget::Cell { x: 40, y: 41 },
        }
        .write_into(&mut record)
        .unwrap();
        ledger.outcome(&CommandEnvelope::synchronized(record, 9), true, Ok(()), 9);
        ledger.after_frame(9);
        let (executed, errors) = ledger.take_report();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(executed.len(), 1);
        assert_eq!(executed[0].action_id, 7);
    }
}
