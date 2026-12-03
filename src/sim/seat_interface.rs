//! Seat-facing tactical input decisions.

use crate::map::entities::EntityCategory;
use crate::sim::combat::TargetKind;
use crate::sim::command::{Command, CommandEnvelope};
use crate::sim::intern::InternedId;
use crate::sim::seat_click::{LeftRelease, ReleaseAction, left_release};
use crate::sim::seat_cursor::HoverObject;
use crate::sim::seat_cursor::OrderMode;
use crate::sim::seat_cursor::{HoverTargetKind, HoverTargetKindWithId};
use crate::sim::world::ControlProjection;

/// The verb a Ctrl / Shift / Alt chord selects for a tactical click.
///
/// Retail contract, read from `TechnoClass::What_Action_OnCell`,
/// `TechnoClass::What_Action_OnObject` and `TechnoClass::Player_Send_Command`:
///
/// * **Ctrl alone → force fire.** The cell path takes the attack branch with no
///   enemy under the cursor; the object path drops the ally guard.
/// * **Alt alone → force move.** The object path returns the plain Move action
///   instead of whatever context action the object would resolve, and the cell
///   path returns Move without running its occupancy probe.
/// * **Ctrl+Shift → attack move.** `What_Action_OnCell` cancels Shift and Ctrl
///   against each other, so the action itself resolves as an ordinary
///   Move/Attack; `Player_Send_Command` then promotes a committed Move or Attack
///   mission to attack-move whenever the chord test passes. That test reads the
///   raw key state, so the chord still fires when Alt is also held — and because
///   the cancel has already cleared Ctrl, the Ctrl+Alt guard-area gate cannot.
/// * **Ctrl+Alt → guard area.** Native's patrol answer for a cell holding a
///   legacy House waypoint never fires in YR, which creates none.
/// * **Shift alone.** On an object it returns the
///   add-to-selection action, which the object click handler has no case for and
///   therefore sends no mission; on a cell it returns the plain Move action, an
///   ordinary immediate move that every Foot's Cell resolver receives. Retail
///   Planning Mode uses its existing shared path owner and separate event opcodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderModifier {
    /// No modifier held — the object/cell context action stands.
    Normal,
    /// Ctrl — force fire.
    ForceFire,
    /// Alt — force move.
    ForceMove,
    /// Ctrl+Shift — attack move.
    AttackMove,
    /// Ctrl+Alt — guard area.
    GuardArea,
    /// Shift — over a Cell, What_Action answers Move before Can_Enter_Cell
    /// (`0x00700B03`).
    Shift,
}

/// Resolve the retail modifier verb from the three held-key states.
///
/// Ordering mirrors the binary: the Ctrl+Shift chord is tested against the raw
/// key state before anything else, then the Ctrl+Alt guard-area gate, then the
/// single-modifier branches. Shift outranks Alt because the cell path returns on
/// Shift before it ever reaches the Alt test, and the object path returns the
/// add-to-selection action before the Alt branch.
pub fn resolve_order_modifiers(ctrl: bool, shift: bool, alt: bool) -> OrderModifier {
    if ctrl && shift {
        OrderModifier::AttackMove
    } else if ctrl && alt {
        OrderModifier::GuardArea
    } else if ctrl {
        OrderModifier::ForceFire
    } else if shift {
        OrderModifier::Shift
    } else if alt {
        OrderModifier::ForceMove
    } else {
        OrderModifier::Normal
    }
}

/// The entity a command acts on, when the command targets exactly one.
///
/// Used to find which queued order belongs to the speaking object.
pub fn command_actor_id(command: &Command) -> Option<u64> {
    match command {
        Command::Move { entity_id, .. }
        | Command::MegaMission { entity_id, .. }
        | Command::MoveToObject { entity_id, .. }
        | Command::AttackMove { entity_id, .. }
        | Command::Guard { entity_id, .. }
        | Command::ToggleInfantryDeploy { entity_id }
        | Command::DeployMcv { entity_id }
        | Command::UndeployBuilding { entity_id }
        // BuildingClass::ClickedAction_Cell @ 0x004436F0 emits SELL16 after
        // ARCHIVE1E; Selection @ 0x004AE750 keeps both at this actor's index.
        | Command::SellBuilding { entity_id }
        | Command::ArchiveObject { entity_id, .. }
        | Command::Stop { entity_id } => Some(*entity_id),
        Command::Attack { attacker_id, .. }
        | Command::ForceAttackCell { attacker_id, .. }
        | Command::PlantC4 { attacker_id, .. } => Some(*attacker_id),
        Command::CaptureBuilding { engineer_id, .. } => Some(*engineer_id),
        Command::UnloadPassengers { transport_id } => Some(*transport_id),
        Command::EjectBunker { bunker_id } => Some(*bunker_id),
        Command::SetRally { producer_ids, .. } if producer_ids.len() == 1 => Some(producer_ids[0]),
        _ => None,
    }
}

/// Selection4AE750 object loop4AE829..4AE85A and ground loop4AE95B..4AE990
/// resolve each object's action in selection-array order.
/// Capability batches may remove handled actors, but must not reorder their
/// single-object events, including each prepared factory rally. Legacy aggregate
/// commands cannot be placed at one actor's index and keep dispatcher order.
/// This index derives from input selection. A MoveFlash belongs to the first
/// receiver and stays ahead of its order ([`push_move_flash`]).
pub fn restore_selection_dispatch_order(queued: &mut [CommandEnvelope], selected: &[u64]) {
    restore_selection_order(queued, selected, |envelope| &envelope.payload);
}

/// Restore the same selection order before commands are enveloped for a seat.
pub fn restore_selection_command_order(queued: &mut [Command], selected: &[u64]) {
    restore_selection_order(queued, selected, |command| command);
}

fn restore_selection_order<T>(
    queued: &mut [T],
    selected: &[u64],
    payload: impl Fn(&T) -> &Command,
) {
    if queued.iter().any(|entry| {
        let command = payload(entry);
        command_actor_id(command).is_none() && !matches!(command, Command::MoveFlash { .. })
    }) {
        return;
    }
    let positions: std::collections::HashMap<_, _> = selected
        .iter()
        .enumerate()
        .map(|(index, &id)| (id, index))
        .collect();
    queued.sort_by_key(|entry| match payload(entry) {
        Command::MoveFlash { .. } => (0, false),
        command => (
            command_actor_id(command)
                .and_then(|id| positions.get(&id).copied())
                .unwrap_or(usize::MAX),
            true,
        ),
    });
}

/// Does this object accept an attack-move order? Its `Can_Attack_Move`
/// ([`crate::sim::world::Simulation::techno_can_attack_move`]).
pub fn entity_can_attack_move(
    sim: &crate::sim::world::Simulation,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    stable_id: u64,
) -> bool {
    rules.is_some_and(|rules| sim.techno_can_attack_move(stable_id, rules))
}

/// Every selected object has to accept an attack-move order for the chord to fire.
///
/// The chord test walks the *whole* current selection — buildings and aircraft
/// included, not just the mobiles that would receive the order — and fails
/// outright the moment one member answers no.
pub fn selection_can_attack_move(
    sim: &crate::sim::world::Simulation,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    selected_ids: &[u64],
) -> bool {
    if selected_ids.is_empty() {
        return false;
    }
    selected_ids
        .iter()
        .all(|&sid| entity_can_attack_move(sim, rules, sid))
}

/// Resolve the key chord after the whole selection's attack-move admission.
pub fn resolve_order_modifiers_for_selection(
    sim: &crate::sim::world::Simulation,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    selected: &[u64],
    ctrl: bool,
    shift: bool,
    alt: bool,
) -> OrderModifier {
    let modifier = resolve_order_modifiers(ctrl, shift, alt);
    if modifier == OrderModifier::AttackMove && !selection_can_attack_move(sim, rules, selected) {
        if alt {
            OrderModifier::ForceMove
        } else {
            OrderModifier::Normal
        }
    } else {
        modifier
    }
}

/// Display4AB51B asks CanFireAtTarget6F7780: ONE SelectWeapon result, not
/// either slot's longest range. The query domain is private to input, across
/// target flight, fire source and InRange, so nested misses never stamp the
/// simulation's canonical Dummy.
pub fn resolved_unit_in_range(
    sim: &crate::sim::world::Simulation,
    actor_id: u64,
    target: &TargetKind,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
    selection_target: Option<&TargetKind>,
) -> bool {
    let Some(rules) = rules else {
        return true;
    };
    if let Some(terrain) = terrain {
        let cells = crate::map::resolved_terrain::NativeCellQuery::isolated(terrain);
        return crate::sim::combat::can_fire_at_target_in_query(
            sim.entities(),
            sim.terrain_objects(),
            sim.overlay_grid(),
            sim.session().binary_frame(),
            rules,
            sim.interner(),
            actor_id,
            target,
            &cells,
            Some(sim.house_alliances()),
            &crate::sim::combat::line_of_fire::LineOfFireInputs {
                overlay_grid: sim.overlay_grid(),
                overlay_registry,
                alliances: Some(sim.house_alliances()),
                buildings: Some(crate::sim::combat::line_of_fire::CellBuildings::of(
                    sim.occupancy(),
                    sim.entities(),
                )),
            },
            selection_target,
        );
    }
    // A world without resolved terrain takes the shared mapless answer;
    // production maps take the native owner above.
    let Some(actor) = sim.entities().get(actor_id) else {
        return false;
    };
    let Some(object) = sim.interner().object_type(actor.type_ref(), rules) else {
        return false;
    };
    let Some((index, _)) = crate::sim::combat::combat_weapon::select_weapon_against_in_query(
        rules,
        actor,
        object,
        &crate::sim::combat::combat_weapon::attacker_facts(actor, object),
        selection_target,
        sim.entities(),
        sim.terrain_objects(),
        sim.overlay_grid(),
        sim.session().binary_frame(),
        sim.interner(),
        None,
        Some(sim.house_alliances()),
    ) else {
        return false;
    };
    let Some(weapon) = crate::sim::combat::combat_weapon::get_weapon(
        actor,
        object,
        index,
        sim.entities(),
        rules,
        sim.interner(),
    ) else {
        return false;
    };
    let techno = match *target {
        TargetKind::Entity(id) => sim.entities().get(id),
        TargetKind::Cell(..) => None,
    };
    let target = match techno {
        Some(entity) => crate::sim::combat::MaplessTarget::Techno(entity),
        None => match crate::sim::movement::ground_pose::target_get_coords(
            *target,
            sim.entities(),
            sim.voxel_anims(),
            sim.terrain_objects(),
            None,
        ) {
            Some(point) => crate::sim::combat::MaplessTarget::Point(point),
            None => return false,
        },
    };
    crate::sim::combat::mapless_in_range(
        actor,
        target,
        weapon,
        rules,
        sim.interner(),
        Some(sim.entities()),
    )
}

/// Whether the cursor owner `actor_id`'s own What_Action decides a click or
/// hover over the friendly object `target_id` ([`attack_action`]), rather
/// than the friendly selection route. Every class's does. Over an own object
/// that is not selected the Techno tail answers Select (7) as the selection
/// route would. An armed human player's object over another house's object,
/// an ally's too, answers 0 there (`0x0070056C..0x0070059B`), as it does
/// over a selected object (`0x007005BF`). A Unit (`0x007403EB`) or an
/// Infantryman (`0x0051F05E..0x0051F08B`) it may control turns that 0 into
/// NoMove, an Aircraft into its Cell action (`0x00417D7C`), and a Building
/// keeps it (`0x0044750D`), the arrow. A lone selected Aircraft over itself
/// is Techno's Self (`0x007000B9..0x007000DF`), which an Aircraft carrying no
/// passengers turns into 0 (`0x00417DCD..0x00417DF4`), so it keeps the
/// selection route.
pub fn object_action_answers_friendly(
    sim: &crate::sim::world::Simulation,
    selected: &[u64],
    actor_id: u64,
    target_id: u64,
) -> bool {
    sim.entities().get(actor_id).is_some_and(|actor| {
        actor.category() != EntityCategory::Aircraft || selected != [target_id]
    })
}

/// The target is an object whose type (vt+0x88) is `Immune=` (`+0x233`),
/// which every class's object action turns from Attack into NoMove: a
/// Techno's, or a Terrain object's TerrainType.
pub fn target_is_immune(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    target: &TargetKind,
) -> bool {
    let TargetKind::Entity(id) = *target else {
        return false;
    };
    if let Some(target) = sim.entities().get(id) {
        return sim
            .interner()
            .object_type(target.type_ref(), rules)
            .is_some_and(|target| target.immune);
    }
    sim.terrain_objects()
        .get(id)
        .and_then(|terrain| {
            rules.terrain_object_type_case_insensitive(sim.interner().resolve(terrain.type_ref()))
        })
        .is_some_and(|terrain| terrain.immune)
}

/// Ares 3.0 InfantryClass_GetActionOnObject_IvanGrinder (Ares.dll
/// `100254B0`, hook `0x0051EB48`, `Ext/Infantry/Hooks.cpp`), at the head of
/// the Ivan arm, ahead of its bomb test: a Crazy Ivan (`+0xEAE`) over a
/// `Grinding=` building (Type `+0x16AD`) of a House allied with his own
/// (the same House or his ally bits, `+0x5788`) answers Grind (0xB) instead
/// of IvanBomb or NoIvanBomb, unless the force-fire key is down
/// (`InputManagerClass::IsForceFireKeyPressed`: the keys at `0x00A8EC00`
/// and `0x00A8EC04`, which Shift does not cancel here as it does in the
/// stock rows). Ares' stub (`10025410`) returns the answer from
/// What_Action at once, and Foot ClickedAction (`0x004D74E0`) sends it as
/// mission Eaten with the Grinder as Destination. The player's own Grinder
/// is allied too.
pub fn ares_ivan_grinds(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    ivan_id: u64,
    target_id: u64,
    force_fire_key: bool,
) -> bool {
    if !rules.ares() || force_fire_key {
        return false;
    }
    let (Some(ivan), Some(target)) = (sim.entities().get(ivan_id), sim.entities().get(target_id))
    else {
        return false;
    };
    sim.interner()
        .object_type(ivan.type_ref(), rules)
        .is_some_and(|object| object.ivan)
        && target.category() == EntityCategory::Structure
        && sim
            .interner()
            .object_type(target.type_ref(), rules)
            .is_some_and(|object| object.grinding)
        && crate::sim::combat::combat_weapon::is_ally_by_object(
            Some(sim.house_alliances()),
            sim.interner(),
            ivan.owner(),
            target.owner(),
        )
}

/// `InfantryClass::What_Action_OnObject`'s Ivan arm
/// (`0x0051EB24..0x0051EB7E`): a player's Crazy Ivan (`Ivan=`, `+0xEAE`)
/// whose action is Attack answers NoIvanBomb over an object that carries a
/// bomb (`+0x38`) or is not `Bombable=` (`+0x22E`), else IvanBomb.
pub fn ivan_bomb_refused(
    target: &crate::sim::game_entity::GameEntity,
    target_obj: Option<&crate::rules::object_type::ObjectType>,
) -> bool {
    target.bomb().is_some() || !target_obj.is_some_and(|o| o.bombable)
}

/// [`ivan_bomb_refused`] for any object under the cursor, a Terrain object
/// included: one never carries a bomb, since BombListClass::Attach gets a
/// null target for anything that is not a Techno (AbstractFlags bit 1,
/// `0x0046934D..0x00469361`), so only its type's `Bombable=` refuses it.
/// The Ivan still answers IvanBomb, and his shot at a tree plants nothing.
pub fn ivan_bomb_object_refused(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    target_id: u64,
) -> bool {
    if let Some(target) = sim.entities().get(target_id) {
        return ivan_bomb_refused(target, sim.interner().object_type(target.type_ref(), rules));
    }
    !sim.terrain_objects().get(target_id).is_some_and(|terrain| {
        rules
            .terrain_object_type_case_insensitive(sim.interner().resolve(terrain.type_ref()))
            .is_some_and(|terrain| terrain.bombable)
    })
}

/// Whether `actor_id` is a Crazy Ivan whose Attack over `target_id` is
/// NoIvanBomb ([`ivan_bomb_refused`]), which
/// `FootClass::ClickedAction_Object` (0x004D74E0) ignores. An unforced click
/// on a bombed target never gets that far: its GetFireError is ILLEGAL
/// (`0x006FCBAD`, [`shot_is_illegal`]), so the Ivan's What_Action answers 0
/// or Select there ([`attack_action`]).
pub fn ivan_cannot_bomb(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target_id: u64,
) -> bool {
    let is_ivan = sim
        .entities()
        .get(actor_id)
        .and_then(|e| sim.interner().object_type(e.type_ref(), rules))
        .is_some_and(|o| o.ivan);
    is_ivan && ivan_bomb_object_refused(sim, rules, target_id)
}

/// The ILLEGAL test of `TechnoClass::What_Action_OnObject`'s attack rung
/// (`0x00700536..0x0070055B`): GetFireError (vt+0x3C0, with the selected
/// weapon and range asked; [`Simulation::selected_weapon_fire_error`])
/// answers ILLEGAL (5) for the object. The Infiltrate arm
/// (`0x007004A0..0x00700531`) keeps the rung for an `Infiltrate=`
/// infantryman over a building that is `Capturable=` when he is not
/// `Agent=`, `Spyable=` when he is, or `CanC4=` when he is `C4=`. A Cell
/// target asks no such test.
///
/// Input asks it with the Dummy's coordinate word detached
/// ([`SharedCellDummy::detached`]), so GetFireError's missing-cell lookups
/// stamp a private copy and a cursor or click leaves the simulation's
/// retained Dummy as it was. [`resolved_unit_in_range`] isolates its query
/// for the same reason.
///
/// [`Simulation::selected_weapon_fire_error`]: crate::sim::world::Simulation::selected_weapon_fire_error
/// [`SharedCellDummy::detached`]: crate::map::resolved_terrain::SharedCellDummy::detached
pub fn shot_is_illegal(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target: &TargetKind,
) -> bool {
    let TargetKind::Entity(target_id) = *target else {
        return false;
    };
    let infiltrate_arm = sim
        .entities()
        .get(actor_id)
        .filter(|actor| actor.category() == EntityCategory::Infantry)
        .and_then(|actor| sim.interner().object_type(actor.type_ref(), rules))
        .filter(|infantry| infantry.infiltrate)
        .zip(
            sim.entities()
                .get(target_id)
                .filter(|object| object.category() == EntityCategory::Structure)
                .and_then(|object| sim.interner().object_type(object.type_ref(), rules)),
        )
        .is_some_and(|(infantry, building)| {
            // Ares 3.0 100261F0 (hook 0x007004AD): any action of the shared
            // classification keeps the rung.
            if rules.ares() {
                sim.infiltrate_action(actor_id, target_id, rules)
                    != crate::sim::world::InfiltrateAction::None
            } else {
                (if infantry.agent {
                    building.spyable
                } else {
                    building.capturable
                }) || (infantry.c4 && building.can_c4)
            }
        });
    !infiltrate_arm
        && sim
            .effective_shared_cell_dummy()
            .detached(|| sim.selected_weapon_fire_error(rules, actor_id, *target, true))
            == crate::sim::combat::fire_error::FireError::Illegal
}

