//! VERA ferry order (`docs/ferry.md`): a transport carries units from a
//! pick-up spot to a drop spot and comes back for more, until it is given
//! something else to do. This is the routes' owner for every seat: the
//! windowed client's Ferry key and drop click and an API seat's
//! `MODE_FERRY` click make the routes, and each seat's frame pass sends
//! their orders for its own house.
//!
//! Each transport repeats four legs:
//!
//! - **Loading:** it waits at the pick-up spot. Own units that come to a stop
//!   inside the pick-up circle are told to board.
//! - **To the drop:** once it is full, or it holds someone and nobody has been
//!   boarding for [`QUIET_TICKS`], it moves to the free cell nearest the drop
//!   spot within the drop zone.
//! - **Unloading:** the transport's ordinary self-click unload.
//! - **To the pick-up:** empty again, it moves back.
//!
//! Like AutoLoad this is input policy. It only emits the orders a click
//! produces: Enter (Foot `ClickedAction` `0x004D74E0`), a Cell Move through
//! the click's own goal resolver ([`ordinary_cell_move_goal_with`]) and the
//! mobile self-click Unload (`0x004D75E1`). They travel as the seat's
//! ordinary commands, so a replay or another client sees the same commands,
//! and nothing here mutates simulation state. The engine's own admission
//! ([`crate::sim::passenger::can_enter_transport`],
//! `UnitClass::Receive_Radio @ 0x00737430`) decides every boarding.
//!
//! A route is the seat's input state: it is not saved in a save game, the
//! computer does not use it, and it ends when its transport is lost, is
//! stopped (the Stop key or order), gets a new ferry order, is found away
//! from its route, or another match starts.
//!
//! The drop zone's free cell reads the ground occupancy of every object
//! there, seen or not, as the windowed feature always has: a crossing can
//! steer around a unit its player cannot see.

use crate::map::entities::EntityCategory;
use crate::rules::object_type::ObjectType;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::TargetKind;
use crate::sim::command::Command;
use crate::sim::game_entity::GameEntity;
use crate::sim::intern::InternedId;
use crate::sim::mission::MissionType;
use crate::sim::movement::locomotor::MovementLayer;
use crate::sim::occupancy::CellObjectMember;
use crate::sim::passenger::PassengerCargo;
use crate::sim::seat_input_modes::ferry_transport;
use crate::sim::seat_interface::{ordinary_cell_move_goal_with, unload_command_with};
use crate::sim::world::{ControlProjection, Simulation};

/// A map cell `(rx, ry)`.
pub type Cell = (u16, u16);

/// Logic frames between two looks at the routes.
pub const CHECK_INTERVAL: u64 = 8;
/// Radius of the pick-up circle in cells, measured between cell centres.
pub const PICKUP_RADIUS_CELLS: i64 = 4;
/// Radius of the drop zone in cells: a transport leaving for the drop spot
/// heads for the free cell nearest the spot within it.
pub const DROP_RADIUS_CELLS: i64 = 3;
/// A loading transport farther than this from its pick-up spot has been
/// driven away.
const LEASH_CELLS: i64 = PICKUP_RADIUS_CELLS + 3;
/// A drop spot this close to the pick-up spot is refused: units set down
/// inside the circle would board again.
pub const MIN_ROUTE_CELLS: i64 = PICKUP_RADIUS_CELLS + 3;
/// A ground transport within this many cells of a waypoint is sent on to
/// the next.
const VIA_REACH_CELLS: i64 = 2;
/// The same for a Jumpjet or aircraft, which slows and sinks about a cell
/// before its destination (`State3_Translate`'s slow radius, `0x0054BFF0`)
/// and covers about a cell between two looks.
const VIA_AIR_REACH_CELLS: i64 = 4;
/// A Move to a waypoint may be given a cell this far from it: the group
/// spread (`0x0064CDA0`) hands transports sent to one cell a cell each, up to
/// six probes out.
const VIA_SPREAD_CELLS: i64 = 8;
/// The most waypoints one route takes.
pub const MAX_VIA: usize = 8;
/// A transport that stops within this many cells of a leg's end has arrived.
const ARRIVE_CELLS: i64 = 3;
/// Logic frames with nobody boarding before a partly loaded transport leaves.
const QUIET_TICKS: u64 = 75;
/// Logic frames an order may take to show on the transport before it is sent
/// again.
const RESEND_TICKS: u64 = 60;
/// Logic frames a unit on its way aboard is given to get there: it holds its
/// transport that long, and is not told to board again before.
const BOARDING_TICKS: u64 = 300;
/// Logic frames a fresh boarding order counts as boarding before the unit's
/// own mission shows it.
const ORDER_GRACE_TICKS: u64 = 30;
/// A crossing may land this many cells outside the drop zone when every cell
/// in it is taken.
const DROP_OVERFLOW_CELLS: i64 = 4;
/// Upper bounds on the routes kept and the boarding orders of one look.
const MAX_ROUTES: usize = 64;
const MAX_BOARD_ORDERS: usize = 32;

