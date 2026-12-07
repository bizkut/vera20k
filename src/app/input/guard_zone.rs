//! VERA guard zone's keys, clicks and marks (`docs/guard-zone.md`). The zones
//! and the orders they send are [`crate::sim::seat_guard_zone`]'s; this is the
//! local player's input around them: the Guard Zone key (`Ctrl+G`), the Guard
//! key on support buildings (`G`), the armed click, its preview and voice,
//! and the rings.

use std::cell::RefCell;

use crate::app::input::commands::{preferred_local_owner_name, try_schedule_command};
use crate::app::input::dispatch::selected_stable_ids_in_order;
use crate::app::input::state::MatchInputState;
use crate::app::match_runtime::state::MatchState;
use crate::sim::command::CommandEnvelope;
use crate::sim::components::DriveCoord;
use crate::sim::seat_guard_zone::{
    Cell, GUARD_RADIUS_CELLS, GuardCandidate, GuardKind, GuardMode, GuardZoneKind, GuardZones,
    candidate, support_key_arms,
};
use crate::util::lepton::LEPTONS_PER_CELL_I32;

/// Visual ring category rendered on the ground pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GuardRingKind {
    Ground,
    Air,
    Support,
}

/// The ring a candidate's zone draws as.
fn ring_kind(candidate: GuardCandidate, mode: GuardMode) -> GuardRingKind {
    match mode {
        GuardMode::Support => GuardRingKind::Support,
        GuardMode::Guard => match candidate.unit_kind.or(candidate.factory_kind) {
            Some(GuardKind::Air) => GuardRingKind::Air,
            _ => GuardRingKind::Ground,
        },
    }
}

/// The local player's guard zones and the armed click (`Ctrl+G` Guard or `G`
/// Support).
#[derive(Debug, Default)]
pub(crate) struct GuardZoneState {
    /// Armed click mode: `Some(GuardMode::Guard)` from `Ctrl+G`, or
    /// `Some(GuardMode::Support)` from `G` on support building(s).
    armed: Option<GuardMode>,
    /// The zones and their orders: [`crate::sim::seat_guard_zone`].
    pub(crate) zones: GuardZones,
    /// Cached answers for draw reads while a simulation tick may be lent.
    candidates_seen: RefCell<Vec<GuardCandidate>>,
    preview_seen: RefCell<Option<(Cell, GuardRingKind, bool)>>,
}

impl GuardZoneState {
    pub(crate) fn armed(&self) -> bool {
        self.armed.is_some()
    }

    /// Drop the armed click; returns whether it had been armed.
    pub(crate) fn disarm(&mut self) -> bool {
        self.armed.take().is_some()
    }
}

/// The selected armed mobile units, production buildings, and support
/// buildings that can accept a Guard (`Ctrl+G`) or Support (`G`) click.
fn selected_guard_candidates(match_state: &MatchState) -> Vec<GuardCandidate> {
    crate::app::match_runtime::sim_host::home_answer(
        &match_state.sim_runtime,
        &match_state.input.guard_zone.candidates_seen,
        || find_selected_guard_candidates(match_state),
    )
}

fn find_selected_guard_candidates(match_state: &MatchState) -> Vec<GuardCandidate> {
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
    .filter_map(|id| candidate(sim, &control, rules, id, owner))
    .collect()
}

/// The Guard Zone key (`Ctrl+G`): arm the guard-area click for armed combat
/// units and production buildings (`FactoryGuard`); a second press disarms it.
/// Does NOT bind building support superweapons (those use `G`).
pub(crate) fn hotkey_pressed(match_state: &mut MatchState) {
    if match_state.input.guard_zone.armed == Some(GuardMode::Guard) {
        match_state.input.guard_zone.disarm();
        return;
    }
    match_state.input.guard_zone.disarm();
    match_state.input.ferry.disarm();
    let eligible = selected_guard_candidates(match_state)
        .into_iter()
        .any(|c| c.matches(GuardMode::Guard));
    if eligible {
        match_state.input.guard_zone.armed = Some(GuardMode::Guard);
    }
}