/// Foot ClickedAction_Object's AreaGuard case (`0x004D7543`) for a GuardArea
/// over an object: Ctrl+Alt's guard rung, or a healer infantryman over
/// itself, which Infantry's ClickedAction (`0x0051F190`) hands on
/// unchanged. A berserk receiver is refused at its head (`0x004D74E0`);
/// the case asks IsActive (vt+0x9C, `0x007010D0`) and vt+0xA0 and orders
/// nothing without them, so an unarmed member of a group stays put;
/// otherwise Area Guard on the object.
pub fn object_guard_command(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    receiver: u64,
    target_id: u64,
) -> Option<Command> {
    (!sim
        .entities()
        .get(receiver)
        .is_some_and(|entity| entity.berserk.is_active())
        && sim.local_techno_is_active_with(control, receiver, rules)
        && sim.local_techno_controllable_with(control, receiver, rules))
    .then_some(Command::Guard {
        entity_id: receiver,
        target: Some(TargetKind::Entity(target_id)),
    })
}

/// Foot ClickedAction_Object's case 0x3B (`0x004D74E0`), a healer
/// infantryman's AttackSupport over an object
/// ([`crate::sim::world::InfantryHealAction::AttackSupport`]): Area Guard on
/// the healer itself when the Damage of its GetWeapon(0) (vt+0x3F8) heals,
/// else Guard on itself, as when its Secondary heals and its Primary does
/// not (mission `5 + 6`, `0x004D7C93`). Either is a MEGAMISSION with the
/// healer as Target (vt+0x378). The case asks neither IsActive nor vt+0xA0.
/// Only a mod's healers reach it.
pub fn attack_support_command(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    receiver: u64,
) -> Option<Command> {
    let entity = sim.entities().get(receiver)?;
    let object = sim.interner().object_type(entity.type_ref(), rules)?;
    let heals = crate::sim::combat::combat_weapon::get_weapon(
        entity,
        object,
        0,
        sim.entities(),
        rules,
        sim.interner(),
    )
    .is_some_and(|weapon| weapon.damage < 0);
    let target = Some(TargetKind::Entity(receiver));
    Some(if heals {
        Command::Guard {
            entity_id: receiver,
            target,
        }
    } else {
        Command::MegaMission {
            entity_id: receiver,
            mission: crate::sim::mission::MissionType::Guard,
            target,
            destination: None,
        }
    })
}
pub fn context_actor_viewer(
    sim: &crate::sim::world::Simulation,
    actor_owner: InternedId,
) -> Option<InternedId> {
    if sim.session().has_custom_control_grants() {
        sim.session().current_house()
    } else {
        Some(actor_owner)
    }
}
/// Foot's shroud rung (`0x004DDED0`) for a nonzero answer over `object`, a
/// Techno or Terrain object: in a campaign, where the local player's map
/// shrouds the object's coordinate (the Map's own shroud, whoever owns the
/// actor), Move or NoMove ([`Simulation::foot_object_shroud_action`]), which
/// the Move-action class rungs then take
/// ([`Simulation::foot_object_class_action`]). None where it does not apply.
/// Techno's key answers ([`object_key_action`]) reach it as its other
/// answers do ([`base_action`]).
///
/// [`Simulation::foot_object_shroud_action`]: crate::sim::world::Simulation::foot_object_shroud_action
/// [`Simulation::foot_object_class_action`]: crate::sim::world::Simulation::foot_object_class_action
pub fn shrouded_object_action(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    object: u64,
) -> Option<crate::sim::world::MoveAction> {
    let player = if control.is_named_seat() {
        control.local_command_house()
    } else {
        sim.session().current_house()
    }?;
    let shrouded = sim.foot_object_shroud_action(player, actor_id, object, rules)?;
    let viewer = if control.is_named_seat() {
        Some(player)
    } else {
        context_actor_viewer(sim, sim.entities().get(actor_id)?.owner())
    }?;
    Some(sim.foot_object_class_action_with(control, viewer, actor_id, object, shrouded, rules))
}
/// What Techno What_Action_OnObject's key rungs answer
/// (`0x00700006..0x00700217`), for the cursor and the click alike, as
/// Foot's shroud rung leaves them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKeyAction {
    /// Shift's ToggleSelect (8, `0x00700107`). Over a Terrain object, which
    /// cannot be selected, the release selects nothing and keeps the
    /// selection.
    ToggleSelect,
    /// Ctrl+Alt's GuardArea (0x1A, `0x007001DD`, [`guard_area_admitted`]).
    GuardArea,
    /// Alt's Move (`0x007001E9..0x00700217`), in any chord. Foot
    /// `0x004D74E0` moves the receiver to the object or near it.
    Move,
    /// Foot's shroud rung's NoMove for any of them ([`shrouded_object_action`]),
    /// which `0x004D74E0` refuses for a type without `MoveToShroud=`
    /// (`0x004D77BD..0x004D77EA`).
    NoMove,
}

/// The key rungs of `actor_id`'s What_Action over `object`: `target` is the
/// object as a Techno, or None for a Terrain object, which is no ally for the
/// guard rung (`0x004F9A90` reads its vt+0x3C, TerrainClass's null house).
/// They follow the berserk exit and warp arm (`0x006FFEC9`, `0x006FFF03`).
/// Shift without Ctrl answers ToggleSelect for a player's object that is not
/// mission-only (`0x007000EB..0x00700107`); Alt, Ctrl+Alt and Ctrl+Shift+Alt
/// answer Move for a player's controllable object (vt+0xA0) once the guard
/// rung refused. In a campaign a Foot's shroud rung then makes any of them
/// Move or NoMove over an object whose coordinate the player's map shrouds
/// ([`shrouded_object_action`]); Infantry tests for ToggleSelect only after
/// it (`0x0051E44C`).
/// None leaves the later rungs (for a Terrain object, plain, Ctrl and
/// Ctrl+Shift: [`crate::app::input::cursor::terrain_object_feedback`]). A
/// selected building's Move over a Terrain object then asks its own factory
/// rungs (`0x004473F4..0x0044750B`, [`building_object_orders`]).
pub fn object_key_action(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    object: u64,
    target: Option<u64>,
    modifier: OrderModifier,
    force_move_key: bool,
) -> Option<ObjectKeyAction> {
    object_key_action_with(
        sim,
        &sim.control_projection(),
        rules,
        actor_id,
        object,
        target,
        modifier,
        force_move_key,
    )
}

pub fn object_key_action_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    object: u64,
    target: Option<u64>,
    modifier: OrderModifier,
    force_move_key: bool,
) -> Option<ObjectKeyAction> {
    let actor = sim.entities().get(actor_id)?;
    if actor.berserk.is_active() || actor.is_warped_out() {
        return None;
    }
    let human = control.can_order(actor.owner());
    let alt = matches!(
        modifier,
        OrderModifier::ForceMove | OrderModifier::GuardArea
    ) || (modifier == OrderModifier::AttackMove && force_move_key);
    let action = if modifier == OrderModifier::Shift {
        (human && !actor.is_mission_only()).then_some(ObjectKeyAction::ToggleSelect)
    } else if modifier == OrderModifier::GuardArea
        && target.is_some()
        && guard_area_admitted(sim, control, rules, actor_id, target)
    {
        Some(ObjectKeyAction::GuardArea)
    } else {
        (alt && human && sim.local_techno_controllable_with(control, actor_id, rules))
            .then_some(ObjectKeyAction::Move)
    }?;
    Some(
        match shrouded_object_action(sim, control, rules, actor_id, object) {
            Some(crate::sim::world::MoveAction::Move) => ObjectKeyAction::Move,
            Some(_) => ObjectKeyAction::NoMove,
            None => action,
        },
    )
}

/// Whether What_Action's later rungs over a Terrain object see Ctrl: it sets
/// the forced flag even with Alt held (`0x00700048..0x00700072`), so Ctrl
/// and Ctrl+Alt force, while Ctrl+Shift clears it for the Shift test
/// (`0x007000AC..0x007000B4`).
pub fn terrain_forced(modifier: OrderModifier) -> bool {
    matches!(
        modifier,
        OrderModifier::ForceFire | OrderModifier::GuardArea
    )
}
/// Techno object700191..700217 / Cell700830..700894. The keyboard chord
/// alone is not a Guard action. Object targets must be allied and the actor
/// no Aircraft (RTTI 2, 7001B4..7001BA); bare ground requires IsActive7010D0.
/// The cell rung's patrol answer (0x33, `0x00700897`) needs a legacy House
/// waypoint, which YR never creates (see `Simulation::cell_move_action`).
/// A berserk object answers 0 before the rung (object `0x006FFEC9`, Cell
/// `0x00700609`). Shared by the hover and click producers; no simulation
/// state is changed.
pub fn guard_area_admitted(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target_id: Option<u64>,
) -> bool {
    let Some(actor) = sim.entities().get(actor_id) else {
        return false;
    };
    if actor.berserk.is_active()
        || !control.can_order(actor.owner())
        || !sim.local_techno_controllable_with(control, actor_id, rules)
    {
        return false;
    }
    match target_id {
        // The ally test (`Is_Ally_ByObject @ 0x004F9A90`) has no identity
        // check: in a group, Ctrl+Alt on a member guards that member.
        Some(target_id) => {
            actor.category() != EntityCategory::Aircraft
                && sim.entities().get(target_id).is_some_and(|target| {
                    crate::map::houses::is_allied_with(
                        sim.house_alliances().as_map(),
                        sim.interner().resolve(actor.owner()),
                        sim.interner().resolve(target.owner()),
                    )
                })
        }
        None => sim.local_techno_is_active_with(control, actor_id, rules),
    }
}

/// Techno What_Action on a Cell's Ctrl+Alt rung (`0x00700815..0x007008A3`):
/// whether `actor_id` answers GuardArea (0x1A) on `cell`, ahead of the move
/// rungs, as `viewer` sees it. The class wrappers then keep it, except:
/// - over a shrouded Cell centre a Foot's wrapper turns it into Move or
///   NoMove ([`Simulation::foot_cell_shroud_action`]), as the move rungs
///   answer there;
/// - a Building with a rally line turns it into Move (`0x0044774B`); any
///   other Building's wrapper (`0x00447540`) keeps it, shroud or not.
///
/// The hover, the Foot click and the Building click all ask this.
///
/// [`Simulation::foot_cell_shroud_action`]: crate::sim::world::Simulation::foot_cell_shroud_action
pub fn cell_guard_area_action(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    viewer: Option<InternedId>,
    cell: (u16, u16),
) -> bool {
    cell_guard_area_action_with(
        sim,
        &sim.control_projection(),
        rules,
        actor_id,
        viewer,
        cell,
    )
}

pub fn cell_guard_area_action_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    viewer: Option<InternedId>,
    cell: (u16, u16),
) -> bool {
    let Some(actor) = sim.entities().get(actor_id) else {
        return false;
    };
    let rewritten = if actor.category() == EntityCategory::Structure {
        sim.interner()
            .object_type(actor.type_ref(), rules)
            .is_some_and(|object| object.has_rally_line())
    } else {
        viewer.is_some_and(|viewer| {
            sim.foot_cell_shroud_action(viewer, actor_id, cell, rules)
                .is_some()
        })
    };
    !rewritten && guard_area_admitted(sim, control, rules, actor_id, None)
}

/// Infantry's garrison arm (`0x0051E668..0x0051E6B1`): `actor_id` may
/// occupy the `CanBeOccupied=` building `building_id`
/// ([`crate::sim::passenger::can_enter_transport`]). It ignores Foot's
/// answer, save Shift's ToggleSelect, which returns first (`0x0051E453`),
/// and only Ctrl without Shift refuses it (`0x0051E3B0..0x0051E42A`): Alt
/// and Ctrl+Shift+Alt garrison, Ctrl and Ctrl+Alt do not. Cursor and click
/// ask it alike.
pub fn infantry_garrisons(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    building_id: u64,
    modifier: OrderModifier,
    force_move_key: bool,
) -> bool {
    infantry_garrisons_with(
        sim,
        &sim.control_projection(),
        rules,
        actor_id,
        building_id,
        modifier,
        force_move_key,
    )
}

pub fn infantry_garrisons_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    building_id: u64,
    modifier: OrderModifier,
    force_move_key: bool,
) -> bool {
    !matches!(
        modifier,
        OrderModifier::ForceFire | OrderModifier::GuardArea
    ) && sim
        .entities()
        .get(building_id)
        .filter(|target| target.category() == EntityCategory::Structure)
        .and_then(|target| sim.interner().object_type(target.type_ref(), rules))
        .is_some_and(|object| object.can_be_occupied)
        && object_key_action_with(
            sim,
            control,
            rules,
            actor_id,
            building_id,
            Some(building_id),
            modifier,
            force_move_key,
        ) != Some(ObjectKeyAction::ToggleSelect)
        && sim.can_enter_transport(rules, actor_id, building_id)
}
/// The selected Engineers whose click on `target` is DisarmBomb
/// (`InfantryClass::What_Action_OnObject`, 0x0051E462): their first action
/// over an object carrying a bomb their player sees, whoever owns it.
/// `InfantryClass::ClickedAction_Object` (0x0051F190) sends it as Attack, so
/// the DefuseKit shot defuses the bomb; it refuses the Engineer's own body.
pub fn disarm_bomb_engineers(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    selected: &[u64],
    target: u64,
    player: InternedId,
) -> Vec<u64> {
    let bombed = sim
        .entities()
        .get(target)
        .is_some_and(|entity| entity.bomb().is_some());
    // Ares InfantryClass_GetActionOnObject2 (10056C00, hook 0x51E488) skips
    // a bomb that is not `IvanBomb.Detachable`.
    if !bombed || !sim.bomb_detachable(target, rules) || !sim.bomb_seen_by(target, player) {
        return Vec::new();
    }
    selected
        .iter()
        .copied()
        .filter(|&id| {
            id != target
                && sim.entities().get(id).is_some_and(|e| {
                    e.category() == EntityCategory::Infantry
                        && sim
                            .interner()
                            .object_type(e.type_ref(), rules)
                            .is_some_and(|o| o.engineer)
                })
        })
        .collect()
}

/// The action [`attack_action`] answers, shared by cursor and click. When it
/// is the action of the object that owns the cursor, a click dispatches
/// Attack and NoMove to every receiver; Select, and 0 over an object the
/// player may select and has not, select that object instead
/// (`DisplayClass::BandBox_LeftUp` `0x004ABDD3..0x004ABE11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttackAction {
    None,
    Select,
    Attack,
    NoMove,
    Rally,
    /// Move (1) over an object: an Aircraft's own Cell action under it
    /// (`0x00417D7C`), which its ClickedAction sends to Foot's Move arm.
    Move,
    /// GuardArea (0x1A): a player's negative-damage Infantry turns Attack on
    /// a Cell into this action (Infantry51F838..51F85B).
    GuardArea,
    /// AttackSupport (0x3B): a player's healing Unit's Attack on a Cell
    /// (`0x007404FD..0x00740522`). SetCursorFromAction (`0x004AAE90`) has no
    /// case for it, so it shows the arrow (row 0), and Foot's ClickedAction_Cell
    /// (`0x004D7D50`) takes its default case (`0x004D8237`): the click is
    /// consumed and sends nothing.
    AttackSupport,
}

/// Techno6FFEC0's disguise and real-owner admission,70025D..70041E.
/// Native friendly-attack grants also override a disguise refusal.
/// All consumers ask this through the existing action owner.
/// IsAlly reads the real owner and the asking House's directional mask;
/// display friendliness alone cannot decide whether to attack or select.
pub fn object_attack_is_admitted(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target_id: u64,
) -> bool {
    object_attack_is_admitted_with(sim, &sim.control_projection(), rules, actor_id, target_id)
}

pub fn object_attack_is_admitted_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target_id: u64,
) -> bool {
    use crate::sim::combat::combat_weapon;

    let Some(actor) = sim.entities().get(actor_id) else {
        return false;
    };
    let Some(target) = sim.entities().get(target_id) else {
        // Terrain has no House (Object4104A0) and IsDisguisedTo426430
        // returns false. Neither restriction applies to a real Terrain.
        return crate::sim::movement::ground_pose::target_get_coords(
            TargetKind::Entity(target_id),
            sim.entities(),
            sim.voxel_anims(),
            sim.terrain_objects(),
            None,
        )
        .is_some();
    };
    let allied = combat_weapon::is_ally_by_object(
        Some(sim.house_alliances()),
        sim.interner(),
        actor.owner(),
        target.owner(),
    );
    //70025D..70030F: this is the firing blink, not the reacquisition timer.
    let disguise_admitted =
        rules.general.attack_cursor_on_disguise
            || sim
                .interner()
                .object_type(target.type_ref(), rules)
                .is_some_and(|target_type| target_type.perma_disguise)
            || target.seldom.disguise.as_ref().is_some_and(|disguise| {
                disguise.blink_remaining(sim.session().binary_frame()) != 0
            })
            || !target.is_disguised_to(
                actor.owner(),
                Some(sim.fog()),
                Some(sim.house_alliances()),
                sim.interner(),
            )
            || (target
                .disguise_house(
                    true,
                    if control.is_named_seat() {
                        control.local_command_house()
                    } else {
                        sim.session().current_house()
                    },
                    false,
                )
                .is_none()
                && sim.fires_at_terrain(
                    actor_id,
                    &TargetKind::Entity(target_id),
                    rules,
                    Some(rules.overlay_registry()),
                ));
    if !allied && disguise_admitted {
        return true;
    }
    let Some(kind) = sim.interner().object_type(actor.type_ref(), rules) else {
        return false;
    };
    if kind.attacks_friendlies() {
        return true;
    }
    let cells = sim
        .resolved_terrain()
        .map(crate::map::resolved_terrain::NativeCellQuery::isolated);
    let weapon = combat_weapon::select_weapon_against_in_query(
        rules,
        actor,
        kind,
        &combat_weapon::attacker_facts(actor, kind),
        Some(&TargetKind::Entity(target_id)),
        sim.entities(),
        sim.terrain_objects(),
        sim.overlay_grid(),
        sim.session().binary_frame(),
        sim.interner(),
        cells.as_ref(),
        Some(sim.house_alliances()),
    )
    .and_then(|(_, weapon)| weapon);
    let ivan_transport = weapon
        .as_ref()
        .is_some_and(|weapon| weapon.warhead.ivan_bomb)
        && sim
            .interner()
            .object_type(target.type_ref(), rules)
            .is_some_and(|target| target.passengers > 0);
    (kind.attack_cursor_on_friendlies && !ivan_transport)
        || (weapon.as_ref().is_some_and(|weapon| weapon.warhead.sonic)
            && target.category() != EntityCategory::Structure
            && target.parasite.is_infested())
}

