//! `ResponseData`: the rules' static tables (RFC 0002 section 14).
//!
//! Every value is the production readers' parsed value, never a re-parse of
//! the INI text: the same `ObjectType`, `WeaponType`, `WarheadType` and
//! `SuperWeaponType` records the simulation plays, in the ids `RequestData`'s
//! dense indexes use (`rules.all_objects()` order for types; the weapons',
//! warheads' and `[SuperWeaponTypes]` registration order for the others).

use vera20k_core::rules::locomotor_type::{MovementZone, SpeedType};
use vera20k_core::rules::mission_data::MissionType;
use vera20k_core::rules::object_type::ObjectCategory;
use vera20k_core::rules::ruleset::RuleSet;
use vera20k_core::rules::terrain_rules::LandType;
use vera20k_core::sim::production;
use vera20k_wasm_ext::FACTORY_KINDS;

use super::act::{TargetSpec, ValueSpec, row_name, row_spec};
use crate::proto;

/// The rules' static tables for the categories `request` asks for.
pub(crate) fn data(rules: &RuleSet, request: &proto::RequestData) -> proto::ResponseData {
    let mut response = proto::ResponseData {
        rules_hash: rules.simulation_config_hash(),
        ..proto::ResponseData::default()
    };
    if request.unit_types {
        response.unit_types = rules
            .all_objects()
            .enumerate()
            .map(|(index, object)| {
                let weights = object.threat_weights();
                proto::UnitTypeData {
                    type_id: u32::try_from(index).unwrap_or(u32::MAX),
                    name: object.id.clone(),
                    ui_name: object.ui_name.clone().unwrap_or_default(),
                    category: unit_category(object.category),
                    cost: object.cost,
                    strength: object.strength,
                    armor: object.armor.clone(),
                    speed: object.speed,
                    speed_type: object.speed_type.name().to_owned(),
                    movement_zone: object.movement_zone.name().to_owned(),
                    sight: object.sight,
                    tech_level: object.tech_level,
                    owners: object.owner.clone(),
                    required_houses: object.required_houses.clone(),
                    forbidden_houses: object.forbidden_houses.clone(),
                    prerequisites: object
                        .prerequisite
                        .iter()
                        .map(|&entry| proto::PrerequisiteGroup {
                            types: rules.prerequisite_names(entry),
                        })
                        .collect(),
                    build_limit: object.build_limit,
                    factory_kind: production::category_for_object(object).label().to_owned(),
                    power: object.power,
                    foundation: foundation_cells(object),
                    ammo: object.ammo,
                    passengers: object.passengers,
                    size: clamped_i32(object.size),
                    primary_weapon: object.primary().unwrap_or_default().to_owned(),
                    // Base weapon slot 1 (`TechnoTypeClass+0x8B4`, `Secondary=` or
                    // `Weapon2=`), as `ObjectType::secondary` reads it.
                    secondary_weapon: object.weapon_at(1).unwrap_or_default().to_owned(),
                    cloakable: object.cloakable,
                    sensors: object.sensors,
                    deploys_into: object.deploys_into.clone().unwrap_or_default(),
                    harvester: object.harvester,
                    engineer: object.engineer,
                    naval: object.naval,
                    construction_yard: object.construction_yard,
                    refinery: object.refinery,
                    elite_primary_weapon: object.elite_weapon_at(0).unwrap_or_default().to_owned(),
                    elite_secondary_weapon: object
                        .elite_weapon_at(1)
                        .unwrap_or_default()
                        .to_owned(),
                    occupy_weapon: object.occupy_weapon.clone().unwrap_or_default(),
                    elite_occupy_weapon: object.elite_occupy_weapon.clone().unwrap_or_default(),
                    my_effectiveness_coefficient: weights[0],
                    target_effectiveness_coefficient: weights[1],
                    target_special_threat_coefficient: weights[2],
                    target_strength_coefficient: weights[3],
                    target_distance_coefficient: weights[4],
                    special_threat_value: object.special_threat_value,
                    threat_posed: object.threat_posed,
                    // `GuardRange=` is held in cells; the field travels in
                    // leptons.
                    guard_range: object
                        .guard_range
                        .map(|cells| clamped_i32(cells.to_num::<f64>() * 256.0)),
                    naval_targeting: object.naval_targeting,
                    land_targeting: object.land_targeting,
                    insignificant: object.insignificant,
                    legal_target: object.legal_target,
                    detect_disguise: object.detect_disguise,
                    can_passive_acquire: object.can_passive_acquire,
                }
            })
            .collect();
    }
    if request.weapons {
        let mut weapons = Vec::new();
        let mut index = 0u32;
        while let Some(weapon) = rules.weapon_at(index) {
            // What a weapon can hit is the projectile's `AG=`/`AA=`, the
            // reader `BulletTypeClass::ReadINI` fills (RFC 0002 section 14's
            // "what it can target"). A weapon with no projectile has neither.
            let (targets_ground, targets_air) = rules
                .weapon_projectile(weapon)
                .map_or((false, false), |projectile| (projectile.ag, projectile.aa));
            weapons.push(proto::WeaponData {
                weapon_id: index,
                name: weapon.id.clone(),
                damage: weapon.damage,
                rate_of_fire: weapon.rof,
                range: weapon.range_leptons,
                minimum_range: weapon.minimum_range_leptons,
                burst: weapon.burst,
                projectile: weapon.projectile.clone().unwrap_or_default(),
                warhead: weapon.warhead.clone().unwrap_or_default(),
                targets_ground,
                targets_air,
                never_use: weapon.never_use,
            });
            index = index.saturating_add(1);
        }
        response.weapons = weapons;
    }
    if request.warheads {
        let mut warheads = Vec::new();
        let mut index = 0u32;
        let armors = rules.armor_names().len();
        while let Some(warhead) = rules.warhead_at(index) {
            // `WarheadTypeClass::interaction` for each armor in `ArmorId`
            // order: Ares' `Versus.<armor>` record where the game reads one,
            // else the stock Verses. `interaction_at` answers for a prefix of
            // the armors (those the warhead holds), so the list stays
            // aligned with the `armors` table.
            let interactions: Vec<_> = (0..armors)
                .filter_map(|armor| warhead.interaction_at(armor))
                .collect();
            warheads.push(proto::WarheadData {
                warhead_id: index,
                name: warhead.id.clone(),
                verses_percent: interactions
                    .iter()
                    .map(|interaction| percent(f64::from_bits(interaction.multiplier().bits())))
                    .collect(),
                can_fire: interactions.iter().map(|i| i.can_fire()).collect(),
                can_retaliate: interactions.iter().map(|i| i.can_retaliate()).collect(),
                can_passively_acquire: interactions
                    .iter()
                    .map(|i| i.can_passively_acquire())
                    .collect(),
                // `CellSpread=` is stored in cells (`WarheadTypeClass+0x124`);
                // the field travels in leptons.
                cell_spread: clamped_i32(warhead.cell_spread_f64 * 256.0),
                percent_at_max: percent(warhead.percent_at_max_f64),
            });
            index = index.saturating_add(1);
        }
        response.warheads = warheads;
    }
    if request.superweapons {
        response.superweapons = rules
            .super_weapon_order
            .iter()
            .enumerate()
            .map(|(index, name)| {
                // The registration list and the type map come from one read;
                // a slot that resolves to nothing keeps its position so later
                // dense ids do not shift.
                let Some(super_weapon) = rules.super_weapon(name) else {
                    return proto::SuperWeaponData {
                        superweapon_id: u32::try_from(index).unwrap_or(u32::MAX),
                        name: name.clone(),
                        ..proto::SuperWeaponData::default()
                    };
                };
                proto::SuperWeaponData {
                    superweapon_id: u32::try_from(index).unwrap_or(u32::MAX),
                    name: super_weapon.id.clone(),
                    kind: super_weapon.kind.name().to_owned(),
                    recharge_time: super_weapon.recharge_time_frames,
                    is_powered: super_weapon.is_powered,
                    shows_timer: super_weapon.show_timer,
                    fires_on_press: vera20k_core::sim::seat_targeting::super_weapon_fires_on_press(
                        rules,
                        &super_weapon.id,
                    ),
                    radar_launch: vera20k_core::sim::seat_radar::action::radar_launches_super_weapon(
                        rules, index,
                    ),
                }
            })
            .collect();
    }
    if request.names {
        response.names = name_tables(rules);
    }
    if request.abilities {
        response.abilities = abilities(rules);
    }
    response
}

