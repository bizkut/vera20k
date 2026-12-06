//! VERA ferry order's keys and marks (`docs/ferry.md`). The routes and the
//! orders they send are [`crate::sim::seat_ferry`]'s; this is the local
//! player's input around them.
//!
//! The player selects transports that stand at the pick-up spot, presses the
//! Ferry key and clicks the drop spot; with the Planning Mode key held the
//! clicks before it add waypoints. The routes are local input state: they
//! end with the Stop key, a new ferry order, or another match.

use crate::app::frontend::state::FrontendState;
use crate::app::input::commands::{preferred_local_owner_name, try_schedule_command};
use crate::app::input::dispatch::selected_stable_ids_in_order;
use crate::app::input::state::MatchInputState;
use crate::app::match_runtime::state::MatchState;
use crate::sim::components::DriveCoord;
use crate::sim::seat_ferry::{
    Cell, DROP_RADIUS_CELLS, FerryRoute, FerryRoutes, MAX_VIA, PICKUP_RADIUS_CELLS, drop_routes,
    waypoint_accepted,
};
use crate::sim::seat_input_modes::ferry_transport;

/// The local player's ferry routes and the armed drop click.
#[derive(Debug, Default)]
pub(crate) struct FerryState {
    /// The Ferry key was pressed: the next left click names the drop spot.
    armed: bool,
    /// The Planning Mode key, held while the click is armed: clicks add
    /// waypoints.
    via_key: Option<winit::keyboard::KeyCode>,
    /// The waypoints clicked so far for the armed click.
    pending_via: Vec<Cell>,
    /// The routes and their orders: [`crate::sim::seat_ferry`].
    pub(crate) routes: FerryRoutes,
    /// [`selected_transports`] and [`armed_preview`] as last answered with
    /// the world home (`sim_host::home_answer`): the draw asks them through
    /// a shared `&MatchState`, hence the cells.
    transports_seen: std::cell::RefCell<Vec<u64>>,
    preview_seen: std::cell::RefCell<Option<(Vec<Cell>, Cell, bool)>>,
}

impl FerryState {
    pub(crate) fn armed(&self) -> bool {
        self.armed
    }

    /// Drop the armed click; whether there was one.
    pub(crate) fn disarm(&mut self) -> bool {
        self.via_key = None;
        self.pending_via.clear();
        std::mem::take(&mut self.armed)
    }

    /// The Planning Mode key went down while the click is armed; whether it
    /// was up before.
    fn press_via_key(&mut self, physical: winit::keyboard::KeyCode) -> bool {
        self.via_key.replace(physical).is_none()
    }

    /// A key came up; the waypoint key no longer marks clicks. Whether it was
    /// the waypoint key.
    fn release_via_key(&mut self, physical: winit::keyboard::KeyCode) -> bool {
        let held = self.via_key == Some(physical);
        if held {
            self.via_key = None;
        }
        held
    }

    /// Whether the waypoint key is held: the armed click adds a waypoint.
    pub(crate) fn waypoint_click(&self) -> bool {
        self.armed && self.via_key.is_some()
    }
}

/// The selected transports a ferry order can take.
fn selected_transports(match_state: &MatchState) -> Vec<u64> {
    crate::app::match_runtime::sim_host::home_answer(
        &match_state.sim_runtime,
        &match_state.input.ferry.transports_seen,
        || find_selected_transports(match_state),
    )
}

fn find_selected_transports(match_state: &MatchState) -> Vec<u64> {
    let Some(runtime) = match_state.sim_runtime.runtime() else {
        return Vec::new();
    };
    let sim = &runtime.simulation;
    let rules = &runtime.resources.rules;
    let Some(owner) =
        preferred_local_owner_name(match_state).and_then(|name| sim.interner().get(&name))
    else {
        return Vec::new();
    };
    let control = sim.control_projection();
    selected_stable_ids_in_order(
        Some(sim),
        Some(rules),
        &match_state.input.selection_order,
        match_state.input.selection_order_pending,
    )
    .into_iter()
    .filter(|&id| ferry_transport(sim, &control, rules, id, owner).is_some())
    .collect()
}