/// What_Action_OnObject's attack rung without Ctrl (`0x00700400..0x0070043E`)
/// needs the object's type (vt+0x88) to be `LegalTarget=` (`+0x231`,
/// `0x0070042E`) or TechnoClass vt+0x398 (asked at `0x007002EE`,
/// [`Simulation::fires_at_terrain`]) to answer yes. For a Terrain object the
/// type is its TerrainType (retail: only `VEINHOLE` is `LegalTarget=`); a
/// Techno uses its own ObjectType byte.
///
/// [`Simulation::fires_at_terrain`]: crate::sim::world::Simulation::fires_at_terrain
fn object_target_is_legal(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target_id: u64,
) -> bool {
    let legal_target = match sim.terrain_objects().get(target_id) {
        Some(terrain) => rules
            .terrain_object_type_case_insensitive(sim.interner().resolve(terrain.type_ref()))
            .is_some_and(|terrain| terrain.legal_target),
        None => sim.entities().get(target_id).is_some_and(|target| {
            sim.interner()
                .object_type_in_category(target.type_ref(), target.category().into(), rules)
                .is_some_and(|kind| kind.legal_target)
        }),
    };
    legal_target
        || sim.fires_at_terrain(
            actor_id,
            &TargetKind::Entity(target_id),
            rules,
            Some(rules.overlay_registry()),
        )
}

