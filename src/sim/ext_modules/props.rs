//! Object properties past the first set (appendix 7.1), the viewpoint
//! properties (`Relation`, with `Revealed` and `Placeable` in [`super::cells`])
//! and type and rules properties (7.7), each read through its owner.
//!
//! | Property | Owner |
//! | --- | --- |
//! | `Layer` | `Simulation::entity_display_layer` (the In_Which_Layer dispatch), native layer numbers 0..4 |
//! | `LandType` | the object's cell, as the cell property reads it |
//! | `Target` | TarCom (`TechnoClass+0x2B4`): an object or cell reference, 0 for none |
//! | `Experience` | the VeterancyClass value (`+0x150`) in percent: 100 is veteran, 200 elite |
//! | `Storage` | the miner's hold, or a slave's, in bales (`StorageClass` amount) |
//! | `Transport` | the carrier relation (`PassengerRole::inside_transport_id`): transport or garrisoned building |
//! | `PassengerCount` | the cargo count (`+0x114`) plus a building's garrison occupants |
//! | `TransportSpaceLeft` | `Passengers=` less the cargo's total `Size=` (CargoTotalSize); a garrison's `MaxNumberOccupants=` less its occupants |
//! | `Team`, `Tag` | the team VM's member table and the trigger runtime's attachments: 0 without one |
//! | `DisguiseType`, `DisguiseOwner` | the disguise runtime, 0 when undisguised |
//! | `Moving` | the locomotor's Is_Moving (`motion_query::is_moving`) |
//! | `Facing`, `TurretFacing` | the body facing (`+0x388`) and the turret's (`+0x370`; a building aims its body), high byte as map facings store them |
//! | `Armor` | the type's bound armor index |
//! | `SubCell` | the cached infantry spot (`movement::foot_mark::InfantrySpot`, 0 centre and 1..4) of `CellClass::PlaceInfantryInCell @ 0x00481180`; `Unsupported` for a non-infantryman or one built in limbo |
//! | `BuildProgress` | a building's build-up, from the shared StageClass step (`BuildingClass::UpdateAnimation @ 0x004509D0`, step `0x004509DE`) against its `+0xF04 + 12*mode` construction control; 100 when not building up, `Unsupported` for other objects |
//! | `QueuedMission`, `SuspendedMission` | the mission owner's other slots (`+0xB4` queued, `+0xB0` suspended); 255 for the native no-mission sentinel, as `Mission` |
//! | `ArchiveTarget` | `TechnoClass::ArchiveTarget` (`Techno+0x218`, `Set_ArchiveTarget @ 0x0070C610`): an object or cell reference, 0 for none |
//! | `WeaponCooldownFrames` | the rearm countdown (`TechnoClass+0x2EC`, `RearmTimer::remaining`); 0 once rearmed |
//! | `Weapon`, `SecondaryWeaponType` | `TechnoClass::GetCurrentWeapon @ 0x0070E1A0` (GetWeapon `0x0070E140` of the gunner slot) and GetWeapon slot 1: a weapon type reference, 0 without one |
//! | `SightRange` | the retained type `Sight=` (`vision::SightFacts`, the base `TechnoClass::UpdateReveal @ 0x0070AF50` reads at `0x0070AF9D`) |
//! | `SensorRange`, `DetectsCloak`, `DetectsDisguise` | the type's `SensorsSight=`, `Sensors=` and `DetectDisguise=` (`TechnoTypeClass::ReadINI`), the sensor lifecycle's coverage and cloak/disguise detection flags |
//! | `RallyPoint` | a building's rally cell: `BuildingClass::SetRallyPoint @ 0x00443860` stores it as the factory's ArchiveTarget (`Techno+0x218`); 0 for none, `Unsupported` for other objects |
//! | `PrimaryFactory` | the building's native primary flag (`TechnoClass+0x3D3`, `ProductionState::is_primary_factory`); `Unsupported` for other objects |
//! | `Repairing`, `Selling` | the building repair byte (`Building+0x6E8`, `RepairByte::is_on`) and the effective Selling mission (`MissionClass::Get_Mission @ 0x005B3040`); `Unsupported` for other objects |
//! | `MindControlledBy` | MindControlledBy (`Techno+0x2C0`, `MindControlLink::controller`): the controller, 0 for none |
//! | `SpawnCount`, `SlaveCount` | `SpawnManagerClass` (`Techno+0x2D0`) alive slots and `SlaveManagerClass` (`Techno+0x2D8`) held slaves |
//! | `IronCurtainFrames`, `ForceShieldFrames` | `TechnoClass::IronCurtain @ 0x0070E2B0`'s timer (`Techno+0x18C`), for the kind the Force Shield byte (`+0x1C4`) names; 0 otherwise |
//! | `EmpFrames` | the EMP counter (`Techno+0x504`, IsUnderEMP `0x0070EFD0`) |
//! | `BerserkFrames` | the berserk time (`Techno+0x29C`, started by the Psychedelic arm and counted down at `0x006F9F0D`) |
//! | `Temporal` | TemporalTargetingMe (`Techno+0x278`): a temporal erase chain heads at it |
//! | `HarvestState` | a harvester's cycle (`GameEntity::miner_state`, the `MissionCom::handler_state` cursor of `UnitClass::Mission_Harvest @ 0x0073E5E0`); `Unsupported` for a non-harvester |
//! | `Dock` | a harvester's docking contact (`Techno+0x418` Tether set by TETHER `0x006F4B72`): the refinery it docked with, 0 for none; `Unsupported` for a non-harvester |
//! | `Relation` | `HouseAlliances::is_allied` of the viewpoint house, `multiplay_passive` for Neutral |
//! | `Destination` | NavCom (`Foot+0x5A4`, `NavigationState::nav_com`): a cell or object reference, 0 for none (always for buildings) |
//! | `WeaponReady` | the rearm timer (`RearmTimer`) has run out; while it runs GetFireError answers Rearm (`0x006FC94F`) |
//! | `Deployed` | the native deployed state (`GameEntity::is_fully_deployed`: Unit `+0x6E0`, infantry Doing 28..30) |
//! | `UnderConstruction` | a building whose BState (`Building+0x534`) is 0, the build-up animation |
//! | `Parasite` | ParasiteEatingMe (`Foot+0x694`): the object whose parasite holds it, 0 for none |
//! | `Cloaked` | CloakState (`TechnoClass+0x220`) is 2, fully cloaked (`CloakRuntime::is_fully_cloaked`); 1 cloaking and 3 uncloaking read 0 |
//! | `NearbyEnemyCount` | the objects on the map within the object's `Sight=` (cells, as leptons from its centre) whose owner its owner's `Relation` calls an enemy |
//! | `TargetInRange`, `CanFireAtTarget` | `Simulation::target_check` against TarCom, for the slot SelectWeapon (vt+0x2E4) picks: CanFireAt's InRange (`0x006F77B0`), and GetFireError with range (vt+0x3C0) answering Ok; 0 without a target |
//! | `DoorOpen` | the DoorClass (`Techno+0x350`) is not closed (opening, open or closing): a `WeaponsFactory=` or `Gate=` building, a vehicle with `Passengers=` |
//! | `Animating` | a building whose BState (`Building+0x534`) is Active (2), Begin_Mode's working body mode |
//! | `ImageOverride` | the TechnoType a module draws the object as (`held::ActionHeld`), 0 for itself |
//! | `ControlGroup` | `Unsupported`: client only, the local player's groups (reading it in the simulation would desync) |
//! | `Visible` | `Simulation::object_seen_by` for the viewpoint house: fog (`FogState::shows_objects_to`, current sight under FogOfWar) and the screen GetVisualState (`0x00703860`) for cloaking and sensors |
//! | `Engage` | `Simulation::engage_check_for` for the viewpoint object: GetFireError without range (vt+0x3BC) of the weapon SelectWeapon picks, that Warhead's Verses against the target's armor, and CanFireAt's InRange (`0x006F77B0`) |
//! | House `Factory.<Kind>.*` | `FactoryRegistry::owner_view`: the House slot, else the first building-held factory of the category |
//! | TechnoType `Buildable` | `production::buildable_by_player` for the viewpoint house: HouseClass::CanBuild with the human arm's requirements and prerequisites (`0x004F7BF1..0x004F7F52`) |
//! | Type `Name`, global `GameMode` | string IDs of the engine's string table (`IniNames`, the one `ini_register` and the parameter texts use): a type's rules ID, the session's multiplayer mode class (its `mpmodes` section, 0 without one) |
//!
//! Type references read the rules' parsed values: TechnoType `Category`,
//! `Strength`, `Cost`, `Soylent`, `Speed` (INI percent), `ROT`, `Crushable`,
//! `Selfhealing`, `Explodes`, `Power`, `Sight`, `Ammo`, `InitialAmmo`,
//! `Storage`, `Passengers`, `SizeLimit`, `TechLevel`, `Armor`, `Points`; Weapon
//! `Damage`, `ROF`, `Burst`, `MinimumRange`, `Range` (leptons); Warhead
//! `CellSpread` (leptons, truncated), `PercentAtMax` (fixed, truncated),
//! `Wall`, `Wood`, `Sparky`, `Fire`, `Conventional`, `Rocker`, `InfDeath`.
//! All are read-only during a match (the in-match allowlist is empty).
//!
//! A query's `viewpoint` may be an object: `Engage` reads for it, the house
//! viewpoint properties for its owner. Filter clauses keep the trigger house
//! (no object), so `Engage` there answers `Unsupported`. `Buildable` is read
//! in `find` scope 3 `Types` (`find_types`), with a house viewpoint.
//!
//! A string property's `get` adds its text to the string table when new
//! (simulation state, saved and hashed like the parameter texts); a filter
//! clause only looks the text up, so it matches a string ID some call
//! already holds.
//!
//! Residuals:
//! - `Engage` takes the target type's own `Armor=` for the Verses test (no
//!   `TargetArmor` override, which is preview). A transient GetFireError
//!   answer (Rearm, Facing, Moving, Busy, Cloaked, MustDeploy, Ammo) reads
//!   as `Ok` when in range, and hides an Illegal check GetFireError makes
//!   after it.
//! - `Visible` follows the translucent fog's rule (current sight under
//!   FogOfWar), the same for every client; retail rendering under FogOfWar
//!   darkens but still draws objects on explored cells. A tunnel unit's
//!   underground ripple counts as visible.
//! - `Team` and `Tag` answer `Unsupported` for an object in a team or with a
//!   tag: the appendix gives teams and tags kind 0 handles from the shared
//!   creation counter, but teams number from their own counter and tags are
//!   tag-storage indices, so a reference would change the save layout.
//! - `DisguiseType` answers `Unsupported` for a Mirage disguised as terrain:
//!   no name kind holds terrain types.
//! - `DoorOpen` reads the door itself; its write only holds how a war
//!   factory's or gate's door is drawn (`held::ActionHeld`). `Animating` is
//!   read-only: VERA binds no art `AnimActive=` body range a write could
//!   show, and reads 1 only where a native caller begins Active (the
//!   missile silo).
//! - `TargetInRange` reads the weapon SelectWeapon picks against the target,
//!   the primary unless the target calls for the secondary.
//! - `SightRange` is the retained type `Sight=`: elevation, the veteran sight
//!   bonus and a module's range override scale the reveal radius
//!   (`vision::entity_sight_geometry`) but are not this value. `SensorRange`
//!   is the type's `SensorsSight=` in cells; a building's
//!   `GetSensorRange4566B0` ring (gap generator, cloak generator, weapon
//!   range) is a different read. `DetectsCloak` is the type's `Sensors=`
//!   flag; an object whose `SensorsSight=` circles cover cloaked objects
//!   detects them through the sensor grid even without it.
//! - `Temporal` reports TemporalTargetingMe (being erased), not the object's
//!   own temporal link. `SpawnCount` is the manager's `CountAliveSpawns`;
//!   `SlaveCount` counts the manager's non-empty nodes (the ControlNode
//!   vector has no separate native count).
//! - `MindControlling` is not a property: the victims of an own controller
//!   are found with a `MindControlledBy =` clause, so the gate lists only
//!   victims the seat may read (another house's victim answers `Refused`
//!   to that own property, and the selected link line the RFC calls
//!   `screen` is not added yet).
//! - `Weapon` and `SecondaryWeaponType` read the resolved weapon as a type
//!   reference; the 7.2 `PrimaryWeapon`/`SecondaryWeapon` *overrides* are not
//!   read, so a module replacement is not in the value yet.
//! - A house's `Name` is not read (player names are not simulation state).
//! - `Experience` converts the float with one f32-to-f64 widening and a
//!   multiply by 100 (exact IEEE operations, truncated); it is a report, not
//!   a value the simulation computes with.

