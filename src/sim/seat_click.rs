//! Seat-facing release decisions for tactical clicks.

use crate::map::entities::EntityCategory;
use crate::rules::ruleset::RuleSet;
use crate::sim::intern::InternedId;
use crate::sim::seat_cursor::HoverTargetKindWithId;
use crate::sim::seat_interface::AttackAction;
use crate::sim::seat_interface::OrderModifier;
use crate::sim::world::{ControlProjection, Simulation};

/// Input at the clicked cell. `object` is the seat's already visibility-filtered pick.
#[derive(Debug, Clone, Copy)]
pub struct ClickTarget {
    pub cell: (u16, u16),
    pub object: Option<crate::sim::seat_cursor::HoverObject>,
    pub cell_visible: bool,
}

/// Raw modifier keys; individual native rungs read the keys independently.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClickModifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// Additional player-owned state used by the windowed tactical input path.
pub enum ClickMode<'a> {
    Normal,
    Tactical {
        owner: InternedId,
        order_mode: crate::sim::seat_cursor::OrderMode,
        planning: bool,
        formation_locks: &'a crate::sim::seat_formation::FormationLocks,
        select_friendly_clicks: bool,
        full_visibility: bool,
    },
}

/// A resolved click and the client-only cues accompanying its commands.
pub struct ClickResolution {
    pub release: LeftRelease,
    pub commands: Vec<crate::sim::command::Command>,
    /// The normal selection consumer handles the click (e.g. Shift toggle).
    pub pick: bool,
    pub speaker: Option<u64>,
    pub rally_announce: bool,
    pub planning_cell: Option<(u16, u16)>,
    /// The dispatch consumed an attack action even if command scheduling refuses it.
    pub consumed_attack_action: bool,
}

fn click_result(
    release: LeftRelease,
    pick: bool,
    commands: Vec<crate::sim::command::Command>,
    speaker: Option<u64>,
    rally_announce: bool,
) -> ClickResolution {
    ClickResolution {
        release,
        commands,
        pick,
        speaker,
        rally_announce,
        planning_cell: None,
        consumed_attack_action: false,
    }
}

/// Resolve the same ordered tactical click for a native viewer or a named seat.
/// The caller owns picking, event scheduling and presentation.
pub fn resolve_click(
    sim: &Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    selected: &[u64],
    target: ClickTarget,
    modifiers: ClickModifiers,
    mode: ClickMode<'_>,
) -> ClickResolution {
    let mut result = resolve_click_inner(sim, rules, control, selected, target, modifiers, mode);
    crate::sim::seat_interface::restore_selection_command_order(&mut result.commands, selected);
    result
}