/// The Ferry key: arm the drop click when a transport is selected; a second
/// press drops it again.
pub(crate) fn hotkey_pressed(match_state: &mut MatchState) {
    if match_state.input.ferry.disarm() {
        return;
    }
    match_state.input.guard_zone.disarm();
    match_state.input.ferry.armed = !selected_transports(match_state).is_empty();
}

/// The Planning Mode key's edge while the drop click is armed: held, clicks
/// add waypoints. Going down and coming up it gives Planning Mode's own
/// sounds (`StartPlanningModeSound`, `EndPlanningModeSound`), as the key does
/// there.
pub(crate) fn via_key_edge(
    frontend: &FrontendState,
    match_state: &mut MatchState,
    physical: winit::keyboard::KeyCode,
    down: bool,
) {
    let ferry = &mut match_state.input.ferry;
    let changed = if down {
        ferry.press_via_key(physical)
    } else {
        ferry.release_via_key(physical)
    };
    if !changed {
        return;
    }
    let sound = crate::app::state::active_rules(frontend, match_state).and_then(|rules| {
        if down {
            rules.general.start_planning_mode_sound.as_deref()
        } else {
            rules.general.end_planning_mode_sound.as_deref()
        }
        .map(|name| rules.sound_name(name))
    });
    if let Some(sound_id) = sound {
        match_state
            .match_audio
            .sound_events
            .push(crate::audio::events::GameSoundEvent::UiSound { sound_id });
    }
}

/// The armed left click: every selected transport ferries from where it
/// stands to the clicked cell. Returns whether the click was taken.
pub(crate) fn drop_click(match_state: &mut MatchState) -> bool {
    // With the Planning Mode key held, the click is a waypoint and the drop
    // click stays armed.
    if match_state.input.ferry.waypoint_click() {
        let clicked = crate::app::match_runtime::sim_tick::screen_point_to_world_cell(
            match_state,
            match_state.input.cursor_x,
            match_state.input.cursor_y,
        );
        // A cell none of the selected transports can move to is not taken.
        let accepted = armed_preview(match_state).is_some_and(|(_, _, accepted)| accepted);
        let pending = &mut match_state.input.ferry.pending_via;
        if accepted && pending.len() < MAX_VIA {
            pending.push(clicked);
        }
        return true;
    }
    let via = std::mem::take(&mut match_state.input.ferry.pending_via);
    if !match_state.input.ferry.disarm() {
        return false;
    }
    let transports = selected_transports(match_state);
    if transports.is_empty() {
        return false;
    }
    let clicked = crate::app::match_runtime::sim_tick::screen_point_to_world_cell(
        match_state,
        match_state.input.cursor_x,
        match_state.input.cursor_y,
    );
    let routes: Vec<FerryRoute> = {
        let Some(runtime) = match_state.sim_runtime.runtime() else {
            return true;
        };
        let sim = &runtime.simulation;
        let Some(owner) =
            preferred_local_owner_name(match_state).and_then(|name| sim.interner().get(&name))
        else {
            return true;
        };
        drop_routes(
            sim,
            &sim.control_projection(),
            &runtime.resources.rules,
            owner,
            &transports,
            clicked,
            &via,
        )
    };
    for route in routes {
        match_state
            .input
            .guard_zone
            .zones
            .end_for(&[route.transport()]);
        match_state.input.ferry.routes.add(route);
    }
    true
}

/// The Stop key ends the selected transports' routes.
pub(crate) fn stop_selected(input: &mut MatchInputState, selected: &[u64]) {
    input.ferry.routes.end_for(selected);
}

