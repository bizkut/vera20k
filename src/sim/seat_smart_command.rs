//! Ctrl+D smart command: one hotkey, nine mutually-exclusive convenience
//! actions chosen from the *whole* selection. The key only ever emits ordinary
//! [`Command`]s, so every client and replay sees identical orders; it never
//! mutates simulation state.
//!
//! The action is picked by what every selected unit has in common. Because
//! the engine projects `infiltrate = infiltrate | c4 | engineer | agent`, the
//! order of the checks matters: the most specific capability wins, so an
//! Engineer is never mistaken for a spy.
//!
//! Moved from `app/input/smart_command.rs` (RFC 0002 section 15, phase 5) so
//! the API's `ActionAutoLoad` can ask the same targetless question for a named
//! seat. No native address: this is a VERA convenience action, not a gamemd
//! input.
//!
//! The feature is *single-player only* (campaign + skirmish): its target
//! search and "分散" assignment are convenience heuristics whose balance has
//! not been considered for networked play. That gate is input policy and stays
//! with the caller; [`selection_orders`] itself only decides.
//!
//! ## Dependency rules
//! - Part of sim/; no window, GPU or audio, and no app types.

use crate::map::entities::EntityCategory;
use crate::rules::object_type::ObjectType;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::TargetKind;
use crate::sim::combat::combat_weapon::is_ally_by_object;
use crate::sim::command::Command;
use crate::sim::game_entity::GameEntity;
use crate::sim::mission::MissionType;
use crate::sim::movement::ground_pose::object_center_xy;
use crate::sim::movement::locomotor::MovementLayer;
use crate::sim::passenger::PassengerCargo;
use crate::sim::superweapon::invulnerability::is_invulnerable;
use crate::sim::world::{ControlProjection, Simulation};

/// Garrison / engineer / sabotage / charge targets within this many cells.
const NEAR_RANGE_CELLS: i64 = 10;
/// Tank-bunker targets are deliberately tighter so a tank never crosses the
/// map to fill a bunker.
const BUNKER_RANGE_CELLS: i64 = 5;
/// Infantry-absorb (bio reactor) targets: tighter still. Keeping this smaller
/// than [`NEAR_RANGE_CELLS`] is what distinguishes "feed a reactor nearby"
/// from "garrison a structure a little further out".
const REACTOR_RANGE_CELLS: i64 = 4;
/// One cell in world leptons (`ObjectClass` Location units).
const LEPTONS_PER_CELL: i64 = 256;
/// Upper bound on the orders one hotkey press may issue.
const MAX_ORDERS: usize = 512;
/// AutoLoad carriers farther than this many cells from every selected
/// passenger are not considered.
const SEARCH_RANGE_CELLS: i64 = 30;

/// The action Ctrl+D resolves to, in descending order of capability
/// specificity. Ordering is load-bearing — see the module header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SmartMode {
    C4,
    Transport,
    Engineer,
    Spy,
    Infiltrate,
    Ivan,
    Tesla,
    Garrison,
    Bunker,
    Reactor,
}

/// A selected actor that can perform one of the convenience actions.
#[derive(Debug, Clone, Copy)]
struct Actor {
    id: u64,
    pos: [i32; 2],
}

fn dist_sq(a: [i32; 2], b: [i32; 2]) -> i64 {
    let dx = i64::from(a[0]) - i64::from(b[0]);
    let dy = i64::from(a[1]) - i64::from(b[1]);
    dx * dx + dy * dy
}

fn in_range(a: [i32; 2], b: [i32; 2], cells: i64) -> bool {
    let limit = cells * LEPTONS_PER_CELL;
    dist_sq(a, b) <= limit * limit
}

/// The Ctrl+D smart command's orders for `selected`, from the whole
/// selection's common capability (VERA extension; single-player input policy).
///
/// `control` is the seat's gate, so a named seat only plans for units it may
/// order and the windowed client passes its own projection. Returns an empty
/// list when the selection has no common action or nothing is in range.
pub fn selection_orders(
    sim: &Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    selected: &[u64],
) -> Vec<Command> {
    selection_orders_visible(sim, rules, control, selected, &|_| true)
}