use vera20k_wasm_ext::{
    Area, ENGAGE_ILLEGAL, ENGAGE_NO_DAMAGE, ENGAGE_OK, ENGAGE_OUT_OF_RANGE, FindPage, Invalid,
    NAME_TECHNO_TYPE, NAME_WARHEAD, NAME_WEAPON, Query, SCOPE_CELLS, Status,
};

use super::{Reader, Ref, cell_ref, decode_ref, house_ref, techno_type, type_ref};
use crate::map::entities::EntityCategory;
use crate::rules::object_type::ObjectCategory;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::TargetKind;
use crate::sim::combat::combat_weapon;
use crate::sim::combat::fire_error::FireError;
use crate::sim::components::NavTargetRef;
use crate::sim::ext_modules::held::ext_module_image;
use crate::sim::game_entity::GameEntity;
use crate::sim::intern::InternedId;
use crate::sim::superweapon::invulnerability::InvulnKind;
use crate::sim::world::engage_check;
use crate::sim::world::entity_display_layer;
use crate::sim::world::entity_object_type;
use crate::sim::world::object_seen_by;
use crate::sim::world::target_check;

/// `Relation` values (appendix 8.3, enum 9).
const RELATION_SELF: i64 = 0;
const RELATION_ALLY: i64 = 1;
const RELATION_ENEMY: i64 = 2;
const RELATION_NEUTRAL: i64 = 3;