fn resolve_click_inner(
    sim: &Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    selected: &[u64],
    target: ClickTarget,
    modifiers: ClickModifiers,
    mode: ClickMode<'_>,
) -> ClickResolution {
    use crate::sim::combat::TargetKind;
    use crate::sim::command::Command;
    use crate::sim::seat_building::{
        BuildingClick, building_click_orders_with, building_selection_click_with,
    };
    use crate::sim::seat_click_attack::{attack_branch_orders, unit_repair_branch_orders};
    use crate::sim::seat_cursor::{HoverObject, HoverTargetKind, OrderMode};
    use crate::sim::seat_interface::{
        AttackDispatch, ObjectKeyAction, armed_action_with, cursor_owner, disarm_bomb_engineers,
        engineer_capture_orders_with, object_click_release_with, object_key_action_with,
        object_key_target, projected_order_selection_with, resolve_order_modifiers_for_selection,
        terrain_forced, vehicle_capture_action,
    };

    let (
        mut order_mode,
        planning,
        formation_locks,
        select_friendly_clicks,
        full_visibility,
        viewer,
    ) = match mode {
        ClickMode::Normal => (
            OrderMode::Move,
            false,
            None,
            true,
            false,
            control.local_command_house(),
        ),
        ClickMode::Tactical {
            owner,
            order_mode,
            planning,
            formation_locks,
            select_friendly_clicks,
            full_visibility,
        } => (
            order_mode,
            planning,
            Some(formation_locks),
            select_friendly_clicks,
            full_visibility,
            if control.is_named_seat() {
                control.local_command_house()
            } else {
                Some(owner)
            },
        ),
    };
    let Some(owner) = viewer else {
        return click_result(LeftRelease::Nothing, true, Vec::new(), None, false);
    };
    let hover = target.object.and_then(HoverObject::techno);
    let current_objects = projected_order_selection_with(
        sim,
        control,
        Some(rules),
        selected,
        hover.as_ref().map(|target| target.stable_id),
    );
    if current_objects.is_empty() {
        return click_result(LeftRelease::Nothing, true, Vec::new(), None, false);
    }
    let speaker = current_objects.first().copied();
    let mut selected_ids = sim.click_order_receivers(&current_objects, rules.ares());
    let mut selected_units: Vec<_> = selected_ids
        .iter()
        .copied()
        .filter(|&id| {
            sim.entities()
                .get(id)
                .is_some_and(|e| e.category() != EntityCategory::Structure)
        })
        .collect();
    let mut modifier = resolve_order_modifiers_for_selection(
        sim,
        Some(rules),
        &current_objects,
        modifiers.ctrl,
        modifiers.shift,
        modifiers.alt,
    );
    // Techno's Shift rung (`0x00700082` -> action 8) precedes the
    // Infantry and Unit class rows, but not the Ares hooks at their heads.
    let shift_action = target
        .object
        .and_then(|object| object_key_target(object, hover.as_ref()))
        .filter(|_| modifier == OrderModifier::Shift && !selected_ids.is_empty())
        .and_then(|(object, target)| {
            let best = cursor_owner(sim, rules, &current_objects, object)?;
            object_key_action_with(
                sim,
                control,
                rules,
                best,
                object,
                target,
                modifier,
                modifiers.alt,
            )
        });
    // Selection__DispatchMultiUnitOrder clamps the shared Cell first
    // (`0x004AE77E`, `Clamp_To_Playfield @ 0x00586E50`); every later
    // receiver's What_Action and ClickedAction see it. Object hit-testing
    // above keeps the raw screen-derived world point.
    let cell = sim.clamped_click_cell(target.cell);
    let head = head_release_with(
        sim,
        control,
        rules,
        &current_objects,
        hover.as_ref(),
        cell,
        shift_action,
    );
    if head == Some(HeadRelease::ToggleSelect) {
        return click_result(LeftRelease::Nothing, true, Vec::new(), speaker, false);
    }
    // Techno What_Action answers Self for the lone selected object clicking
    // itself (`0x007000B9..0x007000E8`) before Alt's force-move rung
    // (`0x007001E9..0x00700217`), so Alt leaves that click a plain one.
    if modifier != OrderModifier::Shift
        && hover
            .as_ref()
            .is_some_and(|target| current_objects.as_ref() == [target.stable_id])
    {
        modifier = OrderModifier::Normal;
    }
    let key_modifier = modifier;
    if matches!(
        shift_action,
        Some(ObjectKeyAction::Move | ObjectKeyAction::NoMove)
    ) {
        modifier = OrderModifier::ForceMove;
    }
    let force_fire = modifier == OrderModifier::ForceFire;
    let context_actions_enabled = matches!(
        modifier,
        OrderModifier::Normal | OrderModifier::Shift | OrderModifier::AttackMove
    );
    if modifier == OrderModifier::AttackMove {
        order_mode = OrderMode::AttackMove;
    }
    let overlay = rules.overlay_registry();
    let mut queued = Vec::new();
    if let Some(HeadRelease::Hook(release)) = head {
        return match release {
            // Detonate passes the ClickedAction refusal (0x4D74EC).
            Err(bombed) => {
                if let Some(record) = sim.encode_detonate_record(bombed) {
                    queued.push(Command::SynchronizedRecord { record });
                }
                click_result(LeftRelease::Dispatch, false, queued, None, false)
            }
            Ok(LeftRelease::Dispatch) => {
                if let Some(target) = hover.as_ref() {
                    queued.extend(
                        selected_units
                            .iter()
                            .copied()
                            .filter(|&id| id != target.stable_id)
                            .filter_map(|id| {
                                crate::sim::seat_interface::object_attack_click_command_with(
                                    sim,
                                    control,
                                    &current_objects,
                                    rules,
                                    overlay,
                                    owner,
                                    order_mode,
                                    modifier,
                                    modifiers.alt,
                                    modifiers.ctrl,
                                    id,
                                    target.stable_id,
                                )
                            }),
                    );
                }
                click_result(LeftRelease::Dispatch, false, queued, speaker, false)
            }
            Ok(release) => click_result(release, false, queued, speaker, false),
        };
    }
    if selected_ids.is_empty() {
        let release = berserk_selection_click_with(
            sim,
            control,
            rules,
            &current_objects,
            hover.as_ref(),
            cell,
            owner,
        );
        return click_result(release, false, queued, speaker, false);
    }
    let mut consumed_attack = false;
    if let Some(target) = hover.as_ref() {
        let dispatch = unit_repair_branch_orders(
            sim,
            control,
            rules,
            &current_objects,
            &selected_ids,
            target,
            owner,
            modifier,
            order_mode,
            modifiers.alt,
        );
        if dispatch.selects {
            return click_result(LeftRelease::Select, false, Vec::new(), speaker, false);
        }
        consumed_attack |= dispatch.consumed;
        queued.extend(dispatch.commands);
        selected_units.retain(|id| !dispatch.receivers.contains(id));
        selected_ids.retain(|id| !dispatch.receivers.contains(id));
        if selected_ids.is_empty() {
            return ClickResolution {
                consumed_attack_action: consumed_attack && !dispatch.select_fallback,
                ..click_result(LeftRelease::Dispatch, false, queued, speaker, false)
            };
        }
    }
    // An Engineer's DisarmBomb is its first action over a bombed object.
    // Every selected object takes its own action
    // (`Selection__DispatchMultiUnitOrder` 0x004AE750, object loop
    // 0x004AE829..0x004AE85A).
    if modifier != OrderModifier::Shift
        && let Some(target) = hover.as_ref()
    {
        let friendly = matches!(
            target.kind,
            HoverTargetKind::FriendlyUnit | HoverTargetKind::FriendlyStructure
        );
        let engineers = disarm_bomb_engineers(sim, rules, &selected_units, target.stable_id, owner);
        let dispatched = !engineers.is_empty()
            && (!friendly
                || cursor_owner(sim, rules, &selected_ids, target.stable_id)
                    .is_some_and(|best| engineers.contains(&best)));
        if dispatched {
            queued.extend(engineers.iter().map(|&attacker_id| Command::Attack {
                attacker_id,
                target_id: target.stable_id,
            }));
            selected_units.retain(|id| !engineers.contains(id));
            selected_ids.retain(|id| !engineers.contains(id));
            if friendly || selected_units.is_empty() {
                return click_result(LeftRelease::Dispatch, false, queued, speaker, false);
            }
        }
    }
    // Infantry51E49E's Engineer building override precedes Ctrl/Alt's
    // base action. Reuse the existing admission/command producer here;
    // later legacy capability batches must not reclassify these actors.
    if modifier != OrderModifier::Shift
        && let Some(target) = hover.as_ref()
        && let Some(orders) =
            engineer_capture_orders_with(sim, control, rules, &mut selected_units, target)
    {
        consumed_attack = true;
        queued.extend(orders);
        selected_ids.retain(|id| {
            selected_units.contains(id)
                || sim
                    .entities()
                    .get(*id)
                    .is_some_and(|actor| actor.category() == EntityCategory::Structure)
        });
        if selected_ids.is_empty() {
            return ClickResolution {
                consumed_attack_action: true,
                ..click_result(LeftRelease::Dispatch, false, queued, speaker, false)
            };
        }
    }
    if let Some(target) = hover.as_ref() {
        let mut consumed = false;
        selected_units.retain(|&id| {
            if !vehicle_capture_action(
                sim,
                control,
                rules,
                id,
                target.stable_id,
                modifier,
                modifiers.alt,
            ) {
                return true;
            }
            consumed = true;
            // Foot4D7716 asks vt+A0 before publishing the Capture event.
            if sim.local_techno_controllable_with(control, id, rules) {
                queued.push(Command::MegaMission {
                    entity_id: id,
                    mission: crate::sim::mission::MissionType::Capture,
                    target: None,
                    destination: Some(TargetKind::Entity(target.stable_id)),
                });
            }
            false
        });
        if consumed {
            consumed_attack = true;
            selected_ids.retain(|id| {
                selected_units.contains(id)
                    || sim
                        .entities()
                        .get(*id)
                        .is_some_and(|actor| actor.category() == EntityCategory::Structure)
            });
            if selected_ids.is_empty() {
                return ClickResolution {
                    consumed_attack_action: true,
                    ..click_result(LeftRelease::Dispatch, false, queued, speaker, false)
                };
            }
        }
    }
    let terrain = match target.object {
        Some(HoverObject::Terrain(id)) => Some(id),
        _ => None,
    };
    let terrain_target = terrain.filter(|&terrain| {
        cursor_owner(sim, rules, &current_objects, terrain).is_none_or(|best| {
            object_key_action_with(
                sim,
                control,
                rules,
                best,
                terrain,
                None,
                key_modifier,
                modifiers.alt,
            )
            .is_none()
        })
    });
    let object_forced = force_fire || (terrain_target.is_some() && terrain_forced(modifier));
    let attack_target = match (target.object, terrain_target) {
        (Some(HoverObject::Techno(target)), _) => TargetKind::Entity(target.stable_id),
        (_, Some(id)) => TargetKind::Entity(id),
        _ => TargetKind::Cell(cell.0, cell.1),
    };
    let enemy = hover.as_ref().is_some_and(|target| {
        matches!(
            target.kind,
            HoverTargetKind::EnemyUnit | HoverTargetKind::EnemyStructure
        )
    });
    // Foot's Cell wrapper (`0x004DDDE0`): over the clicked Cell's centre,
    // raised to a bridge deck, that the player's map shrouds, a Foot's
    // Attack becomes Move or NoMove, which the Move rungs below answer; a
    // Building keeps it (`0x00447540`). Nothing is shrouded under the
    // sandbox's full visibility, as for the cursor.
    let foot_shrouded = |id| {
        !full_visibility
            && sim
                .foot_cell_shroud_action(owner, id, cell, rules)
                .is_some()
    };
    let cell_shot = force_fire && matches!(attack_target, TargetKind::Cell(..));
    let dispatch = if force_fire || terrain_target.is_some() || (enemy && context_actions_enabled) {
        let receivers: Vec<_> = selected_ids
            .iter()
            .copied()
            .filter(|&id| !(cell_shot && foot_shrouded(id)))
            .collect();
        attack_branch_orders(
            sim,
            control,
            rules,
            &current_objects,
            &receivers,
            attack_target,
            object_forced,
            order_mode,
            overlay,
        )
    } else if let TargetKind::Cell(rx, ry) = attack_target
        && !force_fire
        && modifier != OrderModifier::GuardArea
    {
        let rung: Vec<_> = selected_ids
            .iter()
            .copied()
            .filter(|&id| {
                !foot_shrouded(id)
                    && sim.cell_attack_rung_admits_with(control, id, (rx, ry), rules, Some(overlay))
                    && matches!(
                        armed_action_with(
                            sim,
                            control,
                            &current_objects,
                            rules,
                            id,
                            &attack_target,
                            true,
                            Some(overlay)
                        ),
                        Some(
                            AttackAction::Attack
                                | AttackAction::AttackSupport
                                | AttackAction::GuardArea
                        )
                    )
            })
            .collect();
        attack_branch_orders(
            sim,
            control,
            rules,
            &current_objects,
            &rung,
            attack_target,
            true,
            order_mode,
            overlay,
        )
    } else {
        AttackDispatch {
            receivers: Default::default(),
            commands: Vec::new(),
            consumed: false,
            select_fallback: false,
            selects: false,
        }
    };
    consumed_attack |= dispatch.consumed;
    queued.extend(dispatch.commands);
    if let TargetKind::Entity(id) = attack_target {
        let receivers: Vec<_> = dispatch.receivers.iter().copied().collect();
        match object_click_release_with(
            sim,
            control,
            rules,
            &current_objects,
            &receivers,
            id,
            overlay,
            object_forced,
        ) {
            LeftRelease::Select => {
                return click_result(LeftRelease::Select, false, Vec::new(), speaker, false);
            }
            LeftRelease::Nothing => {
                return click_result(LeftRelease::Nothing, false, Vec::new(), speaker, false);
            }
            LeftRelease::Dispatch => {}
        }
    }
    selected_ids.retain(|id| !dispatch.receivers.contains(id));
    if selected_ids.is_empty() {
        return ClickResolution {
            consumed_attack_action: consumed_attack && !dispatch.select_fallback,
            ..click_result(LeftRelease::Dispatch, false, queued, speaker, false)
        };
    }
    selected_units.retain(|id| !dispatch.receivers.contains(id));
    let structure_selected = selected_ids.iter().any(|&id| {
        sim.entities()
            .get(id)
            .is_some_and(|e| e.category() == EntityCategory::Structure)
    });
    let mut rally_announce = false;
    if structure_selected && !selected_units.is_empty() {
        let (orders, announce) = building_click_orders_with(
            sim,
            control,
            rules,
            &selected_ids,
            owner,
            hover.as_ref(),
            terrain,
            cell,
            modifier,
            modifiers.alt,
        );
        queued.extend(orders);
        rally_announce |= announce;
    }
    if structure_selected && selected_units.is_empty() {
        match building_selection_click_with(
            sim,
            control,
            rules,
            overlay,
            &current_objects,
            &selected_ids,
            owner,
            hover.as_ref(),
            terrain,
            cell,
            modifier,
            modifiers.alt,
        ) {
            BuildingClick::Select => {
                return click_result(LeftRelease::Select, false, Vec::new(), speaker, false);
            }
            BuildingClick::Nothing => {
                return click_result(LeftRelease::Nothing, false, Vec::new(), speaker, false);
            }
            BuildingClick::Orders(orders, announce) => {
                queued.extend(orders);
                rally_announce |= announce;
            }
        }
        return click_result(
            LeftRelease::Dispatch,
            false,
            queued,
            speaker,
            rally_announce,
        );
    }
    // Selection4AE750 object loop4AE829..4AE85A and ground loop4AE95B..4AE990
    // resolve each object's action in selection-array order.
    crate::sim::seat_click_mobile::resolve_mobile_click(
        sim,
        control,
        rules,
        overlay,
        &current_objects,
        &selected_ids,
        selected_units,
        owner,
        target.object,
        cell,
        modifier,
        key_modifier,
        order_mode,
        modifiers.alt,
        modifiers.ctrl,
        planning,
        formation_locks,
        select_friendly_clicks,
        target.cell_visible,
        full_visibility,
        consumed_attack,
        queued,
        speaker,
        rally_announce,
    )
}