/// The retail Guard key (`G`, `HotkeyCommand::GuardObject`): when NO selected
/// entity can accept retail AreaGuard (i.e. only buildings are selected) and at
/// least one selected building provides a guard-compatible support superweapon,
/// arm Support Deploy Zone mode (`GuardMode::Support`) instead of doing nothing
/// ([`support_key_arms`]). Returns `true` if `G` was consumed by support-zone
/// mode, `false` to let retail Guard run untouched.
pub(crate) fn try_support_hotkey_pressed(match_state: &mut MatchState) -> bool {
    if match_state.input.guard_zone.armed == Some(GuardMode::Support) {
        match_state.input.guard_zone.disarm();
        return true;
    }
    let arms = {
        let Some(runtime) = match_state.sim_runtime.runtime() else {
            return false;
        };
        let sim = &runtime.simulation;
        let rules = &runtime.resources.rules;
        let Some(owner) =
            preferred_local_owner_name(match_state).and_then(|name| sim.interner().get(&name))
        else {
            return false;
        };
        let selected = selected_stable_ids_in_order(
            Some(sim),
            Some(rules),
            &match_state.input.selection_order,
            match_state.input.selection_order_pending,
        );
        support_key_arms(sim, &sim.control_projection(), rules, owner, &selected)
    };
    if !arms {
        return false;
    }
    match_state.input.ferry.disarm();
    match_state.input.guard_zone.armed = Some(GuardMode::Support);
    true
}

/// The armed left click: assign selected eligible entities according to the
/// armed mode (`GuardMode::Guard` -> units & production factories;
/// `GuardMode::Support` -> building support/superweapon deploy zones) through
/// [`GuardZones::assign`]. Returns whether the click was consumed.
pub(crate) fn zone_click(match_state: &mut MatchState) -> bool {
    let Some(mode) = match_state.input.guard_zone.armed.take() else {
        return false;
    };
    let candidates: Vec<GuardCandidate> = selected_guard_candidates(match_state)
        .into_iter()
        .filter(|c| c.matches(mode))
        .collect();
    if candidates.is_empty() {
        return false;
    }
    let clicked = crate::app::match_runtime::sim_tick::screen_point_to_world_cell(
        match_state,
        match_state.input.cursor_x,
        match_state.input.cursor_y,
    );
    let Some(owner_name) = preferred_local_owner_name(match_state) else {
        return true;
    };
    let mut zones = std::mem::take(&mut match_state.input.guard_zone.zones);
    let (units, guard_sound) = {
        let Some(runtime) = match_state.sim_runtime.runtime() else {
            match_state.input.guard_zone.zones = zones;
            return true;
        };
        let sim = &runtime.simulation;
        let rules = &runtime.resources.rules;
        let Some(owner) = sim.interner().get(&owner_name) else {
            match_state.input.guard_zone.zones = zones;
            return true;
        };
        let units = zones.assign(
            sim,
            rules,
            &sim.control_projection(),
            owner,
            mode,
            &candidates,
            clicked,
        );
        let sound = rules.general.guard_sound.as_deref().map(|sound_id| {
            crate::audio::events::GameSoundEvent::UiSound {
                sound_id: rules.sound_name(sound_id),
            }
        });
        (units, sound)
    };
    match_state.input.guard_zone.zones = zones;
    let Some(unit_ids) = units else {
        return true;
    };
    let voice_event = unit_ids.first().and_then(|&first_id| {
        match_state
            .sim_runtime
            .write_sim(crate::app::match_runtime::sim_host::SimWrite::Command)
            .and_then(|runtime| {
                crate::app::match_runtime::sound_dispatch::default_order_voice_event(
                    &mut runtime.simulation,
                    &runtime.resources.rules,
                    first_id,
                    match_state.input.selection_voice_enabled,
                )
            })
    });
    // Guarding overrides any active ferry route on those units.
    match_state.input.ferry.routes.end_for(&unit_ids);
    if let Some(voice) = voice_event {
        match_state.match_audio.sound_events.push(voice);
    } else {
        crate::app::input::dispatch::push_local_eva(
            &mut match_state.match_audio,
            crate::app::match_runtime::eva_producers::EVA_NEW_RALLY_POINT_ESTABLISHED,
        );
    }
    if let Some(sound) = guard_sound {
        match_state.match_audio.sound_events.push(sound);
    }
    // Kick off the first orders immediately rather than waiting for the next
    // CHECK_INTERVAL tick.
    dispatch_check(match_state, &owner_name, true);
    true
}

