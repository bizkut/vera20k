//! Seat-facing attack and repair click decisions.

use crate::map::entities::EntityCategory;
use crate::sim::combat::TargetKind;
use crate::sim::command::Command;
use crate::sim::intern::InternedId;
use crate::sim::seat_cursor::{HoverTargetKind, HoverTargetKindWithId, OrderMode};
use crate::sim::seat_interface::{
    AttackAction, AttackDispatch, HealerAction, InfantryAttackAction, OrderModifier,
    armed_action_with, attack_action_with, attack_support_command, context_actor_viewer,
    cursor_owner, entity_can_attack_move, guard_area_admitted, healer_object_action_with,
    infantry_attack_action_with, ivan_cannot_bomb, move_click_command, object_click_payload_with,
    object_guard_command, object_move_destination_with,
};
use crate::sim::world::ControlProjection;
/// Unit73FD7C's post-processing precedes the generic friendly selection and
/// Ctrl attack paths. Selection/keyboard and mission promotion stay with their
/// existing owners. Shift and one selected object's self action precede
/// the native repair arm. Saved caller/output controls: bunker_attack_action
/// repair_rows; Unit738890 converts Repair29 to the ordinary Attack mission.
/// The self gate and DetermineAction read `current_objects`, the whole
/// selection; only `receivers` (`click_order_receivers`) get orders.
pub fn unit_repair_branch_orders(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    current_objects: &[u64],
    receivers: &[u64],
    target: &HoverTargetKindWithId,
    issuing_house: InternedId,
    modifier: OrderModifier,
    order_mode: OrderMode,
    force_move_key: bool,
) -> AttackDispatch {
    use crate::sim::world::{InfantryHealAction, UnitRepairAction};
    let mut output = AttackDispatch {
        receivers: Default::default(),
        commands: Vec::new(),
        consumed: false,
        select_fallback: false,
        selects: false,
    };
    if modifier == OrderModifier::Shift
        || current_objects == [target.stable_id]
        || target.kind == HoverTargetKind::HiddenEnemy
    {
        return output;
    }
    let friendly = matches!(
        target.kind,
        HoverTargetKind::FriendlyUnit | HoverTargetKind::FriendlyStructure
    );
    let heal_action = |id| {
        healer_object_action_with(
            sim,
            control,
            current_objects,
            rules,
            id,
            target.stable_id,
            issuing_house,
            modifier,
            force_move_key,
        )
    };
    let owner_action =
        cursor_owner(sim, rules, current_objects, target.stable_id).and_then(heal_action);
    // An Infantryman's Select ends its What_Action (`0x0051E78B`), where a
    // Unit's goes on to its building arm (`0x00740122`), so the release
    // selects.
    if owner_action == Some(HealerAction::Infantry(InfantryHealAction::Select)) {
        output.selects = true;
        return output;
    }
    // DetermineAction's one chosen object owns a normal friendly click. A
    // repair-capable member must not turn the whole group's Select into Repair.
    if friendly
        && matches!(modifier, OrderModifier::Normal | OrderModifier::AttackMove)
        && !matches!(
            owner_action,
            Some(
                HealerAction::Unit(UnitRepairAction::Repair)
                    | HealerAction::Infantry(InfantryHealAction::Heal { .. })
            )
        )
    {
        return output;
    }
    for &id in receivers {
        let Some(action) = heal_action(id) else {
            continue;
        };
        output.receivers.insert(id);
        let payload = match action {
            HealerAction::Unit(UnitRepairAction::Select)
            | HealerAction::Infantry(InfantryHealAction::Select) => {
                output.select_fallback = true;
                continue;
            }
            HealerAction::Infantry(InfantryHealAction::AttackSupport) => {
                output.consumed = true;
                let Some(command) = attack_support_command(sim, rules, id) else {
                    continue;
                };
                command
            }
            // Infantry ClickedAction (`0x0051F190`) sends Heal as Attack.
            HealerAction::Unit(UnitRepairAction::Repair)
            | HealerAction::Infantry(InfantryHealAction::Heal { .. }) => {
                output.consumed = true;
                // Repair29 replaced Ctrl+Alt's base action before the mission
                // producer; it sends Attack1, not a Guard.
                let Some(command) = object_click_payload_with(
                    sim,
                    control,
                    rules,
                    order_mode,
                    id,
                    target.stable_id,
                ) else {
                    continue;
                };
                command
            }
            HealerAction::Unit(UnitRepairAction::Move) => {
                output.consumed = true;
                let Some(destination) = object_move_destination_with(
                    sim,
                    control,
                    rules,
                    issuing_house,
                    id,
                    target.stable_id,
                    crate::sim::world::MoveAction::NoMove,
                    force_move_key,
                ) else {
                    continue;
                };
                move_click_command(sim, rules, order_mode, id, destination)
            }
        };
        output.commands.push(payload);
    }
    output
}