/// Once per logic frame, after the frame's events: the routes' orders
/// ([`FerryRoutes::frame_pass`]) for the local house.
pub(crate) fn frame_pass(match_state: &mut MatchState) {
    if match_state.input.ferry.routes.routes().is_empty() {
        return;
    }
    let Some(owner_name) = preferred_local_owner_name(match_state) else {
        return;
    };
    let mut routes = std::mem::take(&mut match_state.input.ferry.routes);
    let orders = match match_state.sim_runtime.runtime() {
        Some(runtime) => {
            let sim = &runtime.simulation;
            match sim.interner().get(&owner_name) {
                Some(owner) => routes.frame_pass(
                    sim,
                    &runtime.resources.rules,
                    &sim.control_projection(),
                    owner,
                ),
                None => Vec::new(),
            }
        }
        None => Vec::new(),
    };
    match_state.input.ferry.routes = routes;
    for order in orders {
        // An order the queue cannot take now is sent again by a later look.
        let _ = try_schedule_command(match_state, &owner_name, order);
    }
}

/// The armed click as it would land on the cell under the cursor: the
/// selected transports' cells, that cell, and whether the click would be
/// taken: a route for at least one of them, or with the waypoint key held a
/// cell at least one of them can move to. `None` while no click is armed or no transport
/// is selected.
fn armed_preview(match_state: &MatchState) -> Option<(Vec<Cell>, Cell, bool)> {
    if !match_state.input.ferry.armed() {
        return None;
    }
    crate::app::match_runtime::sim_host::home_answer(
        &match_state.sim_runtime,
        &match_state.input.ferry.preview_seen,
        || find_armed_preview(match_state),
    )
}

fn find_armed_preview(match_state: &MatchState) -> Option<(Vec<Cell>, Cell, bool)> {
    let transports = selected_transports(match_state);
    let runtime = match_state.sim_runtime.runtime()?;
    let sim = &runtime.simulation;
    let owner =
        preferred_local_owner_name(match_state).and_then(|name| sim.interner().get(&name))?;
    let clicked = crate::app::match_runtime::sim_tick::screen_point_to_world_cell(
        match_state,
        match_state.input.cursor_x,
        match_state.input.cursor_y,
    );
    let pickups: Vec<Cell> = transports
        .iter()
        .filter_map(|&id| sim.entities().get(id))
        .map(|entity| (entity.position.rx(), entity.position.ry()))
        .collect();
    if pickups.is_empty() {
        return None;
    }
    // A waypoint click needs only a cell one of them can move to; the drop
    // click needs a whole route.
    let waypoint_click = match_state.input.ferry.waypoint_click();
    let rules = &runtime.resources.rules;
    let control = sim.control_projection();
    let accepted = if waypoint_click {
        waypoint_accepted(sim, &control, rules, owner, &transports, clicked)
    } else {
        !drop_routes(sim, &control, rules, owner, &transports, clicked, &[]).is_empty()
    };
    Some((pickups, clicked, accepted))
}

/// Whether the armed drop click would be taken where the cursor is; `None`
/// while none is armed. The cursor shows a refusal.
pub(crate) fn armed_click_accepted(match_state: &MatchState) -> Option<bool> {
    armed_preview(match_state).map(|(_, _, accepted)| accepted)
}

/// One circle of the ferry's marks: the corners of a closed line, in leptons
/// at the height of the ground under its centre.
#[derive(Debug, Clone)]
pub(crate) struct FerryRing {
    pub points: Vec<DriveCoord>,
    /// The drop zone's circle; otherwise a pick-up area's.
    pub drop: bool,
    /// Part of the preview of a click that would be refused.
    pub refused: bool,
}

/// The routes that show their marks: only a selected transport's.
/// Drawing reads the objects from the presentation frame.
fn shown_routes(match_state: &MatchState) -> Vec<&FerryRoute> {
    let frame = match_state.sim_runtime.frame();
    match_state
        .input
        .ferry
        .routes
        .routes()
        .iter()
        .filter(|route| {
            frame
                .and_then(|frame| frame.object(route.transport()))
                .is_some_and(|entity| entity.selection.is_selected())
        })
        .collect()
}

/// A ferry's waypoints as one path of cells, drawn in Planning Mode's look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FerryPath {
    /// The pick-up spot, the waypoints in order, and the drop spot once it is
    /// clicked.
    pub cells: Vec<Cell>,
    /// The drop click is still armed: Planning Mode's colour for nodes it has
    /// not committed yet.
    pub pending: bool,
}