/// The attack rung of the actor's What_Action and the tail it falls to.
///
/// Object target (`TechnoClass::What_Action_OnObject @ 0x006FFEC0`): the
/// rung is a human player's (`0x007003ED`), for an armed actor (`Is_Armed`,
/// vt+0x2AC) or an `Infiltrate=` infantryman (`0x00700444..0x00700474`), and
/// asks its control capability (vt+0xA0) or its selected weapon's range
/// (`0x0070047A..0x0070049A`). Unless `forced`, a shot ILLEGAL to the actor
/// leaves the rung as well ([`shot_is_illegal`]); `forced` is the force-fire
/// key, which What_Action reads itself (`0x00700048..0x00700072`): Ctrl,
/// alone or in the Ctrl+Alt chord. Off the rung, the tail
/// (`0x0070056C..0x007005E6`) answers 0 when an armed human player's object
/// points at another house's object, or for a loaner (`+0x3D4`) the player
/// owns (`+0x41A`); otherwise Select for an object the player may select
/// (vt+0x138) that is neither selected (`+0x83`) nor warped out (vt+0x1D4),
/// and 0 for any other.
///
/// Cell target (`TechnoClass::What_Action_OnCell @ 0x00700600`): the rung is
/// a human player's too (`0x007008A6..0x007008B3`), and the caller has asked
/// the weapon ([`armed_action`]); control or range answers Attack
/// (`0x007009F3..0x00700A44`). A rejected rung continues at the Cell
/// movement tail (`0x00700AB7`), which callers resolve through
/// `cell_move_action` and `ordinary_cell_move_goal`. Any other house's object
/// answers 0 there (`0x00700AB7..0x00700AC4`).
///
/// Before that tail, a second rung (`0x00700A46..0x00700AA8`) answers Attack
/// when vt+0x398 accepts the cell (an `IsARock=` overlay under a
/// `TerrainFire=` weapon) and control or range holds; the unforced callers ask
/// it with the first through [`Simulation::cell_attack_rung_admits`].
///
/// This asks no ROF or reload. Over an object a Foot's shroud rung comes
/// next ([`shrouded_object_action`]); so far it is [`base_action`]. Then
/// the class post-processing below. See
/// the original DetermineAction/Unit/Foot/Techno and Display action corpus
/// in tools/spatial_oracle/bunker_attack_action.json.
///
/// The real-owner ally gate and its shared weapon/type grants are handled by
/// [`object_attack_is_admitted`]. A different allied House therefore takes
/// the identity-sensitive tail, then the existing class postprocessing.
///
/// Unforced, an object target must pass [`object_target_is_legal`] and
/// [`object_attack_is_admitted`]. Both cursor and click use that answer.
///
/// [`Simulation::cell_attack_rung_admits`]: crate::sim::world::Simulation::cell_attack_rung_admits
pub fn attack_action(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target: &TargetKind,
    forced: bool,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> AttackAction {
    attack_action_with(
        sim,
        &sim.control_projection(),
        &[],
        rules,
        actor_id,
        target,
        forced,
        overlay_registry,
    )
}

pub fn attack_action_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    selected: &[u64],
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target: &TargetKind,
    forced: bool,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> AttackAction {
    let mut action = base_action(
        sim,
        control,
        selected,
        rules,
        actor_id,
        target,
        forced,
        overlay_registry,
    );
    let Some(actor) = sim.entities().get(actor_id) else {
        return action;
    };
    let Some(kind) = sim.interner().object_type(actor.type_ref(), rules) else {
        return action;
    };
    // InfantryClass::What_Action_OnObject's healer arm replaces Foot's
    // answer after the Engineer's refusal of an Attack (0x0051E6B4..0x0051E6D5,
    // [`infantry_attack_action`]): GuardArea over itself (0x0051E748), whose
    // click is `object_guard_command`, and AttackSupport over a Terrain
    // object (0x0051E797), whose click guards the healer
    // (`attack_support_command`). Its rows over a Techno are
    // [`healer_object_action`]'s.
    if !(kind.engineer && action == AttackAction::Attack)
        && let TargetKind::Entity(target_id) = *target
    {
        if target_id == actor_id && sim.infantry_healer_guards_itself(control, actor_id, rules) {
            return AttackAction::GuardArea;
        }
        if healer_supports_over_terrain(sim, control, rules, actor_id, target_id) {
            return AttackAction::AttackSupport;
        }
    }
    let human = control.can_order(actor.owner());
    let armed = crate::sim::combat::combat_weapon::is_armed(
        actor,
        kind,
        sim.entities(),
        rules,
        sim.interner(),
    );
    let infiltrator = actor.category() == EntityCategory::Infantry && kind.infiltrate;
    let healing_weapon = human
        && matches!(
            actor.category(),
            EntityCategory::Unit | EntityCategory::Infantry
        )
        && crate::sim::combat::combat_weapon::weapon_damage_value(
            actor,
            kind,
            sim.entities(),
            rules,
            sim.interner(),
        ) < 0;
    let healing_unit = actor.category() == EntityCategory::Unit && healing_weapon;
    // UnitClass::What_Action_OnCell 0x007404FD..0x00740522: a player's Unit
    // whose GetWeaponDamageValue(-1) (0x006F3970) is negative, an IFV with an
    // Engineer, turns Foot's Attack on a Cell into AttackSupport (0x3B), which
    // every later Unit rung returns unchanged (0x0074072B..0x0074075F).
    if action == AttackAction::Attack && healing_unit && matches!(target, TargetKind::Cell(..)) {
        action = AttackAction::AttackSupport;
    }
    // gamemd.exe InfantryClass::What_Action_OnCell 0x0051F838..0x0051F85B:
    // the same negative GetWeaponDamageValue(-1) instead answers GuardArea,
    // before the deploy-fire rungs. Object healing has its own class ladder.
    if action == AttackAction::Attack
        && actor.category() == EntityCategory::Infantry
        && healing_weapon
        && matches!(target, TargetKind::Cell(..))
    {
        action = AttackAction::GuardArea;
    }
    // UnitClass::What_Action_OnObject's healer arm (0x0073FD7C)
    // asks Is_Ally_ByObject (0x004F9A90), which refuses a Terrain object's
    // null House, so the answer is 0 (0x00740115) and the Foot tail below
    // makes it NoMove. A Techno target's healer arm is
    // `Simulation::unit_repair_action`.
    if healing_unit
        && let TargetKind::Entity(target_id) = *target
        && sim.terrain_objects().get(target_id).is_some()
    {
        action = AttackAction::None;
    }
    // UnitClass::What_Action_OnObject 0x0073FE48: a Unit that is not IsActive
    // (0x007010D0; a Robot Tank without its control) turns Foot's Attack over
    // an object into Move where it may crush it (a crusher, and
    // Is_Crushable_By 0x005F6CD0), otherwise Select (0x0073FE3B).
    if action == AttackAction::Attack
        && actor.category() == EntityCategory::Unit
        && let TargetKind::Entity(target_id) = *target
        && !sim.local_techno_is_active_with(control, actor_id, rules)
    {
        action = if crate::sim::combat::veterancy::is_crusher(actor.veterancy.rank_kind(), kind)
            && sim.object_crushable_by_unit(actor_id, target_id, rules)
        {
            AttackAction::Move
        } else {
            AttackAction::Select
        };
    }
    // Unit74077F..7407E5 /740389..7403E8: the fully deployed
    // SimpleDeployer repeats SelectWeapon(NULL), then range. This returns
    // Action2, unlike the Techno control/range Action0 branch above.
    if action == AttackAction::Attack
        && actor.category() == EntityCategory::Unit
        && kind.is_simple_deployer
        && actor.is_fully_deployed()
        && (!kind.deploy_fire
            || !resolved_unit_in_range(
                sim,
                actor_id,
                target,
                Some(rules),
                sim.resolved_terrain(),
                overlay_registry,
                None,
            ))
    {
        action = AttackAction::NoMove;
    }
    // A player's Deployer= infantryman in Doing 27..30 (Type+0xEC8,
    // +0x6C4) keeps Attack only for a DeployFire= type (+0x6AC) whose
    // SelectWeapon(NULL) weapon reaches the target, else NoMove: over an
    // object CanFireAt (vt+0x3A8, Infantry51EB81..51EC11), on a Cell
    // IsCloseEnough3D (vt+0x164 0x6F7970, which asks CanFireAt on the Cell
    // under the Cell's centre; Infantry51F8BB..51F94E).
    if action == AttackAction::Attack
        && actor.category() == EntityCategory::Infantry
        && human
        && kind.deployer
        && actor.infantry_deploy_doing()
        && (!kind.deploy_fire
            || !resolved_unit_in_range(
                sim,
                actor_id,
                target,
                Some(rules),
                sim.resolved_terrain(),
                overlay_registry,
                None,
            ))
    {
        action = AttackAction::NoMove;
    }
    // Infantry51EE3B..51EEEF: a player's Infiltrate= infantryman's Attack is
    // Capture over a building it may infiltrate, which its producers ask
    // first (Simulation::infiltrator_building_action); otherwise it is 0
    // while he is unarmed (51F04E..51F05C).
    if action == AttackAction::Attack
        && infiltrator
        && human
        && !armed
        && let TargetKind::Entity(target_id) = *target
        && !sim.infiltrator_building_action_with(control, actor_id, target_id, rules)
    {
        action = AttackAction::None;
    }
    // Over an object, the Foot class tails turn 0 into another action: NoMove
    // for a player's Unit or Infantry it may control, and an Aircraft's own
    // Cell action under the object, using the tactical viewer for shared control.
    if action == AttackAction::None
        && let TargetKind::Entity(target_id) = *target
    {
        action = if aircraft_cell_attack_under_object(
            sim,
            control,
            selected,
            rules,
            actor_id,
            target_id,
            overlay_registry,
        ) {
            AttackAction::Attack
        } else if let Some(viewer) = if control.is_named_seat() {
            control.local_command_house()
        } else {
            context_actor_viewer(sim, actor.owner())
        } {
            match sim.foot_object_class_action_with(
                control,
                viewer,
                actor_id,
                target_id,
                crate::sim::world::MoveAction::None,
                rules,
            ) {
                // Harvest is a Unit's Cell answer, never an object's.
                crate::sim::world::MoveAction::None
                | crate::sim::world::MoveAction::Harvest
                | crate::sim::world::MoveAction::EnterTunnel => AttackAction::None,
                crate::sim::world::MoveAction::Move => AttackAction::Move,
                crate::sim::world::MoveAction::NoMove => AttackAction::NoMove,
            }
        } else {
            AttackAction::None
        };
    }
    // Attack over an Immune= type (vt+0x88 +0x233) is NoMove at the end of
    // the Unit (74041B..74049A) and Aircraft (417F4A..417F63) object
    // actions. An Aircraft's ClickedAction refuses it (417C12); a Unit's
    // moves to the object or a Cell near it (Foot4D74E0,
    // Simulation::object_move_click). The Infantry tail (51F160..51F179)
    // follows its C4, weapon-cursor and Ivan arms, so it is the last arm of
    // infantry_attack_action.
    // RESIDUAL: the Unit's Attack reaches 740486 only when vt+0x310
    // (0x00700D10, 74041B..74042E) admits it, and is 0 otherwise. That test
    // refuses a Unit in a tube (Foot +0x684 >= 0) whose vt+0x4E4
    // (0x00736D50) answers yes, and a Unit whose vt+0x37C (0x00746C90)
    // answers yes (`GameEntity::is_under_emp`): one under EMP or one counting
    // down art `DeathFrames=`. Not ported. Stock EMP is UNREACHABLE:
    // EMPulseClass::Apply (0x004C5718) is reached only from the unreferenced
    // constructor 0x004C52B0. A death-counting Unit has Health 0 and cannot be
    // selected (0x006F32D3). `DeployToFire=` is not in retail RULESMD, and
    // for a human's Unit CanDeployNow needs it (its TickTank branch is
    // computer-only), so that arm is DORMANT.
    if action == AttackAction::Attack
        && matches!(
            actor.category(),
            EntityCategory::Unit | EntityCategory::Aircraft
        )
        && target_is_immune(sim, rules, target)
    {
        action = AttackAction::NoMove;
    }
    if actor.category() == EntityCategory::Structure {
        // Building447366..4473C7 /4476F3..447749 inspect GetWeapon(0),
        // irrespective of SelectWeapon. These are class post-processing of
        // Attack, not a replacement range owner. A Tiberian Sun limpet mine
        // takes no attack order either: Firestorm 2.0 `BuildingClass::
        // What_Action` tests `IsLimpetMine=` in the same list (object
        // `0x0042ECC6`, cell `0x0042EF65`; `sim::limpet`).
        if action == AttackAction::Attack
            && let Some(weapon) = crate::sim::combat::combat_weapon::get_weapon(
                actor,
                kind,
                0,
                sim.entities(),
                rules,
                sim.interner(),
            )
            && (rules
                .weapon_projectile(weapon)
                .is_some_and(|projectile| !projectile.ag)
                || kind.emp_pulse_cannon
                || kind.is_limpet_mine
                || actor.mission.current().known()
                    == Some(crate::sim::mission::MissionType::Selling))
        {
            action = AttackAction::None;
        }
        if action == AttackAction::Attack && target_is_immune(sim, rules, target) {
            // Object447512..447527; the Cell wrapper has no such target.
            action = AttackAction::NoMove;
        }
        if action == AttackAction::None
            && matches!(target, TargetKind::Cell(..))
            && kind.has_rally_line()
            && human
        {
            // Cell44774B..447768; existing factory destination owner commits it.
            action = AttackAction::Rally;
        }
    }
    action
}

/// [`attack_action`] before the class rungs: Techno's rung and tail and,
/// over an object, Foot's shroud rung. It is the answer each class
/// What_Action over an object starts from (Unit `0x0073FD62`, Infantry
/// `0x0051E44C`, Aircraft `0x00417CD3`), which Infantry's C4 and
/// infiltration arms test for Attack (`cmp ebp,5` at `0x0051E9F1` and
/// `0x0051EE62`, [`infantry_arm_attacks`]).
fn base_action(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    selected: &[u64],
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target: &TargetKind,
    forced: bool,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> AttackAction {
    let Some(actor) = sim.entities().get(actor_id) else {
        return AttackAction::None;
    };
    // gamemd.exe TechnoClass::What_Action_OnCell @0x00700600 (700609)
    // and What_Action_OnObject @0x006FFEC0 (6FFEC9) refuse berserk before
    // modifier and weapon checks. The class wrappers own action 0's fallback.
    if actor.berserk.is_active() {
        return AttackAction::None;
    }
    let Some(kind) = sim.interner().object_type(actor.type_ref(), rules) else {
        return AttackAction::None;
    };
    let human = control.can_order(actor.owner());
    let armed = crate::sim::combat::combat_weapon::is_armed(
        actor,
        kind,
        sim.entities(),
        rules,
        sim.interner(),
    );
    let infiltrator = actor.category() == EntityCategory::Infantry && kind.infiltrate;
    let admitted = match target {
        TargetKind::Entity(target_id) => {
            human
                && (armed || infiltrator)
                && (forced
                    || (object_attack_is_admitted_with(sim, control, rules, actor_id, *target_id)
                        && object_target_is_legal(sim, rules, actor_id, *target_id)))
        }
        TargetKind::Cell(..) => human,
    };
    // TechnoClass::What_Action_OnObject's tail (`0x0070056C..0x007005E6`):
    // Select over an object the player may select that is not selected,
    // unless an armed player's object points at another House's, or at its
    // own loaner. The warp arm (`0x006FFF03..0x006FFF8A`) asks the same
    // without the target's own warp test (`0x007005CD`).
    let selects = |target_id: u64, warp_test: bool| {
        sim.entities().get(target_id).is_some_and(|object| {
            !(armed && human && object.owner() != actor.owner())
                && !(actor.is_mission_only()
                    && if control.is_named_seat() {
                        control.local_command_house() == Some(actor.owner())
                    } else {
                        actor.seldom.discovery.owned_by_current_house()
                    })
                && (if control.is_named_seat() {
                    sim.object_is_selectable_for_viewer(
                        target_id,
                        rules,
                        control.local_command_house(),
                    )
                } else {
                    sim.object_is_selectable(target_id, rules)
                })
                && (if control.is_named_seat() {
                    !selected.contains(&target_id)
                } else {
                    !object.seldom.selection.is_selected()
                })
                && !(warp_test && object.is_warped_out())
        })
    };
    // An object being warped out (vt+0x1D4) answers before the attack rung:
    // 0 on a Cell (`0x00700731`; warping in too, `0x00700743`), and over an
    // object the tail's Select, else 0. The class tails below still run on
    // the answer; none turns its 0 into NoMove, as the object is not
    // controllable (vt+0xA0, `0x00700C40`), but a Building's Cell tail still
    // answers its rally.
    // NPATCH (NPExt bug-fix changelog item 28, issue #2979): the warp rung
    // also catches a still-warping-in actor over an entity target. Native
    // limits the warp-in arm to Cell targets, so a pre-emergence chrono
    // legionnaire fell through to the attack rung, whose pure weapon-range
    // alternative showed a force-attack cursor over friendlies.
    let warping = if rules.npatch_fixes() {
        actor.is_warped_out() || actor.is_warping_in()
    } else {
        actor.is_warped_out() || (actor.is_warping_in() && matches!(target, TargetKind::Cell(..)))
    };
    let mut action = if warping {
        match *target {
            TargetKind::Entity(target_id) if selects(target_id, false) => AttackAction::Select,
            _ => AttackAction::None,
        }
    } else if admitted
        && (sim.local_techno_controllable_with(control, actor_id, rules)
            || resolved_unit_in_range(
                sim,
                actor_id,
                target,
                Some(rules),
                sim.resolved_terrain(),
                overlay_registry,
                Some(target),
            ))
        && (forced || !shot_is_illegal(sim, rules, actor_id, target))
        // Ares3.0 hooks700536/7008D4 ->1004A460/1004A430 leave
        // this rung for NoManualFire. Keep the original selection/Foot
        // fallback below; a Unit's rejected object attack becomes NoMove,
        // whose click still moves near the object. Do not gate CanFire or
        // received simulation missions: auto-targeting/scripts bypass UI.
        // Infantry's C4 and infiltration arms ask this Attack too
        // ([`infantry_arm_attacks`]).
        && !kind.no_manual_fire()
    {
        AttackAction::Attack
    } else if let TargetKind::Entity(target_id) = *target
        && selects(target_id, true)
    {
        AttackAction::Select
    } else {
        AttackAction::None
    };
    if action != AttackAction::None
        && let TargetKind::Entity(target_id) = *target
        && let Some(shrouded) = shrouded_object_action(sim, control, rules, actor_id, target_id)
    {
        action = match shrouded {
            crate::sim::world::MoveAction::Move => AttackAction::Move,
            crate::sim::world::MoveAction::NoMove => AttackAction::NoMove,
            crate::sim::world::MoveAction::None
            | crate::sim::world::MoveAction::Harvest
            | crate::sim::world::MoveAction::EnterTunnel => AttackAction::None,
        };
    }
    action
}

/// Whether Infantry's C4 and infiltration arms see Attack over `target_id`
/// (`cmp ebp,5` at `0x0051E9F1` and `0x0051EE62`): no key rung answers
/// ([`object_key_action`]; Ctrl+Shift+Alt's Move, as Shift clears Ctrl at
/// `0x007000AC..0x007000B4`), and the unforced [`base_action`] is Attack, so
/// they refuse where Techno's rung does (an ILLEGAL shot without the
/// Infiltrate grant, `NoManualFire=`) or Foot's shroud rung answers Move or
/// NoMove. Cursor and click ask it alike.
pub fn infantry_arm_attacks(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target_id: u64,
    modifier: OrderModifier,
    force_move_key: bool,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> bool {
    infantry_arm_attacks_with(
        sim,
        &sim.control_projection(),
        &[],
        rules,
        actor_id,
        target_id,
        modifier,
        force_move_key,
        overlay_registry,
    )
}

pub fn infantry_arm_attacks_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    selected: &[u64],
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target_id: u64,
    modifier: OrderModifier,
    force_move_key: bool,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> bool {
    object_key_action_with(
        sim,
        control,
        rules,
        actor_id,
        target_id,
        Some(target_id),
        modifier,
        force_move_key,
    )
    .is_none()
        && base_action(
            sim,
            control,
            selected,
            rules,
            actor_id,
            &TargetKind::Entity(target_id),
            false,
            overlay_registry,
        ) == AttackAction::Attack
}

/// Whether an Aircraft's 0 over the object `target_id` becomes Attack. The
/// Aircraft wrapper asks its own What_Action on the Cell under the object
/// (`0x00417D7C..0x00417DCB`, [`Simulation::object_coords_cell`]): Aircraft
/// `0x00417F80`, a human player's only, through Foot's shroud wrapper
/// (`0x004DDDE0`) to Techno `0x00700600`, whose unforced Attack rung
/// (`0x007008A6..0x007009F1`, [`Simulation::cell_attack_rung_admits`]) answers
/// over a destroyable cliff or another house's Wall its `Wall=` warhead may hit
/// (retail Harrier and Black Eagle warheads have it), and whose TerrainFire
/// rung (`0x00700A46`) answers over an `IsARock=` overlay for a `TerrainFire=`
/// weapon, each with the forced shot's tail at the Cell. A shrouded Cell takes
/// the Attack back (`0x004DDE64..0x004DDEBE`). Aircraft `0x00417FB1` and
/// `0x00417DCD` keep it only with a weapon in slot 0 (vt+0x3F8). The Immune
/// rung then tests the object (`0x00417F4A`), and the click sends the Attack to
/// Foot `0x004D74E0` as an attack on the object
/// ([`object_attack_click_command`]).
///
/// RESIDUAL: the slot-0 test stands on the rung's current weapon. Trigger: an
/// aircraft type with a Secondary but no Primary weapon (none in retail, whose
/// aircraft all carry a Primary). Effect: Attack where native answers 0.
///
/// [`Simulation::object_coords_cell`]: crate::sim::world::Simulation::object_coords_cell
/// [`Simulation::cell_attack_rung_admits`]: crate::sim::world::Simulation::cell_attack_rung_admits
fn aircraft_cell_attack_under_object(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    selected: &[u64],
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target_id: u64,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> bool {
    let Some(actor) = sim
        .entities()
        .get(actor_id)
        .filter(|actor| actor.category() == EntityCategory::Aircraft)
    else {
        return false;
    };
    let Some(cell) = sim.object_coords_cell(target_id) else {
        return false;
    };
    let Some(viewer) = (if control.is_named_seat() {
        control.local_command_house()
    } else {
        context_actor_viewer(sim, actor.owner())
    }) else {
        return false;
    };
    sim.clicked_cell_is_shrouded(viewer, cell) == Ok(false)
        && sim.cell_attack_rung_admits_with(control, actor_id, cell, rules, overlay_registry)
        && attack_action_with(
            sim,
            control,
            selected,
            rules,
            actor_id,
            &TargetKind::Cell(cell.0, cell.1),
            true,
            overlay_registry,
        ) == AttackAction::Attack
}

/// [`attack_action`] for an armed actor: the Ctrl branch (`forced`), and a
/// building's unforced one. An unarmed receiver answers `None` and keeps its
/// ordinary action paths. Cell7008BD reads GetCurrentWeapon, which also
/// resolves an occupied building's firing occupant; Object700468 asks
/// virtual IsArmed.
pub fn armed_action(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target: &TargetKind,
    forced: bool,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> Option<AttackAction> {
    armed_action_with(
        sim,
        &sim.control_projection(),
        &[],
        rules,
        actor_id,
        target,
        forced,
        overlay_registry,
    )
}

pub fn armed_action_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    selected: &[u64],
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target: &TargetKind,
    forced: bool,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> Option<AttackAction> {
    let actor = sim.entities().get(actor_id)?;
    let object = sim.interner().object_type(actor.type_ref(), rules)?;
    let armed = match target {
        TargetKind::Cell(..) => crate::sim::combat::combat_weapon::current_weapon(
            actor,
            object,
            sim.entities(),
            rules,
            sim.interner(),
        )
        .is_some(),
        TargetKind::Entity(_) => crate::sim::combat::combat_weapon::is_armed(
            actor,
            object,
            sim.entities(),
            rules,
            sim.interner(),
        ),
    };
    armed.then(|| {
        attack_action_with(
            sim,
            control,
            selected,
            rules,
            actor_id,
            target,
            forced,
            overlay_registry,
        )
    })
}

/// Resolved attack receiver batch. These are ephemeral input decisions;
/// source state and mutation authority remain with Simulation.
pub struct AttackDispatch {
    pub receivers: std::collections::BTreeSet<u64>,
    pub commands: Vec<Command>,
    pub consumed: bool,
    pub select_fallback: bool,
    /// DetermineAction's object answered Select, so BandBox_LeftUp selects the
    /// target and dispatches nothing (`0x004ABDD3`).
    pub selects: bool,
}

/// The keys a healer's object action reads ([`crate::sim::world::HealArmKeys`]):
/// Alt, the ForceMove binding (held for Ctrl+Alt too), and the Foot answer
/// the infantry tail keeps (`0x0051E776..0x0051E782`): Ctrl+Alt's admitted
/// GuardArea or a Move, which Alt's key rung ([`object_key_action`]) or, in
/// a campaign, Foot's shroud rung over a shrouded object gives
/// (`shroud_moves`, [`base_action`]).
fn heal_arm_keys(
    key_action: Option<ObjectKeyAction>,
    modifier: OrderModifier,
    force_move_key: bool,
    shroud_moves: bool,
) -> crate::sim::world::HealArmKeys {
    crate::sim::world::HealArmKeys {
        force_move: matches!(
            modifier,
            OrderModifier::ForceMove | OrderModifier::GuardArea
        ) || (modifier == OrderModifier::AttackMove && force_move_key),
        guard_area: key_action == Some(ObjectKeyAction::GuardArea),
        moves: key_action == Some(ObjectKeyAction::Move) || shroud_moves,
    }
}

/// Ctrl forcing Techno What_Action_OnObject's attack rung (`0x0070021A`):
/// Ctrl, or Ctrl+Alt whose key rungs refused (`0x00700191..0x00700217`).
pub fn ctrl_forces_attack_rung(
    modifier: OrderModifier,
    key_action: Option<ObjectKeyAction>,
) -> bool {
    key_action.is_none()
        && matches!(
            modifier,
            OrderModifier::ForceFire | OrderModifier::GuardArea
        )
}

/// Infantry What_Action's healer self arm (`0x0051E748`) as the cursor and the
/// click ask it: [`attack_action`]'s GuardArea over the actor itself, with
/// `forced` when Ctrl forces the attack rung ([`ctrl_forces_attack_rung`]),
/// which a healing Engineer refuses first.
pub fn healer_guards_itself(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    selected: &[u64],
    rules: &crate::rules::ruleset::RuleSet,
    actor: u64,
    forced: bool,
) -> bool {
    attack_action_with(
        sim,
        control,
        selected,
        rules,
        actor,
        &TargetKind::Entity(actor),
        forced,
        None,
    ) == AttackAction::GuardArea
}

/// Infantry What_Action's healer arm over a Terrain object (`0x0051E797`):
/// the object has no House, so the ally test (`0x004F9A90`) refuses it and a
/// human player's healer answers AttackSupport. The arm comes after Foot's
/// What_Action, so it replaces the key rungs' Move, NoMove or GuardArea
/// too; only Shift's ToggleSelect returns before it (`0x0051E453`), and
/// the Engineer's refusal (`0x0051E6B4`) tests only an Attack answer, which
/// no key rung gives. The cursor and the click share it.
pub fn healer_supports_over_terrain(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    actor: u64,
    terrain: u64,
) -> bool {
    sim.terrain_objects().get(terrain).is_some()
        && sim.entities().get(actor).is_some_and(|entity| {
            sim.infantry_heal_action_with(
                control,
                actor,
                terrain,
                entity.owner(),
                Default::default(),
                rules,
            ) == Some(crate::sim::world::InfantryHealAction::AttackSupport)
        })
}

/// A healer's action over another Techno, which the cursor and the click
/// share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealerAction {
    /// A Unit's repair arm ([`crate::sim::world::Simulation::unit_repair_action`]).
    Unit(crate::sim::world::UnitRepairAction),
    /// An Infantryman's heal arm
    /// ([`crate::sim::world::Simulation::infantry_heal_action`]).
    Infantry(crate::sim::world::InfantryHealAction),
}

/// A healer's object action: a Unit's repair arm or an Infantryman's heal
/// arm, which InfantryClass::What_Action_OnObject reaches only after the
/// rows before it ([`infantry_rows_precede_heal_arm`]).
pub fn healer_object_action(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor: u64,
    target: u64,
    issuing_house: InternedId,
    modifier: OrderModifier,
    force_move_key: bool,
) -> Option<HealerAction> {
    healer_object_action_with(
        sim,
        &sim.control_projection(),
        &[],
        rules,
        actor,
        target,
        issuing_house,
        modifier,
        force_move_key,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn healer_object_action_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    selected: &[u64],
    rules: &crate::rules::ruleset::RuleSet,
    actor: u64,
    target: u64,
    issuing_house: InternedId,
    modifier: OrderModifier,
    force_move_key: bool,
) -> Option<HealerAction> {
    let key_action = object_key_action_with(
        sim,
        control,
        rules,
        actor,
        target,
        Some(target),
        modifier,
        force_move_key,
    );
    // Without a key answer Foot's is the base action, which the shroud rung
    // makes Move or NoMove (`0x004DDED0`).
    let shroud_moves = key_action.is_none()
        && base_action(
            sim,
            control,
            selected,
            rules,
            actor,
            &TargetKind::Entity(target),
            ctrl_forces_attack_rung(modifier, key_action),
            None,
        ) == AttackAction::Move;
    let keys = heal_arm_keys(key_action, modifier, force_move_key, shroud_moves);
    if sim.entities().get(actor)?.category() != EntityCategory::Infantry {
        return sim
            .unit_repair_action_with(control, actor, target, issuing_house, keys, rules)
            .map(HealerAction::Unit);
    }
    // The arm answers nothing for an infantryman that does not heal, so ask
    // it before the rows that precede it.
    let action =
        sim.infantry_heal_action_with(control, actor, target, issuing_house, keys, rules)?;
    (!infantry_rows_precede_heal_arm(
        sim,
        control,
        selected,
        rules,
        actor,
        target,
        modifier,
        force_move_key,
        ctrl_forces_attack_rung(modifier, key_action),
    ))
    .then_some(HealerAction::Infantry(action))
}

/// The rows InfantryClass::What_Action_OnObject answers over `target` before
/// its healer arm: an Engineer's DisarmBomb (`0x0051E462..0x0051E49B`) and
/// building rows (`0x0051E49E..0x0051E665`), the garrison rung
/// (`0x0051E668..0x0051E6A5`) and the Engineer's refusal of an Attack base
/// action (`0x0051E6B4..0x0051E6D5`), `forced` when Ctrl forces it.
#[allow(clippy::too_many_arguments)]
fn infantry_rows_precede_heal_arm(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    selected: &[u64],
    rules: &crate::rules::ruleset::RuleSet,
    actor: u64,
    target: u64,
    modifier: OrderModifier,
    force_move_key: bool,
    forced: bool,
) -> bool {
    let Some(entity) = sim.entities().get(actor) else {
        return false;
    };
    let engineer = sim
        .interner()
        .object_type(entity.type_ref(), rules)
        .is_some_and(|object| object.engineer);
    (engineer
        && (!disarm_bomb_engineers(sim, rules, &[actor], target, entity.owner()).is_empty()
            || sim
                .engineer_building_action_with(control, actor, target, rules)
                .is_some()
            || base_action(
                sim,
                control,
                selected,
                rules,
                actor,
                &TargetKind::Entity(target),
                forced,
                None,
            ) == AttackAction::Attack))
        || infantry_garrisons_with(sim, control, rules, actor, target, modifier, force_move_key)
}

/// The order one receiver commits for a Move click's destination.
/// ClickedMission (`0x006FFBE0`) promotes Move to attack-move (mission 29)
/// while the attack-move chord or toggle is on (`0x00731BF0`) and the
/// receiver can attack-move (vt+0x4C0), and the event keeps the click's
/// destination, a Cell or the object (`0x006FFDA5..0x006FFDE6`). The
/// promotion is per object: a unit whose type refuses it keeps the plain Move
/// it committed, even when the rest of the group attack-moves.
pub fn move_click_command(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    order_mode: OrderMode,
    entity_id: u64,
    destination: TargetKind,
) -> Command {
    let attack_move =
        order_mode == OrderMode::AttackMove && entity_can_attack_move(sim, Some(rules), entity_id);
    match destination {
        _ if attack_move => Command::AttackMove {
            entity_id,
            target: None,
            destination: Some(destination),
        },
        TargetKind::Cell(target_rx, target_ry) => Command::Move {
            entity_id,
            target_rx,
            target_ry,
        },
        TargetKind::Entity(target_id) => Command::MoveToObject {
            entity_id,
            target_id,
        },
    }
}

/// The command one selected unit commits for a tactical click on an object.
///
/// ClickedMission (`0x006FFBE0`) promotes the committed **Attack** to
/// attack-move as readily as a committed Move, gated per object on its own
/// type predicate, and the event keeps the clicked object as its target
/// (`0x004D76B1..0x004D76C1`). `Assign_Target_Command` stores it as MegaTarget
/// and answers Attack, so the unit attacks it as an attack-mover; a member
/// whose type refuses attack-move commits the plain attack. A forced
/// Attack is promoted too: in the attack-move mode (`0x00B0FE58`, set by
/// `0x00731AF0`) `Is_Attack_Move_Chord_Active @ 0x00731BF0` passes before
/// it reads any key, so Ctrl there attack-moves onto the object.
pub fn object_click_payload(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    order_mode: OrderMode,
    attacker_id: u64,
    target_id: u64,
) -> Option<Command> {
    object_click_payload_with(
        sim,
        &sim.control_projection(),
        rules,
        order_mode,
        attacker_id,
        target_id,
    )
}

pub fn object_click_payload_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    order_mode: OrderMode,
    attacker_id: u64,
    target_id: u64,
) -> Option<Command> {
    let actor = sim.entities().get(attacker_id)?;
    // gamemd.exe InfantryClass::ClickedAction_Object 0x0051F190 (51F1C7)
    // and UnitClass::ClickedAction_Object 0x00738890 (7388D5) reject self Attack.
    if attacker_id == target_id
        && matches!(
            actor.category(),
            EntityCategory::Infantry | EntityCategory::Unit
        )
    {
        return None;
    }
    // gamemd.exe FootClass::ClickedAction_Object 0x004D769F..0x004D76C1:
    // the resulting Attack5 asks IsActive7010D0 before ClickedMission.
    // Infantry capture/sabotage return before this owner; Cell Attack4D80B1
    // and Building44343C do not have this Foot gate. Never recheck on receipt.
    if actor.category() != EntityCategory::Structure
        && !sim.local_techno_is_active_with(control, attacker_id, rules)
    {
        return None;
    }
    Some(match order_mode {
        OrderMode::AttackMove if entity_can_attack_move(sim, Some(rules), attacker_id) => {
            Command::AttackMove {
                entity_id: attacker_id,
                target: Some(TargetKind::Entity(target_id)),
                destination: None,
            }
        }
        _ => Command::Attack {
            attacker_id,
            target_id,
        },
    })
}

/// Infantry51E9C1..51EB21 post-processes an admitted Attack5. Weapon
/// cursor actions64/71 remain Attack commands; C4 action16 plants a charge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfantryAttackAction {
    Attack,
    Sabotage,
    WeaponDemolish,
    AirStrike,
    Select,
    Infiltrate,
    NoMove,
}

pub fn infantry_attack_action(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target_id: u64,
) -> Option<InfantryAttackAction> {
    infantry_attack_action_with(sim, &sim.control_projection(), rules, actor_id, target_id)
}

pub fn infantry_attack_action_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target_id: u64,
) -> Option<InfantryAttackAction> {
    use crate::sim::combat::combat_weapon;
    let actor = sim.entities().get(actor_id)?;
    if actor.category() != EntityCategory::Infantry {
        return None;
    }
    let object = sim.interner().object_type(actor.type_ref(), rules)?;
    // Infantry51E6B4..51E6D5 refuses any Attack left after the Engineer
    // building/disarm prefixes. Ctrl cannot turn DefuseKit into a gun.
    if object.engineer {
        return Some(InfantryAttackAction::NoMove);
    }
    // The target is a Techno or, under Ctrl, a Terrain object, which the C4
    // and weapon-cursor arms below read as no building and no Unit.
    let target = sim.entities().get(target_id);
    if target.is_none() && sim.terrain_objects().get(target_id).is_none() {
        return None;
    }
    if let Some(target) = target {
        let hover = HoverTargetKindWithId {
            stable_id: target_id,
            kind: if target.category() == EntityCategory::Structure {
                HoverTargetKind::EnemyStructure
            } else {
                HoverTargetKind::EnemyUnit
            },
        };
        if let Some(c4) = infantry_c4_action_with(sim, control, rules, actor_id, &hover, true) {
            return Some(match c4 {
                InfantryC4Action::Sabotage => InfantryAttackAction::Sabotage,
                InfantryC4Action::Attack => InfantryAttackAction::Attack,
            });
        }
    }
    let cells = sim
        .resolved_terrain()
        .map(crate::map::resolved_terrain::NativeCellQuery::isolated);
    let (_, weapon) = combat_weapon::select_weapon_against_in_query(
        rules,
        actor,
        object,
        &combat_weapon::attacker_facts(actor, object),
        Some(&TargetKind::Entity(target_id)),
        sim.entities(),
        sim.terrain_objects(),
        sim.overlay_grid(),
        sim.session().binary_frame(),
        sim.interner(),
        cells.as_ref(),
        Some(sim.house_alliances()),
    )?;
    let weapon = weapon?.weapon;
    if weapon.sabotage_cursor {
        return Some(
            if target.is_some_and(|target| {
                target.category() == EntityCategory::Unit
                    && target.bunker.link().installed_in().is_some()
            }) {
                InfantryAttackAction::Select
            } else {
                InfantryAttackAction::WeaponDemolish
            },
        );
    }
    // Infantry51EAD2..51EB21: anything the airstrike arm accepts keeps Attack
    // and returns before the tail below. Phobos
    // `TechnoClass_WhatAction_AllowAirstrike` (`0x51EAE0`) replaces the
    // building-only `CanC4` test: `AllowAirstrike` decides, defaulting to
    // `CanC4` for a building and to targetable for every other kind, while
    // `InvisibleInGame` still refuses a building.
    if weapon.mig_attack_cursor {
        #[cfg(feature = "phobos")]
        let air_strike = target.is_some_and(|target| {
            sim.interner()
                .object_type(target.type_ref(), rules)
                .is_some_and(|object| {
                    let building = target.category() == EntityCategory::Structure;
                    object.allows_airstrike(building) && !(building && object.invisible_in_game)
                })
        });
        #[cfg(not(feature = "phobos"))]
        let air_strike = target.is_some_and(|target| {
            target.category() == EntityCategory::Structure
                && sim
                    .interner()
                    .object_type(target.type_ref(), rules)
                    .is_some_and(|building| building.can_c4 && !building.invisible_in_game)
        });
        return Some(if air_strike {
            InfantryAttackAction::AirStrike
        } else {
            InfantryAttackAction::Attack
        });
    }
    // Infantry51EE54..51EEEF only rewrites an admitted Attack. The
    // simulation already owns CanInfiltrate and building admission.
    if sim.infiltrator_building_action_with(control, actor_id, target_id, rules) {
        return Some(InfantryAttackAction::Infiltrate);
    }
    // Infantry51F160..51F179: the Attack left is NoMove over an Immune=
    // type. A player's Crazy Ivan has returned at his bomb arm
    // (51EB24..51EB7E) before it.
    if !(object.ivan && control.can_order(actor.owner()))
        && target_is_immune(sim, rules, &TargetKind::Entity(target_id))
    {
        return Some(InfantryAttackAction::NoMove);
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfantryC4Action {
    Attack,
    Sabotage,
}

/// The type-C4 arm of Infantry What_Action51E9C1..51EB21, which needs the
/// Attack it is handed (`admitted_attack`, `cmp ebp,5` at `0x0051E9F1`):
/// unforced, [`infantry_arm_attacks`]. A non-vehicle building
/// terminates this arm even when CanC4/InvisibleInGame leave action Attack;
/// it must not fall through to the later infiltration arm (51EE54).
/// Shared by click dispatch and cursor feedback. Rank-granted C4 remains
/// outside the existing type-C4 input path.
pub fn infantry_c4_action(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    hover: &HoverTargetKindWithId,
    admitted_attack: bool,
) -> Option<InfantryC4Action> {
    infantry_c4_action_with(
        sim,
        &sim.control_projection(),
        rules,
        actor_id,
        hover,
        admitted_attack,
    )
}

pub fn infantry_c4_action_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    hover: &HoverTargetKindWithId,
    admitted_attack: bool,
) -> Option<InfantryC4Action> {
    if !admitted_attack {
        return None;
    }
    let actor = sim.entities().get(actor_id)?;
    let target = sim.entities().get(hover.stable_id)?;
    if actor.category() != EntityCategory::Infantry
        || target.category() != EntityCategory::Structure
        || !control.can_order(actor.owner())
        || !sim.interner().object_type(actor.type_ref(), rules)?.c4
    {
        return None;
    }
    let building = sim.interner().object_type(target.type_ref(), rules)?;
    // Building virtual+80: 457620 -> BuildingType465D40, not invulnerability.
    if building.is_1x1_with_undeploy() {
        return None;
    }
    Some(if building.can_c4 && !building.invisible_in_game {
        InfantryC4Action::Sabotage
    } else {
        InfantryC4Action::Attack
    })
}

/// [`Simulation::entry_click_action`] under the base action the key rungs
/// ([`object_key_action`]) and [`attack_action`] give:
/// - Shift's ToggleSelect (8) returns first (`0x0051E453`), and Ctrl+Alt's
///   GuardArea (0x1A) skips every entry row;
/// - Alt answers Move (1) first (`0x007001E9`), in the Ctrl+Shift+Alt chord
///   too, which only the passenger rows take, as they take the Move or
///   NoMove Foot's shroud rung makes of Shift's or Alt's answer in a
///   campaign;
/// - otherwise [`attack_action`], forced under Ctrl: Select (7) takes every
///   row, and Attack (5) none. Every other answer takes only the passenger
///   rows: an armed player's object over another house's object (0,
///   `0x0070056C`) or a selected one. Ctrl leaves the attack rung to the
///   tail for an actor neither armed nor `Infiltrate=`
///   (`0x00700444..0x00700474`), so an Engineer's Ctrl over a carrier still
///   asks it.
///
/// A player's deployed `Deployer=` infantryman (Doing 27..30) answers NoMove
/// (2) for a Move before the rows (`0x0051EB81..0x0051EBD7`).
///
/// RESIDUAL: Ctrl+Alt skips the rows also where its guard rung refuses (an
/// Aircraft, `0x007001B4..0x007001BA`) and Alt's Move answers, or where the
/// campaign shroud rung rewrites it; natively the rows that take Alt's Move
/// take those. Cursor and click skip them alike. Trigger: Ctrl+Alt by an
/// Aircraft over a friendly object it may enter, or over a shrouded carrier
/// in a campaign; rare.
///
/// [`Simulation::entry_click_action`]: crate::sim::world::Simulation::entry_click_action
pub fn entry_action(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target_id: u64,
    modifier: OrderModifier,
    force_move_key: bool,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> Option<crate::sim::world::EntryClickAction> {
    entry_action_with(
        sim,
        &sim.control_projection(),
        &[],
        rules,
        actor_id,
        target_id,
        modifier,
        force_move_key,
        overlay_registry,
    )
}

pub fn hovered_entry_action(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    selected: &[u64],
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    hover: &HoverTargetKindWithId,
    modifier: OrderModifier,
    force_move_key: bool,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> Option<crate::sim::world::EntryClickAction> {
    use crate::sim::world::EntryClickAction;

    let grind_only = match hover.kind {
        HoverTargetKind::FriendlyStructure | HoverTargetKind::FriendlyUnit => false,
        // TacticalPick classifies for the represented House. The delegated
        // actor may still enter its own Grinder (Infantry 0x0051F0AF,
        // Unit 0x00740122), even when that House is hostile to the viewer.
        HoverTargetKind::EnemyStructure if sim.session().has_custom_control_grants() => {
            let actor = sim.entities().get(actor_id)?;
            let target = sim.entities().get(hover.stable_id)?;
            if actor.owner() != target.owner() {
                return None;
            }
            true
        }
        _ => return None,
    };
    let action = entry_action_with(
        sim,
        control,
        selected,
        rules,
        actor_id,
        hover.stable_id,
        modifier,
        force_move_key,
        overlay_registry,
    )?;
    (!grind_only || action == EntryClickAction::Grind).then_some(action)
}

fn entry_action_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    selected: &[u64],
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target_id: u64,
    modifier: OrderModifier,
    force_move_key: bool,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> Option<crate::sim::world::EntryClickAction> {
    use crate::sim::world::EntryBaseAction;
    if modifier == OrderModifier::GuardArea {
        return None;
    }
    let key = object_key_action_with(
        sim,
        control,
        rules,
        actor_id,
        target_id,
        Some(target_id),
        modifier,
        force_move_key,
    );
    let (base, moves) = match key {
        Some(ObjectKeyAction::ToggleSelect | ObjectKeyAction::GuardArea) => return None,
        Some(ObjectKeyAction::Move) => (EntryBaseAction::Other, true),
        Some(ObjectKeyAction::NoMove) => (EntryBaseAction::Other, false),
        None => match attack_action_with(
            sim,
            control,
            selected,
            rules,
            actor_id,
            &TargetKind::Entity(target_id),
            modifier == OrderModifier::ForceFire,
            overlay_registry,
        ) {
            AttackAction::Select => (EntryBaseAction::Select, false),
            AttackAction::Attack => return None,
            action => (EntryBaseAction::Other, action == AttackAction::Move),
        },
    };
    if moves
        && sim.entities().get(actor_id).is_some_and(|actor| {
            actor.category() == EntityCategory::Infantry
                && control.can_order(actor.owner())
                && actor.infantry_deploy_doing()
                && sim
                    .interner()
                    .object_type(actor.type_ref(), rules)
                    .is_some_and(|object| object.deployer)
        })
    {
        return None;
    }
    sim.entry_click_action_with(control, actor_id, target_id, base, rules)
}

/// Ares 3.0 `10049690` (hook `0x51E7BF`): whether `actor` captures the
/// vehicle `target`, for the cursor and the click alike, while Ares plays.
pub fn vehicle_capture_action(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    actor: u64,
    target: u64,
    modifier: OrderModifier,
    force_move_key: bool,
) -> bool {
    // Shift and the admitted Ctrl+Alt GuardArea return before51E7A6.
    rules.ares()
        && !matches!(
            object_key_action_with(
                sim,
                control,
                rules,
                actor,
                target,
                Some(target),
                modifier,
                force_move_key
            ),
            Some(ObjectKeyAction::ToggleSelect | ObjectKeyAction::GuardArea)
        )
        && sim.ares_vehicle_capture_action(control, actor, target, rules)
}

/// The data capability shared by self-click, self-hover and the deploy key.
/// `UnitClass::What_Action_OnObject @ 0x0074000B` admits `IsSimpleDeployer`
/// to the deploy action; `CanDeploySlashUnload @ 0x00700E81` reads that same
/// UnitType flag. Deploy/undeploy transitions do not remove the capability.
/// The simulation owns command admission and the deployment lifecycle.
pub fn is_simple_deploy_unit(
    entity: &crate::sim::game_entity::GameEntity,
    object: &crate::rules::object_type::ObjectType,
) -> bool {
    entity.category() == EntityCategory::Unit && object.is_simple_deployer
}

/// The deploy key's per-object admission (`deploy_key_commands`'s filter):
/// a controllable or active object the game's `CanDeploySlashUnload
/// 0x00700D50` admits, and not berserk. The windowed walk and the API's
/// `abilities{unit}` rows share this one owner.
pub fn deploy_key_admits(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    id: u64,
) -> bool {
    (sim.local_techno_controllable_with(control, id, rules)
        || sim.local_techno_is_active_with(control, id, rules))
        && sim.can_deploy_slash_unload(id, rules)
        && sim
            .entities()
            .get(id)
            .is_some_and(|entity| !entity.berserk.is_active())
}

/// The deploy key's per-object event for an object it admits: DEPLOY event
/// opcode9 (vt+0x374(9), `0x00730D15`), whose receiver queues Mission Unload16.
/// The historical `DeployMcv` wire name also carries a SimpleDeployer toggle,
/// a transport's empty or loaded order and a tank bunker's deploy out.
/// The walk admits a bunkered unit only through IsActive (vt+0x9C):
/// vt+0xA0 refuses a bunker link, and a box never selects one, but a click
/// does. The windowed deploy key and the API's `abilities{unit}` rows share
/// this one owner.
pub fn deploy_key_command(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    entity_id: u64,
    local_owner: Option<InternedId>,
) -> Option<Command> {
    let entity = sim.entities().get(entity_id)?;
    let local_owner = if sim.session().has_custom_control_grants() {
        if !control.can_order(entity.owner()) {
            return None;
        }
        control.local_command_house()
    } else {
        local_owner
    };
    let obj = rules.and_then(|rules| sim.interner().object_type(entity.type_ref(), rules));
    match entity.category() {
        // Selection730B28..730B5E sends Event9 for an occupied Building.
        // Its native receiver owns NULL setters and Unload; self-click keeps
        // the separate MEGAMISSION/absorber admission in transport_orders.
        EntityCategory::Structure => (!entity.passenger_role().occupants().is_empty()
            && local_owner.is_none_or(|owner| control.can_order_from(entity.owner(), owner)))
        .then_some(Command::DeployMcv { entity_id }),
        EntityCategory::Infantry => Some(Command::ToggleInfantryDeploy { entity_id }),
        // A unit in a tank bunker deploys out of it: its Unload's bunker arm
        // (`0x0073D63B`) runs before the transport arm.
        EntityCategory::Unit if entity.bunker.link().installed_in().is_some() => {
            Some(Command::DeployMcv { entity_id })
        }
        // Unit D emits Event9 without a cargo-count test (`0x00730D15` →
        // `0x006FFE00`); self-click keeps its separate loaded-only admission.
        // Native controls: tools/spatial_oracle/ground_transport_deploy.json.
        EntityCategory::Unit if obj.is_some_and(|object| object.passengers > 0) => {
            Some(Command::DeployMcv { entity_id })
        }
        _ => {
            // Aircraft and other deployers retain their existing routing.
            unload_command_with(sim, control, entity, obj, local_owner).or_else(|| {
                let object = obj?;
                (is_simple_deploy_unit(entity, object)
                    || object.deploys_into.is_some()
                    || rules.is_some_and(|rules| {
                        crate::sim::deploy::unit_fires_on_deploy(sim.interner(), entity, rules)
                    }))
                .then_some(Command::DeployMcv { entity_id })
            })
        }
    }
}

/// Permanent validity check for a guarding mobile unit: dead, dying, limbo,
/// captured/mind-controlled, inside a transport, or non-armed/healer units
/// cannot hold a guard assignment. The Guard Zone key's arming and the API's
/// `MODE_GUARD_ZONE` eligibility share this one owner.
pub fn guard_unit_alive<'a>(
    sim: &'a crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    rules: &'a crate::rules::ruleset::RuleSet,
    id: u64,
    owner: InternedId,
) -> Option<(&'a GameEntity, &'a crate::rules::object_type::ObjectType)> {
    let entity = sim.entities().get(id)?;
    if !entity.is_alive()
        || entity.death.is_dying()
        || entity.lifecycle.in_limbo()
        || !control.can_order_from(entity.owner(), owner)
        || entity.passenger_role().is_inside_transport()
        || !matches!(
            entity.category(),
            EntityCategory::Infantry | EntityCategory::Unit | EntityCategory::Aircraft
        )
    {
        return None;
    }
    let object = sim.interner().object_type(entity.type_ref(), rules)?;
    let armed = object.primary().is_some()
        || crate::sim::combat::combat_weapon::is_armed(
            entity,
            object,
            sim.entities(),
            rules,
            sim.interner(),
        );
    if !armed {
        return None;
    }
    // Exclude pure healers (negative primary weapon damage) so repair/medic
    // units are not ordered to attack enemies.
    let heals = crate::sim::combat::combat_weapon::weapon_damage_value(
        entity,
        object,
        sim.entities(),
        rules,
        sim.interner(),
    ) < 0;
    if heals {
        return None;
    }
    Some((entity, object))
}

/// The factory half of the Guard Zone key's candidate admission: a live,
/// orderable structure whose type is a guard factory (an Aircraft, Infantry
/// or Unit factory, or a unit-reload pad). The windowed client's guard
/// candidates and the API's `MODE_GUARD_ZONE` eligibility share this owner.
pub fn guard_factory_alive<'a>(
    sim: &'a crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    rules: &'a crate::rules::ruleset::RuleSet,
    id: u64,
    owner: InternedId,
) -> Option<(&'a GameEntity, &'a crate::rules::object_type::ObjectType)> {
    let entity = sim.entities().get(id)?;
    if entity.category() != EntityCategory::Structure
        || !entity.is_alive()
        || entity.death.is_dying()
        || entity.lifecycle.in_limbo()
        || !control.can_order_from(entity.owner(), owner)
    {
        return None;
    }
    let object = sim.interner().object_type(entity.type_ref(), rules)?;
    let guard_factory = matches!(
        object.factory_type(),
        Some(
            crate::rules::object_type::FactoryType::AircraftType
                | crate::rules::object_type::FactoryType::InfantryType
                | crate::rules::object_type::FactoryType::UnitType
        )
    ) || object.unit_reload;
    guard_factory.then_some((entity, object))
}

/// Temporary controllability check: missile spawners mid-launch
/// (`0 < count < SpawnsNumber`), EMP'd/immobilized units, and warping chrono
/// units fail this temporarily without losing their guard zone assignment.
pub fn guard_unit_orderable_now(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    id: u64,
    entity: &GameEntity,
) -> bool {
    !entity.berserk.is_active()
        && !entity.is_warped_out()
        && !entity.is_mission_only()
        && sim.local_techno_controllable_with(control, id, rules)
        && sim.local_techno_is_active_with(control, id, rules)
}

/// Techno What_Action's Detonate rung (`0x006FFF8D..0x00700003`) for the
/// lone selected (`[0xA8ECC8] == 1`) `target` over itself, past the berserk
/// and warp exits (`0x006FFEC9`, `0x006FFF03`): its bomb may go off on a
/// click ([`crate::sim::world::Simulation::bomb_detonate_action`]). The
/// carrier's owner is not asked: a player may set off a bomb on a selected
/// enemy. Cursor and click share it; both ask an Engineer's DisarmBomb
/// first (Infantry `0x0051E462`). The click sends the DETONATE event
/// (`Simulation::encode_detonate_record`), with no voice.
///
/// RESIDUALS: only Infantry and Units are represented. Native also answers
/// it for an Aircraft or Building carrier, whose class ladders VERA does not
/// route through this rung, and a player's healer Unit (negative weapon
/// damage) over itself answers Select first (`0x0073FDF0..0x0073FE3B`).
/// Shift's ToggleSelect, which native asks after this rung, is asked first.
pub fn self_detonates(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    selected_ids: &[u64],
    target: u64,
) -> bool {
    // Ares 3.0 IvanBombsA (10056D30, hook 0x6FFEC0) answers before the
    // berserk and warp exits; the click's berserk and deactivation refusals
    // let Detonate through (0x51F1D8, 0x7388EB, 0x4D74EC: 10056BF0,
    // 10056DA0, 1004CBC0).
    let exits = |entity: &crate::sim::game_entity::GameEntity| {
        !rules.ares() && (entity.berserk.is_active() || entity.is_warped_out())
    };
    selected_ids == [target]
        && sim.entities().get(target).is_some_and(|entity| {
            matches!(
                entity.category(),
                EntityCategory::Infantry | EntityCategory::Unit
            ) && !exits(entity)
        })
        && sim.bomb_detonate_action(target, rules)
}

/// What a Deactivated (`+0x1C8`) object answers over an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AresDeactivatedAction {
    Detonate,
    Select,
    None,
}

/// Ares hooks at the head of each class What_Action over an object (Unit
/// `0x73FD5A`, Infantry `0x51E440`, Aircraft `0x417CCB`, Building
/// `0x447218`; Ares.dll `1004CF50`, `1004CC30`, `1004CB00`, `1004CB70`):
/// a Deactivated `actor` answers `TechnoExt::GetDeactivatedAction @
/// 10044AD0` alone, None when it is not Deactivated. Detonate over itself as
/// the lone selection when its bomb may be set off ([`self_detonates`]),
/// Select over an allied (`HouseClass::IsAlliedWith`) selectable object,
/// else 0. None without Ares.
pub fn ares_deactivated_action(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    selected: &[u64],
    actor: u64,
    target: u64,
) -> Option<AresDeactivatedAction> {
    ares_deactivated_action_with(
        sim,
        &sim.control_projection(),
        rules,
        selected,
        actor,
        target,
    )
}

pub fn ares_deactivated_action_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    selected: &[u64],
    actor: u64,
    target: u64,
) -> Option<AresDeactivatedAction> {
    if !rules.ares() {
        return None;
    }
    let actor = sim
        .entities()
        .get(actor)
        .filter(|actor| actor.deactivated.is_offline())?;
    Some(if self_detonates(sim, rules, selected, target) {
        AresDeactivatedAction::Detonate
    } else if sim.entities().get(target).is_some_and(|target| {
        sim.house_alliances()
            .is_allied(sim.interner(), actor.owner(), target.owner())
    }) && (if control.is_named_seat() {
        sim.object_is_selectable_for_viewer(target, rules, control.local_command_house())
    } else {
        sim.object_is_selectable(target, rules)
    }) {
        AresDeactivatedAction::Select
    } else {
        AresDeactivatedAction::None
    })
}

/// Ares 3.0 InfantryClass_GetActionOnObject_EMP (Ares.dll `10053DB0`, hook
/// at InfantryClass::What_Action_OnObject's entry `0x0051E3B0`, resuming at
/// its return `0x0051F187`): an Infantryman whose type is `Deployer=`
/// (`+0xEC8`) answers NoDeploy (0x1E) over itself while under EMP (vt+0x37C),
/// whatever the selection and keys. It precedes every other rung: Ares'
/// Deactivated hook (`0x0051E440`, [`ares_deactivated_action`]), the healer
/// self arm, the bomb and Techno's self rung. False without Ares.
pub fn ares_emp_deployer_refuses_itself(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor: u64,
    target: u64,
) -> bool {
    rules.ares()
        && actor == target
        && sim.entities().get(actor).is_some_and(|entity| {
            entity.category() == EntityCategory::Infantry
                && entity.is_under_emp()
                && sim
                    .interner()
                    .object_type(entity.type_ref(), rules)
                    .is_some_and(|object| object.deployer)
        })
}

/// Ares 3.0 BuildingClass_GetActionOnObject_TargetABuilding (`100171B0`,
/// hook `0x44725F`): the building `id` answers Enter over the building
/// `target` when its occupants may traverse there (canTraverseTo
/// `10011690`), while Ares plays. The cursor asks it too.
pub fn ares_trench_enter(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    id: u64,
    target: u64,
) -> bool {
    ares_trench_enter_with(sim, &sim.control_projection(), rules, id, target)
}

pub fn ares_trench_enter_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    id: u64,
    target: u64,
) -> bool {
    if !rules.ares() || !sim.ares_can_traverse_to(id, target, rules) {
        return false;
    }
    if !sim.session().has_custom_control_grants() {
        return true;
    }
    sim.object_coords_cell(target)
        .and_then(|cell| sim.encode_ares_trench_redirect_record(id, cell))
        .is_some_and(|record| {
            sim.can_issue_local_command_with(
                control,
                &Command::SynchronizedRecord { record },
                rules,
            )
        })
}