/// Whether one candidate target is readable. The windowed client is the
/// native single-player decision and reads every live object; an API seat
/// passes its own read boundary (`client_reads`), a deliberate anti-maphack
/// difference. gamemd has no Ctrl+D: the orders this emits are the click's
/// (`ClickedAction 0x004D74E0` -> `BuildMegaMissionEnvelope 0x004C6860`),
/// which native only produces for objects the player can see.
pub type Visible<'a> = &'a dyn Fn(u64) -> bool;

/// [`selection_orders`] with a target-read boundary for the candidate search.
pub fn selection_orders_visible(
    sim: &Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    selected: &[u64],
    visible: Visible<'_>,
) -> Vec<Command> {
    let actors = surface_selection(sim, rules, control, selected);
    match detect_mode(sim, rules, &actors, visible) {
        Some(mode) => plan_mode(sim, rules, control, &actors, mode, visible),
        None => Vec::new(),
    }
}

/// Live, player-controllable surface actors, in selection order. Buildings
/// and air units never act; everything else that is alive and ground-based is
/// a candidate whose common capabilities decide the mode.
fn surface_selection(
    sim: &Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    selected: &[u64],
) -> Vec<Actor> {
    selected
        .iter()
        .filter_map(|&id| {
            let entity = sim.entities().get(id)?;
            if !entity.is_alive()
                || entity.death.is_dying()
                || entity.category() == EntityCategory::Structure
                || entity.movement_layer_or_ground() == MovementLayer::Air
                || !sim.local_techno_controllable_with(control, id, rules)
            {
                return None;
            }
            Some(Actor {
                id,
                pos: object_center_xy(entity),
            })
        })
        .collect()
}

fn object_of<'a>(
    sim: &Simulation,
    entity: &GameEntity,
    rules: &'a RuleSet,
) -> Option<&'a ObjectType> {
    sim.interner().object_type(entity.type_ref(), rules)
}

/// A Tesla charger is identified by its secondary weapon's warhead carrying
/// `ElectricAssault=yes`, exactly as the simulation's own auto-charge does —
/// never by a weapon name string.
fn is_tesla_charger(sim: &Simulation, rules: &RuleSet, id: u64) -> bool {
    let Some(entity) = sim.entities().get(id) else {
        return false;
    };
    let Some(object) = object_of(sim, entity, rules) else {
        return false;
    };
    object
        .weapon_at(1)
        .and_then(|name| rules.weapon(name))
        .and_then(|weapon| rules.weapon_warhead(weapon))
        .is_some_and(|warhead| warhead.electric_assault)
}

/// Determine one action from the whole selection. More specific infantry
/// capabilities are checked first so the projected `infiltrate` flag cannot
/// swallow engineers, C4 troops or spies.
fn detect_mode(
    sim: &Simulation,
    rules: &RuleSet,
    actors: &[Actor],
    visible: Visible<'_>,
) -> Option<SmartMode> {
    if actors.is_empty() {
        return None;
    }
    // Transport loading is the only mixed selection: a carrier plus anything
    // it can board. It is checked first because a carrier's own capability
    // flags would otherwise make the "all are X" infantry tests fail anyway.
    let has_carrier = actors.iter().any(|actor| {
        sim.entities()
            .get(actor.id)
            .and_then(|entity| object_of(sim, entity, rules))
            .is_some_and(|object| object.passengers > 0)
    });
    let has_boarder = actors.iter().any(|actor| {
        let Some(entity) = sim.entities().get(actor.id) else {
            return false;
        };
        let infantry = entity.category() == EntityCategory::Infantry;
        infantry || entity.category() == EntityCategory::Unit
    });
    if has_carrier && has_boarder && actors.len() > 1 {
        return Some(SmartMode::Transport);
    }

    // Give each unit exactly one role (most specific capability first), then
    // require every role to match. This is the "清一色" rule: a mixed group
    // never falls through to a broad category such as Reactor.
    let roles: Vec<Option<SmartMode>> = actors
        .iter()
        .map(|actor| role_of(sim, rules, actor))
        .collect();
    let Some(first) = roles[0] else {
        return None;
    };
    if !roles.iter().all(|role| *role == Some(first)) {
        return None;
    }
    // An `Occupier=` rifleman is also a plain infantryman, so `role_of` would
    // always resolve him to Garrison and the reactor branch would be dead.
    // When a bio reactor is right next to the squad, feeding it wins over a
    // garrisonable building further out: the reactor search is deliberately
    // tighter than the garrison search for exactly this reason.
    if matches!(first, SmartMode::Garrison | SmartMode::Reactor)
        && nearby_infantry_absorb(sim, rules, actors, visible)
    {
        return Some(SmartMode::Reactor);
    }
    Some(first)
}