/// Whom a viewpoint property is read for (appendix 7, "Viewpoint"): the
/// trigger house in a filter clause, the query's `viewpoint` in `find`, no
/// one in a direct `get` (the property then answers `Unsupported`).
/// A client module's viewpoint is always its own house (RFC 10).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct View {
    /// The viewpoint house's array index: the query's house, or its
    /// viewpoint object's owner.
    pub(crate) house: Option<usize>,
    /// The query's viewpoint object, which object viewpoint properties
    /// (`Engage`) read for.
    pub(crate) object: Option<u64>,
    /// The query's TechnoType ID, which `Placeable` places (cells queries
    /// only).
    pub(crate) placing: Option<u32>,
}

impl View {
    /// A filter clause's view: the trigger house.
    pub(super) fn of_trigger_house(house: Option<u32>) -> Self {
        Self {
            house: house.map(|index| index as usize),
            object: None,
            placing: None,
        }
    }
}

impl Reader<'_> {
    /// A query's view: its `viewpoint`, which must be 0, a house or an
    /// object (whose owner is then the viewpoint house; a gone object leaves
    /// the house unset), and for a cells query its TechnoType.
    pub(super) fn query_view(&self, query: &Query) -> Result<View, Invalid> {
        let (house, object) = match decode_ref(query.viewpoint)? {
            None => (None, None),
            Some(Ref::House(index)) => (Some(index), None),
            Some(Ref::Object(id)) => (
                self.entities
                    .get(id)
                    .and_then(|entity| self.houses.index_of(entity.owner())),
                Some(id),
            ),
            Some(_) => {
                return Err(Invalid(format!(
                    "viewpoint {:#x} is not a house or an object",
                    query.viewpoint
                )));
            }
        };
        let placing = match decode_ref(query.type_ref)? {
            Some(Ref::Type {
                kind: NAME_TECHNO_TYPE,
                id,
            }) if query.scope == SCOPE_CELLS => Some(id),
            _ => None,
        };
        Ok(View {
            house,
            object,
            placing,
        })
    }

    /// The viewpoint house; `Unsupported` without one, `Gone` past the
    /// houses.
    pub(super) fn viewpoint(&self, view: View) -> Result<InternedId, Status> {
        let index = view.house.ok_or(Status::Unsupported)?;
        self.houses.order().get(index).copied().ok_or(Status::Gone)
    }

    /// `Relation` of house `owner` to the viewpoint house: itself, an ally
    /// (the viewpoint house's IsAlliedWith `0x004F9A50`), a passive house
    /// (civilians), or an enemy.
    pub(super) fn relation(&self, owner: InternedId, view: View) -> (i64, Status) {
        let viewer = match self.viewpoint(view) {
            Ok(viewer) => viewer,
            Err(status) => return (0, status),
        };
        let value = if owner == viewer {
            RELATION_SELF
        } else if self.alliances.is_allied(self.interner, viewer, owner) {
            RELATION_ALLY
        } else if self
            .houses
            .get(&owner)
            .is_some_and(|house| house.multiplay_passive())
        {
            RELATION_NEUTRAL
        } else {
            RELATION_ENEMY
        };
        (value, Status::Ok)
    }

    /// The appendix 7.1 properties `object_property` leaves to this module.
    pub(super) fn more_object_property(&self, entity: &GameEntity, name: &str) -> (i64, Status) {
        let object = || entity_object_type(self.interner, entity, self.rules);
        let frame = self.session.binary_frame();
        let id = entity.stable_id();
        let value = match name {
            "Layer" => match entity_display_layer(
                self.entities,
                self.interner,
                self.map.resolved_terrain.as_ref(),
                id,
                self.rules,
            ) {
                Some(layer) => i64::from(layer.index()),
                None => return (0, Status::Gone),
            },
            "LandType" => {
                return self.cell_property(
                    entity.position.rx(),
                    entity.position.ry(),
                    name,
                    View::default(),
                );
            }
            "Target" => match entity.attack_target.target() {
                None => 0,
                Some(TargetKind::Entity(target)) => target as i64,
                Some(TargetKind::Cell(x, y)) => cell_ref(x, y),
            },
            "Experience" => {
                let raw = f32::from_bits(entity.veterancy.raw().bits());
                (f64::from(raw) * 100.0) as i64
            }
            "Storage" => match entity.miner() {
                Some(miner) => miner.cargo().len() as i64,
                None => entity.seldom.slave.cargo().len() as i64,
            },
            "Transport" => entity
                .passenger_role()
                .inside_transport_id()
                .map_or(0, |transport| transport as i64),
            "PassengerCount" => {
                let role = entity.passenger_role();
                i64::from(role.passenger_count()) + i64::from(role.occupants().count().max(0))
            }
            "TransportSpaceLeft" => {
                let role = entity.passenger_role();
                let cargo = role
                    .cargo()
                    .filter(|cargo| cargo.capacity() > 0)
                    .map(|cargo| i64::from(cargo.capacity()) - i64::from(cargo.total_size()));
                let garrison = || {
                    let occupants = object()
                        .filter(|_| entity.category() == EntityCategory::Structure)
                        .map_or(0, |o| o.max_number_occupants);
                    i64::from(occupants) - i64::from(role.occupants().count().max(0))
                };
                cargo.unwrap_or_else(garrison).max(0)
            }
            "Team" => match self.teams.team_for_member(id) {
                None => 0,
                Some(_) => return (0, Status::Unsupported),
            },
            "Tag" => match self.triggers.object_tag(id) {
                None => 0,
                Some(_) => return (0, Status::Unsupported),
            },
            "DisguiseType" | "DisguiseOwner" => {
                let Some(disguise) = entity
                    .seldom
                    .disguise
                    .as_ref()
                    .filter(|disguise| disguise.is_disguised())
                else {
                    return (0, Status::Ok);
                };
                if name == "DisguiseOwner" {
                    disguise
                        .house()
                        .and_then(|house| self.houses.index_of(house))
                        .map_or(0, house_ref)
                } else {
                    match disguise
                        .type_id()
                        .and_then(|ty| self.interner.type_handle(ty, self.rules))
                    {
                        Some(handle) => type_ref(NAME_TECHNO_TYPE, handle.0),
                        None => return (0, Status::Unsupported),
                    }
                }
            }
            "Moving" => {
                i64::from(crate::sim::movement::motion_query::is_moving(entity) == Some(true))
            }
            "Facing" => i64::from(entity.body_facing_byte(frame)),
            "TurretFacing" => {
                if !object().is_some_and(|o| o.has_turret) {
                    return (0, Status::Unsupported);
                }
                match (&entity.barrel_facing, entity.category()) {
                    (_, EntityCategory::Structure) => i64::from(entity.body_facing_byte(frame)),
                    (Some(turret), _) => i64::from(turret.current(frame) >> 8),
                    (None, _) => return (0, Status::Unsupported),
                }
            }
            "Armor" => match object() {
                Some(o) => o.armor_id().index() as i64,
                None => return (0, Status::NotFound),
            },
            "Destination" => match entity.navigation.nav_com() {
                None => 0,
                Some(NavTargetRef::Cell { rx, ry }) => cell_ref(rx, ry),
                Some(NavTargetRef::Object { id }) => id as i64,
            },
            "WeaponReady" => i64::from(entity.seldom.rearm_timer.remaining(frame as i32) == 0),
            "Deployed" => i64::from(entity.is_fully_deployed()),
            "UnderConstruction" => i64::from(
                entity.category() == EntityCategory::Structure && entity.in_construction_bstate(),
            ),
            "Parasite" => entity.parasite.eater().map_or(0, |eater| eater as i64),
            "Cloaked" => i64::from(entity.cloak().is_some_and(|cloak| cloak.is_fully_cloaked())),
            "NearbyEnemyCount" => self.nearby_enemy_count(entity, |other| Some(other.owner())),
            "TargetInRange" | "CanFireAtTarget" => match entity.attack_target.target() {
                None => 0,
                Some(target) => {
                    let (in_range, can_fire) = target_check(
                        self.occupancy,
                        self.entities,
                        self.voxel_anims,
                        self.interner,
                        self.terrain_objects,
                        self.session,
                        self.fog,
                        self.alliances,
                        self.active_wave_links,
                        self.houses,
                        self.map.resolved_terrain.as_ref(),
                        self.map.overlay_grid.as_ref(),
                        self.power_states,
                        self.rules,
                        id,
                        target,
                    );
                    i64::from(if name == "TargetInRange" {
                        in_range
                    } else {
                        can_fire
                    })
                }
            },
            "DoorOpen" => {
                let has_door = object().is_some_and(|o| match entity.category() {
                    EntityCategory::Structure => o.weapons_factory || o.gate,
                    EntityCategory::Unit => o.passengers > 0,
                    _ => false,
                });
                if !has_door {
                    return (0, Status::Unsupported);
                }
                i64::from(entity.door_phase() != crate::sim::door::DoorPhase::ClosedStable)
            }
            "Animating" if entity.category() == EntityCategory::Structure => {
                i64::from(entity.in_active_bstate())
            }
            "Animating" => return (0, Status::Unsupported),
            "ImageOverride" => match ext_module_image(self.ext_modules, id) {
                None => 0,
                Some(image) => match self.rules.type_handle(image) {
                    Some(handle) => type_ref(NAME_TECHNO_TYPE, handle.0),
                    None => 0,
                },
            },
            "SubCell" => match entity.seldom.sub_cell.get() {
                Some(spot) => i64::from(spot),
                None => return (0, Status::Unsupported),
            },
            "BuildProgress" if entity.category() == EntityCategory::Structure => {
                if entity.building_body_state() != Some(0) {
                    return (100, Status::Ok);
                }
                let [start, count, _] = entity
                    .built_construction_control()
                    .unwrap_or(crate::rules::buildup_asset_catalog::NO_BUILDUP);
                let done = entity.construction_stage_value().saturating_sub(start);
                (i64::from(done) * 100 / i64::from(count.max(1))).clamp(0, 100)
            }
            "BuildProgress" => return (0, Status::Unsupported),
            "QueuedMission" => super::mission_number(entity.mission.queued().raw()),
            "SuspendedMission" => super::mission_number(entity.mission.suspended().raw()),
            "ArchiveTarget" => match entity.archive_target() {
                None => 0,
                Some(TargetKind::Entity(target)) => target as i64,
                Some(TargetKind::Cell(x, y)) => cell_ref(x, y),
            },
            "WeaponCooldownFrames" => {
                i64::from(entity.seldom.rearm_timer.remaining(frame as i32).max(0))
            }
            "Weapon" => {
                let Some(object) = object() else {
                    return (0, Status::NotFound);
                };
                let weapon = combat_weapon::current_weapon(
                    entity,
                    object,
                    self.entities,
                    self.rules,
                    self.interner,
                );
                match self.weapon_reference(weapon) {
                    Ok(value) => value,
                    Err(status) => return (0, status),
                }
            }
            "SecondaryWeaponType" => {
                let Some(object) = object() else {
                    return (0, Status::NotFound);
                };
                let weapon = combat_weapon::get_weapon(
                    entity,
                    object,
                    1,
                    self.entities,
                    self.rules,
                    self.interner,
                );
                match self.weapon_reference(weapon) {
                    Ok(value) => value,
                    Err(status) => return (0, status),
                }
            }
            "SightRange" => i64::from(entity.seldom.sight.range()),
            "SensorRange" => match object() {
                Some(object) => i64::from(object.sensors_sight),
                None => return (0, Status::NotFound),
            },
            "DetectsCloak" => match object() {
                Some(object) => i64::from(object.sensors),
                None => return (0, Status::NotFound),
            },
            "DetectsDisguise" => match object() {
                Some(object) => i64::from(object.detect_disguise),
                None => return (0, Status::NotFound),
            },
            "RallyPoint" if entity.category() == EntityCategory::Structure => {
                match entity.rally_cell() {
                    Some((x, y)) => cell_ref(x, y),
                    None => 0,
                }
            }
            "RallyPoint" => return (0, Status::Unsupported),
            "PrimaryFactory" if entity.category() == EntityCategory::Structure => {
                i64::from(self.production.is_primary_factory(id))
            }
            "PrimaryFactory" => return (0, Status::Unsupported),
            "Repairing" if entity.category() == EntityCategory::Structure => {
                i64::from(entity.building.repairing.is_on())
            }
            "Repairing" => return (0, Status::Unsupported),
            "Selling" if entity.category() == EntityCategory::Structure => {
                i64::from(entity.building_down())
            }
            "Selling" => return (0, Status::Unsupported),
            "MindControlledBy" => entity
                .seldom
                .mind_control
                .controller()
                .map_or(0, |controller| controller as i64),
            "SpawnCount" => entity
                .spawn_manager()
                .map_or(0, |manager| manager.count_alive_spawns() as i64),
            "SlaveCount" => entity
                .slave_manager()
                .map_or(0, |manager| manager.slaves().count() as i64),
            "IronCurtainFrames" | "ForceShieldFrames" => match entity.invulnerability {
                Some(state) => {
                    let kind = if name == "IronCurtainFrames" {
                        InvulnKind::IronCurtain
                    } else {
                        InvulnKind::ForceShield
                    };
                    if state.kind() == kind {
                        i64::from(state.timer().remaining(frame as i32).max(0))
                    } else {
                        0
                    }
                }
                None => 0,
            },
            "EmpFrames" => i64::from(entity.emp_remaining().max(0)),
            "BerserkFrames" => i64::from(entity.berserk.timer()),
            "Temporal" => i64::from(entity.temporal.is_warped()),
            "HarvestState" => {
                if !entity.is_harvester() {
                    return (0, Status::Unsupported);
                }
                match entity.miner_state() {
                    Some(state) => state.cursor() as i64,
                    None => return (0, Status::Unsupported),
                }
            }
            "Dock" => {
                if !entity.is_harvester() {
                    return (0, Status::Unsupported);
                }
                entity.seldom.tether.partner().map_or(0, |dock| dock as i64)
            }
            // The local player's control groups exist only on the client: a
            // simulation read would differ between the machines.
            "ControlGroup" => return (0, Status::Unsupported),
            _ => return (0, Status::Unsupported),
        };
        (value, Status::Ok)
    }

    /// A resolved weapon's type reference (appendix 7.1 `Weapon` and
    /// `SecondaryWeaponType`): `Ok(0)` for no weapon, `NotFound` if the rules
    /// no longer hold it.
    fn weapon_reference(
        &self,
        weapon: Option<&crate::rules::weapon_type::WeaponType>,
    ) -> Result<i64, Status> {
        let Some(weapon) = weapon else {
            return Ok(0);
        };
        self.rules
            .weapon_index(&weapon.id)
            .map(|index| type_ref(NAME_WEAPON, index))
            .ok_or(Status::NotFound)
    }

    /// `NearbyEnemyCount`: the objects on the map within `entity`'s
    /// `Sight=` (cells, measured in leptons between the centres) whose owner
    /// is an enemy of `entity`'s owner, as `Relation` reads it. A client
    /// supplies the house it can see, or `None` for a hidden object.
    pub(super) fn nearby_enemy_count(
        &self,
        entity: &GameEntity,
        owner_of: impl Fn(&GameEntity) -> Option<InternedId>,
    ) -> i64 {
        use crate::sim::movement::ground_pose::position_world_xy;
        let Some(owner) = self.houses.index_of(entity.owner()) else {
            return 0;
        };
        let view = View {
            house: Some(owner),
            ..View::default()
        };
        let reach = i64::from(entity.seldom.sight.range().max(0)) * 256;
        let [x, y] = position_world_xy(&entity.position);
        self.entities
            .values()
            .filter(|other| other.lifecycle.object_alive() && !other.lifecycle.in_limbo())
            .filter(|other| {
                let [ox, oy] = position_world_xy(&other.position);
                let (dx, dy) = (i64::from(ox) - i64::from(x), i64::from(oy) - i64::from(y));
                dx * dx + dy * dy <= reach * reach
            })
            .filter_map(owner_of)
            .filter(|&owner| self.relation(owner, view) == (RELATION_ENEMY, Status::Ok))
            .count() as i64
    }

    /// TechnoType `Buildable` for the viewpoint house
    /// (`production::buildable_by_player`); `Unsupported` without one.
    pub(super) fn buildable(&self, id: u32, view: View) -> Result<(i64, Status), Invalid> {
        let object = i32::try_from(id)
            .ok()
            .and_then(|id| techno_type(self.rules, id))
            .ok_or_else(|| Invalid(format!("no TechnoType {id}")))?;
        Ok(match self.viewpoint(view) {
            Ok(house) => (
                i64::from(crate::sim::production::buildable_by_player(
                    self.entities,
                    self.interner,
                    self.type_tech_levels,
                    self.production,
                    self.session,
                    self.debug_tools,
                    self.houses,
                    self.triggers,
                    self.ext_modules,
                    self.rules,
                    house,
                    object,
                )),
                Status::Ok,
            ),
            Err(status) => (0, status),
        })
    }

    /// `ProductionQueued` (appendix 7.7, 0.3.0) of TechnoType `id` for the
    /// viewpoint house: the copies of it its factory of that kind
    /// (`FactoryRegistry::owner_view`) holds, the one in production
    /// included; 0 without a factory. A direct `get` has no viewpoint and
    /// answers `Unsupported`.
    pub(super) fn production_queued(&self, id: u32, view: View) -> Result<(i64, Status), Invalid> {
        let object = i32::try_from(id)
            .ok()
            .and_then(|id| techno_type(self.rules, id))
            .ok_or_else(|| Invalid(format!("no TechnoType {id}")))?;
        let house = match self.viewpoint(view) {
            Ok(house) => house,
            Err(status) => return Ok((0, status)),
        };
        let category = crate::sim::production::category_for_object(object);
        let (Some(type_id), Some(factory)) = (
            self.interner.get(&object.id),
            self.production.factories().owner_view(house, category),
        ) else {
            return Ok((0, Status::Ok));
        };
        let active = factory.object.is_some_and(|held| held.type_id == type_id);
        let queued = factory
            .queue
            .iter()
            .filter(|e| e.type_id == type_id)
            .count();
        Ok((i64::from(active) + queued as i64, Status::Ok))
    }

    /// `find` over types (scope 3), by type ID: a wildcard type
    /// (`0xFFFFFFFF`) lists every type of its name kind, a specific one only
    /// itself. TechnoTypes, Weapons and Warheads, the kinds with type
    /// properties; another kind, an area or an owner answers `Unsupported`.
    pub(super) fn find_types(
        &self,
        query: &Query,
        cap: usize,
    ) -> Result<(FindPage, Status), Invalid> {
        let Some(Ref::Type { kind, id }) = decode_ref(query.type_ref)? else {
            return Err(Invalid(format!(
                "{:#x} is not a type for a Types query",
                query.type_ref
            )));
        };
        if query.area != Area::Map || query.owner != 0 {
            return Ok((FindPage::default(), Status::Unsupported));
        }
        let count = match kind {
            NAME_TECHNO_TYPE => self.rules.all_objects().count(),
            NAME_WEAPON => (0..)
                .take_while(|&i| self.rules.weapon_at(i).is_some())
                .count(),
            NAME_WARHEAD => (0..)
                .take_while(|&i| self.rules.warhead_at(i).is_some())
                .count(),
            _ => return Ok((FindPage::default(), Status::Unsupported)),
        };
        let count = u32::try_from(count).unwrap_or(u32::MAX);
        let ids = match id {
            u32::MAX => 0..count,
            id if id < count => id..id + 1,
            _ => return Err(Invalid(format!("name kind {kind} has no ID {id}"))),
        };
        let first = u32::try_from(query.after).unwrap_or(u32::MAX);
        let mut page = FindPage::default();
        for id in ids.start.max(first)..ids.end {
            let key = i64::from(id);
            if page.found.len() == cap || !page.examine(key, query) {
                break;
            }
            let reference = type_ref(kind, id);
            match self.passes(reference, query)? {
                Some(true) => page.found.push((key, reference)),
                Some(false) => {}
                None => return Ok((FindPage::default(), Status::Unsupported)),
            }
        }
        Ok((page, Status::Ok))
    }

    /// A string property's text (value type `string`): a type's `Name`, its
    /// rules ID, and the global `GameMode`, the multiplayer mode class's
    /// `mpmodes` section (empty without one). `None` for other properties.
    pub(super) fn property_text(
        &self,
        reference: Ref,
        name: &str,
    ) -> Result<Option<Result<String, Status>>, Invalid> {
        Ok(Some(match (reference, name) {
            (Ref::Type { kind, id }, "Name") => match type_name(self.rules, kind, id)? {
                Some(text) => Ok(text.to_owned()),
                None => Err(Status::Unsupported),
            },
            (Ref::Global, "GameMode") => Ok(self
                .session
                .multiplayer_mode_class()
                .map_or("", crate::skirmish_modes::MpModeClass::section)
                .to_owned()),
            _ => return Ok(None),
        }))
    }

    /// `Visible`: the viewpoint house sees the object now, as its screen
    /// shows it (`Simulation::object_seen_by`).
    pub(super) fn visible(&self, entity: &GameEntity, view: View) -> (i64, Status) {
        match self.viewpoint(view) {
            Ok(viewer) => (
                i64::from(object_seen_by(
                    self.interner,
                    self.session,
                    self.fog,
                    self.alliances,
                    self.map.resolved_terrain.as_ref(),
                    self.rules,
                    entity,
                    viewer,
                )),
                Status::Ok,
            ),
            Err(status) => (0, status),
        }
    }

    /// `Engage` (`EngageResult`) of the viewpoint object as the shooter
    /// against object `target` (`Simulation::engage_check_for`, the one
    /// mapping this property and the machine API's query share):
    /// GetFireError's Illegal and Cant are `Illegal`; a Warhead with Verses 0
    /// against the target's armor is `NoDamage`; out of InRange is
    /// `OutOfRange`; else `Ok` (the other GetFireError answers, rearming,
    /// facing, moving, busy and the like, pass with time). `Unsupported`
    /// without a viewpoint object, `Gone` once the shooter is gone.
    pub(super) fn engage(&self, target: u64, view: View) -> (i64, Status) {
        let Some(shooter) = view.object else {
            return (0, Status::Unsupported);
        };
        if self.entities.get(shooter).is_none() {
            return (0, Status::Gone);
        }
        let (error, no_damage, in_range) = engage_check(
            self.occupancy,
            self.entities,
            self.voxel_anims,
            self.interner,
            self.terrain_objects,
            self.session,
            self.fog,
            self.alliances,
            self.active_wave_links,
            self.houses,
            self.map.resolved_terrain.as_ref(),
            self.map.overlay_grid.as_ref(),
            self.power_states,
            self.rules,
            shooter,
            target,
        );
        let value = match error {
            FireError::Illegal | FireError::Cant => ENGAGE_ILLEGAL,
            _ if no_damage => ENGAGE_NO_DAMAGE,
            _ if !in_range => ENGAGE_OUT_OF_RANGE,
            _ => ENGAGE_OK,
        };
        (value, Status::Ok)
    }

    /// A house's `Factory.<Kind>.*` property (appendix 7.5) from the factory
    /// producing that kind for it (`FactoryRegistry::owner_view`): `Type`
    /// the object in production, `Progress` its stage (`+0x24`, 54 steps)
    /// in percent, `Ready` IsComplete (`0x004CA130`), `Queued` the object in
    /// production plus the entries queued behind it. 0 for each without a
    /// factory.
    pub(super) fn factory_property(&self, house: InternedId, name: &str) -> (i64, Status) {
        use crate::sim::production::{PRODUCTION_STEPS, ProductionCategory};
        let Some((kind, field)) = name
            .strip_prefix("Factory.")
            .and_then(|rest| rest.split_once('.'))
        else {
            return (0, Status::Unsupported);
        };
        let category = match kind {
            "Building" => ProductionCategory::Building,
            "Defense" => ProductionCategory::Defense,
            "Infantry" => ProductionCategory::Infantry,
            "Vehicle" => ProductionCategory::Vehicle,
            "Naval" => ProductionCategory::Ship,
            "Aircraft" => ProductionCategory::Aircraft,
            _ => return (0, Status::Unsupported),
        };
        if !matches!(field, "Type" | "Progress" | "Ready" | "Queued") {
            return (0, Status::Unsupported);
        }
        let Some(factory) = self.production.factories().owner_view(house, category) else {
            return (0, Status::Ok);
        };
        let value = match field {
            "Type" => match factory.object {
                None => 0,
                Some(object) => match self.interner.type_handle(object.type_id, self.rules) {
                    Some(handle) => type_ref(NAME_TECHNO_TYPE, handle.0),
                    None => return (0, Status::NotFound),
                },
            },
            "Progress" if factory.object.is_some() => {
                i64::from(factory.progress.min(PRODUCTION_STEPS)) * 100
                    / i64::from(PRODUCTION_STEPS)
            }
            "Progress" => 0,
            "Ready" => i64::from(factory.complete_object().is_some()),
            _ => i64::from(factory.object.is_some()) + factory.queue.len() as i64,
        };
        (value, Status::Ok)
    }
}