/// The order table as one ability per (command row, value) (RFC 0002
/// section 14): rows whose value is a fixed type set expand to one entry
/// each, rows with no value (and rows whose type is supplied at action
/// time) are one entry, the factory-kind rows are one entry per kind, and
/// `SetOnline` one per direction. Dense ids follow this order, which the
/// rules' own lists fix for a `rules_hash`.
fn abilities(rules: &RuleSet) -> Vec<proto::Ability> {
    let mut abilities = Vec::new();
    for row in 0..=31u32 {
        let Some((target, value, _)) = row_spec(row) else {
            continue;
        };
        let target = ability_target(target);
        match (row, value) {
            // Every row that names a techno type has one ability per type the
            // rules could build: queue, hold, cancel one, cancel all.
            (_, ValueSpec::Techno) => {
                let prefix = match row {
                    9 => "Produce",
                    10 => "Hold",
                    11 => "Cancel",
                    _ => "CancelAll",
                };
                for object in rules.all_objects() {
                    if object.tech_level < 0 {
                        continue;
                    }
                    push_ability(
                        &mut abilities,
                        row,
                        target,
                        format!("{prefix}_{}", object.id),
                        object.id.clone(),
                        0,
                    );
                }
            }
            (12, ValueSpec::Building) => {
                for object in rules.all_objects() {
                    if object.category != ObjectCategory::Building {
                        continue;
                    }
                    push_ability(
                        &mut abilities,
                        row,
                        target,
                        format!("Place_{}", object.id),
                        object.id.clone(),
                        0,
                    );
                }
            }
            (19, ValueSpec::SuperWeapon) => {
                for name in &rules.super_weapon_order {
                    push_ability(
                        &mut abilities,
                        row,
                        target,
                        format!("Launch_{name}"),
                        name.clone(),
                        0,
                    );
                }
            }
            (27, ValueSpec::FactoryKind) => {
                for kind in 2..=5u32 {
                    push_ability(
                        &mut abilities,
                        row,
                        target,
                        "TakeProduct".to_owned(),
                        String::new(),
                        kind,
                    );
                }
            }
            (31, ValueSpec::ProducerKind) => {
                for kind in 0..=5u32 {
                    push_ability(
                        &mut abilities,
                        row,
                        target,
                        "CycleProducer".to_owned(),
                        String::new(),
                        kind,
                    );
                }
            }
            (28, ValueSpec::Switch) => {
                push_ability(
                    &mut abilities,
                    row,
                    target,
                    "SetOnline".to_owned(),
                    String::new(),
                    1,
                );
                push_ability(
                    &mut abilities,
                    row,
                    target,
                    "SetOffline".to_owned(),
                    String::new(),
                    0,
                );
            }
            _ => push_ability(
                &mut abilities,
                row,
                target,
                row_name(row).to_owned(),
                String::new(),
                0,
            ),
        }
    }
    abilities
}