/// A bio reactor with its remaining `Passengers=` slots. Carrying the free
/// capacity on the target lets both detection and planning agree on which
/// reactors can still take a soldier, so a full reactor is never fed.
#[derive(Debug, Clone, Copy)]
struct ReactorTarget {
    target: Target,
    free: u32,
}

/// Living, non-grinding bio reactors within the (tight) reactor range of any
/// actor, paired with their remaining cargo slots. This mirrors the engine's
/// own `can_load` absorbs gate (`radio/receive.rs`): `cargo.count() <
/// Passengers`. The result is shared by [`nearby_infantry_absorb`] and the
/// Reactor plan so detection and ordering can never disagree about what can
/// be fed.
fn nearby_reactors(
    sim: &Simulation,
    rules: &RuleSet,
    actors: &[Actor],
    visible: Visible<'_>,
) -> Vec<ReactorTarget> {
    let mut out = Vec::new();
    for entity in sim.entities().values_of_category(EntityCategory::Structure) {
        if !visible(entity.stable_id()) || !entity.is_alive() || entity.death.is_dying() {
            continue;
        }
        let Some(object) = object_of(sim, entity, rules) else {
            continue;
        };
        if !object.infantry_absorb || object.grinding {
            continue;
        }
        let capacity = object.passengers.max(0) as u32;
        let aboard = entity
            .passenger_role()
            .cargo()
            .map_or(0, |cargo| cargo.count());
        let free = capacity.saturating_sub(aboard);
        if free == 0 {
            continue;
        }
        let pos = object_center_xy(entity);
        if actors
            .iter()
            .any(|actor| in_range(actor.pos, pos, REACTOR_RANGE_CELLS))
        {
            out.push(ReactorTarget {
                target: Target {
                    id: entity.stable_id(),
                    pos,
                },
                free,
            });
        }
    }
    out
}

/// Whether any actor stands next to a bio reactor that still has room. A
/// full reactor must not flip a garrison selection into Reactor mode — there
/// is nothing to feed and the soldiers should keep their garrison order.
fn nearby_infantry_absorb(
    sim: &Simulation,
    rules: &RuleSet,
    actors: &[Actor],
    visible: Visible<'_>,
) -> bool {
    !nearby_reactors(sim, rules, actors, visible).is_empty()
}

/// The single most specific convenience role of one unit. `infiltrate` is
/// projected onto c4/engineer/agent, so it is checked last among infantry and
/// only when none of the specific flags applies.
fn role_of(sim: &Simulation, rules: &RuleSet, actor: &Actor) -> Option<SmartMode> {
    let entity = sim.entities().get(actor.id)?;
    let object = object_of(sim, entity, rules)?;
    if object.engineer {
        return Some(SmartMode::Engineer);
    }
    if object.c4 {
        return Some(SmartMode::C4);
    }
    if object.agent {
        return Some(SmartMode::Spy);
    }
    if object.ivan {
        return Some(SmartMode::Ivan);
    }
    if is_tesla_charger(sim, rules, actor.id) {
        return Some(SmartMode::Tesla);
    }
    if object.infiltrate {
        return Some(SmartMode::Infiltrate);
    }
    if object.occupier {
        return Some(SmartMode::Garrison);
    }
    match entity.category() {
        EntityCategory::Unit if object.bunkerable => Some(SmartMode::Bunker),
        EntityCategory::Infantry => Some(SmartMode::Reactor),
        _ => None,
    }
}

/// A target building within range of an actor.
#[derive(Debug, Clone, Copy)]
struct Target {
    id: u64,
    pos: [i32; 2],
}