fn cell_dist_sq(a: Cell, b: Cell) -> i64 {
    let dx = i64::from(a.0) - i64::from(b.0);
    let dy = i64::from(a.1) - i64::from(b.1);
    dx * dx + dy * dy
}

fn within(a: Cell, b: Cell, cells: i64) -> bool {
    cell_dist_sq(a, b) <= cells * cells
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leg {
    Loading,
    ToDrop,
    Unloading,
    ToPickup,
}

/// What one look reads from a route's live transport.
#[derive(Debug, Clone, Copy)]
pub struct TransportFacts {
    pub cell: Cell,
    /// On Guard with no destination and a locomotor at rest.
    pub idle: bool,
    /// Passengers aboard.
    pub passengers: u32,
    /// The hold has no free `Size=` unit left.
    pub full: bool,
    /// Someone is on the way aboard.
    pub boarding: bool,
    /// The cell its Move is heading for, when it has one.
    pub heading: Option<Cell>,
    /// How near a waypoint it is sent on: [`VIA_REACH_CELLS`] or
    /// [`VIA_AIR_REACH_CELLS`].
    pub reach: i64,
}

/// The order a look sends for a route's transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FerryAction {
    None,
    /// Move to a leg's end: the pick-up spot, or the drop zone.
    MoveTo(Cell),
    /// Move to a waypoint on the way there.
    MoveVia(Cell),
    Unload,
    /// The route is over.
    End,
}

/// One transport's route and where it is on it.
#[derive(Debug, Clone)]
pub struct FerryRoute {
    transport: u64,
    pickup: Cell,
    drop: Cell,
    /// Where the current Move leg ends: the pick-up spot, or the cell of the
    /// drop zone chosen for this crossing.
    target: Cell,
    leg: Leg,
    /// Logic frame the current leg's order was last sent.
    ordered_at: u64,
    /// The transport has been seen busy since `ordered_at`.
    seen_busy: bool,
    /// Loading: the last logic frame someone was boarding or the hold changed.
    last_boarding: u64,
    last_count: u32,
    /// The waypoints between the pick-up spot and the drop spot, in the
    /// order they are passed on the way out; the way back takes them in
    /// reverse.
    via: Vec<Cell>,
    /// How many waypoints of the current Move leg are still ahead.
    via_left: usize,
}

impl FerryRoute {
    pub fn new(transport: u64, pickup: Cell, drop: Cell, passengers: u32, now: u64) -> Self {
        Self {
            transport,
            pickup,
            drop,
            target: drop,
            leg: Leg::Loading,
            ordered_at: now,
            seen_busy: false,
            last_boarding: now,
            last_count: passengers,
            via: Vec::new(),
            via_left: 0,
        }
    }

    /// The same route through these waypoints.
    pub fn with_via(mut self, via: Vec<Cell>) -> Self {
        self.via = via;
        self
    }

    /// The route's transport.
    pub fn transport(&self) -> u64 {
        self.transport
    }

