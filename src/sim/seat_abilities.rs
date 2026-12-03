//! The per-unit answer of RFC 0002 section 15's `abilities{unit}` query.
//!
//! One seat-owned unit's commands that it admits now, independent of a
//! target: the capability rows the click-resolution code offers for it. The
//! command table is RFC 0001 appendix 8.3; `needs_point` says the row takes a
//! cell or an object. The answer is a hint relative to the observation, never
//! a guarantee of admission: the receiver still checks the issued order
//! (`sim::world::world_commands::can_issue_local_command`).
//!
//! Rows come from the same owners the click path uses: movement and
//! attack-move admission (`seat_interface::entity_can_attack_move`), the
//! self-click unload (`seat_interface::unload_command_with`), weapon
//! resolution (`combat_weapon::weapon_for_index`), the type's harvester,
//! engineer, deploy and factory data, and the superweapon views. Nothing is
//! hashed, written or advanced; the caller checks house ownership first, and
//! this function rechecks it.
//!
//! Rows not emitted, deliberately: 18 PlantC4 and 29 ArchiveObject need
//! private type gates (`C4`/Ares archive) with no public reader today; 22
//! SellWallAtCell is a wall-cell action, not a unit's; 12 PlaceReadyBuilding
//! is a ready-building row whose value the caller chooses, not the unit.
//! Rows 10/11 and 30 are included for factories only. These are named
//! residuals, not silent defaults.

use crate::map::entities::EntityCategory;
use crate::rules::ruleset::RuleSet;
use crate::sim::intern::InternedId;
use crate::sim::world::{ControlProjection, Simulation};

/// One command-table row a unit admits now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitAbility {
    /// The `ActionRawOrder.command` row.
    pub command: u32,
    /// The row takes a cell or an object.
    pub needs_point: bool,
}

/// The row's target kind from the one command-table owner
/// (`sim::ext_modules::orders::command_spec`). A row this engine does not run
/// never reaches here, so the fallback is `false`.
fn ability(command: u32) -> UnitAbility {
    UnitAbility {
        command,
        needs_point: crate::sim::ext_modules::CommandLabel::row_target_takes_point(
            i32::try_from(command).unwrap_or(-1),
        )
        .unwrap_or(false),
    }
}