/// Append one ability at the next dense id, which the rules' own lists fix
/// for a `rules_hash`.
fn push_ability(
    abilities: &mut Vec<proto::Ability>,
    command: u32,
    target: i32,
    name: String,
    r#type: String,
    factory_kind: u32,
) {
    let ability_id = u32::try_from(abilities.len()).unwrap_or(u32::MAX);
    let takes_units = row_spec(command).is_some_and(|(_, _, units)| units);
    abilities.push(proto::Ability {
        ability_id,
        name,
        command,
        r#type,
        factory_kind,
        target,
        takes_units,
    });
}

/// The row's target as the protocol's ability target (RFC 0002 section 14).
fn ability_target(target: TargetSpec) -> i32 {
    use proto::AbilityTarget as Target;
    match target {
        TargetSpec::None => Target::None as i32,
        TargetSpec::Cell => Target::Cell as i32,
        TargetSpec::Object => Target::Unit as i32,
        TargetSpec::Any => Target::Any as i32,
    }
}

fn unit_category(category: ObjectCategory) -> i32 {
    let category = match category {
        ObjectCategory::Infantry => proto::UnitCategory::Infantry,
        ObjectCategory::Vehicle => proto::UnitCategory::Vehicle,
        ObjectCategory::Aircraft => proto::UnitCategory::Aircraft,
        ObjectCategory::Building => proto::UnitCategory::Building,
    };
    category as i32
}