    /// The pick-up spot: where the transport stood when it was given.
    pub fn pickup(&self) -> Cell {
        self.pickup
    }

    /// The drop spot.
    pub fn drop_spot(&self) -> Cell {
        self.drop
    }

    /// The waypoints, in the order the way out passes them.
    pub fn via(&self) -> &[Cell] {
        &self.via
    }

    /// The leg the transport is on.
    pub fn leg(&self) -> Leg {
        self.leg
    }

    /// The waypoint the current Move leg heads for next, if any is left.
    fn via_point(&self) -> Option<Cell> {
        let passed = self.via.len().checked_sub(self.via_left)?;
        match self.leg {
            _ if self.via_left == 0 => None,
            Leg::ToDrop => self.via.get(passed).copied(),
            Leg::ToPickup => self.via.get(self.via_left - 1).copied(),
            Leg::Loading | Leg::Unloading => None,
        }
    }

    /// Start a Move leg through every waypoint: the order for its first
    /// stretch.
    fn set_out(&mut self, leg: Leg, end: Cell, now: u64) -> FerryAction {
        self.begin(leg, now);
        self.target = end;
        self.via_left = self.via.len();
        match self.via_point() {
            Some(point) => FerryAction::MoveVia(point),
            None => FerryAction::MoveTo(end),
        }
    }

    /// Leave out the waypoint ahead: the order for the stretch after it.
    fn skip_waypoint(&mut self, now: u64) -> FerryAction {
        self.via_left = self.via_left.saturating_sub(1);
        self.ordered_at = now;
        match self.via_point() {
            Some(next) => FerryAction::MoveVia(next),
            None => FerryAction::MoveTo(self.target),
        }
    }

    /// A Move leg with waypoints still ahead. The transport is sent on to
    /// the next point, without stopping, once it is within its reach of the
    /// waypoint or of the cell near the waypoint its Move was given, or has
    /// stopped as near the waypoint as that Move took it. One that stops
    /// farther than [`VIA_SPREAD_CELLS`] from the waypoint was sent
    /// elsewhere, and its ferry ends. `None` once no waypoint is left and
    /// the leg's end decides.
    fn pass_waypoints(&mut self, transport: &TransportFacts, now: u64) -> Option<FerryAction> {
        let point = self.via_point()?;
        let waited = now.saturating_sub(self.ordered_at);
        let stopped = transport.idle && waited >= ORDER_GRACE_TICKS;
        let own_cell = transport
            .heading
            .filter(|&cell| within(cell, point, VIA_SPREAD_CELLS));
        if within(transport.cell, point, transport.reach)
            || own_cell.is_some_and(|cell| within(transport.cell, cell, transport.reach))
            || (stopped && within(transport.cell, point, VIA_SPREAD_CELLS))
        {
            // A transport sent on while at rest has yet to be seen moving.
            self.seen_busy = !transport.idle;
            return Some(self.skip_waypoint(now));
        }
        Some(if !stopped {
            FerryAction::None
        } else if self.seen_busy {
            FerryAction::End
        } else if waited < RESEND_TICKS {
            FerryAction::None
        } else {
            self.ordered_at = now;
            FerryAction::MoveVia(point)
        })
    }

    fn begin(&mut self, leg: Leg, now: u64) {
        self.leg = leg;
        self.ordered_at = now;
        self.seen_busy = false;
    }