/// Collect live structures of `category` within `cells` of any actor and
/// accepted by `admit`. Each target appears once.
fn nearby_targets(
    sim: &Simulation,
    rules: &RuleSet,
    actors: &[Actor],
    cells: i64,
    admit: impl Fn(&GameEntity, &ObjectType) -> bool,
    visible: Visible<'_>,
) -> Vec<Target> {
    let mut out = Vec::new();
    for entity in sim.entities().values_of_category(EntityCategory::Structure) {
        if !visible(entity.stable_id()) || !entity.is_alive() || entity.death.is_dying() {
            continue;
        }
        let Some(object) = object_of(sim, entity, rules) else {
            continue;
        };
        if !admit(entity, object) {
            continue;
        }
        let pos = object_center_xy(entity);
        if actors.iter().any(|actor| in_range(actor.pos, pos, cells)) {
            out.push(Target {
                id: entity.stable_id(),
                pos,
            });
        }
    }
    out
}

/// Evenly spread `actors` over `targets`: each actor takes the nearest target
/// that still has a free slot, preferring targets with the fewest assignments.
/// `slots` is a per-target cap; callers that bomb or charge pass a small value,
/// callers that fill buildings pass [`spread_all`]. Returns `(actor, target)`.
fn spread(actors: &[Actor], targets: &[Target], slots: u32) -> Vec<(u64, u64)> {
    if actors.is_empty() || targets.is_empty() {
        return Vec::new();
    }
    let mut assigned = vec![0_u32; targets.len()];
    let mut orders = Vec::new();
    for actor in actors {
        let mut best: Option<usize> = None;
        for (index, target) in targets.iter().enumerate() {
            if assigned[index] >= slots {
                continue;
            }
            let candidate = (assigned[index], dist_sq(actor.pos, target.pos));
            let replace = best
                .map(|cur| candidate < (assigned[cur], dist_sq(actor.pos, targets[cur].pos)))
                .unwrap_or(true);
            if replace {
                best = Some(index);
            }
        }
        if let Some(index) = best {
            assigned[index] += 1;
            orders.push((actor.id, targets[index].id));
        }
        if orders.len() >= MAX_ORDERS {
            break;
        }
    }
    orders
}

/// Give every selected actor an order, balancing the load over the available
/// buildings. Garrison houses hold a whole squad, reactors absorb a crowd and
/// one infiltration team can enter several structures at once, so the
/// per-target cap must be the whole selection rather than one. The simulation
/// still rejects the overflow when a building is actually full.
fn spread_all(actors: &[Actor], targets: &[Target]) -> Vec<(u64, u64)> {
    spread(actors, targets, actors.len() as u32)
}

/// Like [`spread`], but each target carries its own free-slot count. Used by
/// the reactor plan so a reactor with one vacancy gets one soldier, never a
/// whole squad, and a full reactor gets none. The `cap` is a soft ceiling —
/// ordering more than the engine admits is harmless (it refuses the excess),
/// but ordering less would silently leave free slots unused.
fn spread_by_capacity(actors: &[Actor], targets: &[ReactorTarget]) -> Vec<(u64, u64)> {
    let plain: Vec<Target> = targets.iter().map(|entry| entry.target).collect();
    let caps: Vec<u32> = targets.iter().map(|entry| entry.free).collect();
    if actors.is_empty() || targets.is_empty() {
        return Vec::new();
    }
    let mut assigned = vec![0_u32; targets.len()];
    let mut orders = Vec::new();
    for actor in actors {
        let mut best: Option<usize> = None;
        for (index, target) in plain.iter().enumerate() {
            if assigned[index] >= caps[index] {
                continue;
            }
            let candidate = (assigned[index], dist_sq(actor.pos, target.pos));
            let replace = best
                .map(|cur| candidate < (assigned[cur], dist_sq(actor.pos, plain[cur].pos)))
                .unwrap_or(true);
            if replace {
                best = Some(index);
            }
        }
        if let Some(index) = best {
            assigned[index] += 1;
            orders.push((actor.id, plain[index].id));
        }
        if orders.len() >= MAX_ORDERS {
            break;
        }
    }
    orders
}

fn ally_of(sim: &Simulation, actor: u64, target: u64) -> bool {
    let (Some(a), Some(b)) = (sim.entities().get(actor), sim.entities().get(target)) else {
        return false;
    };
    is_ally_by_object(
        Some(sim.house_alliances()),
        sim.interner(),
        a.owner(),
        b.owner(),
    )
}

