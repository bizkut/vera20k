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
            });
            index = index.saturating_add(1);
        }
        response.weapons = weapons;
    }
    if request.warheads {
        let mut warheads = Vec::new();
        let mut index = 0u32;
        while let Some(warhead) = rules.warhead_at(index) {
            warheads.push(proto::WarheadData {
                warhead_id: index,
                name: warhead.id.clone(),
                // Verses are fractions in `ArmorId` order; the table reports
                // the same order in percent.
                verses_percent: warhead
                    .verses_f64
                    .iter()
                    .map(|verses| percent(*verses))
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
                }
            })
            .collect();
    }
    if request.names {
        response.names = name_tables(rules);
    }
    response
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
}