    /// Advance the route by one look and name the order to send.
    pub fn step(&mut self, transport: &TransportFacts, now: u64) -> FerryAction {
        if !transport.idle {
            self.seen_busy = true;
        }
        match self.leg {
            Leg::Loading => {
                if !within(transport.cell, self.pickup, LEASH_CELLS) {
                    return FerryAction::End;
                }
                if transport.boarding || transport.passengers != self.last_count {
                    self.last_boarding = now;
                    self.last_count = transport.passengers;
                }
                let quiet = now.saturating_sub(self.last_boarding) >= QUIET_TICKS;
                if transport.passengers > 0 && (transport.full || (!transport.boarding && quiet)) {
                    return self.set_out(Leg::ToDrop, self.drop, now);
                }
                FerryAction::None
            }
            Leg::ToDrop | Leg::ToPickup if self.via_left > 0 => self
                .pass_waypoints(transport, now)
                .unwrap_or(FerryAction::None),
            Leg::ToDrop => match self.arrival(transport, self.target, now) {
                Arrival::Travelling => FerryAction::None,
                Arrival::Arrived => {
                    self.begin(Leg::Unloading, now);
                    FerryAction::Unload
                }
                Arrival::Resend => FerryAction::MoveTo(self.drop),
                Arrival::Astray => FerryAction::End,
            },
            Leg::Unloading => {
                // The Unload mission runs to its end (it queues Guard), and a
                // transport on water first drives to land.
                if !transport.idle || now.saturating_sub(self.ordered_at) < RESEND_TICKS {
                    return FerryAction::None;
                }
                if transport.passengers == 0 {
                    return self.set_out(Leg::ToPickup, self.pickup, now);
                }
                // Still loaded and at rest: the passengers left aboard found
                // no way out. Cross again, to a cell with room for them.
                if !within(transport.cell, self.drop, LEASH_CELLS) {
                    return FerryAction::End;
                }
                self.begin(Leg::ToDrop, now);
                self.target = self.drop;
                self.via_left = 0;
                FerryAction::MoveTo(self.drop)
            }
            Leg::ToPickup => match self.arrival(transport, self.pickup, now) {
                Arrival::Travelling => FerryAction::None,
                Arrival::Arrived => {
                    self.begin(Leg::Loading, now);
                    self.last_boarding = now;
                    self.last_count = transport.passengers;
                    FerryAction::None
                }
                Arrival::Resend => FerryAction::MoveTo(self.pickup),
                Arrival::Astray => FerryAction::End,
            },
        }
    }

    /// Where a Move leg stands. A transport that moved and then stopped away
    /// from the leg's end was stopped, sent elsewhere or could not get there.
    fn arrival(&mut self, transport: &TransportFacts, end: Cell, now: u64) -> Arrival {
        if !transport.idle {
            return Arrival::Travelling;
        }
        let near = within(transport.cell, end, ARRIVE_CELLS);
        // An order sent while passing a waypoint needs a moment to show.
        if !near && !self.via.is_empty() && now.saturating_sub(self.ordered_at) < ORDER_GRACE_TICKS
        {
            return Arrival::Travelling;
        }
        if self.seen_busy {
            return if near {
                Arrival::Arrived
            } else {
                Arrival::Astray
            };
        }
        // Never seen moving: the order is still on its way, was refused, or
        // the transport already stands at the end.
        if now.saturating_sub(self.ordered_at) < RESEND_TICKS {
            Arrival::Travelling
        } else if near {
            Arrival::Arrived
        } else {
            self.ordered_at = now;
            Arrival::Resend
        }
    }
}

enum Arrival {
    Travelling,
    Arrived,
    Resend,
    Astray,
}

/// A unit on its way aboard a route's transport: one this helper told to
/// board, or one the player sent, from the look that first saw it.
#[derive(Debug, Clone, Copy)]
struct Boarder {
    unit: u64,
    transport: u64,
    at: u64,
}

impl Boarder {
    /// Whether the transport still waits for this unit: its order is fresh,
    /// or it is on its way and has not used up [`BOARDING_TICKS`]. A unit
    /// that never gets aboard stops holding the ferry.
    fn holds(&self, sim: &Simulation, now: u64) -> bool {
        let age = now.saturating_sub(self.at);
        age < ORDER_GRACE_TICKS || (age < BOARDING_TICKS && on_the_way_aboard(sim, self.unit))
    }
}

/// One seat's ferry routes and the units on their way aboard them.
#[derive(Debug, Default, Clone)]
pub struct FerryRoutes {
    routes: Vec<FerryRoute>,
    boarders: Vec<Boarder>,
}