use crate::rules::object_type::ObjectType;
use crate::sim::game_entity::GameEntity;

/// Resolve self-click/cursor unload and the aircraft deploy key.
/// Unit transport D is handled by dispatch's separate Event9 route.
/// Structures unload their actual occupants or an InfantryAbsorb Cargo;
/// mobile transports retain their passenger-count gate.
/// The same projection authorizes the transport for the cursor and the key.
pub fn unload_command(
    sim: &crate::sim::world::Simulation,
    entity: &GameEntity,
    obj: Option<&ObjectType>,
    local_owner: Option<InternedId>,
) -> Option<Command> {
    unload_command_with(sim, &sim.control_projection(), entity, obj, local_owner)
}

pub fn unload_command_with(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    entity: &GameEntity,
    obj: Option<&ObjectType>,
    local_owner: Option<InternedId>,
) -> Option<Command> {
    let can_order = match local_owner {
        Some(owner) => control.can_order_from(entity.owner(), owner),
        None if sim.session().has_custom_control_grants() => control.can_order(entity.owner()),
        None => true,
    };
    if !can_order {
        return None;
    }
    let obj = obj?;
    let has_passengers = entity
        .passenger_role()
        .cargo()
        .is_some_and(|cargo| !cargo.is_empty());
    let can_unload = match entity.category() {
        // Building44731C..447358 reads independent Cargo+114 and Occupants+694.
        EntityCategory::Structure => {
            !entity.passenger_role().occupants().is_empty()
                || (obj.infantry_absorb && has_passengers)
        }
        EntityCategory::Unit => obj.passengers > 0 && has_passengers,
        // Aircraft417DCD..417DDA keeps Self while the hold (+0x114) holds
        // anyone, whatever Passengers=: a Carryall's cargo too.
        EntityCategory::Aircraft => has_passengers,
        EntityCategory::Infantry => false,
    };
    if !can_unload {
        return None;
    }
    Some(Command::UnloadPassengers {
        transport_id: entity.stable_id(),
    })
}
/// Preserve the native owner test for stock self-clicks. A custom seat
/// projects the same actor permission as its eventual command.
pub fn context_owns_actor(
    sim: &crate::sim::world::Simulation,
    actor: &GameEntity,
    local_owner: InternedId,
) -> bool {
    sim.control_projection()
        .can_order_from(actor.owner(), local_owner)
}
/// Infantry51EC14..51EC9F blocks Doing27..31 only when Type+6C4
/// (UndeployDelay) > -1; Type+6A8 (DeployFireWeapon) is unrelated.
/// Unit740015..74003F blocks an empty mobile transport outside a tank bunker
/// (`+0x2E4`, `0x00740023`). Both answer NoDeploy30 rather than a self
/// action. The D-key's receiver is separate.
fn self_deploy_is_blocked(
    entity: &crate::sim::game_entity::GameEntity,
    object: &crate::rules::object_type::ObjectType,
) -> bool {
    (entity.category() == EntityCategory::Infantry
        && object.deployer
        && object.undeploy_delay > -1
        && entity
            .infantry_sprite_pose()
            .is_some_and(|(doing, _)| (27..=31).contains(&doing)))
        || (entity.category() == EntityCategory::Unit
            && object.passengers > 0
            && !object.is_simple_deployer
            && entity.bunker.link().installed_in().is_none()
            && !object.no_manual_unload()
            && entity
                .passenger_role()
                .cargo()
                .is_none_or(|cargo| cargo.is_empty()))
}
/// The command a click on the one selected object issues when it clicks
/// itself. `TechnoClass::What_Action_OnObject` returns ACTION_SELF only when
/// the target is the acting object, exactly one object is selected
/// (`[0xA8ECC8] == 1`, `0x007000C1`) and its owner is the current player
/// (`0x007000B9..0x007000DF`). With more selected, a click on one of them
/// takes the tail (`0x0070056C..0x007005E6`), whose 0 over a selected object
/// (`0x007005BF`) a player's Unit or Infantryman turns into NoMove
/// (`0x007403EB`, `0x0051F05E`), as the cursor shows. NoMove dispatches
/// (`0x004ABE88`): each receiver asks its own What_Action, the others move
/// near the clicked one and a Unit refuses itself (`0x007388D5..0x007388E8`),
/// so the click selects nothing ([`object_click_release`]).
///
/// Shared self-action admission for click and hover. Transport cargo,
/// factory primary and simple deployment keep their existing owners; the
/// blocked Infantry/empty-transport suffix is self_deploy_is_blocked.
///
/// A Unit's self action answers NoDeploy where Unit What_Action's site
/// tests refuse it (`Simulation::unit_self_deploy_site_refused`: a
/// DeploysInto unit's placement, a loaded transport's first-passenger land
/// and height) or CanDeploySlashUnload does (`0x0073FFEA`)
/// ([`self_deploy_is_refused`]). In Planning Mode (`0x00AC4CF4`) a Unit's or
/// Infantryman's every self action answers NoDeploy
/// (`Planning__AllowsAction 0x00637DB0`, called at `0x0073FEA0`,
/// `0x0051EC1B`, `0x0051ECA4`); a building's or aircraft's is unaffected.
/// NoDeploy orders nothing.
pub fn self_click_command(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
    local_owner: InternedId,
    selected_ids: &[u64],
    hover: Option<&HoverTargetKindWithId>,
    planning: bool,
) -> Option<Command> {
    self_click_command_with(
        sim,
        &sim.control_projection(),
        rules,
        registry,
        local_owner,
        selected_ids,
        hover,
        planning,
    )
}