/// What `DisplayClass::BandBox_LeftUp @ 0x004AB9B0` does with the action
/// DetermineAction answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftRelease {
    /// Dispatch (`0x004ABE88`); the action-line timer starts at `0x004ABFA9`.
    Dispatch,
    /// Nothing (`0x004AC294`).
    Nothing,
    /// The ordinary selection click (`0x004ABE18`).
    Select,
}

/// The part of DetermineAction's answer that the left release distinguishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseAction {
    Select,
    Zero,
    Other,
}

impl From<AttackAction> for ReleaseAction {
    fn from(action: AttackAction) -> Self {
        match action {
            AttackAction::Select => Self::Select,
            AttackAction::None => Self::Zero,
            AttackAction::Attack
            | AttackAction::NoMove
            | AttackAction::Rally
            | AttackAction::Move
            | AttackAction::GuardArea
            | AttackAction::AttackSupport => Self::Other,
        }
    }
}

/// `DisplayClass::BandBox_LeftUp @ 0x004AB9B0`: Select selects the target
/// (`0x004ABDD3..0x004ABDDA`); action 0 selects a selectable target not
/// already selected (`0x004ABDE1..0x004ABE11`). Other actions dispatch.
pub fn left_release(
    sim: &Simulation,
    rules: &RuleSet,
    action: ReleaseAction,
    target: Option<u64>,
) -> LeftRelease {
    decide_release(action, target, |id| {
        sim.object_is_selectable(id, rules)
            && sim
                .entities()
                .get(id)
                .is_some_and(|object| !object.seldom.selection.is_selected())
    })
}