impl FerryRoutes {
    /// The routes, in the order they were given.
    pub fn routes(&self) -> &[FerryRoute] {
        &self.routes
    }

    /// End the routes of these transports, as the Stop key does.
    pub fn end_for(&mut self, transports: &[u64]) {
        self.routes
            .retain(|route| !transports.contains(&route.transport));
    }

    /// Add a route; a transport's earlier route is replaced.
    pub fn add(&mut self, route: FerryRoute) {
        self.end_for(&[route.transport]);
        if self.routes.len() < MAX_ROUTES {
            self.routes.push(route);
        }
    }

    /// One look at every route: the orders to send, in issue order. Routes
    /// that ended are dropped.
    pub fn check(
        &mut self,
        sim: &Simulation,
        rules: &RuleSet,
        control: &ControlProjection<'_>,
        owner: InternedId,
        now: u64,
    ) -> Vec<Command> {
        let Self {
            routes, boarders, ..
        } = self;
        // A unit still on its way is remembered past its time, so that it is
        // not counted as a new boarder.
        boarders.retain(|boarder| {
            now.saturating_sub(boarder.at) < BOARDING_TICKS || on_the_way_aboard(sim, boarder.unit)
        });
        let ferrying: Vec<u64> = routes.iter().map(|route| route.transport).collect();
        // The drop cells other transports are crossing to or unloading on.
        let mut claimed: Vec<(u64, Cell)> = routes
            .iter()
            .filter(|route| matches!(route.leg, Leg::ToDrop | Leg::Unloading))
            .map(|route| (route.transport, route.target))
            .collect();
        let mut orders = Vec::new();
        routes.retain_mut(|route| {
            let Some((entity, object)) =
                ferry_transport(sim, control, rules, route.transport, owner)
            else {
                return false;
            };
            let cargo = entity.passenger_role().cargo();
            // A unit the player clicked aboard shows as the transport's
            // boarding contact.
            for id in entity.seldom.radio_contacts.iter_live() {
                if on_the_way_aboard(sim, id) && !boarders.iter().any(|boarder| boarder.unit == id)
                {
                    boarders.push(Boarder {
                        unit: id,
                        transport: route.transport,
                        at: now,
                    });
                }
            }
            let mut boarding = boarders
                .iter()
                .any(|boarder| boarder.transport == route.transport && boarder.holds(sim, now));
            let mut board = Vec::new();
            if route.leg == Leg::Loading && orders.len() < MAX_BOARD_ORDERS {
                board = board_orders(
                    sim,
                    control,
                    rules,
                    owner,
                    route,
                    entity,
                    object,
                    &ferrying,
                    boarders.as_slice(),
                    now,
                );
                board.truncate(MAX_BOARD_ORDERS - orders.len());
                boarding |= !board.is_empty();
            }
            let facts = TransportFacts {
                cell: (entity.position.rx(), entity.position.ry()),
                idle: at_rest(entity),
                passengers: cargo.map_or(0, PassengerCargo::count),
                full: cargo.map_or(0, PassengerCargo::total_size) >= object.passengers,
                boarding,
                heading: match entity.navigation.nav_com() {
                    Some(crate::sim::components::NavTargetRef::Cell { rx, ry }) => Some((rx, ry)),
                    _ => None,
                },
                reach: if entity.locomotor.as_ref().is_some_and(|locomotor| {
                    matches!(
                        locomotor.active_kind(),
                        crate::rules::locomotor_type::LocomotorKind::Jumpjet
                            | crate::rules::locomotor_type::LocomotorKind::Fly
                    )
                }) {
                    VIA_AIR_REACH_CELLS
                } else {
                    VIA_REACH_CELLS
                },
            };
            let mut action = route.step(&facts, now);
            // A waypoint no Move click would send this transport to is left
            // out, and the route carries on with the point after it.
            while let FerryAction::MoveVia(cell) = action {
                action = match ordinary_cell_move_goal_with(
                    sim,
                    control,
                    rules,
                    owner,
                    route.transport,
                    cell,
                    false,
                ) {
                    Some(goal) => {
                        orders.push(Command::Move {
                            entity_id: route.transport,
                            target_rx: goal.0,
                            target_ry: goal.1,
                        });
                        FerryAction::None
                    }
                    None => route.skip_waypoint(now),
                };
            }
            match action {
                FerryAction::None | FerryAction::MoveVia(_) => {}
                FerryAction::MoveTo(cell) => {
                    // A crossing ends on a free cell of the drop zone that no
                    // other route is heading for.
                    let cell = if route.leg == Leg::ToDrop {
                        // With nowhere better, a transport already at the
                        // drop stays where it is.
                        let fallback = if within(facts.cell, route.drop, LEASH_CELLS) {
                            facts.cell
                        } else {
                            route.drop
                        };
                        let cell = drop_cell(sim, control, rules, owner, route, &claimed, fallback);
                        claimed.push((route.transport, cell));
                        cell
                    } else {
                        cell
                    };
                    route.target = cell;
                    let Some(goal) = ordinary_cell_move_goal_with(
                        sim,
                        control,
                        rules,
                        owner,
                        route.transport,
                        cell,
                        false,
                    ) else {
                        return false;
                    };
                    orders.push(Command::Move {
                        entity_id: route.transport,
                        target_rx: goal.0,
                        target_ry: goal.1,
                    });
                }
                FerryAction::Unload => {
                    orders.extend(unload_command_with(
                        sim,
                        control,
                        entity,
                        Some(object),
                        Some(owner),
                    ));
                }
                FerryAction::End => return false,
            }
            for unit in board {
                boarders.push(Boarder {
                    unit,
                    transport: route.transport,
                    at: now,
                });
                orders.push(Command::MegaMission {
                    entity_id: unit,
                    mission: MissionType::Enter,
                    target: None,
                    destination: Some(TargetKind::Entity(route.transport)),
                });
            }
            true
        });
        orders
    }