pub fn self_click_command_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
    local_owner: InternedId,
    selected_ids: &[u64],
    hover: Option<&HoverTargetKindWithId>,
    planning: bool,
) -> Option<Command> {
    let target = hover?;
    if planning_refuses_self(sim, control, local_owner, selected_ids, target, planning)
        || self_is_warped_out(sim, target)
    {
        return None;
    }
    // Ares hooks 0x73FD5A, 0x51E440, 0x417CCB and 0x447218 answer a
    // Deactivated object's What_Action over itself with GetDeactivatedAction
    // 10044AD0 (Detonate or Select), never Self, so it neither deploys nor
    // repacks.
    if rules.ares()
        && sim
            .entities()
            .get(target.stable_id)
            .is_some_and(|entity| entity.deactivated.is_offline())
    {
        return None;
    }
    self_action(sim, control, rules, local_owner, selected_ids, target)
        .filter(|_| !unit_refuses_deploy(sim, rules, registry, target.stable_id))
}

/// The lone selected object's NoDeploy (0x1E) over itself: a refused self
/// action ([`self_deploy_is_refused`]), or one blocked before it
/// ([`self_deploy_is_blocked`], [`is_simple_deploy_unit`]). Cursor and click
/// share it. The release dispatches NoDeploy, so a click on it orders and
/// selects nothing (`0x004ABE88`).
pub fn self_answers_no_deploy(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
    local_owner: InternedId,
    selected_ids: &[u64],
    target: &HoverTargetKindWithId,
    planning: bool,
) -> bool {
    self_answers_no_deploy_with(
        sim,
        &sim.control_projection(),
        rules,
        registry,
        local_owner,
        selected_ids,
        target,
        planning,
    )
}

pub fn self_answers_no_deploy_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
    local_owner: InternedId,
    selected_ids: &[u64],
    target: &HoverTargetKindWithId,
    planning: bool,
) -> bool {
    !self_is_warped_out(sim, target)
        && (self_deploy_is_refused(
            sim,
            control,
            rules,
            registry,
            local_owner,
            selected_ids,
            target,
            planning,
        ) || (selected_ids == [target.stable_id]
            && sim.entities().get(target.stable_id).is_some_and(|entity| {
                control.can_order_from(entity.owner(), local_owner)
                    && sim
                        .interner()
                        .object_type(entity.type_ref(), rules)
                        .is_some_and(|object| {
                            self_deploy_is_blocked(entity, object)
                                || is_simple_deploy_unit(entity, object)
                        })
            })))
}

/// Techno's warp arm (`0x006FFF03..0x006FFF8A`) precedes the self rung
/// (`0x007000B9`): an object being warped out (a Chronosphere's warp-out,
/// which leaves it selected) answers 0 over itself, as it is selected, so it
/// neither deploys nor answers NoDeploy.
fn self_is_warped_out(sim: &crate::sim::world::Simulation, target: &HoverTargetKindWithId) -> bool {
    sim.entities()
        .get(target.stable_id)
        .is_some_and(|entity| entity.is_warped_out())
}
/// Unit What_Action's NoDeploy answer (`0x0073FFF4`) for a self action its
/// site tests or CanDeploySlashUnload refuse, and Planning Mode's for any
/// Unit or Infantry self action.
fn self_deploy_is_refused(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
    local_owner: InternedId,
    selected_ids: &[u64],
    target: &HoverTargetKindWithId,
    planning: bool,
) -> bool {
    planning_refuses_self(sim, control, local_owner, selected_ids, target, planning)
        || (unit_refuses_deploy(sim, rules, registry, target.stable_id)
            && self_action(sim, control, rules, local_owner, selected_ids, target).is_some())
}

/// `Planning__AllowsAction(4)` (`0x00637DB0`) refuses a Unit's or
/// Infantryman's own Self action while Planning Mode is on.
fn planning_refuses_self(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    local_owner: InternedId,
    selected_ids: &[u64],
    target: &HoverTargetKindWithId,
    planning: bool,
) -> bool {
    planning
        && selected_ids == [target.stable_id]
        && sim.entities().get(target.stable_id).is_some_and(|entity| {
            control.can_order_from(entity.owner(), local_owner)
                && matches!(
                    entity.category(),
                    EntityCategory::Unit | EntityCategory::Infantry
                )
        })
}

fn unit_refuses_deploy(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
    id: u64,
) -> bool {
    sim.entities()
        .get(id)
        .is_some_and(|entity| entity.category() == EntityCategory::Unit)
        && (sim.unit_self_deploy_site_refused(id, rules, registry)
            || !sim.can_deploy_slash_unload(id, rules))
}

fn self_action(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    local_owner: InternedId,
    selected_ids: &[u64],
    target: &HoverTargetKindWithId,
) -> Option<Command> {
    if selected_ids != [target.stable_id] {
        return None;
    }
    let entity = sim
        .entities()
        .get(target.stable_id)
        .filter(|entity| control.can_order_from(entity.owner(), local_owner))?;
    let obj = sim.interner().object_type(entity.type_ref(), rules);
    if obj.is_some_and(|object| self_deploy_is_blocked(entity, object)) {
        return None;
    }
    // Unit740023/740107: a unit in a tank bunker skips the transport arm
    // and offers Deploy whenever CanDeploySlashUnload admits it; its normal
    // Unload mission releases the installed tank from the bunker.
    if entity.category() == EntityCategory::Unit && entity.bunker.link().installed_in().is_some() {
        return Some(Command::DeployMcv {
            entity_id: target.stable_id,
        });
    }
    // Ares 3.0 `NoManualUnload`: Unit What_Action leaves an unbunkered
    // transport's self arm with action 0 (1004BEF0, hook 0x740031 ->
    // 0x740115) ahead of its empty-hold NoDeploy (`self_deploy_is_blocked`),
    // and Aircraft What_Action its Self (10048A90, hook 0x417DD2 -> 0x417DF4).
    if obj.is_some_and(|object| {
        object.no_manual_unload()
            && match entity.category() {
                EntityCategory::Unit => object.passengers > 0 && !object.is_simple_deployer,
                EntityCategory::Aircraft => true,
                _ => false,
            }
    }) {
        return None;
    }
    // Building447286..4472E7's gap rung precedes its cargo rungs; its Self
    // click queues Unload443514, which toggles the super-charge. Residual:
    // a type both GapGenerator= and a factory would also take the primary
    // tail4472EC and Event17 (44345F); no retail type is both.
    if let Some(offered) = sim.gap_generator_self_action(target.stable_id, rules) {
        return offered.then_some(Command::UnloadPassengers {
            transport_id: target.stable_id,
        });
    }
    // Ares 3.0 100173A0 (hook 0x44731C): a tunnel entrance with its
    // owner's network loaded offers the unload action. Only the Ares-form sim
    // fills a network, so this runs in every game. Its click is the
    // absorbers' ClickedMission(Unload) arm (0x443534), which Ares opens to
    // tunnel entrances (100172F0, hook 0x44351A).
    if sim.ares_tunnel_offers_unload(target.stable_id, rules) {
        return Some(Command::UnloadPassengers {
            transport_id: target.stable_id,
        });
    }
    if let Some(command) = unload_command_with(sim, control, entity, obj, Some(local_owner)) {
        return Some(command);
    }
    if entity.category() == EntityCategory::Structure {
        // Building44731C..447358 keeps self action for cargo/garrisons or
        // factory primary selection. The tank-bunker link is separate from
        // those containers and does not grant the Building a self action.
        // Repacking is a cell-targeted order.
        let command = Command::TogglePrimaryFactory {
            entity_id: target.stable_id,
        };
        return if crate::sim::production::can_select_factory_primary(
            sim.entities(),
            sim.interner(),
            sim.production(),
            rules,
            target.stable_id,
        ) && sim.can_issue_local_command_with(control, &command, rules)
        {
            // Building4472EC preserves Action4 only for a nonprimary
            // factory; Click443450..443494 queues this target's Event17.
            Some(command)
        } else {
            None
        };
    }
    if entity.category() == EntityCategory::Infantry && obj.is_some_and(|o| o.deploy_fire) {
        return Some(Command::ToggleInfantryDeploy {
            entity_id: target.stable_id,
        });
    }
    // Unit What_Action offers its self action to a simple deployer, a
    // DeploysInto unit or a `DeployFire=` one (`0x0074000B`, `0x007400F0`).
    obj.is_some_and(|o| {
        o.deploys_into.is_some()
            || if entity.category() == EntityCategory::Unit {
                o.is_simple_deployer || o.deploy_fire
            } else {
                o.deployer
            }
    })
    .then_some(Command::DeployMcv {
        entity_id: target.stable_id,
    })
}
/// The garrison orders of the `selected` objects [`infantry_garrisons`]
/// admits: Infantry What_Action answers action 9, and Foot ClickedAction
/// (`0x004D7716..0x004D773A`) sends Capture8 with NULL Target and the
/// building as Destination. Actual arrival belongs to the existing
/// Capture/PerCell owners, as for computer occupiers (#1400). Passenger
/// carriers take [`entry_orders`].
pub fn garrison_entry_orders(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    selected: &[u64],
    building_id: u64,
    modifier: OrderModifier,
    force_move_key: bool,
) -> Vec<Command> {
    garrison_entry_orders_with(
        sim,
        &sim.control_projection(),
        rules,
        selected,
        building_id,
        modifier,
        force_move_key,
    )
}