/// Build the orders for a resolved mode. Targets and admission reuse the
/// engine's own read-only queries so a command is only sent where the native
/// click would also be admitted.
fn plan_mode(
    sim: &Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    actors: &[Actor],
    mode: SmartMode,
    visible: Visible<'_>,
) -> Vec<Command> {
    match mode {
        SmartMode::Transport => transport_orders(
            sim,
            rules,
            control,
            &actors.iter().map(|a| a.id).collect::<Vec<_>>(),
        ),
        SmartMode::C4 => {
            let targets = nearby_targets(sim, rules, actors, NEAR_RANGE_CELLS, |entity, object| {
                object.can_c4
                    && !object.invisible_in_game
                    && !object.is_1x1_with_undeploy()
                    && !is_invulnerable(
                        entity.invulnerability.as_ref(),
                        sim.session().binary_frame(),
                    )
            }, visible);
            spread(actors, &targets, 1)
                .into_iter()
                // Sabotage only hostile/neutral buildings; never blow up an
                // ally (PlantC4's gate does not check alliance itself).
                .filter(|&(actor, target)| !ally_of(sim, actor, target))
                .map(|(actor, target)| Command::PlantC4 {
                    attacker_id: actor,
                    target_building_id: target,
                })
                .collect()
        }
        SmartMode::Engineer => {
            let targets =
                nearby_targets(sim, rules, actors, NEAR_RANGE_CELLS, |_entity, object| {
                    object.capturable || object.can_be_occupied
                }, visible);
            spread_all(actors, &targets)
                .into_iter()
                .filter(|&(actor, target)| {
                    matches!(
                        sim.engineer_building_action(actor, target, rules),
                        Some(crate::sim::world::EngineerBuildingAction::Capture)
                            | Some(crate::sim::world::EngineerBuildingAction::Damage)
                            | Some(crate::sim::world::EngineerBuildingAction::Repair(true))
                    )
                })
                .map(|(actor, target)| Command::CaptureBuilding {
                    engineer_id: actor,
                    target_building_id: target,
                })
                .collect()
        }
        SmartMode::Spy | SmartMode::Infiltrate => {
            let targets =
                nearby_targets(sim, rules, actors, NEAR_RANGE_CELLS, |_entity, _object| {
                    true
                }, visible);
            spread_all(actors, &targets)
                .into_iter()
                .filter(|&(actor, target)| {
                    !ally_of(sim, actor, target)
                        && sim.infiltrator_building_action(actor, target, rules)
                        && !matches!(
                            sim.infiltrate_action(actor, target, rules),
                            crate::sim::world::InfiltrateAction::None
                        )
                })
                .map(|(actor, target)| Command::CaptureBuilding {
                    engineer_id: actor,
                    target_building_id: target,
                })
                .collect()
        }
        SmartMode::Ivan => {
            // Two independent reasons the old version issued zero orders:
            // `values()` includes the selected Ivans themselves at distance
            // zero, so `spread` always handed each Ivan his own id, and the
            // trailing `actor != target` filter then dropped every order.
            // Exclude the actors from the candidate set *before* spreading so
            // the nearest eligible object can actually be picked.
            let mut targets: Vec<Target> = Vec::new();
            for entity in sim.entities().values() {
                if !entity.is_alive() || entity.death.is_dying() {
                    continue;
                }
                let id = entity.stable_id();
                if !visible(id) || actors.iter().any(|actor| actor.id == id) {
                    continue;
                }
                // Match the native `IvanBomb` cursor: a target already carrying
                // a bomb, or one that is not `Bombable=`, is refused outright.
                if entity.bomb().is_some() {
                    continue;
                }
                let Some(object) = object_of(sim, entity, rules) else {
                    continue;
                };
                if !object.bombable {
                    continue;
                }
                let pos = object_center_xy(entity);
                if actors
                    .iter()
                    .any(|actor| in_range(actor.pos, pos, NEAR_RANGE_CELLS))
                {
                    targets.push(Target { id, pos });
                }
            }
            spread(actors, &targets, 1)
                .into_iter()
                // Never let an Ivan bomb an ally, matching the C4 guard.
                .filter(|&(actor, target)| !ally_of(sim, actor, target))
                .map(|(actor, target)| Command::Attack {
                    attacker_id: actor,
                    target_id: target,
                })
                .collect()
        }
        SmartMode::Tesla => {
            let targets =
                nearby_targets(sim, rules, actors, NEAR_RANGE_CELLS, |_entity, object| {
                    object.overpowerable
                }, visible);
            spread(actors, &targets, 3)
                .into_iter()
                .filter(|&(actor, target)| ally_of(sim, actor, target))
                .map(|(actor, target)| Command::Attack {
                    attacker_id: actor,
                    target_id: target,
                })
                .collect()
        }
        SmartMode::Garrison => {
            let targets =
                nearby_targets(sim, rules, actors, NEAR_RANGE_CELLS, |_entity, object| {
                    object.can_be_occupied && !object.grinding
                }, visible);
            spread_all(actors, &targets)
                .into_iter()
                .filter(|&(actor, target)| {
                    let (Some(p), Some(b)) =
                        (sim.entities().get(actor), sim.entities().get(target))
                    else {
                        return false;
                    };
                    let (Some(po), Some(bo)) = (object_of(sim, p, rules), object_of(sim, b, rules))
                    else {
                        return false;
                    };
                    sim.can_dock_occupier_garrison(
                        p,
                        b,
                        po,
                        bo,
                        b.passenger_role().occupants(),
                        rules,
                    )
                })
                .map(|(actor, target)| Command::CaptureBuilding {
                    engineer_id: actor,
                    target_building_id: target,
                })
                .collect()
        }
        SmartMode::Bunker => {
            let targets =
                nearby_targets(sim, rules, actors, BUNKER_RANGE_CELLS, |entity, object| {
                    object.bunker
                        && entity.building.bunker_runtime.is_some()
                        && entity.bunker.occupant().is_none()
                        && entity.seldom.radio_contacts.slot(0).is_none()
                }, visible);
            spread(actors, &targets, 1)
                .into_iter()
                .filter(|&(actor, _target)| {
                    crate::sim::docking::bunker_link::can_auto_deploy_here(
                        sim.entities(),
                        sim.interner(),
                        actor,
                        rules,
                    )
                })
                .map(|(actor, target)| Command::MegaMission {
                    entity_id: actor,
                    mission: MissionType::Enter,
                    target: None,
                    destination: Some(TargetKind::Entity(target)),
                })
                .collect()
        }
        SmartMode::Reactor => {
            // Only reactors with a free `Passengers=` slot are targets, and
            // each gets at most its own vacancy. A far bigger squad than the
            // total number of slots simply leaves the excess soldiers where
            // they stand instead of sending a fresh wave on every press.
            let reactors = nearby_reactors(sim, rules, actors, visible);
            spread_by_capacity(actors, &reactors)
                .into_iter()
                .map(|(actor, target)| Command::MegaMission {
                    entity_id: actor,
                    mission: MissionType::Enter,
                    target: None,
                    destination: Some(TargetKind::Entity(target)),
                })
                .collect()
        }
    }
}