/// The waypoint paths to draw: one for each selected transport's route that
/// has waypoints, and while the drop click is armed one from each selected
/// transport through the waypoints clicked so far.
pub(crate) fn waypoint_paths(match_state: &MatchState) -> Vec<FerryPath> {
    let mut paths: Vec<FerryPath> = shown_routes(match_state)
        .into_iter()
        .filter(|route| !route.via().is_empty())
        .map(|route| FerryPath {
            cells: std::iter::once(route.pickup())
                .chain(route.via().iter().copied())
                .chain(std::iter::once(route.drop_spot()))
                .collect(),
            pending: false,
        })
        .collect();
    let ferry = &match_state.input.ferry;
    if ferry.armed
        && !ferry.pending_via.is_empty()
        && let Some(frame) = match_state.sim_runtime.frame()
    {
        for id in selected_transports(match_state) {
            if let Some(entity) = frame.object(id) {
                let pickup = (entity.position.rx(), entity.position.ry());
                paths.push(FerryPath {
                    cells: std::iter::once(pickup)
                        .chain(ferry.pending_via.iter().copied())
                        .collect(),
                    pending: true,
                });
            }
        }
    }
    paths
}

/// The ferry's circles: for each selected transport's route one around its
/// pick-up area and one around its drop zone; and, while a drop click is
/// armed, the same circles for the selected transports and the cell under the
/// cursor. The waypoints are [`waypoint_paths`].
pub(crate) fn marks(match_state: &MatchState) -> Vec<FerryRing> {
    use crate::util::lepton::{GROUND_LEVEL_HEIGHT_LEPTONS, LEPTONS_PER_CELL_I32};
    let routes = shown_routes(match_state);
    let preview = armed_preview(match_state);
    if routes.is_empty() && preview.is_none() {
        return Vec::new();
    }
    let cells = match_state
        .sim_view()
        .and_then(|view| crate::app::match_runtime::sim_tick::tactical_cells(view.simulation()));
    let cell = LEPTONS_PER_CELL_I32 as f32;
    let pickup_radius = (PICKUP_RADIUS_CELLS as f32 + 0.5) * cell;
    let drop_radius = (DROP_RADIUS_CELLS as f32 + 0.5) * cell;
    // A circle around a cell's centre, at its ground height, as 64 corners.
    let ring = |at: Cell, drop: bool, refused: bool| {
        let radius = if drop { drop_radius } else { pickup_radius };
        let level = cells
            .and_then(|cells| cells.cell_level(at.0, at.1))
            .unwrap_or(0);
        let x = (i32::from(at.0) * LEPTONS_PER_CELL_I32 + LEPTONS_PER_CELL_I32 / 2) as f32;
        let y = (i32::from(at.1) * LEPTONS_PER_CELL_I32 + LEPTONS_PER_CELL_I32 / 2) as f32;
        let z = i32::from(level) * GROUND_LEVEL_HEIGHT_LEPTONS;
        FerryRing {
            points: (0..64)
                .map(|corner| {
                    let angle = std::f32::consts::TAU * corner as f32 / 64.0;
                    DriveCoord {
                        x: (x + radius * angle.cos()) as i32,
                        y: (y + radius * angle.sin()) as i32,
                        z,
                    }
                })
                .collect(),
            drop,
            refused,
        }
    };
    let mut rings = Vec::new();
    for route in routes {
        rings.push(ring(route.pickup(), false, false));
        rings.push(ring(route.drop_spot(), true, false));
    }
    if let Some((pickups, clicked, accepted)) = preview {
        // With the waypoint key held the click adds a waypoint, not the drop:
        // no drop zone follows the cursor, and a cell no transport can move
        // to is the cursor's to refuse.
        let waypoint_click = match_state.input.ferry.waypoint_click();
        for pickup in pickups {
            rings.push(ring(pickup, false, !accepted && !waypoint_click));
        }
        if !waypoint_click {
            rings.push(ring(clicked, true, !accepted));
        }
    }
    rings
}

#[cfg(all(test, tests_app_input_d_z))]
#[path = "ferry_tests.rs"]
mod tests;