/// `Category` values (appendix 8.3, enum 10) of a TechnoType.
const fn type_category(category: ObjectCategory) -> i64 {
    match category {
        ObjectCategory::Infantry => 0,
        ObjectCategory::Vehicle => 1,
        ObjectCategory::Aircraft => 2,
        ObjectCategory::Building => 3,
    }
}

/// A type's `Name`: the rules ID `lookup` takes. `None` for a name kind
/// without rules names; an ID that names nothing is invalid.
pub(super) fn type_name(rules: &RuleSet, kind: i32, id: u32) -> Result<Option<&str>, Invalid> {
    let invalid = || Invalid(format!("name kind {kind} has no ID {id}"));
    let signed = i32::try_from(id).map_err(|_| invalid())?;
    match super::rules_id_name(rules, kind, signed) {
        None => Ok(None),
        Some(Some(name)) => Ok(Some(name)),
        Some(None) => Err(invalid()),
    }
}

/// A type's property (appendix 7.7). A wildcard or unknown ID is invalid;
/// a name kind without properties answers `Unsupported`.
pub(super) fn type_property(
    rules: &RuleSet,
    kind: i32,
    id: u32,
    name: &str,
) -> Result<(i64, Status), Invalid> {
    let value = match kind {
        NAME_TECHNO_TYPE => {
            let object = i32::try_from(id)
                .ok()
                .and_then(|id| techno_type(rules, id))
                .ok_or_else(|| Invalid(format!("no TechnoType {id}")))?;
            match name {
                "Category" => type_category(object.category),
                "Strength" => i64::from(object.strength),
                "Cost" => i64::from(object.cost),
                "Soylent" => i64::from(object.soylent),
                "Speed" => i64::from(object.speed),
                "ROT" => i64::from(object.turret_rot),
                "Crushable" => i64::from(object.crushable),
                "Selfhealing" => i64::from(object.self_healing),
                "Explodes" => i64::from(object.explodes),
                "Power" => i64::from(object.power),
                "Sight" => i64::from(object.sight),
                "Ammo" => i64::from(object.ammo),
                "InitialAmmo" => i64::from(object.initial_ammo),
                "Storage" => i64::from(object.storage),
                "Passengers" => i64::from(object.passengers),
                // `SizeLimit=` is a double; the property is its whole part.
                "SizeLimit" => object.size_limit as i64,
                "TechLevel" => i64::from(object.tech_level),
                "Armor" => object.armor_id().index() as i64,
                "Points" => i64::from(object.points),
                _ => return Ok((0, Status::Unsupported)),
            }
        }
        NAME_WEAPON => {
            let weapon = rules
                .weapon_at(id)
                .ok_or_else(|| Invalid(format!("no Weapon {id}")))?;
            match name {
                "Damage" => i64::from(weapon.damage),
                "ROF" => i64::from(weapon.rof),
                "Burst" => i64::from(weapon.burst),
                "MinimumRange" => i64::from(weapon.minimum_range_leptons),
                "Range" => i64::from(weapon.range_leptons),
                _ => return Ok((0, Status::Unsupported)),
            }
        }
        NAME_WARHEAD => {
            let warhead = rules
                .warhead_at(id)
                .ok_or_else(|| Invalid(format!("no Warhead {id}")))?;
            match name {
                // Cells as leptons and the fraction as `fixed`, truncated.
                "CellSpread" => (warhead.cell_spread_f64 * 256.0) as i64,
                "PercentAtMax" => (warhead.percent_at_max_f64 * 65536.0) as i64,
                "Wall" => i64::from(warhead.wall),
                "Wood" => i64::from(warhead.wood),
                "Sparky" => i64::from(warhead.sparky),
                "Fire" => i64::from(warhead.fire),
                "Conventional" => i64::from(warhead.conventional),
                "Rocker" => i64::from(warhead.rocker),
                "InfDeath" => i64::from(warhead.inf_death),
                _ => return Ok((0, Status::Unsupported)),
            }
        }
        _ => return Ok((0, Status::Unsupported)),
    };
    Ok((value, Status::Ok))
}
