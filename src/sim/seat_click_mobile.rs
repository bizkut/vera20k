//! Mobile-receiver portion of tactical click resolution.

use crate::rules::overlay_types::OverlayTypeRegistry;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::TargetKind;
use crate::sim::command::Command;
use crate::sim::intern::InternedId;
use crate::sim::seat_click::{ClickResolution, LeftRelease};
use crate::sim::seat_cursor::{HoverObject, HoverTargetKind, OrderMode};
use crate::sim::seat_formation::{FormationLocks, locked_move_cells};
use crate::sim::seat_interface::*;
use crate::sim::world::{ControlProjection, Simulation};

/// Resolve the mobile receiver loop after the shared click prefixes. The pick
/// and cell have already been admitted for the seat, and `queued` contains the
/// commands emitted by those prefixes in their original order.
#[allow(clippy::too_many_arguments)]
pub fn resolve_mobile_click(
    sim: &Simulation,
    control: &ControlProjection<'_>,
    rules: &RuleSet,
    overlay_registry: &OverlayTypeRegistry,
    current_objects: &[u64],
    selected_ids: &[u64],
    mut selected_units: Vec<u64>,
    owner_id: InternedId,
    hover_object: Option<HoverObject>,
    cell: (u16, u16),
    modifier: OrderModifier,
    key_modifier: OrderModifier,
    order_mode: OrderMode,
    force_move_key: bool,
    force_fire_key: bool,
    planning: bool,
    formation_locks: Option<&FormationLocks>,
    select_friendly_clicks: bool,
    _cell_visible: bool,
    full_visibility: bool,
    mut consumed_attack_action: bool,
    mut queued: Vec<Command>,
    speaker: Option<u64>,
    rally_announce: bool,
) -> ClickResolution {
    macro_rules! finish {
        ($speaker:expr, $planning_cell:expr) => {
            return ClickResolution {
                release: LeftRelease::Dispatch,
                commands: queued,
                pick: false,
                speaker: $speaker,
                rally_announce,
                planning_cell: $planning_cell,
                consumed_attack_action: false,
            }
        };
    }
    macro_rules! no_dispatch {
        ($release:expr, $pick:expr) => {
            return ClickResolution {
                release: $release,
                commands: Vec::new(),
                pick: $pick,
                speaker: None,
                rally_announce: false,
                planning_cell: None,
                consumed_attack_action: false,
            }
        };
    }
    let hover = hover_object.and_then(HoverObject::techno);
    let hover_terrain = match hover_object {
        Some(HoverObject::Terrain(id)) => Some(id),
        _ => None,
    };
    let shift_click = modifier == OrderModifier::Shift;
    let force_fire = modifier == OrderModifier::ForceFire;
    // The object receiver 4D74E0 reads the force-move key itself
    // (`0x004D79EC..0x004D7A14`), whatever chord it is part of.
    let force_move = modifier == OrderModifier::ForceMove
        || (modifier == OrderModifier::AttackMove && force_move_key);
    let context_actions_enabled = matches!(
        modifier,
        OrderModifier::Normal | OrderModifier::Shift | OrderModifier::AttackMove
    );
    // The late infiltration batch consumes its receivers before entry and C4.
    let mut consumed_building_action = false;
    if context_actions_enabled && let Some(target) = hover.as_ref() {
        if let Some(orders) = infiltrator_capture_orders_with(
            sim,
            control,
            current_objects,
            rules,
            Some(overlay_registry),
            &mut selected_units,
            target,
            key_modifier,
            force_move_key,
        ) {
            consumed_building_action = true;
            queued.extend(orders);
        }
        if consumed_building_action && selected_units.is_empty() {
            finish!(speaker, None);
        }
    }

    // Passenger rows also take Alt's Move and an unarmed Ctrl tail.
    let mut consumed_entry_action = false;
    if (context_actions_enabled || force_move || force_fire)
        && let Some(target) = hover.as_ref()
        && let Some(orders) = entry_orders_with(
            sim,
            control,
            rules,
            current_objects,
            &mut selected_units,
            target,
            key_modifier,
            force_move_key,
            Some(overlay_registry),
        )
    {
        consumed_building_action = true;
        consumed_entry_action = true;
        queued.extend(orders);
        if selected_units.is_empty() {
            finish!(speaker, None);
        }
    }

    if let Some(target) = hover.as_ref() {
        let orders = garrison_entry_orders_with(
            sim,
            control,
            rules,
            &selected_units,
            target.stable_id,
            key_modifier,
            force_move_key,
        );
        if !orders.is_empty() {
            selected_units.retain(|id| {
                !orders.iter().any(|order| {
                matches!(order, Command::CaptureBuilding { engineer_id, .. } if engineer_id == id)
            })
            });
            queued.extend(orders);
            if !force_move || selected_units.is_empty() {
                finish!(speaker, None);
            }
        }
    }

    // Infantry C4 precedes the later infiltration arm (51E9DA, 51EE54).
    if context_actions_enabled && let Some(target) = hover.as_ref() {
        let start = queued.len();
        for &attacker_id in &selected_units {
            let attacks = infantry_arm_attacks_with(
                sim,
                control,
                current_objects,
                rules,
                attacker_id,
                target.stable_id,
                key_modifier,
                force_move_key,
                Some(overlay_registry),
            );
            if infantry_c4_action_with(sim, control, rules, attacker_id, target, attacks)
                == Some(InfantryC4Action::Sabotage)
            {
                queued.push(Command::PlantC4 {
                    attacker_id,
                    target_building_id: target.stable_id,
                });
            }
        }
        if queued.len() != start {
            finish!(speaker, None);
        }
    }

    let clicked_friendly = hover.as_ref().is_some_and(|target| {
        matches!(
            target.kind,
            HoverTargetKind::FriendlyUnit | HoverTargetKind::FriendlyStructure
        )
    });
    // Infantry's healer self arm 51E748 precedes Detonate and Self.
    if context_actions_enabled
        && let Some(target) = hover.as_ref()
        && let Some(order) =
            lone_self_healer_guard(sim, control, rules, current_objects, target.stable_id)
    {
        queued.extend(order);
        finish!(speaker, None);
    }
    if let Some(target) = hover.as_ref()
        && self_detonates(sim, rules, current_objects, target.stable_id)
        && let Some(record) = sim.encode_detonate_record(target.stable_id)
    {
        queued.push(Command::SynchronizedRecord { record });
        finish!(None, None);
    }
    if context_actions_enabled
        && let Some(cmd) = self_click_command_with(
            sim,
            control,
            rules,
            Some(overlay_registry),
            owner_id,
            current_objects,
            hover.as_ref(),
            planning,
        )
    {
        queued.push(cmd);
        finish!(speaker, None);
    }
    if context_actions_enabled
        && hover.as_ref().is_some_and(|target| {
            self_answers_no_deploy_with(
                sim,
                control,
                rules,
                Some(overlay_registry),
                owner_id,
                current_objects,
                target,
                planning,
            )
        })
    {
        finish!(speaker, None);
    }
    if context_actions_enabled
        && let Some(target) = hover.as_ref()
        && let Some((release, order)) = lone_self_foot_release_with(
            sim,
            control,
            rules,
            owner_id,
            current_objects,
            target.stable_id,
            order_mode,
            force_move_key,
        )
    {
        if release == LeftRelease::Dispatch {
            queued.extend(order);
            finish!(speaker, None);
        }
        no_dispatch!(LeftRelease::Nothing, false);
    }

    // Ares 100254B0 can turn a friendly Ivan's bomb into Grinder entry.
    if clicked_friendly
        && context_actions_enabled
        && !force_move
        && let Some(target) = hover.as_ref()
    {
        let ivans = friendly_ivans_with(
            sim,
            control,
            current_objects,
            rules,
            &selected_units,
            current_objects.len(),
            target.stable_id,
            force_fire_key,
            Some(overlay_registry),
        );
        if cursor_owner(sim, rules, selected_ids, target.stable_id)
            .is_some_and(|best| ivans.iter().any(|&(id, _)| id == best))
        {
            for (id, action) in ivans {
                let order = match action {
                    FriendlyIvanAction::Bomb => Command::Attack {
                        attacker_id: id,
                        target_id: target.stable_id,
                    },
                    FriendlyIvanAction::Grind => {
                        if !sim.local_techno_controllable_with(control, id, rules) {
                            continue;
                        }
                        Command::MegaMission {
                            entity_id: id,
                            mission: crate::sim::mission::MissionType::Eaten,
                            target: None,
                            destination: Some(TargetKind::Entity(target.stable_id)),
                        }
                    }
                };
                queued.push(order);
            }
            finish!(speaker, None);
        }
    }

    let friendly_unit_action = clicked_friendly
        && hover.as_ref().is_some_and(|target| {
            cursor_owner(sim, rules, current_objects, target.stable_id).is_some_and(|id| {
                object_action_answers_friendly(sim, current_objects, id, target.stable_id)
            })
        });
    if select_friendly_clicks
        && clicked_friendly
        && context_actions_enabled
        && (!friendly_unit_action
            || modifier == OrderModifier::Shift
            || consumed_building_action
            || consumed_attack_action)
    {
        if consumed_building_action || consumed_attack_action {
            finish!(speaker, None);
        }
        no_dispatch!(
            if friendly_unit_action {
                LeftRelease::Nothing
            } else {
                LeftRelease::Select
            },
            friendly_unit_action
        );
    }

    // Techno 7001E9 answers Alt Move; Foot 4D74E0 chooses its destination.
    let force_move_object = hover_object
        .and_then(|object| object_key_target(object, hover.as_ref()))
        .filter(|&(object, target)| {
            (force_move || target.is_none())
                && cursor_owner(sim, rules, current_objects, object).is_some_and(|owner| {
                    matches!(
                        object_key_action_with(
                            sim,
                            control,
                            rules,
                            owner,
                            object,
                            target,
                            key_modifier,
                            force_move_key,
                        ),
                        Some(ObjectKeyAction::Move | ObjectKeyAction::NoMove)
                    )
                })
        });
    let force_move_target = force_move_object.map(|(object, _)| object);
    consumed_attack_action |= force_move_target.is_some();
    // When the cursor owner's key rungs refuse the Techno (vt+0xA0,
    // `0x00700191..0x00700217`), its What_Action takes the attack
    // rung (`0x0070021A`), Ctrl still forcing it under Ctrl+Alt, and
    // that answer decides the release, as for a plain click.
    let owner_key_refused = |target_id| {
        cursor_owner(sim, rules, current_objects, target_id).is_some_and(|owner| {
            object_key_action_with(
                sim,
                control,
                rules,
                owner,
                target_id,
                Some(target_id),
                key_modifier,
                force_move_key,
            )
            .is_none()
        })
    };
    // Scroll693271..69328B gives the same picked object to action
    // and release. Re-picking with an empty viewer for Ctrl lost the
    // local shroud and sensor policy; retain the original pick.
    let attack_target = hover
        .as_ref()
        .filter(|target| {
            (!force_move
                && (force_fire
                    || (select_friendly_clicks
                        && friendly_unit_action
                        && matches!(modifier, OrderModifier::Normal | OrderModifier::AttackMove))
                    || modifier == OrderModifier::GuardArea
                    || matches!(
                        target.kind,
                        HoverTargetKind::EnemyUnit | HoverTargetKind::EnemyStructure
                    )))
                || (force_move
                    && key_modifier != OrderModifier::Shift
                    && force_move_object.is_none()
                    && target.kind != HoverTargetKind::HiddenEnemy
                    && owner_key_refused(target.stable_id))
        })
        .map(|target| target.stable_id);
    // BandBox_LeftUp 4ABDD3..4ABE88 decides selection before dispatch.
    if let Some(target_id) = attack_target {
        let release_forced = match modifier {
            OrderModifier::Normal | OrderModifier::AttackMove => Some(false),
            OrderModifier::ForceFire => Some(true),
            OrderModifier::GuardArea => owner_key_refused(target_id).then_some(true),
            OrderModifier::ForceMove => Some(false),
            OrderModifier::Shift => None,
        };
        if !consumed_entry_action && let Some(forced) = release_forced {
            match object_click_release_with(
                sim,
                control,
                rules,
                current_objects,
                selected_ids,
                target_id,
                overlay_registry,
                forced,
            ) {
                LeftRelease::Select => no_dispatch!(LeftRelease::Select, false),
                LeftRelease::Nothing => no_dispatch!(LeftRelease::Nothing, false),
                LeftRelease::Dispatch => {}
            }
        }
        consumed_attack_action = true;
    }
    // Formation lock is VERA's per-receiver ground destination.
    let planning_cell = (attack_target.is_none() && force_move_target.is_none()).then_some(cell);
    let locked_cells = if !planning
        && attack_target.is_none()
        && force_move_target.is_none()
        && force_move_object.is_none()
    {
        formation_locks.and_then(|locks| locked_move_cells(sim, locks, &selected_units, cell))
    } else {
        None
    };
    for stable_id in selected_units {
        let payload = if let Some(target_id) = attack_target {
            let Some(payload) = object_attack_click_command_with(
                sim,
                control,
                current_objects,
                rules,
                overlay_registry,
                owner_id,
                order_mode,
                modifier,
                force_move_key,
                force_fire_key,
                stable_id,
                target_id,
            ) else {
                continue;
            };
            payload
        // A healer's AttackSupport over a Terrain object replaces
        // its Alt or Ctrl+Alt answer (`0x0051E797`).
        } else if let Some(order) = hover_terrain.and_then(|terrain| {
            healer_terrain_key_order(
                sim,
                control,
                rules,
                stable_id,
                terrain,
                key_modifier,
                force_move_key,
            )
        }) {
            order
        } else if let Some((_, Some(target_id))) = force_move_object
            && key_modifier != OrderModifier::Shift
        {
            let Some(payload) = object_attack_click_command_with(
                sim,
                control,
                current_objects,
                rules,
                overlay_registry,
                owner_id,
                order_mode,
                key_modifier,
                force_move_key,
                force_fire_key,
                stable_id,
                target_id,
            ) else {
                continue;
            };
            payload
        } else if modifier == OrderModifier::GuardArea
            && force_move_target.is_none()
            && cell_guard_area_action_with(sim, control, rules, stable_id, Some(owner_id), cell)
        {
            Command::Guard {
                entity_id: stable_id,
                target: Some(TargetKind::Cell(cell.0, cell.1)),
            }
        // The receiver's own Cell action; under Ctrl too once it
        // has no weapon to force-fire (`0x007008C5`).
        } else if force_move_target.is_none()
            && let Some(order) =
                cell_harvest_order(sim, control, rules, owner_id, stable_id, cell, shift_click)
        {
            order
        // Foot4DDDE0's hidden-cell wrapper rewrites a nonzero action
        // except the planning action 0x33 to Move when MoveToShroud and the playfield
        // admit it, otherwise NoMove (4DDE8F..4DDEB0). It does not preserve
        // Attack5.
        // Foot 4DDDE0 takes a forced Cell attack back over shroud.
        } else if force_fire
            && !(!full_visibility
                && sim
                    .foot_cell_shroud_action(owner_id, stable_id, cell, rules)
                    .is_some())
        {
            if let Some(flash) = move_flash_command(
                sim,
                control,
                rules,
                owner_id,
                current_objects,
                stable_id,
                cell,
                shift_click,
            ) {
                queued.push(flash);
            }
            let Some(goal) = ordinary_cell_move_goal_with(
                sim,
                control,
                rules,
                owner_id,
                stable_id,
                cell,
                shift_click,
            ) else {
                continue;
            };
            Command::Move {
                entity_id: stable_id,
                target_rx: goal.0,
                target_ry: goal.1,
            }
        } else {
            if force_move_target.is_none() {
                if let Some(flash) = move_flash_command(
                    sim,
                    control,
                    rules,
                    owner_id,
                    current_objects,
                    stable_id,
                    cell,
                    shift_click,
                ) {
                    queued.push(flash);
                }
            }
            let destination = match force_move_object {
                Some((object, target)) => {
                    let action = match object_key_action_with(
                        sim,
                        control,
                        rules,
                        stable_id,
                        object,
                        target,
                        key_modifier,
                        force_move_key,
                    ) {
                        Some(ObjectKeyAction::NoMove) => crate::sim::world::MoveAction::NoMove,
                        _ => crate::sim::world::MoveAction::Move,
                    };
                    object_move_destination_with(
                        sim,
                        control,
                        rules,
                        owner_id,
                        stable_id,
                        object,
                        action,
                        force_move_key,
                    )
                }
                None => ordinary_cell_move_goal_with(
                    sim,
                    control,
                    rules,
                    owner_id,
                    stable_id,
                    locked_cells
                        .as_ref()
                        .and_then(|cells| cells.get(&stable_id))
                        .copied()
                        .unwrap_or(cell),
                    shift_click,
                )
                .map(|(rx, ry)| TargetKind::Cell(rx, ry)),
            };
            let Some(destination) = destination else {
                continue;
            };
            move_click_command(sim, rules, order_mode, stable_id, destination)
        };
        queued.push(payload);
    }
    ClickResolution {
        release: LeftRelease::Dispatch,
        commands: queued,
        pick: false,
        speaker,
        rally_announce,
        planning_cell,
        consumed_attack_action,
    }
}
