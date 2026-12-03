//! A replay's raw labels (RFC 0002 section 17): the commands a house's
//! player sent, as the order table's rows, for the frame they execute.
//!
//! A replay holds each command as the game admitted it: an API seat's as a
//! semantic command, a windowed game player's as the native record the
//! network carries, whose house and execution frame are in its header. A
//! record is read the way the command step reads it
//! (`Simulation::decode_native_command_record`), then a command reads as its
//! row the way the order table's `Commanded` event reads it
//! (`Simulation::command_label`). The consecutive commands of one
//! house with the same row, target and value are one label with every unit
//! they name, as a player's click sends one command per unit. What a replay
//! does not keep (RFC 0002 section 17, "What a replay's commands are") stays
//! lost: a command no row expresses, and `SuspendProduction`, which keeps the
//! production category and not the cameo clicked, are labels that name the
//! command instead of an action.
//!
//! A mobile PLACE record is the sidebar's own: the local player's strip
//! sends it when a unit is ready (`StripClass::AI @ 0x006A8DC6`, mobile
//! completion `0x006A8EB8`, `production_queue::publish_production_changes`),
//! not the player. It is no label. An API seat's `TakeProduct` is a semantic
//! command and stays one.

use vera20k_core::headless_scenario::HeadlessScenario;
use vera20k_core::rules::ruleset::RuleSet;
use vera20k_core::sim::combat::TargetKind;
use vera20k_core::sim::command::{Command, CommandEnvelope};
use vera20k_core::sim::ext_modules::CommandLabel;
use vera20k_core::sim::intern::InternedId;

use super::act::{TargetSpec, ValueSpec, row_spec};
use crate::proto;

/// The labels of the admitted `commands` that `houses` sent, each with the
/// frame it executes, in admission order. Read before the frame that admits
/// them runs, while the objects they name stand.
pub(crate) fn labels(
    scenario: &HeadlessScenario,
    houses: &[InternedId],
    commands: &[CommandEnvelope],
) -> Vec<proto::ExecutedAction> {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let mut labels: Vec<proto::ExecutedAction> = Vec::new();
    // The house, frame and order of the last label, which a next command of
    // the same click joins.
    let mut last: Option<(InternedId, u64, proto::ActionRawOrder)> = None;
    for admitted in commands {
        // A native record's envelope names no house: its header does.
        let decoded;
        let from_record = matches!(admitted.payload, Command::SynchronizedRecord { .. });
        let command = match &admitted.payload {
            Command::SynchronizedRecord { record } => {
                let frame = u64::try_from(record.frame_stamp()).unwrap_or(0);
                match sim.decode_native_command_record(record, frame) {
                    Some(envelope) => {
                        decoded = envelope;
                        &decoded
                    }
                    // A sender that is no house's player.
                    None => continue,
                }
            }
            _ => admitted,
        };
        if !houses.contains(&command.owner) {
            continue;
        }
        let game_loop = command.execute_tick;
        let player_id = sim
            .houses()
            .index_of(command.owner)
            .and_then(|index| u32::try_from(index).ok());
        let label = |action: Option<proto::action::Action>, units: Vec<u64>, why: String| {
            proto::ExecutedAction {
                game_loop,
                action: action.map(|action| proto::Action {
                    action_id: 0,
                    camera_revision: 0,
                    action: Some(action),
                }),
                unit_tags: units,
                unrepresentable: why,
                player_id,
                ..Default::default()
            }
        };
        let house_action = match command.payload {
            Command::Cheer => Some(proto::action::Action::Cheer(proto::ActionCheer {})),
            Command::Destruct => Some(proto::action::Action::Resign(proto::ActionResign {})),
            Command::Ally { house_index } => u32::try_from(house_index).ok().map(|player_id| {
                proto::action::Action::Diplomacy(proto::ActionDiplomacy { player_id })
            }),
            _ => None,
        };
        if let Some(action) = house_action {
            last = None;
            labels.push(label(Some(action), Vec::new(), String::new()));
            continue;
        }
        // Row 4 is an attack-move to a cell (`order_commands`: no target, the
        // cell as destination). A force-attack-move at a target, or to an
        // object, is another command the row cannot send.
        if let Command::AttackMove {
            ref target,
            ref destination,
            ..
        } = command.payload
            && !(target.is_none() && matches!(destination, Some(TargetKind::Cell(..))))
        {
            last = None;
            labels.push(label(
                None,
                Vec::new(),
                "AttackMove: a target or destination row 4 does not send".to_owned(),
            ));
            continue;
        }
        let command_label = sim.command_label(rules, &command.payload);
        // The strip's mobile PLACE (row 27) from a record: the sidebar's.
        if from_record
            && command_label
                .as_ref()
                .is_some_and(|label| label.number == 27)
        {
            continue;
        }
        let order = command_label
            .ok_or_else(|| command_name(&command.payload))
            .and_then(|command_label| {
                raw_order(rules, &command_label)
                    .map(|order| (order, command_label.actors))
                    .map_err(|why| format!("{}: {why}", command_name(&command.payload)))
            });
        match order {
            Ok((order, actors)) => {
                let mut clicked = order.clone();
                clicked.unit_tags.clear();
                if let Some(previous) = labels.last_mut()
                    && last.as_ref() == Some(&(command.owner, game_loop, clicked.clone()))
                    && !actors.is_empty()
                {
                    previous.unit_tags.extend(&actors);
                    if let Some(proto::action::Action::Order(order)) = previous
                        .action
                        .as_mut()
                        .and_then(|action| action.action.as_mut())
                    {
                        order.unit_tags.extend(&actors);
                    }
                    continue;
                }
                last = Some((command.owner, game_loop, clicked));
                labels.push(label(
                    Some(proto::action::Action::Order(order)),
                    actors,
                    String::new(),
                ));
            }
            Err(why) => {
                last = None;
                labels.push(label(None, Vec::new(), why));
            }
        }
    }
    labels
}