pub fn garrison_entry_orders_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    selected: &[u64],
    building_id: u64,
    modifier: OrderModifier,
    force_move_key: bool,
) -> Vec<Command> {
    selected
        .iter()
        .copied()
        .filter(|&id| {
            infantry_garrisons_with(
                sim,
                control,
                rules,
                id,
                building_id,
                modifier,
                force_move_key,
            )
        })
        .map(|engineer_id| Command::CaptureBuilding {
            engineer_id,
            target_building_id: building_id,
        })
        .collect()
}
/// Engineer object actions before event enqueue. No duplicate geometry query.
/// Some(empty) is a consumed no-order hut click; None allows other actions.
pub fn engineer_capture_orders(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    selected: &mut Vec<u64>,
    hover: &HoverTargetKindWithId,
) -> Option<Vec<Command>> {
    engineer_capture_orders_with(sim, &sim.control_projection(), rules, selected, hover)
}

pub fn engineer_capture_orders_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    selected: &mut Vec<u64>,
    hover: &HoverTargetKindWithId,
) -> Option<Vec<Command>> {
    if !matches!(
        hover.kind,
        HoverTargetKind::FriendlyStructure | HoverTargetKind::EnemyStructure
    ) {
        return None;
    }
    let mut consumed = false;
    let mut orders = Vec::new();
    selected.retain(|&id| {
        let Some(actor) = sim.entities().get(id) else {
            return true;
        };
        if actor.category() != EntityCategory::Infantry
            || !sim
                .interner()
                .object_type(actor.type_ref(), rules)
                .is_some_and(|o| o.engineer)
        {
            return true;
        }
        let Some(action) = sim.engineer_building_action_with(control, id, hover.stable_id, rules)
        else {
            return true;
        };
        use crate::sim::world::EngineerBuildingAction;
        consumed = true;
        // Foot4D7716 calls Infantry+A0/Techno700C40 before enqueue.
        if sim.local_techno_controllable_with(control, id, rules) {
            match action {
                EngineerBuildingAction::Capture
                | EngineerBuildingAction::Damage
                | EngineerBuildingAction::Repair(true) => orders.push(Command::CaptureBuilding {
                    engineer_id: id,
                    target_building_id: hover.stable_id,
                }),
                // Foot clicked actions3/11, 4D76F6/4D7761: NULL Target,
                // building Destination. Event4 and Event36 share these tokens.
                EngineerBuildingAction::EnterHospital | EngineerBuildingAction::EnterGrinder => {
                    orders.push(Command::MegaMission {
                        entity_id: id,
                        mission: if action == EngineerBuildingAction::EnterHospital {
                            crate::sim::mission::MissionType::Enter
                        } else {
                            crate::sim::mission::MissionType::Eaten
                        },
                        target: None,
                        destination: Some(TargetKind::Entity(hover.stable_id)),
                    });
                }
                // Ares NoEnter (10025220) gives no order either.
                EngineerBuildingAction::Repair(false) | EngineerBuildingAction::NoEnter => {}
            }
        }
        false
    });
    consumed.then_some(orders)
}
/// Move-click producer for a click on a Cell. Each receiver resolves its own
/// Cell ([`Simulation::cell_click_destination`]) before event encoding;
/// synchronized/replay/internal Move payloads are already resolved. Original
/// initialized GI and MTNK Shift0x10 still execute that resolver and emit
/// ordinary MegaMission (111-byte Event)/Move2 -> class(Cell,1); neither
/// appends a queued waypoint (Infantry51AA40, Unit741970). Native
/// input/event/true-RET controls: walk_first_path.json `gi_reissue`.
///
/// [`Simulation::cell_click_destination`]: crate::sim::world::Simulation::cell_click_destination
pub fn ordinary_cell_move_goal(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    viewer: InternedId,
    entity_id: u64,
    clicked: (u16, u16),
    shift: bool,
) -> Option<(u16, u16)> {
    ordinary_cell_move_goal_with(
        sim,
        &sim.control_projection(),
        rules,
        viewer,
        entity_id,
        clicked,
        shift,
    )
}

pub fn ordinary_cell_move_goal_with(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    viewer: InternedId,
    entity_id: u64,
    clicked: (u16, u16),
    shift: bool,
) -> Option<(u16, u16)> {
    sim.cell_click_destination_with(control, viewer, entity_id, clicked, shift, rules)
        .unwrap_or_else(|cause| {
            log::warn!("Cell click input: {cause}");
            None
        })
}

/// Move-click producer for a click over an object: the object, or a Cell
/// near it ([`Simulation::object_move_click`]).
///
/// [`Simulation::object_move_click`]: crate::sim::world::Simulation::object_move_click
pub fn object_move_destination(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    viewer: InternedId,
    entity_id: u64,
    target_id: u64,
    action: crate::sim::world::MoveAction,
    force_move_key: bool,
) -> Option<crate::sim::combat::TargetKind> {
    object_move_destination_with(
        sim,
        &sim.control_projection(),
        rules,
        viewer,
        entity_id,
        target_id,
        action,
        force_move_key,
    )
}

pub fn object_move_destination_with(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    viewer: InternedId,
    entity_id: u64,
    target_id: u64,
    action: crate::sim::world::MoveAction,
    force_move_key: bool,
) -> Option<crate::sim::combat::TargetKind> {
    sim.object_move_click_with(
        control,
        viewer,
        entity_id,
        target_id,
        action,
        force_move_key,
        rules,
    )
    .unwrap_or_else(|cause| {
        log::warn!("Move click over an object: {cause}");
        None
    })
}
/// The object whose action owns the cursor over `target` for the selection
/// (gamemd's DetermineAction, shared with the cursor): the click dispatches
/// its orders only when that object's action is one.
pub fn cursor_owner(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    selected: &[u64],
    target: u64,
) -> Option<u64> {
    crate::sim::seat_cursor::select_best_for_action(
        sim,
        selected,
        crate::sim::seat_cursor::ActionDistanceTarget::Object(target),
        Some(rules),
    )
}
pub fn context_order_receiver(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    actor: u64,
) -> bool {
    (!control.is_named_seat() && !sim.session().has_custom_control_grants())
        || projected_actor_can_order(sim, control, actor)
}

pub fn projected_actor_can_order(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    actor: u64,
) -> bool {
    sim.entities()
        .get(actor)
        .is_some_and(|entity| control.can_order(entity.owner()))
}

/// Use one ordered receiver list for tactical and radar previews and release.
/// A selected carrier may still detonate a bomb owned by a controllable House.
pub fn projected_order_selection<'a>(
    sim: &crate::sim::world::Simulation,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    selected: &'a [u64],
    target: Option<u64>,
) -> std::borrow::Cow<'a, [u64]> {
    projected_order_selection_with(sim, &sim.control_projection(), rules, selected, target)
}

pub fn projected_order_selection_with<'a>(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    selected: &'a [u64],
    target: Option<u64>,
) -> std::borrow::Cow<'a, [u64]> {
    use std::borrow::Cow;
    if (!control.is_named_seat() && !sim.session().has_custom_control_grants())
        || rules
            .zip(target)
            .is_some_and(|(rules, target)| self_detonates(sim, rules, selected, target))
    {
        return Cow::Borrowed(selected);
    }

    let can_order = |actor| projected_actor_can_order(sim, control, actor);
    let Some(first_denied) = selected.iter().position(|&actor| !can_order(actor)) else {
        return Cow::Borrowed(selected);
    };
    let mut receivers = selected[..first_denied].to_vec();
    receivers.extend(
        selected[first_denied + 1..]
            .iter()
            .copied()
            .filter(|&actor| can_order(actor)),
    );
    Cow::Owned(receivers)
}
/// The left release when an Ares hook at the head of the selection's cursor
/// owner's What_Action answers
/// ([`crate::app::input::cursor::select_best_for_action`]): DetermineAction
/// takes the owner's action for the whole selection (`0x00692634`,
/// `0x00692655`).
/// - An EMP'd deployer over itself answers NoDeploy
///   ([`ares_emp_deployer_refuses_itself`]), which dispatches
///   ([`LeftRelease::Dispatch`], `0x004ABE88`), so the click selects nothing.
/// - A Deactivated owner answers [`ares_deactivated_action`] over an object
///   and 0 over a Cell (`Simulation::cell_move_action`). Detonate is the
///   caller's; the other two reach [`left_release`], so no object receives
///   an order.
///
/// None without Ares. These hooks precede Techno's Shift rung
/// (`0x00700107`), for the click ([`super::queue::head_release`]) as for the cursor,
/// and a Select or 0 under Shift still clears the selection first
/// ([`super::ContextClick::Select`]).
pub fn ares_head_hook_selection_click(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    current_objects: &[u64],
    hover: Option<&HoverTargetKindWithId>,
    cell: (u16, u16),
) -> Option<Result<LeftRelease, u64>> {
    ares_head_hook_selection_click_with(
        sim,
        &sim.control_projection(),
        rules,
        current_objects,
        hover,
        cell,
    )
}

pub fn ares_head_hook_selection_click_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    current_objects: &[u64],
    hover: Option<&HoverTargetKindWithId>,
    cell: (u16, u16),
) -> Option<Result<LeftRelease, u64>> {
    use crate::sim::seat_cursor::ActionDistanceTarget;
    if !rules.ares() {
        return None;
    }
    let target = hover.map_or(ActionDistanceTarget::CellCentre(cell.0, cell.1), |target| {
        ActionDistanceTarget::Object(target.stable_id)
    });
    let best =
        crate::sim::seat_cursor::select_best_for_action(sim, current_objects, target, Some(rules))?;
    let Some(target) = hover else {
        return sim
            .entities()
            .get(best)
            .is_some_and(|best| best.deactivated.is_offline())
            .then_some(Ok(LeftRelease::Nothing));
    };
    if ares_emp_deployer_refuses_itself(sim, rules, best, target.stable_id) {
        return Some(Ok(LeftRelease::Dispatch));
    }
    Some(
        match ares_deactivated_action_with(
            sim,
            control,
            rules,
            current_objects,
            best,
            target.stable_id,
        )? {
            AresDeactivatedAction::Detonate => Err(target.stable_id),
            AresDeactivatedAction::Select => Ok(seat_left_release(
                sim,
                control,
                rules,
                ReleaseAction::Select,
                Some(target.stable_id),
                current_objects,
            )),
            AresDeactivatedAction::None => Ok(seat_left_release(
                sim,
                control,
                rules,
                ReleaseAction::Zero,
                Some(target.stable_id),
                current_objects,
            )),
        },
    )
}
/// The left release over another house's object or a Terrain object:
/// [`left_release`] of the [`attack_action`] of the object that owns the
/// cursor ([`cursor_owner`]), when it is one of the `receivers`; any other
/// owner answered in an earlier arm, whose release dispatches. The click asks it twice: for the attack
/// branch's receivers right after that branch, where an armed owner's 0 over
/// another house's object out of its range (Techno `0x0070056C..0x007005E6`,
/// kept by Building `0x0044750D`) selects the object and sends nothing, the
/// other receivers' orders included (`0x004ABE18`, `0x004ABE88`); then for
/// the receivers left.
///
/// Over a Terrain object the owner decides the same way: its 0 (an unarmed
/// building's, or an armed one's out of range) does nothing
/// (`0x004AC294`), since no retail TerrainType is selectable (vt+0x138 at
/// `0x004ABDF5` reads `+0x230`, which the constructor clears at
/// `0x0071DB18`), and the other receivers' orders are dropped.
///
/// DORMANT: a `Selectable=yes` TerrainType (ObjectType ReadINI `0x005F948C`)
/// would let that 0 select the tree; VERA never selects a Terrain object.
/// Neither RULESMD nor any of the 177 stock skirmish maps sets the key on a
/// TerrainType (census through the production map loader).
///
/// A release that selects hands the click to the selection's click pick,
/// which asks the same `Tactical::PickObjectAtScreenPoint` port
/// ([`crate::app::input::entity_pick::pick_object_at_point`]) with the same
/// Display order, presented positions, fog and viewer, and nothing changes
/// between the two calls. So it selects the object DetermineAction saw, as
/// native's one pick does (`0x00692515` → `0x00693271` / `0x0069328B`);
/// `hover_and_click_match_original_weighted_pick_and_encounter_ties` pins
/// both against the native tie corpus (spatial_oracle/pointer_pick.json).
pub fn object_click_release(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    current_objects: &[u64],
    receivers: &[u64],
    target_id: u64,
    overlay_registry: &crate::rules::overlay_types::OverlayTypeRegistry,
    forced: bool,
) -> LeftRelease {
    object_click_release_with(
        sim,
        &sim.control_projection(),
        rules,
        current_objects,
        receivers,
        target_id,
        overlay_registry,
        forced,
    )
}

pub fn object_click_release_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    current_objects: &[u64],
    receivers: &[u64],
    target_id: u64,
    overlay_registry: &crate::rules::overlay_types::OverlayTypeRegistry,
    forced: bool,
) -> LeftRelease {
    let Some(best) = cursor_owner(sim, rules, current_objects, target_id)
        .filter(|best| receivers.contains(best))
    else {
        return LeftRelease::Dispatch;
    };
    let mut action = attack_action_with(
        sim,
        control,
        current_objects,
        rules,
        best,
        &TargetKind::Entity(target_id),
        forced,
        Some(overlay_registry),
    );
    if action == AttackAction::Attack
        && infantry_attack_action_with(sim, control, rules, best, target_id)
            == Some(InfantryAttackAction::Select)
    {
        action = AttackAction::Select;
    }
    seat_left_release(
        sim,
        control,
        rules,
        action.into(),
        Some(target_id),
        current_objects,
    )
}
/// The selected objects whose action over a friendly object is Enter, Grind
/// or NoEnter ([`entry_action`]) leave `selected`, each on its own
/// What_Action as `Selection__DispatchMultiUnitOrder`'s object loop
/// (`0x004AE829..0x004AE85A`) asks it. Foot ClickedAction (`0x004D74E0`)
/// sends a controllable (vt+0xA0) one mission Enter (case 3) or Eaten (case
/// 0xB) with NULL Target and the object as Destination; NoEnter has no case
/// and orders nothing. Without Alt the loop runs only when the action of the
/// object that owns the cursor ([`cursor_owner`] of `current_objects`) is an
/// order: one of these, or its [`attack_action`] when the [`left_release`]
/// of that dispatches. For its Select, or a 0 over an object the player may
/// select, BandBox_LeftUp selects the object instead (`0x004AB9B0` ->
/// `0x004ABE18`) and never reaches the dispatcher. A selected carrier that
/// owns the cursor over itself answers NoMove (its rung skips itself at
/// `0x00740312`, and `0x007403EB` turns the 0 into NoMove), so the passengers
/// selected with it still enter. Alt's Move is an order, so the loop always
/// runs, and the objects it leaves take the force-move. None when no
/// selected object takes an entry action.
pub fn entry_orders(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    current_objects: &[u64],
    selected: &mut Vec<u64>,
    hover: &HoverTargetKindWithId,
    modifier: OrderModifier,
    force_move_key: bool,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> Option<Vec<Command>> {
    entry_orders_with(
        sim,
        &sim.control_projection(),
        rules,
        current_objects,
        selected,
        hover,
        modifier,
        force_move_key,
        overlay_registry,
    )
}

pub fn entry_orders_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    current_objects: &[u64],
    selected: &mut Vec<u64>,
    hover: &HoverTargetKindWithId,
    modifier: OrderModifier,
    force_move_key: bool,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> Option<Vec<Command>> {
    if !matches!(
        hover.kind,
        HoverTargetKind::FriendlyStructure | HoverTargetKind::FriendlyUnit
    ) && !(hover.kind == HoverTargetKind::EnemyStructure
        && sim.session().has_custom_control_grants())
    {
        return None;
    }
    let action = |id| {
        hovered_entry_action(
            sim,
            control,
            current_objects,
            rules,
            id,
            hover,
            modifier,
            force_move_key,
            overlay_registry,
        )
    };
    let force_move = modifier == OrderModifier::ForceMove
        || (modifier == OrderModifier::AttackMove && force_move_key);
    if !force_move {
        let owner = cursor_owner(sim, rules, current_objects, hover.stable_id)?;
        if action(owner).is_none()
            && seat_left_release(
                sim,
                control,
                rules,
                attack_action_with(
                    sim,
                    control,
                    current_objects,
                    rules,
                    owner,
                    &TargetKind::Entity(hover.stable_id),
                    modifier == OrderModifier::ForceFire,
                    overlay_registry,
                )
                .into(),
                Some(hover.stable_id),
                current_objects,
            ) != LeftRelease::Dispatch
        {
            return None;
        }
    }
    let mut consumed = false;
    let mut orders = Vec::new();
    selected.retain(|&id| {
        let Some(action) = action(id) else {
            return true;
        };
        consumed = true;
        let mission = match action {
            crate::sim::world::EntryClickAction::Enter => crate::sim::mission::MissionType::Enter,
            crate::sim::world::EntryClickAction::Grind => crate::sim::mission::MissionType::Eaten,
            crate::sim::world::EntryClickAction::NoEnter
            | crate::sim::world::EntryClickAction::Nothing => return false,
            // Aircraft ClickedAction (`0x00417BD0`) case 0x11:
            // Player_Assign_Mission(Move, NULL, unit).
            crate::sim::world::EntryClickAction::Tote => {
                if sim.local_techno_controllable_with(control, id, rules) {
                    orders.push(Command::MoveToObject {
                        entity_id: id,
                        target_id: hover.stable_id,
                    });
                }
                return false;
            }
        };
        if sim.local_techno_controllable_with(control, id, rules) {
            orders.push(Command::MegaMission {
                entity_id: id,
                mission,
                target: None,
                destination: Some(TargetKind::Entity(hover.stable_id)),
            });
        }
        false
    });
    consumed.then_some(orders)
}

fn seat_left_release(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    action: ReleaseAction,
    target: Option<u64>,
    selected: &[u64],
) -> LeftRelease {
    if control.is_named_seat() {
        crate::sim::seat_click::left_release_for_seat(
            sim,
            rules,
            action,
            target,
            selected,
            control.local_command_house(),
        )
    } else {
        left_release(sim, rules, action, target)
    }
}
/// The selected spies whose action over `hover` is Capture
/// (`Simulation::infiltrator_building_action`), which needs their Attack
/// there ([`infantry_arm_attacks`]): `ClickedAction_Object`
/// (0x0051F190) keeps action 9, and `FootClass::ClickedAction_Object`
/// (0x004D74E0) queues it as it does an Engineer's capture. None when no
/// selected object takes the arm.
pub fn infiltrator_capture_orders(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
    selected: &mut Vec<u64>,
    hover: &HoverTargetKindWithId,
    modifier: OrderModifier,
    force_move_key: bool,
) -> Option<Vec<Command>> {
    infiltrator_capture_orders_with(
        sim,
        &sim.control_projection(),
        &[],
        rules,
        overlay_registry,
        selected,
        hover,
        modifier,
        force_move_key,
    )
}

pub fn infiltrator_capture_orders_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    current_objects: &[u64],
    rules: &crate::rules::ruleset::RuleSet,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
    selected: &mut Vec<u64>,
    hover: &HoverTargetKindWithId,
    modifier: OrderModifier,
    force_move_key: bool,
) -> Option<Vec<Command>> {
    if !matches!(
        hover.kind,
        HoverTargetKind::FriendlyStructure | HoverTargetKind::EnemyStructure
    ) {
        return None;
    }
    let mut consumed = false;
    let mut orders = Vec::new();
    selected.retain(|&id| {
        let attacks = infantry_arm_attacks_with(
            sim,
            control,
            current_objects,
            rules,
            id,
            hover.stable_id,
            modifier,
            force_move_key,
            overlay_registry,
        );
        if !attacks
            || infantry_c4_action_with(sim, control, rules, id, hover, attacks).is_some()
            || sim.can_enter_transport(rules, id, hover.stable_id)
            || !sim.infiltrator_building_action_with(control, id, hover.stable_id, rules)
        {
            return true;
        }
        consumed = true;
        // Foot4D7716 calls Infantry+A0/Techno700C40 before enqueue.
        if sim.local_techno_controllable_with(control, id, rules) {
            orders.push(Command::CaptureBuilding {
                engineer_id: id,
                target_building_id: hover.stable_id,
            });
        }
        false
    });
    consumed.then_some(orders)
}
/// What a selected Crazy Ivan's click on an own or allied object does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FriendlyIvanAction {
    /// IvanBomb, sent as Attack.
    Bomb,
    /// Ares' Grind over an allied Grinder ([`ares_ivan_grinds`]), sent as
    /// mission Eaten.
    Grind,
}