/// A building's occupied cells from its anchor (`Foundation::cell_offsets`).
/// A negative offset cannot be expressed by `CellPoint`'s unsigned cells and
/// is left out; no stock foundation has one.
fn foundation_cells(
    object: &vera20k_core::rules::object_type::ObjectType,
) -> Vec<proto::CellPoint> {
    object
        .foundation
        .cell_offsets()
        .filter_map(|(dx, dy)| {
            Some(proto::CellPoint {
                x: u32::from(u16::try_from(dx).ok()?),
                y: u32::from(u16::try_from(dy).ok()?),
            })
        })
        .collect()
}

/// A percent for a value the rules store as a fraction. Non-finite outside
/// data reads as 0 rather than a saturated number.
fn percent(value: f64) -> i32 {
    clamped_i32(value * 100.0)
}

/// A rules float as the protocol's `int32`, rounded and clamped instead of
/// saturating from a cast of a non-finite value.
fn clamped_i32(value: f64) -> i32 {
    if !value.is_finite() {
        return 0;
    }
    value
        .round()
        .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
}

fn name_tables(rules: &RuleSet) -> Vec<proto::NameTable> {
    let mut tables = Vec::with_capacity(9);
    tables.push(name_table("armors", rules.armor_names()));
    tables.push(name_table("countries", rules.country_names().to_vec()));
    tables.push(name_table("sides", rules.side_names().to_vec()));
    tables.push(name_table(
        "speed_types",
        SpeedType::ALL
            .iter()
            .map(|speed| speed.name().to_owned())
            .collect(),
    ));
    tables.push(name_table(
        "movement_zones",
        MovementZone::all_ground()
            .iter()
            .map(|zone| zone.name().to_owned())
            .collect(),
    ));
    tables.push(name_table(
        "land_types",
        LandType::ALL
            .iter()
            .map(|land| land.section_name().to_owned())
            .collect(),
    ));
    tables.push(name_table(
        "missions",
        MissionType::all()
            .map(|mission| mission.ini_section().to_owned())
            .collect(),
    ));
    tables.push(name_table(
        "factory_kinds",
        FACTORY_KINDS
            .iter()
            .map(|kind| (*kind).to_owned())
            .collect(),
    ));
    let overlays = rules.overlay_registry();
    let count = overlays.len().min(usize::from(u8::MAX) + 1);
    tables.push(name_table(
        "overlays",
        (0..count)
            .map(|id| overlays.name(id as u8).unwrap_or_default().to_owned())
            .collect(),
    ));
    tables
}

fn name_table(table: &str, names: Vec<String>) -> proto::NameTable {
    proto::NameTable {
        table: table.to_owned(),
        names,
    }
}