/// The same release for a named seat, whose selection is not the session's
/// local selected flags.
pub fn left_release_for_selection(
    sim: &Simulation,
    rules: &RuleSet,
    action: ReleaseAction,
    target: Option<u64>,
    selected: &[u64],
) -> LeftRelease {
    decide_release(action, target, |id| {
        sim.object_is_selectable(id, rules) && !selected.contains(&id)
    })
}

/// Named-seat release, using that seat's visibility and selection.
pub fn left_release_for_seat(
    sim: &Simulation,
    rules: &RuleSet,
    action: ReleaseAction,
    target: Option<u64>,
    selected: &[u64],
    viewer: Option<InternedId>,
) -> LeftRelease {
    decide_release(action, target, |id| {
        sim.object_is_selectable_for_viewer(id, rules, viewer) && !selected.contains(&id)
    })
}

fn decide_release(
    action: ReleaseAction,
    target: Option<u64>,
    can_select: impl FnOnce(u64) -> bool,
) -> LeftRelease {
    match action {
        ReleaseAction::Other => LeftRelease::Dispatch,
        ReleaseAction::Select if target.is_some() => LeftRelease::Select,
        ReleaseAction::Zero if target.is_some_and(can_select) => LeftRelease::Select,
        _ => LeftRelease::Nothing,
    }
}