/// Cancel guard assignments, factory bindings, and support bindings for the
/// given entities (Stop, Guard, Scatter, Deploy), and disarm any pending
/// click mode.
pub(crate) fn stop_selected(input: &mut MatchInputState, selected: &[u64]) {
    input.guard_zone.disarm();
    input.guard_zone.zones.end_for(selected);
}

/// Cancel guard/factory/support bindings superseded by accepted manual context
/// commands ([`GuardZones::cancel_for_commands`]); any of them drops the armed
/// click.
pub(crate) fn cancel_for_commands(input: &mut MatchInputState, commands: &[CommandEnvelope]) {
    if input
        .guard_zone
        .zones
        .cancel_for_commands(commands.iter().map(|env| &env.payload))
    {
        input.guard_zone.disarm();
    }
}

/// Once per logic frame, after the frame's events: the zones' orders
/// ([`GuardZones::frame_pass`]) for the local house.
pub(crate) fn frame_pass(match_state: &mut MatchState) {
    if match_state.input.guard_zone.zones.is_empty() {
        return;
    }
    let Some(owner_name) = preferred_local_owner_name(match_state) else {
        return;
    };
    dispatch_check(match_state, &owner_name, false);
}

/// The zones' look, aiming with the local player's own sight (the session's
/// current house): every [`crate::sim::seat_guard_zone::CHECK_INTERVAL`]
/// frames, or at once after a click.
fn dispatch_check(match_state: &mut MatchState, owner_name: &str, immediate: bool) {
    let mut zones = std::mem::take(&mut match_state.input.guard_zone.zones);
    let orders = match match_state.sim_runtime.runtime() {
        Some(runtime) => {
            let sim = &runtime.simulation;
            let rules = &runtime.resources.rules;
            match sim.interner().get(owner_name) {
                Some(owner) => {
                    let viewer = sim.session().current_house().unwrap_or(owner);
                    let control = sim.control_projection();
                    if immediate {
                        let now = sim.session().tick();
                        zones.check(sim, rules, &control, owner, viewer, now)
                    } else {
                        zones.frame_pass(sim, rules, &control, owner, viewer)
                    }
                }
                None => Vec::new(),
            }
        }
        None => Vec::new(),
    };
    match_state.input.guard_zone.zones = zones;
    for order in orders {
        let _ = try_schedule_command(match_state, owner_name, order);
    }
}

/// Preview of the armed Guard Zone click under the cursor:
/// `(cell, ring_kind, accepted)`.
fn armed_preview(match_state: &MatchState) -> Option<(Cell, GuardRingKind, bool)> {
    if !match_state.input.guard_zone.armed() {
        return None;
    }
    crate::app::match_runtime::sim_host::home_answer(
        &match_state.sim_runtime,
        &match_state.input.guard_zone.preview_seen,
        || find_armed_preview(match_state),
    )
}