// --- AutoLoad (Transport mode) -------------------------------------------------

/// A selected object that may board: its type groups it for balance, and its
/// `Size=` is the capacity unit the carrier's cargo measures.
#[derive(Debug, Clone, Copy)]
struct PassengerFact {
    id: u64,
    type_key: u32,
    size: f64,
    infantry: bool,
    pos: [i32; 2],
}

/// A selected vehicle whose type holds passengers and whose cargo has room.
#[derive(Debug, Clone)]
struct TransportFact {
    id: u64,
    /// `Passengers=` (`i32`, as Receive_Radio reads it).
    capacity: i32,
    /// binary64 `SizeLimit=`.
    size_limit: f64,
    /// A planning copy, updated through the authoritative cargo owner.
    cargo: PassengerCargo,
    pos: [i32; 2],
}

/// Whether this pair is in range, fits the supplied planned total and passes
/// the engine's live admission query. Self-boarding is never planned.
fn admits(
    passenger: &PassengerFact,
    transport: &TransportFact,
    total: i32,
    eligible: &impl Fn(u64, u64) -> bool,
) -> bool {
    passenger.id != transport.id
        && dist_sq(passenger.pos, transport.pos) <= (SEARCH_RANGE_CELLS * LEPTONS_PER_CELL).pow(2)
        && PassengerCargo::size_fits_transport(
            total,
            passenger.size,
            transport.capacity,
            transport.size_limit,
        )
        && eligible(passenger.id, transport.id)
}