/// The command's variant name, as the label of one no row expresses.
fn command_name(command: &Command) -> String {
    let text = format!("{command:?}");
    let end = text
        .find(|character: char| !character.is_ascii_alphanumeric() && character != '_')
        .unwrap_or(text.len());
    text[..end].to_owned()
}

/// `label` as the order table row the API sends; `Err` says what of the
/// row the command does not keep.
fn raw_order(rules: &RuleSet, label: &CommandLabel) -> Result<proto::ActionRawOrder, &'static str> {
    use proto::action_raw_order::{Target, Value};
    let row = u32::try_from(label.number).map_err(|_| "no row")?;
    let (target_spec, value_spec, takes_units) =
        row_spec(row).ok_or("a row the API does not send")?;
    let cell = || {
        label.cell.map(|(x, y)| {
            Target::Cell(proto::CellPoint {
                x: u32::from(x),
                y: u32::from(y),
            })
        })
    };
    let object = || (label.object != 0).then_some(Target::UnitTag(label.object));
    let target = match target_spec {
        TargetSpec::None => None,
        TargetSpec::Cell => Some(cell().ok_or("no cell")?),
        TargetSpec::Object => Some(object().ok_or("no object")?),
        TargetSpec::Any => object().or_else(cell),
    };
    let index = usize::try_from(label.type_index).ok();
    let value = match value_spec {
        ValueSpec::None => None,
        // `SuspendProduction` keeps the category, never the cameo's type.
        ValueSpec::Techno if row == 10 => return Err("it keeps the category, not the type"),
        ValueSpec::Techno | ValueSpec::Building => {
            let object = index
                .and_then(|index| rules.all_objects().nth(index))
                .ok_or("no type")?;
            Some(Value::Type(object.id.clone()))
        }
        ValueSpec::SuperWeapon => {
            let name = index
                .and_then(|index| rules.super_weapon_order.get(index))
                .ok_or("no superweapon")?;
            Some(Value::Type(name.clone()))
        }
        ValueSpec::FactoryKind | ValueSpec::ProducerKind | ValueSpec::Switch => Some(
            Value::FactoryKind(u32::from(label.value.ok_or("no value")?)),
        ),
    };
    Ok(proto::ActionRawOrder {
        command: row,
        target,
        value,
        unit_tags: if takes_units {
            label.actors.clone()
        } else {
            Vec::new()
        },
    })
}