/// A building's trench Enter (Ares 3.0 `100171B0`, hook `0x0044725F`)
/// precedes Building What_Action's call to Techno at `0x00447267`.
/// The head of What_Action before Techno's Shift rung (`0x00700107`).
/// Ares trench Enter (`100171B0`, hook `0x0044725F`) also precedes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadRelease {
    Hook(Result<LeftRelease, u64>),
    ToggleSelect,
}

pub fn head_release(
    sim: &Simulation,
    rules: &RuleSet,
    current_objects: &[u64],
    hover: Option<&crate::sim::seat_cursor::HoverTargetKindWithId>,
    cell: (u16, u16),
    shift: Option<crate::sim::seat_interface::ObjectKeyAction>,
) -> Option<HeadRelease> {
    head_release_with(
        sim,
        &sim.control_projection(),
        rules,
        current_objects,
        hover,
        cell,
        shift,
    )
}

pub fn head_release_with(
    sim: &Simulation,
    control: &ControlProjection<'_>,
    rules: &RuleSet,
    current_objects: &[u64],
    hover: Option<&HoverTargetKindWithId>,
    cell: (u16, u16),
    shift: Option<crate::sim::seat_interface::ObjectKeyAction>,
) -> Option<HeadRelease> {
    use crate::sim::seat_interface::{
        ObjectKeyAction, ares_head_hook_selection_click_with, ares_trench_enter_with, cursor_owner,
    };
    if let Some(release) =
        ares_head_hook_selection_click_with(sim, control, rules, current_objects, hover, cell)
    {
        return Some(HeadRelease::Hook(release));
    }
    let trench = hover.is_some_and(|target| {
        cursor_owner(sim, rules, current_objects, target.stable_id)
            .is_some_and(|best| ares_trench_enter_with(sim, control, rules, best, target.stable_id))
    });
    (shift == Some(ObjectKeyAction::ToggleSelect) && !trench).then_some(HeadRelease::ToggleSelect)
}
/// The left release for a selection whose every object is berserk.
/// DetermineAction's best object is then berserk too (rank 0, `0x00535435`),
/// and its What_Action base answers 0 whatever the modifiers (`0x006FFEC9`,
/// cell `0x00700609`). The class rungs decide the rest:
/// - Infantry: NoMove for a human owner (`0x0051F05E`), on the ground too
///   unless `JumpJet=` (`0x0051FAAB`). A healer's heal arm comes first
///   (`0x0051E6D8`), so a berserk healer infantryman may answer Select over
///   an ally.
/// - Unit: NoMove over an object (`0x007403EB`), 0 on the ground
///   (`0x007404B0`). A healer's repair arm still runs (`0x0073FD7C`), so a
///   berserk repair IFV may answer Select or Repair.
/// - Aircraft: 0, over an object through its cell action (`0x00417D7C`).
///
/// [`left_release`] then decides what the release does.
pub fn berserk_selection_click(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    current_objects: &[u64],
    hover: Option<&HoverTargetKindWithId>,
    cell: (u16, u16),
    issuing_house: InternedId,
) -> LeftRelease {
    berserk_selection_click_with(
        sim,
        &sim.control_projection(),
        rules,
        current_objects,
        hover,
        cell,
        issuing_house,
    )
}