/// The nearest carrier that could take `passenger` with its current cargo, or
/// `i64::MAX` when none is in principle eligible. Used only to order each
/// type's members so crowded selections fill the closest hulls first.
fn nearest_eligible_dist(
    passenger: &PassengerFact,
    transports: &[TransportFact],
    eligible: &impl Fn(u64, u64) -> bool,
) -> i64 {
    transports
        .iter()
        .filter(|transport| admits(passenger, transport, transport.cargo.total_size(), eligible))
        .map(|transport| dist_sq(passenger.pos, transport.pos))
        .min()
        .unwrap_or(i64::MAX)
}

/// Plan the balanced assignment: passengers grouped by type in first-selection
/// order, each group sorted nearest-first, then groups take turns; within a
/// turn the carrier with the fewest assignments for this group, then the
/// fewest overall, then the shortest distance wins.
///
/// A selected vehicle that has served as a carrier may no longer board; a
/// carrier stays available to later passengers while its planned cargo fits.
/// Returns `(passenger_id, transport_id)` in issue order.
fn assign(
    passengers: &[PassengerFact],
    transports: &[TransportFact],
    eligible: impl Fn(u64, u64) -> bool,
) -> Vec<(u64, u64)> {
    if passengers.is_empty() || transports.is_empty() {
        return Vec::new();
    }
    // Type groups in first-occurrence order; members keep selection order
    // until the nearest-first sort below.
    let mut group_of: Vec<(u32, usize)> = Vec::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (index, passenger) in passengers.iter().enumerate() {
        let slot = group_of.iter().find(|(key, _)| *key == passenger.type_key);
        match slot {
            Some((_, group)) => groups[*group].push(index),
            None => {
                group_of.push((passenger.type_key, groups.len()));
                groups.push(vec![index]);
            }
        }
    }

    let nearest: Vec<i64> = passengers
        .iter()
        .map(|passenger| nearest_eligible_dist(passenger, transports, &eligible))
        .collect();
    for members in &mut groups {
        members.sort_by_key(|&index| (nearest[index], index));
    }

    let group_count = groups.len();
    let mut cursors = vec![0_usize; group_count];
    let mut alive = vec![true; group_count];
    let mut cargo: Vec<PassengerCargo> = transports
        .iter()
        .map(|transport| transport.cargo.clone())
        .collect();
    let mut assigned_total = vec![0_usize; transports.len()];
    let mut assigned_by_group = vec![vec![0_usize; transports.len()]; group_count];
    let mut used_as_transport: std::collections::HashSet<u64> = std::collections::HashSet::new();
    let mut used_as_passenger: std::collections::HashSet<u64> = std::collections::HashSet::new();
    let mut orders: Vec<(u64, u64)> = Vec::new();

    while alive.iter().any(|&group_alive| group_alive) && orders.len() < MAX_ORDERS {
        for group in 0..group_count {
            if !alive[group] || orders.len() >= MAX_ORDERS {
                continue;
            }
            // A vehicle carrier that already served cannot board.
            let mut member = cursors[group];
            while member < groups[group].len() {
                let passenger = &passengers[groups[group][member]];
                if !passenger.infantry && used_as_transport.contains(&passenger.id) {
                    member += 1;
                    continue;
                }
                break;
            }
            if member >= groups[group].len() {
                alive[group] = false;
                continue;
            }
            let passenger_index = groups[group][member];
            let passenger = &passengers[passenger_index];

            let mut best: Option<usize> = None;
            let mut best_distance = 0_i64;
            for (slot, transport) in transports.iter().enumerate() {
                if used_as_passenger.contains(&transport.id)
                    || !admits(passenger, transport, cargo[slot].total_size(), &eligible)
                {
                    continue;
                }
                let distance = dist_sq(passenger.pos, transport.pos);
                let candidate = (
                    assigned_by_group[group][slot],
                    assigned_total[slot],
                    distance,
                );
                let replace = match best {
                    None => true,
                    Some(current) => {
                        candidate
                            < (
                                assigned_by_group[group][current],
                                assigned_total[current],
                                best_distance,
                            )
                    }
                };
                if replace {
                    best = Some(slot);
                    best_distance = distance;
                }
            }
            let Some(slot) = best else {
                // Admission and range vary by passenger, even within a type.
                cursors[group] = member + 1;
                alive[group] = cursors[group] < groups[group].len();
                continue;
            };
            cargo[slot].board_forced_chain(&[(passenger.id, passenger.size)]);
            assigned_total[slot] += 1;
            assigned_by_group[group][slot] += 1;
            used_as_transport.insert(transports[slot].id);
            used_as_passenger.insert(passenger.id);
            orders.push((passenger.id, transports[slot].id));
            cursors[group] = member + 1;
            if cursors[group] >= groups[group].len() {
                alive[group] = false;
            }
        }
    }
    orders
}