pub fn attack_branch_orders(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    current_objects: &[u64],
    selected_ids: &[u64],
    attack_target: TargetKind,
    force_fire: bool,
    order_mode: OrderMode,
    overlay_registry: &crate::rules::overlay_types::OverlayTypeRegistry,
) -> AttackDispatch {
    let mut consumed_attack_action = false;
    let mut queued = Vec::new();
    let mut attack_receivers = std::collections::BTreeSet::new();
    let mut select_fallback = false;
    // Over a Terrain object every receiver answers its own What_Action on
    // the object, armed or not: there is no other object route to take.
    let terrain =
        matches!(attack_target, TargetKind::Entity(id) if sim.terrain_objects().get(id).is_some());
    for &id in selected_ids {
        let is_structure = sim
            .entities()
            .get(id)
            .is_some_and(|entity| entity.category() == EntityCategory::Structure);
        if !(force_fire || is_structure || terrain) {
            continue;
        }
        let action = if terrain {
            Some(attack_action_with(
                sim,
                control,
                current_objects,
                rules,
                id,
                &attack_target,
                force_fire,
                Some(overlay_registry),
            ))
        } else {
            armed_action_with(
                sim,
                control,
                current_objects,
                rules,
                id,
                &attack_target,
                force_fire,
                Some(overlay_registry),
            )
        };
        let Some(action) = action else {
            continue;
        };
        if action == AttackAction::Rally {
            continue;
        }
        // NoIvanBomb (`0x0051EB24`) is only reached from an Attack answer
        // (`0x0051EA6F`, `0x0051EB33`); it orders nothing.
        if action == AttackAction::Attack
            && let TargetKind::Entity(target_id) = attack_target
            && ivan_cannot_bomb(sim, rules, id, target_id)
        {
            attack_receivers.insert(id);
            consumed_attack_action = true;
            continue;
        }
        if action == AttackAction::None && matches!(attack_target, TargetKind::Cell(..)) {
            // Rejection of the attack rung still reaches Techno's Cell
            // movement tail700AB7..700C08. Leave this receiver to the
            // existing cell-move/harvest path below, including under Ctrl.
            continue;
        }
        attack_receivers.insert(id);
        // Unit 0x738890, Infantry 0x51F190 and Aircraft 0x417BD0
        // ClickedAction_Object hand an object click's 1 or 2 to Foot
        // 0x4D74E0, which moves near the object, as the unforced click does
        // (`object_attack_click_command`).
        if let Some(move_action) = match action {
            AttackAction::NoMove => Some(crate::sim::world::MoveAction::NoMove),
            AttackAction::Move => Some(crate::sim::world::MoveAction::Move),
            _ => None,
        } && !is_structure
            && let TargetKind::Entity(target_id) = attack_target
        {
            consumed_attack_action = true;
            queued.extend(move_near_object(
                sim,
                control,
                rules,
                order_mode,
                id,
                target_id,
                move_action,
            ));
            continue;
        }
        match action {
            // A healer infantryman's AttackSupport over a Terrain object.
            AttackAction::AttackSupport if matches!(attack_target, TargetKind::Entity(_)) => {
                consumed_attack_action = true;
                queued.extend(attack_support_command(sim, rules, id));
            }
            AttackAction::None
            | AttackAction::NoMove
            | AttackAction::Move
            | AttackAction::AttackSupport => consumed_attack_action = true,
            AttackAction::Rally => unreachable!("rally remains with its existing receiver"),
            AttackAction::Select => select_fallback = true,
            AttackAction::GuardArea => {
                consumed_attack_action = true;
                // gamemd.exe FootClass::ClickedAction_Cell 0x004D7E35..0x004D7E8B:
                // an armed Infantry's admitted GuardArea sends mission 11 with
                // the clicked Cell as target and no destination. ClickedMission
                // 0x006FFC09..0x006FFC23 only promotes Move/Attack, not AreaGuard.
                if matches!(attack_target, TargetKind::Cell(..))
                    && guard_area_admitted(sim, control, rules, id, None)
                {
                    queued.push(Command::Guard {
                        entity_id: id,
                        target: Some(attack_target),
                    });
                } else if let TargetKind::Entity(target_id) = attack_target {
                    // A healer infantryman over itself (`0x0051E748`).
                    queued.extend(object_guard_command(sim, control, rules, id, target_id));
                }
            }
            AttackAction::Attack => {
                consumed_attack_action = true;
                let payload = match attack_target {
                    // Under the attack-move chord or mode ClickedMission
                    // promotes this Attack whatever its target
                    // (`0x006FFC09..0x006FFC1E`): an attack-move with the
                    // Cell as its target and no destination, the tokens Foot
                    // ClickedAction_Cell sends (`0x004D80E9..0x004D80FF`).
                    TargetKind::Cell(target_rx, target_ry)
                        if order_mode == OrderMode::AttackMove
                            && entity_can_attack_move(sim, Some(rules), id) =>
                    {
                        Command::AttackMove {
                            entity_id: id,
                            target: Some(TargetKind::Cell(target_rx, target_ry)),
                            destination: None,
                        }
                    }
                    TargetKind::Cell(target_rx, target_ry) => Command::ForceAttackCell {
                        attacker_id: id,
                        target_rx,
                        target_ry,
                    },
                    TargetKind::Entity(target_id) => {
                        match infantry_attack_action_with(sim, control, rules, id, target_id) {
                            Some(InfantryAttackAction::NoMove) => {
                                let Some(command) = move_near_object(
                                    sim,
                                    control,
                                    rules,
                                    order_mode,
                                    id,
                                    target_id,
                                    crate::sim::world::MoveAction::NoMove,
                                ) else {
                                    continue;
                                };
                                command
                            }
                            Some(InfantryAttackAction::Infiltrate) => Command::CaptureBuilding {
                                engineer_id: id,
                                target_building_id: target_id,
                            },
                            Some(InfantryAttackAction::Sabotage) => Command::PlantC4 {
                                attacker_id: id,
                                target_building_id: target_id,
                            },
                            Some(InfantryAttackAction::Select) => {
                                select_fallback = true;
                                continue;
                            }
                            _ => {
                                let Some(command) = object_click_payload_with(
                                    sim, control, rules, order_mode, id, target_id,
                                ) else {
                                    continue;
                                };
                                command
                            }
                        }
                    }
                };
                queued.push(payload);
            }
        }
    }
    AttackDispatch {
        receivers: attack_receivers,
        commands: queued,
        consumed: consumed_attack_action,
        select_fallback,
        selects: false,
    }
}

/// Foot `0x004D74E0` case 1 or 2 (`action`) for a forced object click: a
/// Move near the object.
fn move_near_object(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    order_mode: OrderMode,
    id: u64,
    target_id: u64,
    action: crate::sim::world::MoveAction,
) -> Option<Command> {
    let viewer = if control.is_named_seat() {
        control.local_command_house()
    } else {
        context_actor_viewer(sim, sim.entities().get(id)?.owner())
    }?;
    let destination =
        object_move_destination_with(sim, control, rules, viewer, id, target_id, action, false)?;
    Some(move_click_command(sim, rules, order_mode, id, destination))
}