pub fn berserk_selection_click_with(
    sim: &Simulation,
    control: &ControlProjection<'_>,
    rules: &RuleSet,
    current_objects: &[u64],
    hover: Option<&HoverTargetKindWithId>,
    cell: (u16, u16),
    issuing_house: InternedId,
) -> LeftRelease {
    use crate::sim::seat_cursor::ActionDistanceTarget;
    let target = hover.map_or(ActionDistanceTarget::CellCentre(cell.0, cell.1), |target| {
        ActionDistanceTarget::Object(target.stable_id)
    });
    let Some((best_id, best)) =
        crate::sim::seat_cursor::select_best_for_action(sim, current_objects, target, Some(rules))
            .and_then(|id| Some((id, sim.entities().get(id)?)))
    else {
        return LeftRelease::Dispatch;
    };
    let action_zero = match best.category() {
        EntityCategory::Aircraft => true,
        EntityCategory::Unit => hover.is_none(),
        EntityCategory::Infantry => {
            hover.is_none()
                && sim
                    .interner()
                    .object_type(best.type_ref(), rules)
                    .is_some_and(|object| object.jumpjet)
        }
        EntityCategory::Structure => false,
    };
    let action = if action_zero {
        ReleaseAction::Zero
    } else if hover.is_some_and(|target| {
        use crate::sim::seat_interface::HealerAction;
        use crate::sim::world::{InfantryHealAction, UnitRepairAction};
        matches!(
            crate::sim::seat_interface::healer_object_action_with(
                sim,
                control,
                current_objects,
                rules,
                best_id,
                target.stable_id,
                issuing_house,
                OrderModifier::Normal,
                false,
            ),
            Some(
                HealerAction::Unit(UnitRepairAction::Select)
                    | HealerAction::Infantry(InfantryHealAction::Select)
            )
        )
    }) {
        ReleaseAction::Select
    } else {
        ReleaseAction::Other
    };
    if control.is_named_seat() {
        left_release_for_seat(
            sim,
            rules,
            action,
            hover.map(|target| target.stable_id),
            current_objects,
            control.local_command_house(),
        )
    } else {
        left_release(sim, rules, action, hover.map(|target| target.stable_id))
    }
}

#[cfg(all(test, tests_sim_p_s))]
#[path = "seat_interface_parity_tests.rs"]
mod seat_interface_parity_tests;