    /// Once per logic frame, after the frame's events: every
    /// [`CHECK_INTERVAL`] frames one look at the routes; the orders to send
    /// for `owner`, in issue order.
    pub fn frame_pass(
        &mut self,
        sim: &Simulation,
        rules: &RuleSet,
        control: &ControlProjection<'_>,
        owner: InternedId,
    ) -> Vec<Command> {
        let now = sim.session().tick();
        if self.routes.is_empty() || now % CHECK_INTERVAL != 0 {
            return Vec::new();
        }
        self.check(sim, rules, control, owner, now)
    }
}

/// On Guard with no destination and a locomotor at rest: a unit that has
/// come to a stop.
fn at_rest(entity: &GameEntity) -> bool {
    entity.mission.current().known() == Some(MissionType::Guard)
        && entity.navigation.nav_com().is_none()
        && crate::sim::movement::motion_query::is_moving(entity) != Some(true)
}

/// A living unit outside any transport whose mission is Enter.
fn on_the_way_aboard(sim: &Simulation, id: u64) -> bool {
    sim.entities().get(id).is_some_and(|entity| {
        entity.is_alive()
            && !entity.passenger_role().is_inside_transport()
            && entity.mission.current().known() == Some(MissionType::Enter)
    })
}

/// The cell this crossing heads for: the one nearest the drop spot that holds
/// nothing on the ground, is not `claimed`, lies clear of the pick-up circle,
/// is where a Move click on it would send the transport and has an empty
/// cell beside it for the passengers. Cells of the drop zone come first; when
/// all are taken, cells up to [`DROP_OVERFLOW_CELLS`] outside it. `fallback`
/// when no cell qualifies.
fn drop_cell(
    sim: &Simulation,
    control: &ControlProjection<'_>,
    rules: &RuleSet,
    owner: InternedId,
    route: &FerryRoute,
    claimed: &[(u64, Cell)],
    fallback: Cell,
) -> Cell {
    // Nearest first, so a cell inside the zone wins while one is free.
    let reach = DROP_RADIUS_CELLS + DROP_OVERFLOW_CELLS;
    let mut cells: Vec<(i64, Cell)> = Vec::new();
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            let distance = dx * dx + dy * dy;
            if distance > reach * reach {
                continue;
            }
            if let (Ok(rx), Ok(ry)) = (
                u16::try_from(i64::from(route.drop.0) + dx),
                u16::try_from(i64::from(route.drop.1) + dy),
            ) {
                cells.push((distance, (rx, ry)));
            }
        }
    }
    cells.sort();
    let empty = |cell: Cell| {
        sim.cell_objects(cell, MovementLayer::Ground)
            .all(|member| member == CellObjectMember::Entity(route.transport))
    };
    // Empty cells beside `cell`, for the passengers to step onto.
    let room = |cell: Cell| {
        (-1i32..=1)
            .flat_map(|dy| (-1i32..=1).map(move |dx| (dx, dy)))
            .filter(|&step| step != (0, 0))
            .filter(|&(dx, dy)| {
                match (
                    u16::try_from(i32::from(cell.0) + dx),
                    u16::try_from(i32::from(cell.1) + dy),
                ) {
                    (Ok(rx), Ok(ry)) => empty((rx, ry)),
                    _ => false,
                }
            })
            .count()
    };
    let free: Vec<(Cell, usize)> = cells
        .into_iter()
        .map(|(_, cell)| cell)
        .filter(|&cell| {
            !claimed
                .iter()
                .any(|&(other, taken)| other != route.transport && taken == cell)
                && !within(cell, route.pickup, PICKUP_RADIUS_CELLS + 2)
                && empty(cell)
                && ordinary_cell_move_goal_with(
                    sim,
                    control,
                    rules,
                    owner,
                    route.transport,
                    cell,
                    false,
                ) == Some(cell)
        })
        .map(|cell| (cell, room(cell)))
        .filter(|&(_, room)| room > 0)
        .collect();
    free.first().map_or(fallback, |&(cell, _)| cell)
}