fn find_armed_preview(match_state: &MatchState) -> Option<(Cell, GuardRingKind, bool)> {
    let mode = match_state.input.guard_zone.armed?;
    let candidates: Vec<GuardCandidate> = selected_guard_candidates(match_state)
        .into_iter()
        .filter(|c| c.matches(mode))
        .collect();
    if candidates.is_empty() {
        return None;
    }
    let runtime = match_state.sim_runtime.runtime()?;
    let sim = &runtime.simulation;
    let clicked = crate::app::match_runtime::sim_tick::screen_point_to_world_cell(
        match_state,
        match_state.input.cursor_x,
        match_state.input.cursor_y,
    );
    let ring_kind = match mode {
        GuardMode::Support => GuardRingKind::Support,
        GuardMode::Guard => {
            if candidates
                .iter()
                .all(|&c| ring_kind(c, mode) == GuardRingKind::Air)
            {
                GuardRingKind::Air
            } else {
                GuardRingKind::Ground
            }
        }
    };
    let accepted = sim.playfield_bounds().is_none_or(|bounds| {
        crate::sim::cell_rect::cell_is_in_playfield_height_aware(
            (i32::from(clicked.0), i32::from(clicked.1)),
            Some(bounds),
            sim.resolved_terrain(),
        )
    });
    Some((clicked, ring_kind, accepted))
}

/// Whether the armed Guard Zone click would be accepted under the cursor;
/// `None` while not armed.
pub(crate) fn armed_click_accepted(match_state: &MatchState) -> Option<bool> {
    armed_preview(match_state).map(|(_, _, accepted)| accepted)
}

/// One circle of the guard zone's ground marks: 64 corners in leptons at ground
/// height under its center.
#[derive(Debug, Clone)]
pub(crate) struct GuardZoneRing {
    pub points: Vec<DriveCoord>,
    /// Visual ring style: ground (green), air (sky blue), or support (amber).
    pub kind: GuardRingKind,
    /// True when previewing an armed click over a refused cell.
    pub refused: bool,
}

/// Guard zone circles to draw: one for each distinct guarded area of currently
/// selected guarding units, production buildings, or support buildings, plus
/// the preview ring under the cursor when armed.
pub(crate) fn marks(match_state: &MatchState) -> Vec<GuardZoneRing> {
    use crate::util::lepton::GROUND_LEVEL_HEIGHT_LEPTONS;

    let frame = match_state.sim_runtime.frame();
    let mut shown: Vec<(Cell, GuardRingKind)> = Vec::new();
    for zone in match_state.input.guard_zone.zones.zones() {
        let selected = frame
            .and_then(|frame| frame.object(zone.entity_id))
            .is_some_and(|entity| entity.selection.is_selected());
        if !selected {
            continue;
        }
        let kind = match zone.kind {
            GuardZoneKind::Ground | GuardZoneKind::FactoryGround => GuardRingKind::Ground,
            GuardZoneKind::Air | GuardZoneKind::FactoryAir => GuardRingKind::Air,
            GuardZoneKind::Support => GuardRingKind::Support,
        };
        let key = (zone.center, kind);
        if !shown.contains(&key) {
            shown.push(key);
        }
    }
    let preview = armed_preview(match_state);
    if shown.is_empty() && preview.is_none() {
        return Vec::new();
    }
    let cells = match_state
        .sim_view()
        .and_then(|view| crate::app::match_runtime::sim_tick::tactical_cells(view.simulation()));
    let radius = (GUARD_RADIUS_CELLS as f32 + 0.5) * LEPTONS_PER_CELL_I32 as f32;
    let ring = |at: Cell, kind: GuardRingKind, refused: bool| {
        let level = cells
            .and_then(|cells| cells.cell_level(at.0, at.1))
            .unwrap_or(0);
        let x = (i32::from(at.0) * LEPTONS_PER_CELL_I32 + LEPTONS_PER_CELL_I32 / 2) as f32;
        let y = (i32::from(at.1) * LEPTONS_PER_CELL_I32 + LEPTONS_PER_CELL_I32 / 2) as f32;
        let z = i32::from(level) * GROUND_LEVEL_HEIGHT_LEPTONS;
        GuardZoneRing {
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
            kind,
            refused,
        }
    };

    let mut rings = Vec::new();
    for (center, kind) in shown {
        rings.push(ring(center, kind, false));
    }
    if let Some((clicked, kind, accepted)) = preview {
        rings.push(ring(clicked, kind, !accepted));
    }
    rings
}

#[cfg(all(test, tests_app_input_d_z))]
#[path = "guard_zone_tests.rs"]
mod tests;