/// The selected objects as plan facts. A passenger is a living, unloaded,
/// non-air infantryman or vehicle; a carrier is a selected vehicle of a type
/// with `Passengers=` and `SizeLimit=` that has room now.
fn collect_facts(
    sim: &Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    selected: &[u64],
) -> (Vec<PassengerFact>, Vec<TransportFact>) {
    let mut passengers = Vec::new();
    let mut transports = Vec::new();
    for &id in selected {
        let Some(entity) = sim.entities().get(id) else {
            continue;
        };
        if !entity.is_alive() || entity.death.is_dying() {
            continue;
        }
        if entity.passenger_role().is_inside_transport() {
            continue;
        }
        let Some(object) = sim.interner().object_type(entity.type_ref(), rules) else {
            continue;
        };
        let category = entity.category();
        let infantry = category == EntityCategory::Infantry;
        if !infantry && category != EntityCategory::Unit {
            continue;
        }
        if entity.movement_layer_or_ground() == MovementLayer::Air {
            continue;
        }
        let pos = object_center_xy(entity);
        // ClickedAction's Enter arm (0x004D76C6) requires vt+A0. A loaded
        // carrier also keeps its transport role for this AutoLoad plan.
        if sim.local_techno_controllable_with(control, id, rules)
            && entity
                .passenger_role()
                .cargo()
                .is_none_or(PassengerCargo::is_empty)
        {
            passengers.push(PassengerFact {
                id,
                type_key: entity.type_ref().index(),
                size: object.size,
                infantry,
                pos,
            });
        }
        if category == EntityCategory::Unit
            && let Some(transport) = transport_fact(entity, object, pos)
        {
            transports.push(transport);
        }
    }
    (passengers, transports)
}

fn transport_fact(
    entity: &GameEntity,
    object: &ObjectType,
    pos: [i32; 2],
) -> Option<TransportFact> {
    if object.passengers <= 0 {
        return None;
    }
    let cargo = entity
        .passenger_role()
        .cargo()
        .cloned()
        .unwrap_or_else(|| PassengerCargo::new(object.passengers as u32, object.size_limit));
    Some(TransportFact {
        id: entity.stable_id(),
        capacity: object.passengers,
        size_limit: object.size_limit,
        cargo,
        pos,
    })
}

/// AutoLoad's Enter orders for `selected`, in assignment order: the targetless
/// half of Transport mode, shared by [`selection_orders`] and the client's
/// standalone AutoLoad key.
///
/// Every emitted pair is first put through the engine's own admission query,
/// so an order is only sent when a click there would answer ROGER. Buildings
/// (bunkers, grinders, magnetrons) board through their Garrison / Occupy /
/// Absorb chains, not EnterTransport, so only vehicle carriers are collected.
pub fn transport_orders(
    sim: &Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    selected: &[u64],
) -> Vec<Command> {
    let (passengers, transports) = collect_facts(sim, rules, control, selected);
    assign(&passengers, &transports, |passenger_id, transport_id| {
        sim.can_enter_transport(rules, passenger_id, transport_id)
    })
    .into_iter()
    .map(|(passenger_id, transport_id)| Command::MegaMission {
        entity_id: passenger_id,
        mission: MissionType::Enter,
        target: None,
        destination: Some(TargetKind::Entity(transport_id)),
    })
    .collect()
}

#[cfg(all(test, tests_sim_p_s))]
#[path = "seat_smart_command_tests.rs"]
mod tests;