/// The units to tell aboard this look: the owner's own infantry and vehicles
/// at rest inside the pick-up circle, nearest the transport first, while the
/// planned hold has room and the engine's admission answers yes.
fn board_orders(
    sim: &Simulation,
    control: &ControlProjection<'_>,
    rules: &RuleSet,
    owner: InternedId,
    route: &FerryRoute,
    transport: &GameEntity,
    transport_object: &ObjectType,
    ferrying: &[u64],
    boarders: &[Boarder],
    now: u64,
) -> Vec<u64> {
    let size_of = |entity: &GameEntity| {
        sim.interner()
            .object_type(entity.type_ref(), rules)
            .map(|object| object.size)
    };
    // The hold as it will be once everyone already on the way is aboard.
    let mut planned = transport
        .passenger_role()
        .cargo()
        .cloned()
        .unwrap_or_else(|| {
            PassengerCargo::new(
                transport_object.passengers as u32,
                transport_object.size_limit,
            )
        });
    for boarder in boarders {
        if boarder.transport == route.transport
            && boarder.holds(sim, now)
            && let Some(entity) = sim.entities().get(boarder.unit)
            && !entity.passenger_role().is_inside_transport()
            && let Some(size) = size_of(entity)
        {
            planned.board_forced_chain(&[(boarder.unit, size)]);
        }
    }

    let transport_cell = (transport.position.rx(), transport.position.ry());
    let mut waiting: Vec<(i64, u64, f64)> = Vec::new();
    for dy in -PICKUP_RADIUS_CELLS..=PICKUP_RADIUS_CELLS {
        for dx in -PICKUP_RADIUS_CELLS..=PICKUP_RADIUS_CELLS {
            if dx * dx + dy * dy > PICKUP_RADIUS_CELLS * PICKUP_RADIUS_CELLS {
                continue;
            }
            let (Ok(rx), Ok(ry)) = (
                u16::try_from(i64::from(route.pickup.0) + dx),
                u16::try_from(i64::from(route.pickup.1) + dy),
            ) else {
                continue;
            };
            for member in sim.cell_objects((rx, ry), MovementLayer::Ground) {
                let CellObjectMember::Entity(id) = member else {
                    continue;
                };
                let Some(entity) = sim.entities().get(id) else {
                    continue;
                };
                let category = entity.category();
                if !control.can_order_from(entity.owner(), owner)
                    || !entity.is_alive()
                    || entity.death.is_dying()
                    || !matches!(category, EntityCategory::Infantry | EntityCategory::Unit)
                    || entity.passenger_role().is_inside_transport()
                    || !at_rest(entity)
                    || ferrying.contains(&id)
                    || boarders.iter().any(|boarder| boarder.unit == id)
                    || waiting.iter().any(|&(_, seen, _)| seen == id)
                    // A loaded carrier does not board, as in AutoLoad.
                    || !entity
                        .passenger_role()
                        .cargo()
                        .is_none_or(PassengerCargo::is_empty)
                    || !sim.local_techno_controllable_with(control, id, rules)
                {
                    continue;
                }
                let Some(size) = size_of(entity) else {
                    continue;
                };
                waiting.push((cell_dist_sq((rx, ry), transport_cell), id, size));
            }
        }
    }
    waiting.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));

    let mut board = Vec::new();
    for (_, id, size) in waiting {
        if PassengerCargo::size_fits_transport(
            planned.total_size(),
            size,
            transport_object.passengers,
            transport_object.size_limit,
        ) && sim.can_enter_transport(rules, id, route.transport)
        {
            planned.board_forced_chain(&[(id, size)]);
            board.push(id);
        }
    }
    board
}