#[cfg(test)]
mod tests {
    use super::data;
    use crate::proto;
    use crate::raw::fixture;

    fn requested() -> proto::RequestData {
        proto::RequestData {
            unit_types: true,
            weapons: true,
            warheads: true,
            superweapons: true,
            names: true,
            abilities: true,
        }
    }

    /// The retail rules' AMCV deploys into the GACNST, the GAPOWR generates
    /// power, and at least one weapon reaches a cell. All three are read
    /// through the production `RuleSet` records this module publishes.
    #[test]
    #[ignore = "requires the retail install: RA2_DIR with XMP29U2.MAP"]
    fn retail_data_tables_report_amcv_gapowr_and_a_ranged_weapon() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let rules = &scenario.runtime.resources.rules;
            let response = data(rules, &requested());

            let amcv = response
                .unit_types
                .iter()
                .find(|unit| unit.name.eq_ignore_ascii_case("AMCV"))
                .expect("retail rules list AMCV");
            assert!(amcv.deploys_into.eq_ignore_ascii_case("GACNST"));

            let gapowr = response
                .unit_types
                .iter()
                .find(|unit| unit.name.eq_ignore_ascii_case("GAPOWR"))
                .expect("retail rules list GAPOWR");
            assert!(gapowr.power > 0, "GAPOWR power is {}", gapowr.power);

            assert!(
                response.weapons.iter().any(|weapon| weapon.range > 0),
                "no weapon has a positive range"
            );

            let names = |table: &str| {
                response
                    .names
                    .iter()
                    .find(|entry| entry.table == table)
                    .unwrap_or_else(|| panic!("no {table} name table"))
            };
            assert_eq!(
                names("armors").names.first().map(String::as_str),
                Some("none")
            );
            assert!(names("movement_zones").names.len() == 13);
            assert_eq!(names("factory_kinds").names.len(), 6);
        });
    }

    /// The abilities table expands the order table: a buildable GAPOWR is
    /// `Produce_GAPOWR`, a retail superweapon is `Launch_<name>`, the ids are
    /// dense, and two calls give the same ids for the same rules hash.
    #[test]
    #[ignore = "requires the retail install: RA2_DIR with XMP29U2.MAP"]
    fn abilities_expand_the_order_table_with_stable_ids() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let rules = &scenario.runtime.resources.rules;
            let first = data(rules, &requested());
            let second = data(rules, &requested());
            assert_eq!(first.abilities, second.abilities, "ability ids are stable");
            assert!(!first.abilities.is_empty(), "the order table has abilities");
            for (index, ability) in first.abilities.iter().enumerate() {
                assert_eq!(
                    usize::try_from(ability.ability_id).expect("a small id"),
                    index,
                    "ability ids are dense"
                );
            }

            let produce = first
                .abilities
                .iter()
                .find(|ability| ability.name == "Produce_GAPOWR")
                .expect("GAPOWR is buildable");
            assert_eq!(produce.command, 9);
            assert_eq!(produce.r#type, "GAPOWR");
            assert_eq!(produce.target, proto::AbilityTarget::None as i32);

            let superweapon = rules
                .super_weapon_order
                .first()
                .expect("retail superweapons");
            let launch = first
                .abilities
                .iter()
                .find(|ability| ability.name == format!("Launch_{superweapon}"))
                .expect("the first retail superweapon has an ability");
            assert_eq!(launch.command, 19);
            assert_eq!(launch.r#type, *superweapon);
            assert_eq!(launch.target, proto::AbilityTarget::Cell as i32);

            let place = first
                .abilities
                .iter()
                .find(|ability| ability.name == "Place_GAPOWR")
                .expect("GAPOWR is a building");
            assert_eq!(place.command, 12);
            assert_eq!(place.target, proto::AbilityTarget::Cell as i32);
        });
    }
}