/// The commands `unit` admits now, in command-table row order. `None` when
/// the unit is missing, dead, or not the given house's.
pub fn unit_abilities(
    sim: &Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    house: InternedId,
    unit: u64,
) -> Option<Vec<UnitAbility>> {
    let entity = sim.entities().get(unit)?;
    if entity.owner() != house || !entity.is_alive() || entity.lifecycle.in_limbo() {
        return None;
    }
    let object = sim.interner().object_type(entity.type_ref(), rules)?;
    let category = entity.category();
    let mobile = matches!(
        category,
        EntityCategory::Infantry | EntityCategory::Unit | EntityCategory::Aircraft
    );
    let foot = matches!(category, EntityCategory::Infantry | EntityCategory::Unit);
    let building = category == EntityCategory::Structure;
    let veterancy = entity.veterancy.rank();
    let armed = crate::sim::combat::combat_weapon::weapon_for_index(object, veterancy, 0)
        .or_else(|| crate::sim::combat::combat_weapon::weapon_for_index(object, veterancy, 1))
        .and_then(|record| record.weapon_id)
        .is_some();
    let factory = crate::sim::production::factory_category_for_building(object).is_some();
    let unloads = crate::sim::seat_interface::unload_command_with(
        sim,
        control,
        entity,
        Some(object),
        Some(house),
    )
    .is_some();
    // The deploy key's one owner: an infantryman's toggle, a simple
    // deployer / fire-on-deploy / loaded transport / bunkered unit's
    // `DeployMcv`, or an occupied building's unload.
    let deploy = crate::sim::seat_interface::deploy_key_admits(sim, control, rules, unit)
        .then(|| {
            crate::sim::seat_interface::deploy_key_command(
                sim,
                control,
                Some(rules),
                unit,
                Some(house),
            )
        })
        .flatten();

    let mut rows = Vec::new();
    // 0 Move, 1 MoveToObject, 4 AttackMove, 5 Guard, 23 Scatter, 25 Enter:
    // the mobile click's orders. Enter is the Foot classes' board/garrison
    // action (0x004D74E0); an aircraft's is its own.
    if mobile {
        rows.push(0);
        rows.push(1);
        rows.push(5);
        rows.push(23);
        if foot {
            rows.push(25);
        }
        if crate::sim::seat_interface::entity_can_attack_move(sim, Some(rules), unit) {
            rows.push(4);
        }
    }
    // 2 Stop: every selectable techno takes it.
    rows.push(2);
    // 3 Attack, 21 ForceAttackCell: a resolved weapon.
    if armed {
        rows.push(3);
        rows.push(21);
    }
    // 6 DeployMcv / 20 ToggleInfantryDeploy: the deploy key's own decision.
    // 7 UndeployBuilding is the building's `UndeploysInto` transition (the
    // Construction Yard), which the deploy key itself does not send.
    match deploy {
        Some(crate::sim::command::Command::ToggleInfantryDeploy { .. }) => rows.push(20),
        Some(crate::sim::command::Command::DeployMcv { .. }) if !building => rows.push(6),
        _ => {}
    }
    if building && object.undeploys_into.is_some() {
        rows.push(7);
    }
    // 8 SetRally, 9 QueueProduction, 10 SuspendProduction, 11
    // CancelProductionByType, 24 TogglePrimaryFactory, 27 TakeProduct, 30
    // CancelAllProduction, 31 CycleProducer: the building's factory.
    if factory {
        rows.extend_from_slice(&[8, 9, 10, 11, 24, 27, 30, 31]);
    }
    // 13 SellBuilding, 14 ToggleRepair: a building's own strip actions.
    if building {
        rows.push(13);
        rows.push(14);
        // 28 SetOnline: Ares' TogglePower writes the line byte.
        if rules.ares() && rules.ares_toggle_power_allowed() {
            rows.push(28);
        }
    }
    // 16 UnloadPassengers: a carrier with cargo, through the same projection
    // the self-click and the deploy key use.
    if unloads {
        rows.push(16);
    }
    // 17 CaptureBuilding: an engineer (the capture click's own type gate).
    if object.engineer {
        rows.push(17);
    }
    // 19 LaunchSuperWeapon: a building whose type carries a superweapon.
    if object.super_weapon.is_some() {
        rows.push(19);
    }
    // 26 Harvest: the harvester's own type flag.
    if object.harvester {
        rows.push(26);
    }

    rows.sort_unstable();
    rows.dedup();
    Some(rows.into_iter().map(ability).collect())
}

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    use super::*;
    use crate::sim::house_state::HouseState;
    use crate::sim::world::entry_test_fixture::fixture_with_rules;

    fn world(ini: &str, type_name: &str) -> (Simulation, RuleSet, InternedId, u64) {
        let (mut sim, rules, _registry) = fixture_with_rules(ini);
        let name = sim.interner.intern("Local");
        let country = sim.interner.intern("LocalCountry");
        sim.houses
            .register(HouseState::new(name, 0, Some(country), true, 10_000, 10));
        let id = sim
            .spawn_object(type_name, name, 10, 5, 0, &rules)
            .unwrap_or_else(|| panic!("synthetic {type_name} spawns"));
        (sim, rules, name, id)
    }

    /// A building placed directly in the entity store: a synthetic rules
    /// corpus has no map for `spawn_object`'s placement walk.
    fn structure_world(ini: &str, type_name: &str) -> (Simulation, RuleSet, InternedId, u64) {
        let (mut sim, rules, _registry) = fixture_with_rules(ini);
        let name = sim.interner.intern("Local");
        let country = sim.interner.intern("LocalCountry");
        sim.houses
            .register(HouseState::new(name, 0, Some(country), true, 10_000, 10));
        let type_ref = sim.interner.intern(type_name);
        let mut entity = crate::sim::game_entity::GameEntity::new_at_frame_zero_for_test(
            1,
            20,
            20,
            0,
            0,
            name,
            crate::sim::combat::Health::new(1000),
            type_ref,
            EntityCategory::Structure,
            0,
            5,
            false,
        );
        entity.lifecycle.set_object_alive_for_test(true);
        entity.lifecycle.set_in_limbo_for_test(false);
        sim.entities_mut_for_test().insert(entity);
        (sim, rules, name, 1)
    }

    const TANK: &str = "[Countries]\n0=LocalCountry\n[LocalCountry]\n\
        [VehicleTypes]\n0=TANK\n\
        [TANK]\nStrength=300\nSpeed=5\nSpeedType=Track\nMovementZone=Normal\n\
        Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n";

    fn commands(sim: &Simulation, rules: &RuleSet, house: InternedId, id: u64) -> Vec<u32> {
        let control = sim.control_projection();
        unit_abilities(sim, rules, &control, house, id)
            .expect("the seat's unit admits")
            .into_iter()
            .map(|ability| ability.command)
            .collect()
    }

    #[test]
    fn a_mobile_tank_admits_the_click_rows_and_stop() {
        let (sim, rules, house, id) = world(TANK, "TANK");
        let rows = commands(&sim, &rules, house, id);
        for row in [0, 1, 2, 5, 23, 25] {
            assert!(rows.contains(&row), "row {row} in {rows:?}");
        }
        assert!(!rows.contains(&3), "an unarmed tank has no Attack");
        let abilities = unit_abilities(&sim, &rules, &sim.control_projection(), house, id).unwrap();
        let move_row = abilities.iter().find(|a| a.command == 0).unwrap();
        assert!(move_row.needs_point);
        let stop_row = abilities.iter().find(|a| a.command == 2).unwrap();
        assert!(!stop_row.needs_point);
        assert_eq!(rows.windows(2).all(|pair| pair[0] < pair[1]), true);
    }

    #[test]
    fn the_deploy_rows_follow_the_clients_deploy_key_decision() {
        // A `Deployer=` infantryman toggles (row 20).
        let deployer = "[Countries]\n0=LocalCountry\n[LocalCountry]\n\
            [InfantryTypes]\n0=ENGINEER\n\
            [ENGINEER]\nStrength=100\nSpeed=4\nSpeedType=Foot\nMovementZone=Normal\n\
            Engineer=yes\nDeployer=yes\nLocomotor={4A582742-9839-11d1-B709-00A024DDAFD1}\n";
        let (sim, rules, house, id) = world(deployer, "ENGINEER");
        let rows = commands(&sim, &rules, house, id);
        assert!(rows.contains(&20), "{rows:?}");
        assert!(!rows.contains(&6) && !rows.contains(&7), "{rows:?}");

        // An ordinary infantryman has no deploy row.
        let plain = "[Countries]\n0=LocalCountry\n[LocalCountry]\n\
            [InfantryTypes]\n0=ENGINEER\n\
            [ENGINEER]\nStrength=100\nSpeed=4\nSpeedType=Foot\nMovementZone=Normal\n\
            Engineer=yes\nLocomotor={4A582742-9839-11d1-B709-00A024DDAFD1}\n";
        let (sim, rules, house, id) = world(plain, "ENGINEER");
        let rows = commands(&sim, &rules, house, id);
        assert!(!rows.contains(&20), "{rows:?}");

        // A Construction Yard's `UndeploysInto` is row 7.
        let yard = "[Countries]\n0=LocalCountry\n[LocalCountry]\n\
            [VehicleTypes]\n0=MCV\n\
            [BuildingTypes]\n0=YARD\n\
            [MCV]\nStrength=200\n\
            [YARD]\nStrength=1000\nConstructionYard=yes\nUndeploysInto=MCV\n";
        let (sim, rules, house, id) = structure_world(yard, "YARD");
        let rows = commands(&sim, &rules, house, id);
        assert!(rows.contains(&7), "{rows:?}");
        assert!(!rows.contains(&6) && !rows.contains(&20), "{rows:?}");

        // A simple deployer unit is row 6.
        let simple = "[Countries]\n0=LocalCountry\n[LocalCountry]\n\
            [VehicleTypes]\n0=SIMPL\n\
            [SIMPL]\nStrength=300\nSpeed=5\nSpeedType=Track\nMovementZone=Normal\n\
            IsSimpleDeployer=yes\nLocomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n";
        let (sim, rules, house, id) = world(simple, "SIMPL");
        let rows = commands(&sim, &rules, house, id);
        assert!(rows.contains(&6), "{rows:?}");
    }

    #[test]
    fn an_engineer_admits_capture_and_a_foreign_house_reads_nothing() {
        let ini = "[Countries]\n0=LocalCountry\n[LocalCountry]\n\
            [InfantryTypes]\n0=ENGINEER\n\
            [ENGINEER]\nStrength=100\nSpeed=4\nSpeedType=Foot\nMovementZone=Normal\n\
            Engineer=yes\nLocomotor={4A582742-9839-11d1-B709-00A024DDAFD1}\n";
        let (mut sim, rules, house, id) = world(ini, "ENGINEER");
        assert!(commands(&sim, &rules, house, id).contains(&17));
        let other = sim.interner.intern("Other");
        let control = sim.control_projection();
        assert!(
            unit_abilities(&sim, &rules, &control, other, id).is_none(),
            "another house's unit is not this seat's"
        );
    }
}