/// The route a drop click on `clicked` gives this transport: from the cell it
/// stands on to the cell a Move click there would send it to
/// ([`ordinary_cell_move_goal_with`]). `None` when the transport cannot ferry, no
/// Move goes there, or the two ends are within [`MIN_ROUTE_CELLS`].
pub fn route_for(
    sim: &Simulation,
    control: &ControlProjection<'_>,
    rules: &RuleSet,
    owner: InternedId,
    transport: u64,
    clicked: Cell,
    now: u64,
) -> Option<FerryRoute> {
    let (entity, _) = ferry_transport(sim, control, rules, transport, owner)?;
    let pickup = (entity.position.rx(), entity.position.ry());
    let drop = ordinary_cell_move_goal_with(sim, control, rules, owner, transport, clicked, false)?;
    if within(pickup, drop, MIN_ROUTE_CELLS) {
        return None;
    }
    Some(FerryRoute::new(
        transport,
        pickup,
        drop,
        entity.passenger_role().passenger_count(),
        now,
    ))
}

/// Whether a waypoint click on `clicked` is taken: a cell at least one of
/// the `transports` a Move click would send there.
pub fn waypoint_accepted(
    sim: &Simulation,
    control: &ControlProjection<'_>,
    rules: &RuleSet,
    owner: InternedId,
    transports: &[u64],
    clicked: Cell,
) -> bool {
    transports.iter().any(|&id| {
        ordinary_cell_move_goal_with(sim, control, rules, owner, id, clicked, false).is_some()
    })
}

/// The drop click on `clicked`: a route through `via` for each of the
/// `transports` that can ferry there ([`route_for`]).
pub fn drop_routes(
    sim: &Simulation,
    control: &ControlProjection<'_>,
    rules: &RuleSet,
    owner: InternedId,
    transports: &[u64],
    clicked: Cell,
    via: &[Cell],
) -> Vec<FerryRoute> {
    let now = sim.session().tick();
    transports
        .iter()
        .filter_map(|&id| {
            route_for(sim, control, rules, owner, id, clicked, now)
                .map(|route| route.with_via(via.to_vec()))
        })
        .collect()
}

#[cfg(all(test, tests_sim_p_s))]
#[path = "seat_ferry_tests.rs"]
mod tests;