/// The selected Crazy Ivans whose click on the own or allied `target` plants a
/// bomb or, with Ares, walks into it as a Grinder ([`ares_ivan_grinds`],
/// which answers ahead of the bomb test). The canonical Techno grant and
/// ILLEGAL test must already answer Attack ([`attack_action`], which the
/// cursor asks too). Infantry51EB24..7E consumes that answer without
/// repeating its type/weapon grants; the Ivan makes it IvanBomb
/// ([`ivan_bomb_refused`], 0x0051EB24), and `FootClass::ClickedAction_Object`
/// (0x004D74E0) sends that as Attack. A bombed friend stays a selection
/// click. A lone selected Ivan over himself has the self action (4) instead;
/// in a larger selection nothing stops him bombing himself, as natively. The
/// count is the whole selection's (`[0xA8ECC8]`), berserk objects included.
pub fn friendly_ivans(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    selected: &[u64],
    selection_count: usize,
    target: u64,
    force_fire_key: bool,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> Vec<(u64, FriendlyIvanAction)> {
    friendly_ivans_with(
        sim,
        &sim.control_projection(),
        &[],
        rules,
        selected,
        selection_count,
        target,
        force_fire_key,
        overlay_registry,
    )
}

pub fn friendly_ivans_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    current_objects: &[u64],
    rules: &crate::rules::ruleset::RuleSet,
    selected: &[u64],
    selection_count: usize,
    target: u64,
    force_fire_key: bool,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> Vec<(u64, FriendlyIvanAction)> {
    let bombable = sim.entities().get(target).is_some_and(|entity| {
        let obj = sim.interner().object_type(entity.type_ref(), rules);
        !ivan_bomb_refused(entity, obj)
    });
    selected
        .iter()
        .copied()
        .filter(|&id| {
            (id != target || selection_count > 1)
                && sim.entities().get(id).is_some_and(|e| {
                    sim.interner()
                        .object_type(e.type_ref(), rules)
                        .is_some_and(|o| o.ivan)
                })
                && attack_action_with(
                    sim,
                    control,
                    current_objects,
                    rules,
                    id,
                    &TargetKind::Entity(target),
                    false,
                    overlay_registry,
                ) == AttackAction::Attack
        })
        .filter_map(|id| {
            if ares_ivan_grinds(sim, rules, id, target, force_fire_key) {
                Some((id, FriendlyIvanAction::Grind))
            } else {
                bombable.then_some((id, FriendlyIvanAction::Bomb))
            }
        })
        .collect()
}
/// A receiver's order for an Alt or Ctrl+Alt click on a Terrain object when
/// it is a healer: its key rungs answer, and the healer arm replaces that
/// answer with AttackSupport ([`healer_supports_over_terrain`]), which Foot's
/// case 0x3B sends ([`attack_support_command`]). None leaves the receiver to
/// its key answer, as does Shift's ToggleSelect, which returns before the arm.
#[allow(clippy::too_many_arguments)]
pub fn healer_terrain_key_order(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    receiver: u64,
    terrain: u64,
    modifier: OrderModifier,
    force_move_key: bool,
) -> Option<Command> {
    let key_action = object_key_action_with(
        sim,
        control,
        rules,
        receiver,
        terrain,
        None,
        modifier,
        force_move_key,
    )?;
    (key_action != ObjectKeyAction::ToggleSelect
        && healer_supports_over_terrain(sim, control, rules, receiver, terrain))
    .then(|| attack_support_command(sim, rules, receiver))
    .flatten()
}

/// The object under the click as [`object_key_action`] takes it: a Techno
/// the player may see (`hover`; an enemy the player cannot see is no object
/// to click) or a Terrain object, with the Techno's id as its target.
pub fn object_key_target(
    object: HoverObject,
    hover: Option<&HoverTargetKindWithId>,
) -> Option<(u64, Option<u64>)> {
    match object {
        HoverObject::Terrain(id) => Some((id, None)),
        HoverObject::Techno(_) => hover
            .filter(|target| target.kind != HoverTargetKind::HiddenEnemy)
            .map(|target| (target.stable_id, Some(target.stable_id))),
    }
}

/// The order one receiver commits for a click on another house's object,
/// or an Alt or Ctrl+Alt click on any Techno: its own What_Action there,
/// which the selection's click loop hands to its ClickedAction
/// (`0x004AE829..0x004AE844`). The key rungs answer first
/// ([`object_key_action`]).
///
/// Unforced, that is [`attack_action`]'s answer. NoMove moves the receiver
/// to the object or a Cell near it (Foot `0x004D74E0`), as an attack-move
/// under the chord ([`Simulation::object_move_click`],
/// [`move_click_command`]); Select and 0 order nothing.
///
/// Attack orders [`object_click_payload`]. What_Action decides Attack before
/// ClickedMission promotes it to attack-move, so an unforced shot ILLEGAL to
/// the receiver leaves no Attack to promote: its tail answers 0 or Select
/// there ([`attack_action`]). A Crazy Ivan's Attack over an object he cannot
/// bomb is NoIvanBomb (`0x0051EB24`), which orders nothing; with Ares, his
/// Attack over an allied Grinder is Grind ([`ares_ivan_grinds`]), sent as
/// mission Eaten.
///
/// Ctrl bypasses friendly/ILLEGAL rejection in the existing action owner,
/// but still requires armed or Infiltrate admission (`700444..700474`).
/// Its Select/NoMove tail remains the ordinary selection/movement path.
/// Original controls: allied_object_action.json unarmed_object_controls.
///
/// [`Simulation::object_move_click`]: crate::sim::world::Simulation::object_move_click
pub fn object_attack_click_command(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    overlay_registry: &crate::rules::overlay_types::OverlayTypeRegistry,
    issuing_house: InternedId,
    order_mode: OrderMode,
    modifier: OrderModifier,
    force_move_key: bool,
    attacker_id: u64,
    target_id: u64,
) -> Option<Command> {
    object_attack_click_command_with(
        sim,
        &sim.control_projection(),
        &[],
        rules,
        overlay_registry,
        issuing_house,
        order_mode,
        modifier,
        force_move_key,
        matches!(
            modifier,
            OrderModifier::ForceFire | OrderModifier::AttackMove | OrderModifier::GuardArea
        ),
        attacker_id,
        target_id,
    )
}

/// `force_fire_key` is the force-fire key's own state, which Ares' Ivan rung
/// reads ([`ares_ivan_grinds`]).
pub fn object_attack_click_command_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    selected: &[u64],
    rules: &crate::rules::ruleset::RuleSet,
    overlay_registry: &crate::rules::overlay_types::OverlayTypeRegistry,
    issuing_house: InternedId,
    order_mode: OrderMode,
    modifier: OrderModifier,
    force_move_key: bool,
    force_fire_key: bool,
    attacker_id: u64,
    target_id: u64,
) -> Option<Command> {
    let move_near = |action| {
        let destination = object_move_destination_with(
            sim,
            control,
            rules,
            issuing_house,
            attacker_id,
            target_id,
            action,
            force_move_key,
        )?;
        Some(move_click_command(
            sim,
            rules,
            order_mode,
            attacker_id,
            destination,
        ))
    };
    // The receiver's own key rungs ([`object_key_action`]) come before its
    // attack rung: Shift's ToggleSelect, which Foot ClickedAction's default
    // case takes with no order (`0x004D7CC0`) and Infantry asks before its
    // heal arm (`0x0051E44C`); Ctrl+Alt's guard rung, else Alt's Move, which
    // Foot's shroud rung may make NoMove.
    let key_action = object_key_action_with(
        sim,
        control,
        rules,
        attacker_id,
        target_id,
        Some(target_id),
        modifier,
        force_move_key,
    );
    if key_action == Some(ObjectKeyAction::ToggleSelect) {
        return None;
    }
    // A healer's GuardArea over itself replaces its key answers
    // ([`healer_guards_itself`]).
    if target_id == attacker_id
        && healer_guards_itself(
            sim,
            control,
            selected,
            rules,
            attacker_id,
            ctrl_forces_attack_rung(modifier, key_action),
        )
    {
        return object_guard_command(sim, control, rules, attacker_id, target_id);
    }
    match key_action {
        Some(ObjectKeyAction::GuardArea) => {
            return object_guard_command(sim, control, rules, attacker_id, target_id);
        }
        Some(ObjectKeyAction::NoMove) => {
            return move_near(crate::sim::world::MoveAction::NoMove);
        }
        Some(_) => return move_near(crate::sim::world::MoveAction::Move),
        None => {}
    }
    // A receiver the player may not control (vt+0xA0) passes both key
    // rungs (`0x00700191..0x00700217`) to the attack rung (`0x0070021A`),
    // Ctrl still forcing it under Ctrl+Alt.
    let forced = matches!(
        modifier,
        OrderModifier::ForceFire | OrderModifier::GuardArea
    );
    // Every other receiver asks its own action, including Ctrl; forcing
    // does not invent Attack admission.
    match attack_action_with(
        sim,
        control,
        selected,
        rules,
        attacker_id,
        &TargetKind::Entity(target_id),
        forced,
        Some(overlay_registry),
    ) {
        // Ares' Grind over an allied Grinder: Foot ClickedAction
        // (`0x004D74E0`) case 0xB, for a receiver the player may order.
        AttackAction::Attack
            if ares_ivan_grinds(sim, rules, attacker_id, target_id, force_fire_key) =>
        {
            return sim
                .local_techno_controllable_with(control, attacker_id, rules)
                .then_some(Command::MegaMission {
                    entity_id: attacker_id,
                    mission: crate::sim::mission::MissionType::Eaten,
                    target: None,
                    destination: Some(TargetKind::Entity(target_id)),
                });
        }
        // NoIvanBomb (`0x0051EB24`) orders nothing.
        AttackAction::Attack if ivan_cannot_bomb(sim, rules, attacker_id, target_id) => {
            return None;
        }
        AttackAction::Attack => {}
        AttackAction::NoMove => {
            return move_near(crate::sim::world::MoveAction::NoMove);
        }
        AttackAction::Move => return move_near(crate::sim::world::MoveAction::Move),
        AttackAction::AttackSupport => return attack_support_command(sim, rules, attacker_id),
        AttackAction::Select
        | AttackAction::None
        | AttackAction::Rally
        | AttackAction::GuardArea => {
            return None;
        }
    }
    match infantry_attack_action_with(sim, control, rules, attacker_id, target_id) {
        Some(InfantryAttackAction::NoMove) => {
            return move_near(crate::sim::world::MoveAction::NoMove);
        }
        Some(InfantryAttackAction::Select) => return None,
        // Residual (dormant): Foot's Capture and Sabotage cases
        // (`0x004D7716`, `0x004D7788`) also refuse a receiver the player may
        // not control (vt+0xA0); these arms do not ask. No retail Engineer,
        // Spy or C4 infantryman can be bunkered, deactivated, paralysed or
        // EMP'd, the states that reach the attack rung under Alt.
        Some(InfantryAttackAction::Infiltrate) => {
            return Some(Command::CaptureBuilding {
                engineer_id: attacker_id,
                target_building_id: target_id,
            });
        }
        Some(InfantryAttackAction::Sabotage) => {
            return Some(Command::PlantC4 {
                attacker_id,
                target_building_id: target_id,
            });
        }
        _ => {}
    }
    object_click_payload_with(sim, control, rules, order_mode, attacker_id, target_id)
}

/// A receiver's order when its ClickedAction on a Cell re-asks its What_Action
/// with mouse-over 0 (`0x004D7DA1`) and gets Harvest
/// ([`crate::sim::world::Simulation::cell_move_action`]): case 6 sends
/// ClickedMission Harvest with the Cell as Destination and no Target
/// (`0x004D7E8E`), before the MoveFlash. The class wrapper answers 0 for a
/// House that is not the player's (`0x007404BF`); the MEGAMISSION event
/// itself tests no owner (`0x004C71F6..0x004C721F`).
pub fn cell_harvest_order(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    viewer: InternedId,
    receiver: u64,
    cell: (u16, u16),
    shift: bool,
) -> Option<Command> {
    let query = crate::sim::world::CellActionQuery {
        mouse_over: false,
        shift,
    };
    (sim.cell_move_action_with(control, viewer, receiver, cell, query, rules)
        == Ok(crate::sim::world::MoveAction::Harvest))
    .then(|| {
        Command::clicked_mission(
            receiver,
            crate::sim::mission::MissionType::Harvest,
            TargetKind::Cell(cell.0, cell.1),
        )
    })
}

/// `FootClass::ClickedAction_Cell`'s MoveFlash (`0x004D7EB5..0x004D8065`)
/// for one receiver of a Cell click: only the selection's first object asks
/// ([`crate::sim::world::Simulation::cell_click_flashes_move`]), and its
/// flash is queued before its own order, as native constructs it before the
/// receiver's destination resolves. Planning Mode clicks reach the same
/// receiver loop (`0x004ABF94`), so they flash too; a plan's execution clears
/// the latch around its own ClickedAction (`0x004DC96F..0x004DC984`).
pub fn push_move_flash(
    queued: &mut Vec<CommandEnvelope>,
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    owner_id: InternedId,
    execute_tick: u64,
    current_objects: &[u64],
    receiver: u64,
    cell: (u16, u16),
    shift: bool,
) {
    if let Some(command) = move_flash_command(
        sim,
        control,
        rules,
        owner_id,
        current_objects,
        receiver,
        cell,
        shift,
    ) {
        queued.push(CommandEnvelope::new(owner_id, execute_tick, command));
    }
}

/// Resolve the first receiver's move flash without scheduling it.
pub fn move_flash_command(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    owner_id: InternedId,
    current_objects: &[u64],
    receiver: u64,
    cell: (u16, u16),
    shift: bool,
) -> Option<Command> {
    if current_objects.first() != Some(&receiver) {
        return None;
    }
    let flashes = sim
        .cell_click_flashes_move_with(control, owner_id, receiver, cell, shift, rules)
        .unwrap_or_else(|cause| {
            log::warn!("MoveFlash click input: {cause}");
            false
        });
    flashes.then_some(Command::MoveFlash {
        rx: cell.0,
        ry: cell.1,
    })
}
/// The release of the lone selected Unit or Infantryman `target` clicked by
/// its owner `owner`, once its self action has been neither sent
/// ([`self_click_command`]) nor refused ([`self_answers_no_deploy`]); `None`
/// for any other click. Techno What_Action's self rung
/// (`0x007000B9..0x007000DF`) answers before the attack rung, so no attack
/// grant applies: a Crazy Ivan clicking himself bombs nothing. What is left
/// of the class's self arm is 0 (Unit `0x00740115`, Infantry `0x0051ECFC`),
/// which the class tail turns into NoMove for an object the player may order
/// ([`Simulation::foot_object_class_action`]). NoMove dispatches
/// ([`LeftRelease::Dispatch`]): the receiver's ClickedAction asks the same and sends the
/// order [`Simulation::object_move_click`] gives, which a Unit refuses over
/// itself (`0x007388D5..0x007388E8`) and an Infantryman does not. A 0 over
/// the selected object itself does nothing ([`LeftRelease::Nothing`]).
///
/// [`Simulation::foot_object_class_action`]: crate::sim::world::Simulation::foot_object_class_action
/// [`Simulation::object_move_click`]: crate::sim::world::Simulation::object_move_click
pub fn lone_self_foot_release(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    owner: InternedId,
    selected_ids: &[u64],
    target: u64,
    order_mode: OrderMode,
    force_move_key: bool,
) -> Option<(LeftRelease, Option<Command>)> {
    lone_self_foot_release_with(
        sim,
        &sim.control_projection(),
        rules,
        owner,
        selected_ids,
        target,
        order_mode,
        force_move_key,
    )
}

pub fn lone_self_foot_release_with(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    owner: InternedId,
    selected_ids: &[u64],
    target: u64,
    order_mode: OrderMode,
    force_move_key: bool,
) -> Option<(LeftRelease, Option<Command>)> {
    let entity = sim.entities().get(target).filter(|entity| {
        selected_ids == [target]
            && control.can_order_from(entity.owner(), owner)
            && matches!(
                entity.category(),
                EntityCategory::Unit | EntityCategory::Infantry
            )
    })?;
    let viewer = if control.is_named_seat() {
        Some(owner)
    } else {
        context_actor_viewer(sim, entity.owner())
    }?;
    let action = sim.foot_object_class_action_with(
        control,
        viewer,
        target,
        target,
        crate::sim::world::MoveAction::None,
        rules,
    );
    if action == crate::sim::world::MoveAction::None {
        return Some((LeftRelease::Nothing, None));
    }
    Some((
        LeftRelease::Dispatch,
        object_move_destination_with(
            sim,
            control,
            rules,
            owner,
            target,
            target,
            action,
            force_move_key,
        )
        .map(|destination| move_click_command(sim, rules, order_mode, target, destination)),
    ))
}

/// A lone healer infantryman's release over itself. Infantry What_Action's
/// healer self arm (`0x0051E748`, [`Simulation::infantry_healer_guards_itself`])
/// answers GuardArea in place of the object's Detonate and self answers, and
/// the release dispatches the order [`object_guard_command`] gives. `None`
/// when the arm does not answer.
///
/// [`Simulation::infantry_healer_guards_itself`]: crate::sim::world::Simulation::infantry_healer_guards_itself
pub fn lone_self_healer_guard(
    sim: &crate::sim::world::Simulation,
    control: &ControlProjection<'_>,
    rules: &crate::rules::ruleset::RuleSet,
    selected_ids: &[u64],
    target: u64,
) -> Option<Option<Command>> {
    (selected_ids == [target] && sim.infantry_healer_guards_itself(control, target, rules))
        .then(|| object_guard_command(sim, control, rules, target, target))
}
