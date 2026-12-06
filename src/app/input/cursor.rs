//! Cursor feedback analysis and software cursor frame selection.
//!
//! Determines what cursor state to show based on hover target, selection,
//! and game mode. Split from `presentation::ui_overlays` for file-size limits.

use crate::util::time::Instant;

use crate::app::PlatformState;
use crate::app::frontend::state::FrontendState;
use crate::app::input::commands::preferred_local_owner_name;
use crate::sim::seat_cursor::{ActionQuery, HoverObject};
use crate::app::input::state::MatchInputState;
use crate::app::match_runtime::state::MatchState;
use crate::app::persistence::PersistenceState;
use crate::app::persistence::options_profile::RetailOptionsProfile;
use crate::app::process_assets::ProcessAssets;
use crate::app::renderer_state::RendererState;
use crate::app::types::{CursorFeedbackKind, CursorId, ScrollDir, SoftwareCursorSequence};
use crate::render::cursor_atlas::CURSOR_TIMER_UNIT_MS;
use crate::ui::game_screen::GameScreen;

/// WWMouse's display depth, separate from Scenario's authoritative input
/// lock. Lock684240 hides only at depth0; Unlock684290 unwinds negative
/// depth only when the previous Scenario byte is1. Software presentation
/// uses the same visible/hidden result without Win32 ShowCursor counting.
/// Executed controls: trigger_action_values.json input_history (eight
/// histories, including repeated calls and initial depths-2/-3/+1). The
/// in-game menus' `State_Machine` (`0x0048C8B0`) shows it on entry and hides
/// it once on exit while the Scenario lock is set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CursorVisibility {
    level: i32,
}

impl CursorVisibility {
    pub(crate) fn level(self) -> i32 {
        self.level
    }

    /// Supply a native WWMouse prior in tests. LoadMission559D60 restores the
    /// pre-load depth; production keeps this client's existing counter across
    /// the view transition. Every i32 is a valid stored WWMouse depth.
    #[cfg(test)]
    pub(crate) fn restore_level(&mut self, level: i32) {
        self.level = level;
    }

    pub(crate) fn reset(&mut self) {
        self.level = 0;
    }

    pub(crate) fn is_visible(self) -> bool {
        self.level >= 0
    }

    /// `State_Machine` entry shows the mouse until `GetShowLevel` (`+0x28`)
    /// reads 0 (`ShowCursor` `+0x10`, `0x0048C928..0x0048C94F`).
    pub(crate) fn show_for_menus(&mut self) {
        self.level = 0;
    }

    /// `State_Machine` exit (`0x0048CC4B..0x0048CC5D`) calls `HideCursor`
    /// (`+0xC`) once when the Scenario's input lock (`+0x35A2`) is set, read
    /// after any load the menus made: `LoadOptionsClass::LoadMission`
    /// (`0x00559D60`) restores the depth it was called at.
    pub(crate) fn leave_menus(&mut self, locked: bool) {
        if locked {
            self.level -= 1;
        }
    }

    pub(crate) fn apply_input_lock(&mut self, locked: bool, was_locked: bool) {
        if locked {
            if self.level == 0 {
                self.level = -1;
            }
        } else if was_locked {
            // Original repeatedly calls Show7B9750 until depth reaches0.
            // That owner also clamps positive retained levels to0; only
            // terminal visibility has a software-cursor effect here.
            self.level = 0;
        }
    }
}

/// What the cursor's action reads, once per draw: the selection in order
/// ([`crate::app::input::dispatch::selected_in_order`]) and the object under
/// the cursor ([`crate::app::input::entity_pick::cursor_hover_object`]). Both
/// walk every object, so a draw reads them once and also hands them to the
/// hover health bar, the target lines and the placement rings.
/// Read with the world home and kept for the draws beside a lent tick
/// (`sim_host::home_answer`).
#[derive(Clone, Debug, Default)]
pub(crate) struct CursorTargets {
    pub(crate) selected: Vec<u64>,
    pub(crate) hover: Option<HoverObject>,
}

impl CursorTargets {
    pub(crate) fn read(
        platform: &PlatformState,
        frontend: &FrontendState,
        match_state: &MatchState,
    ) -> Self {
        crate::app::match_runtime::sim_host::home_answer(
            &match_state.sim_runtime,
            &match_state.input.cursor_targets_seen,
            || Self {
                selected: crate::app::input::dispatch::selected_in_order(frontend, match_state),
                hover: crate::app::input::entity_pick::cursor_hover_object(
                    platform,
                    frontend,
                    match_state,
                ),
            },
        )
    }
}

/// The cursor feedback for this frame's `targets`. Its action asks the live
/// objects, so it is answered with the world home and kept for the draws
/// beside a lent tick (`sim_host::home_answer`).
pub(crate) fn current_cursor_feedback_kind(
    platform: &PlatformState,
    renderer: &RendererState,
    frontend: &FrontendState,
    match_state: &MatchState,
    persistence: &PersistenceState,
    targets: &CursorTargets,
) -> Option<CursorFeedbackKind> {
    crate::app::match_runtime::sim_host::home_answer(
        &match_state.sim_runtime,
        &match_state.input.cursor_feedback_seen,
        || {
            find_cursor_feedback_kind(
                platform,
                renderer,
                frontend,
                match_state,
                persistence,
                targets,
            )
        },
    )
}

/// Ask, with the world home, every question a draw answers from a kept
/// answer beside a lent tick (`sim_host::home_answer`): the cursor's targets
/// and action, the ferry's armed drop and the planning hover. Asked before
/// each tick leaves (`sim_tick::advance_one_simulation_frame`), when no draw
/// may find the world home until the ticks stop being lent.
pub(crate) fn answer_kept_questions(
    platform: &PlatformState,
    renderer: &RendererState,
    frontend: &FrontendState,
    match_state: &MatchState,
    process_assets: &ProcessAssets,
    persistence: &PersistenceState,
) {
    let targets = CursorTargets::read(platform, frontend, match_state);
    current_cursor_feedback_kind(
        platform,
        renderer,
        frontend,
        match_state,
        persistence,
        &targets,
    );
    crate::app::input::ferry::armed_click_accepted(match_state);
    crate::app::input::guard_zone::armed_click_accepted(match_state);
    crate::app::input::planning_mode::hover_node(
        platform,
        renderer,
        frontend,
        match_state,
        persistence,
    );
    crate::app::input::tooltips::answer_kept_tactical_tip(
        platform,
        renderer,
        frontend,
        match_state,
        process_assets,
        persistence,
    );
}

fn find_cursor_feedback_kind(
    platform: &PlatformState,
    renderer: &RendererState,
    frontend: &FrontendState,
    match_state: &MatchState,
    persistence: &PersistenceState,
    targets: &CursorTargets,
) -> Option<CursorFeedbackKind> {
    // State_Machine entry (`StateMachine__EnterPause` 0x00683EB0) sets the
    // normal arrow (`SetCursor(0)`) for the whole modal.
    if match_state.match_presentation.in_game_menu.is_open() {
        return None;
    }
    let (x, y) = (match_state.input.cursor_x, match_state.input.cursor_y);
    if let Some(kind) = scroll_or_arrow_cursor(
        over_radar_top_button(
            platform,
            renderer,
            &frontend.screen,
            match_state,
            persistence,
        ) || command_bar_arrow_hit(
            crate::app::state::sidebar_frame(
                platform,
                persistence,
                renderer,
                &frontend.screen,
                &match_state.match_presentation.sidebar_layout_spec,
            ),
            x,
            y,
        ),
        crate::app::input::camera::right_drag_pan_cursor_state(
            platform,
            renderer,
            &frontend.screen,
            match_state,
            persistence,
        ),
        match_state.input.captured_cursor(),
        crate::app::input::camera::edge_scroll_cursor_state(
            platform,
            renderer,
            &frontend.screen,
            match_state,
            persistence,
        ),
    ) {
        return kind;
    }
    if let Some(radar) =
        crate::app::input::radar::cursor(platform, renderer, frontend, match_state, persistence)
    {
        use crate::app::input::radar::RadarCursor;
        return match radar {
            RadarCursor::Kept => match_state.input.shown_cursor(),
            RadarCursor::Arrow => None,
            RadarCursor::Mini(id) => Some(CursorFeedbackKind::Minimap(id)),
        };
    }
    if current_sidebar_view_hit(
        platform,
        renderer,
        &frontend.screen,
        match_state,
        persistence,
    ) {
        return match_state.input.sidebar_cursor();
    }
    let (x, y) = crate::app::presentation::super_timers::cursor_in_view(
        platform,
        renderer,
        &frontend.screen,
        match_state,
        persistence,
    );
    if match_state
        .match_presentation
        .super_timer_dock
        .over_toggle(x, y)
    {
        return Some(CursorFeedbackKind::Default);
    }
    if match_state.input.skirmish_spawn.is_some()
        && super::camera::spawn_pointer_world_point(
            platform,
            renderer,
            &frontend.screen,
            match_state,
            persistence,
        )
        .is_some()
    {
        return Some(CursorFeedbackKind::Deploy);
    }
    let runtime = match_state.sim_runtime.runtime();
    let selected = runtime.map_or(
        std::borrow::Cow::Borrowed(targets.selected.as_slice()),
        |rt| {
            crate::sim::seat_interface::projected_order_selection(
                &rt.simulation,
                crate::app::state::active_rules(frontend, match_state),
                &targets.selected,
                targets
                    .hover
                    .and_then(HoverObject::techno)
                    .map(|target| target.stable_id),
            )
        },
    );
    let selected = selected.as_ref();
    // Superweapon targeting cursor takes precedence over building placement.
    // Sidebar/minimap hits are already short-circuited above, so the SW reticle
    // only renders on the tactical map. DetermineAction answers the armed
    // superweapon only with nothing selected (`0x00692610..0x00692673`); with
    // a selection the best object's What_Action answers below.
    let pointer_mode = match_state.input.targeting.tactical_pointer_mode(
        match_state
            .match_presentation
            .sidebar_gadget_state
            .order_modes(),
        selected.is_empty(),
    );
    if let crate::sim::seat_targeting::TacticalPointerMode::SuperWeapon(section) = pointer_mode {
        if let Some(runtime) = match_state.sim_runtime.runtime()
            && let Some(owner) = preferred_local_owner_name(match_state)
                .and_then(|name| runtime.simulation.interner().get(&name))
            && let Some(sw_type) = runtime.simulation.interner().get(section)
        {
            let cell = crate::app::match_runtime::sim_tick::screen_point_to_world_cell(
                match_state,
                match_state.input.cursor_x,
                match_state.input.cursor_y,
            );
            let allowed = runtime
                .simulation
                .super_weapon_target_check(&runtime.resources.rules, owner, sw_type, cell, false)
                .is_ok();
            // Ares SWTypeExt::ExtData::WhatAction 10033EB0 (hook 0x6CEF84):
            // a handled type shows its Cursor or NoCursor.
            if let Some(cursor) =
                super::ares_cursor::super_weapon_cursor(&runtime.resources.rules, section, allowed)
            {
                return Some(CursorFeedbackKind::SuperWeaponTarget(
                    super::ares_cursor::cursor_id(cursor, false),
                ));
            }
            if !allowed {
                return Some(CursorFeedbackKind::SuperWeaponTarget(CursorId::Default));
            }
        }
        if !crate::app::input::commands::super_weapon_pointer_target_at_cursor_is_valid(
            platform,
            frontend,
            match_state,
            section,
        ) {
            return Some(CursorFeedbackKind::SuperWeaponTarget(
                CursorId::NoForceShield,
            ));
        }
        let cursor_id = crate::app::state::active_rules(frontend, match_state)
            .and_then(|r| r.super_weapon(section))
            .and_then(|sw| sw.action.as_deref())
            .and_then(super_weapon_cursor_id)
            .unwrap_or(CursorId::Default);
        return Some(CursorFeedbackKind::SuperWeaponTarget(cursor_id));
    }
    if let Some(preview) = match_state.input.targeting.preview() {
        return Some(if preview.valid {
            CursorFeedbackKind::PlaceValid
        } else {
            CursorFeedbackKind::PlaceInvalid
        });
    }
    if match_state.input.targeting.armed_building_type().is_some() {
        return Some(CursorFeedbackKind::Invalid);
    }
    let sim = &runtime?.simulation;
    // DetermineAction's no-selection path keeps Repair/Sell only when no
    // armed Super overrides it. Use the same priority as the release owner;
    // its target admission still supplies wrench/dollar or refusal feedback.
    if matches!(
        pointer_mode,
        crate::sim::seat_targeting::TacticalPointerMode::RepairSell
    ) {
        let repair = match_state
            .match_presentation
            .sidebar_gadget_state
            .repair_mode_on;
        let (wx, wy) = crate::app::match_runtime::sim_tick::screen_point_to_world(
            &match_state.input,
            match_state.input.cursor_x,
            match_state.input.cursor_y,
        );
        // Ares 3.0 10057E70 (hook 0x6929FC): an own sellable Unit or
        // Aircraft answers SellUnit.
        if !repair
            && crate::app::input::commands::own_sellable_unit_under_point(
                platform,
                frontend,
                match_state,
                wx,
                wy,
            )
            .is_some()
        {
            return Some(CursorFeedbackKind::SellUnit);
        }
        let valid = if repair {
            crate::app::input::commands::own_repairable_building_under_point(
                platform,
                frontend,
                match_state,
                wx,
                wy,
            )
            .is_some()
        } else {
            crate::app::input::commands::own_sellable_building_under_point(
                platform,
                frontend,
                match_state,
                wx,
                wy,
            )
            .is_some()
                || crate::app::input::commands::sell_wall_under_cursor_is_eligible(
                    platform,
                    frontend,
                    match_state,
                )
        };
        return Some(if repair {
            CursorFeedbackKind::RepairMode(valid)
        } else {
            CursorFeedbackKind::SellMode(valid)
        });
    }
    // DetermineAction's power arm (`0x00692815`, Ares `1005C790`): the
    // Ares cursor table (10057F10) draws its TogglePower/NoTogglePower
    // entries.
    if matches!(
        pointer_mode,
        crate::sim::seat_targeting::TacticalPointerMode::Power
    ) {
        let kind = CursorFeedbackKind::TogglePower(
            super::power_mode::building_under_cursor(platform, frontend, match_state).is_some(),
        );
        return Some(super::ares_cursor::tactical(
            kind,
            &crate::sim::seat_cursor::ares_cursor::CursorOverrides::default(),
            0,
            crate::app::state::active_rules(frontend, match_state),
        ));
    }
    // No early return for an empty selection here. `242c79ad0` carried
    // `if selected.is_empty() { return None; }` (no comment, no native
    // backing), which made the no-selection arm below unreachable and showed
    // the plain arrow over every hovered object. gamemd resolves the object
    // under the cursor for an empty selection too — DetermineAction's
    // `0x00692673` arm answers action 7, row 17 (Select) — so the arm below
    // answers instead. See `no_selection_cursor`.
    // VERA ferry: the armed drop click shows the unload cursor, or its
    // refusal where the click would give no transport a route. With the
    // waypoint key held the click is a waypoint: the Move cursor, or its
    // refusal on a cell no selected transport can move to.
    if match_state.input.ferry.armed() {
        let refused = crate::app::input::ferry::armed_click_accepted(match_state) == Some(false);
        let waypoint = match_state.input.ferry.waypoint_click();
        return Some(match (waypoint, refused) {
            (true, false) => CursorFeedbackKind::Move,
            (true, true) => CursorFeedbackKind::Invalid,
            (false, false) => CursorFeedbackKind::Deploy,
            (false, true) => CursorFeedbackKind::NoDeploy,
        });
    }
    // VERA guard zone: the armed area click shows the guard-area cursor, or
    // its refusal outside the playfield.
    if match_state.input.guard_zone.armed() {
        let refused =
            crate::app::input::guard_zone::armed_click_accepted(match_state) == Some(false);
        return Some(if refused {
            CursorFeedbackKind::Invalid
        } else {
            CursorFeedbackKind::GuardArea
        });
    }
    // PlanMgr63AC41 selects native action0 over a planning node.
    if crate::app::input::planning_mode::node_at_cursor(
        platform,
        renderer,
        frontend,
        match_state,
        persistence,
    )
    .is_some()
    {
        return Some(CursorFeedbackKind::Default);
    }
    // DetermineAction's no-selection arm, reached once the node hover
    // (0x00692F76) passes: beacon mode answers 0x3C over any Cell
    // (0x006929AF), else a beacon's Cell answers 0x3D, row 0x11 like Select
    // (0x006927BC..0x006927C5). The planning byte +0x11B3 whose arm
    // (0x006928A9) would replace 0x3D is never set in YR: its only write of
    // 1, SetWaypointMode 0x004AC7A7, is only ever called with 0.
    if selected.is_empty() {
        if crate::app::input::beacon::mode_active(&match_state.match_presentation) {
            return Some(CursorFeedbackKind::PlaceBeacon);
        }
        let cell = crate::app::match_runtime::sim_tick::screen_point_to_world_cell(
            match_state,
            match_state.input.cursor_x,
            match_state.input.cursor_y,
        );
        if crate::app::input::beacon::beacon_at_cell(match_state, cell) {
            return Some(CursorFeedbackKind::Select);
        }
    }
    let cell = crate::app::match_runtime::sim_tick::screen_point_to_world_cell(
        match_state,
        match_state.input.cursor_x,
        match_state.input.cursor_y,
    );
    // The cursor update asks the Cell's What_Action with mouse-over set
    // (`0x0069300B`).
    let query = action_query(frontend, match_state, sim, selected, true);
    // Ares DisplayClass_SetAction_CustomCursor 10057F10 (hook 0x4AB35A)
    // draws the What_Action answer with the cursor its hooks chose.
    let ares = |kind: CursorFeedbackKind, overrides: &crate::sim::seat_cursor::ares_cursor::CursorOverrides| {
        super::ares_cursor::tactical(kind, overrides, selected.len(), query.rules)
    };
    // Over a shrouded or fogged Cell no object is offered, and the Cell's
    // What_Action answers, drawn through the shrouded switch over shroud.
    if !query.cell_visible(cell) {
        let shrouded = query.cell_shrouded(cell);
        let (kind, overrides) = query.selection_action(cell, None);
        return kind.map(|kind| {
            let kind: CursorFeedbackKind = kind.into();
            let kind = if shrouded {
                shrouded_cell_feedback(kind, query.lead_moves_to_shroud())
            } else {
                kind
            };
            ares(kind, &overrides)
        });
    }
    let owner = preferred_local_owner_name(match_state)?;
    let hover_object = targets.hover;
    if selected.is_empty() {
        let fog = (!match_state.sandbox_full_visibility).then(|| sim.fog());
        let player = sim.interner().get(&owner);
        let hover = hover_object.and_then(HoverObject::techno).filter(|hover| {
            sim.entities().get(hover.stable_id).is_some_and(|entity| {
                !crate::sim::seat_cursor::no_selection_refuses_select(entity, fog, player)
            })
        });
        return crate::sim::seat_cursor::no_selection_cursor(hover.as_ref()).map(Into::into);
    }
    let (kind, overrides) = query.selection_action(cell, hover_object);
    kind.map(|kind| ares(kind.into(), &overrides))
}

pub(crate) fn action_query<'a>(
    frontend: &'a FrontendState,
    match_state: &'a MatchState,
    sim: &'a crate::sim::world::Simulation,
    selected: &'a [u64],
    mouse_over: bool,
) -> ActionQuery<'a> {
    let force_move_key = super::dispatch::is_alt_held(&match_state.input);
    let modifier = crate::sim::seat_interface::resolve_order_modifiers_for_selection(
        sim,
        crate::app::state::active_rules(frontend, match_state),
        selected,
        super::dispatch::is_ctrl_held(&match_state.input),
        super::dispatch::is_shift_held(&match_state.input),
        force_move_key,
    );
    ActionQuery {
        sim,
        control: sim.control_projection(),
        rules: crate::app::state::active_rules(frontend, match_state),
        overlays: crate::app::state::active_overlay_registry(frontend, match_state),
        viewer: preferred_local_owner_name(match_state)
            .and_then(|owner| sim.interner().get(&owner)),
        selected,
        modifier,
        force_move_key,
        force_fire_key: super::dispatch::is_ctrl_held(&match_state.input),
        order_mode: match_state.input.queued_order_mode,
        planning: match_state.input.planning.active(),
        mouse_over,
        full_visibility: match_state.sandbox_full_visibility,
    }
}



/// `DisplayClass::SetCursorFromAction @ 0x004AAE90`'s shrouded switch (byte
/// table `0x004AB838`, jump table `0x004AB7D0`, entered at `0x004AB35A`) for
/// the tactical cursor over a Cell its player's map shrouds, as the answer
/// whose main row it draws: Attack (5) takes Move's row 18, Enter, Harvest
/// and Sabotage row 0, and NoMove row 18 when the first selected object's
/// type has MoveToShroud (`0x004AB3EC..0x004AB42B`). Move, GuardArea and
/// attack-move keep their rows. The radar draws the same switch with its
/// mini set ([`crate::app::input::radar::RadarAction::cursor`]).
pub(crate) fn shrouded_cell_feedback(
    kind: CursorFeedbackKind,
    lead_moves_to_shroud: bool,
) -> CursorFeedbackKind {
    use CursorFeedbackKind as Kind;
    match kind {
        Kind::EnemyUnit | Kind::EnemyStructure | Kind::EnemyOutOfRange => Kind::Move,
        Kind::Invalid if lead_moves_to_shroud => Kind::Move,
        Kind::Enter | Kind::EnterTunnel | Kind::Harvest | Kind::Demolish => Kind::Default,
        other => other,
    }
}

/// Map a game-state cursor intent to the visual CursorId to display.
/// Returns None for feedback kinds that use procedural visuals instead of a software cursor
/// (e.g. building placement preview).
/// Alias mappings live here: FriendlyUnit→Select, etc.
pub(crate) fn cursor_id_for_feedback(kind: CursorFeedbackKind) -> Option<CursorId> {
    match kind {
        CursorFeedbackKind::Default => Some(CursorId::Default),
        // Row 17 — the empty-selection select answer of DetermineAction's
        // no-selection arm (action 7, 0x00692670).
        CursorFeedbackKind::Select => Some(CursorId::Select),
        CursorFeedbackKind::FriendlyUnit | CursorFeedbackKind::FriendlyStructure => {
            Some(CursorId::Select)
        }
        CursorFeedbackKind::Move => Some(CursorId::Move),
        CursorFeedbackKind::AttackMove => Some(CursorId::AttackMove),
        CursorFeedbackKind::GuardArea => Some(CursorId::GuardArea),
        CursorFeedbackKind::EnemyUnit | CursorFeedbackKind::EnemyStructure => {
            Some(CursorId::Attack)
        }
        // Harvest and out-of-range attack share cursor row 21 — the action
        // switch falls through from the attack case straight into the harvest
        // case, so both land on the same row.
        CursorFeedbackKind::EnemyOutOfRange | CursorFeedbackKind::Harvest => {
            Some(CursorId::AttackOutOfRange)
        }
        CursorFeedbackKind::Invalid | CursorFeedbackKind::NoIvanBomb => Some(CursorId::NoMove),
        CursorFeedbackKind::PlaceValid | CursorFeedbackKind::PlaceInvalid => None,
        CursorFeedbackKind::Scroll(dir) => Some(scroll_dir_to_cursor_id(dir)),
        CursorFeedbackKind::ScrollBlocked(dir) => Some(blocked_scroll_dir_to_cursor_id(dir)),
        // Cursor-table row 61, mouse.sha frame 385.
        CursorFeedbackKind::Pan => Some(CursorId::Pan),
        // Rows 62..69, frames 386..393 — a set of their own, NOT the barred
        // edge-scroll rows, which are rows 9..16 / frames 10..17 and carry
        // edge-anchored hotspots instead of centre/centre.
        CursorFeedbackKind::PanBlocked(dir) => Some(pan_dir_to_cursor_id(dir)),
        // The radar's own mini set travels in the payload: its action's row
        // ([`crate::app::input::radar::cursor`]), or the plain arrow mini.
        CursorFeedbackKind::Minimap(id) => Some(id),
        CursorFeedbackKind::Enter | CursorFeedbackKind::EnterTunnel | CursorFeedbackKind::Grind => {
            Some(CursorId::Enter)
        }
        CursorFeedbackKind::NoEnter => Some(CursorId::NoEnter),
        // RESIDUAL (dormant, retail rules set `Carryall=` only on HIND):
        // `SetCursorFromAction @ 0x004AAE90` sends action 0x11 to row 0x3C
        // (`0x004AB45A`, frame 384); VERA draws row 0x36 (frame 329).
        CursorFeedbackKind::Tote => Some(CursorId::Tote),
        // `SetCursorFromAction @ 0x004AAE90` sends Heal (0x1B) to row 0x3C
        // (`0x004AB45A`), the row NoTogglePower draws.
        CursorFeedbackKind::Heal => Some(CursorId::NoTogglePower),
        CursorFeedbackKind::EngineerDamage => Some(CursorId::EngineerRepair),
        CursorFeedbackKind::RepairAction(valid) => Some(if valid {
            CursorId::Repair
        } else {
            CursorId::NoRepair
        }),
        CursorFeedbackKind::Demolish | CursorFeedbackKind::WeaponDemolish => {
            Some(CursorId::Demolish)
        }
        CursorFeedbackKind::AirStrike => Some(CursorId::AirStrike),
        // `DisplayClass::SetCursorFromAction @ 0x004AAE90`: action 0x35 ->
        // row 0x26, action 0x39 -> row 0x3B. NoIvanBomb (0x36) shares
        // NoMove's row 0x13 but retains its distinct input action.
        CursorFeedbackKind::IvanBomb => Some(CursorId::IvanBomb),
        CursorFeedbackKind::DisarmBomb => Some(CursorId::Disarm),
        CursorFeedbackKind::Detonate => Some(CursorId::Demolish),
        CursorFeedbackKind::Deploy => Some(CursorId::Deploy),
        CursorFeedbackKind::NoDeploy => Some(CursorId::NoDeploy),
        // Sidebar repair mode: gamemd's repair-mode arm (DetermineAction
        // 0x006927CD..0x0069280D, the flag at MouseClass+0x11B0) answers
        // action 10 for an own repairable object — row 34, frames 170-189 —
        // and action 15 (NoRepair) otherwise. Row 33 (frames 150-169) is the
        // engineer's hover-repair cursor, RepairAction's row — not this
        // mode's.
        CursorFeedbackKind::RepairMode(valid) => Some(if valid {
            CursorId::EngineerRepair
        } else {
            CursorId::NoRepair
        }),
        CursorFeedbackKind::SellMode(valid) => Some(if valid {
            CursorId::Sell
        } else {
            CursorId::NoSell
        }),
        // Action 0xD, the SellUnit row.
        CursorFeedbackKind::SellUnit => Some(CursorId::SellUnit),
        // Actions 0x21/0x22: rows 0x37 and 0x3C (`0x004AB884` switch).
        CursorFeedbackKind::TogglePower(valid) => Some(if valid {
            CursorId::TogglePower
        } else {
            CursorId::NoTogglePower
        }),
        CursorFeedbackKind::SuperWeaponTarget(id) => Some(id),
        // Row 0x4E: mouse.sha frames 435..449 at rate 4.
        CursorFeedbackKind::PlaceBeacon => Some(CursorId::Beacon),
        CursorFeedbackKind::AresAction(index) => Some(CursorId::Ares { index, mini: false }),
    }
}

fn scroll_dir_to_cursor_id(dir: ScrollDir) -> CursorId {
    match dir {
        ScrollDir::N => CursorId::ScrollN,
        ScrollDir::NE => CursorId::ScrollNE,
        ScrollDir::E => CursorId::ScrollE,
        ScrollDir::SE => CursorId::ScrollSE,
        ScrollDir::S => CursorId::ScrollS,
        ScrollDir::SW => CursorId::ScrollSW,
        ScrollDir::W => CursorId::ScrollW,
        ScrollDir::NW => CursorId::ScrollNW,
    }
}

/// Cursor-table rows 62..69, the right-drag pan's directional variants.
fn pan_dir_to_cursor_id(dir: ScrollDir) -> CursorId {
    match dir {
        ScrollDir::N => CursorId::PanN,
        ScrollDir::NE => CursorId::PanNE,
        ScrollDir::E => CursorId::PanE,
        ScrollDir::SE => CursorId::PanSE,
        ScrollDir::S => CursorId::PanS,
        ScrollDir::SW => CursorId::PanSW,
        ScrollDir::W => CursorId::PanW,
        ScrollDir::NW => CursorId::PanNW,
    }
}

fn blocked_scroll_dir_to_cursor_id(dir: ScrollDir) -> CursorId {
    match dir {
        ScrollDir::N => CursorId::NoMoveN,
        ScrollDir::NE => CursorId::NoMoveNE,
        ScrollDir::E => CursorId::NoMoveE,
        ScrollDir::SE => CursorId::NoMoveSE,
        ScrollDir::S => CursorId::NoMoveS,
        ScrollDir::SW => CursorId::NoMoveSW,
        ScrollDir::W => CursorId::NoMoveW,
        ScrollDir::NW => CursorId::NoMoveNW,
    }
}

/// Phase of the animated software cursor: MouseClass's `CurrentCursor` /
/// `CursorFrame` (+0x5560/+0x5568) and the cursor timer at `0x00ABF2A0`.
///
/// `MouseClass::SetCursor` (`0x005BDC80`) does nothing when the shape and its
/// small flag are unchanged; otherwise it zeroes `CursorFrame` and restarts the
/// timer with the row's rate, so a cursor change restarts its sequence at
/// frame 0. `MouseClass::Action` (`0x005BDDC0`), on every input pass, skips a
/// rate-0 row; once the timer has run out it advances exactly **one** frame
/// (`(CursorFrame + 1) % count`) and restarts the timer from now, so a stall
/// makes the animation lag instead of skipping frames. The timer counts
/// `WallClock__Get16msBucket` (`0x006C8C40`, `timeGetTime() >> 4`) buckets:
/// it starts at the current bucket and runs out when `bucket - start >= rate`,
/// so the first step after a change comes 1..16 ms early against plain
/// milliseconds. In skirmish and campaign gamemd runs that input pass once per
/// `Main_Tick` (`Main__ThrottleFrame` `0x0055E160` polls `GScreenClass::Input`
/// only in network modes), so at slow game speeds a step waits for the next
/// tick; VERA steps on the next drawn frame instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CursorAnimation {
    shape: Option<CursorId>,
    frame: usize,
    /// The 16 ms bucket the cursor timer last started in.
    anchor_bucket: u64,
    /// When the next draw steps the frame; `None` for a still shape.
    next_step_ms: Option<u64>,
}

impl CursorAnimation {
    pub(crate) const fn new() -> Self {
        Self {
            shape: None,
            frame: 0,
            anchor_bucket: 0,
            next_step_ms: None,
        }
    }

    /// Resolve the frame index to draw for `id` at `now_ms`, updating the phase.
    pub(crate) fn advance(
        &mut self,
        id: CursorId,
        frame_count: usize,
        interval_ms: u64,
        now_ms: u64,
    ) -> usize {
        let now = now_ms / CURSOR_TIMER_UNIT_MS;
        let rate = interval_ms / CURSOR_TIMER_UNIT_MS;
        let animated = frame_count > 1 && rate > 0;
        if self.shape != Some(id) {
            self.shape = Some(id);
            self.frame = 0;
            self.anchor_bucket = now;
            self.next_step_ms = animated.then(|| (now + rate) * CURSOR_TIMER_UNIT_MS);
            return 0;
        }
        if !animated {
            self.next_step_ms = None;
            return 0;
        }
        if now.saturating_sub(self.anchor_bucket) >= rate {
            self.frame = (self.frame + 1) % frame_count;
            self.anchor_bucket = now;
        }
        self.next_step_ms = Some((self.anchor_bucket + rate) * CURSOR_TIMER_UNIT_MS);
        self.frame
    }

    /// The index of the frame of `sequence` to draw for cursor `id` right
    /// now, updating the phase.
    ///
    /// The id is part of the query because the phase is keyed on it: asking
    /// for a different cursor than last frame restarts that cursor's
    /// animation.
    pub(crate) fn frame_index(
        &mut self,
        id: CursorId,
        sequence: &SoftwareCursorSequence,
    ) -> Option<usize> {
        if sequence.frames.is_empty() {
            return None;
        }
        let now_ms = cursor_animation_now_ms();
        Some(self.advance(id, sequence.frames.len(), sequence.interval_ms, now_ms))
    }

    /// Whether the drawn cursor's next frame is due: the next draw would
    /// step it.
    pub(crate) fn step_due(&self) -> bool {
        self.next_step_ms
            .is_some_and(|next| cursor_animation_now_ms() >= next)
    }
}

fn cursor_animation_now_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(Instant::now)
        .elapsed()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

/// The cursor `ScrollClass::Action @ 0x006922E0` leaves before the later
/// checks: it runs UpdateMouseScrolling (`0x00692F30`) first, then
/// `TabClass::Action`, whose arrow over the command bar (`0x006D06FD`) and
/// whose path to `RadarClass::AI` through `SidebarClass::Action`
/// (`0x006A7780`) and `PowerClass::AnimationTick` (`0x00640391`) write after
/// it. UpdateMouseScrolling writes the action cursor and the edge arrow only
/// inside its `capture == 0` else-arm: with the capture held, a right-drag pan
/// owns the cursor for as long as it owns the camera, and any other gesture
/// keeps the band's arrow or the last cursor. The active edge band is the
/// outermost pixel of the whole window, sidebar included. `None` leaves the
/// cursor to the later checks.
fn scroll_or_arrow_cursor(
    over_arrow_controls: bool,
    pan: Option<Option<ScrollDir>>,
    captured: Option<Option<CursorFeedbackKind>>,
    edge: Option<(ScrollDir, bool)>,
) -> Option<Option<CursorFeedbackKind>> {
    if over_arrow_controls {
        return Some(Some(CursorFeedbackKind::Default));
    }
    if let Some(blocked) = pan {
        return Some(Some(match blocked {
            Some(dir) => CursorFeedbackKind::PanBlocked(dir),
            None => CursorFeedbackKind::Pan,
        }));
    }
    if let Some(kind) = captured {
        return Some(kind);
    }
    edge.map(|(dir, blocked)| {
        Some(if blocked {
            CursorFeedbackKind::ScrollBlocked(dir)
        } else {
            CursorFeedbackKind::Scroll(dir)
        })
    })
}

/// `TabClass::Action @ 0x006D0680` sets the arrow (`0x006D06FD`) while the
/// mouse is on the command bar, whatever button is held: from the bar's
/// origin (`0xB0FC58`), the tactical view wide and 0x1E of its 32 rows high
/// (`0x006D06BD`).
fn command_bar_arrow_hit(frame: crate::ui::sidebar::SidebarFrame, x: f32, y: f32) -> bool {
    let (left, top, width, _) = frame.strip();
    crate::ui::sidebar::Rect {
        x: left as f32,
        y: top as f32,
        w: width as f32,
        h: (frame.strip_height_in_frame() * 0x1E / 32) as f32,
    }
    .contains(x, y)
}

/// `RadarClass::AI @ 0x00653850` sets the normal arrow (`SetCursor(0)`)
/// whenever the mouse is over the Diplomacy or Options button
/// (`0x00653865..0x006538F3`), on every pass and with any button held, after
/// the radar's own press drew its row: a radar press dragged onto them shows
/// the arrow too.
fn over_radar_top_button(
    platform: &PlatformState,
    renderer: &RendererState,
    screen: &GameScreen,
    match_state: &MatchState,
    persistence: &PersistenceState,
) -> bool {
    crate::app::presentation::sidebar_render::current_sidebar_view(&match_state.match_presentation)
        .is_some_and(|view| {
            top_button_hit(
                crate::app::state::sidebar_frame(
                    platform,
                    persistence,
                    renderer,
                    screen,
                    &match_state.match_presentation.sidebar_layout_spec,
                ),
                view.top_buttons.iter().map(|button| button.rect),
                match_state.input.cursor_x,
                match_state.input.cursor_y,
            )
        })
}

/// Whether (`x`, `y`) lies in one of `rects`, placed by `frame`: left and
/// top inclusive, right and bottom exclusive (`0x0065388E..0x006538A9`).
fn top_button_hit(
    frame: crate::ui::sidebar::SidebarFrame,
    rects: impl IntoIterator<Item = crate::ui::sidebar::Rect>,
    x: f32,
    y: f32,
) -> bool {
    rects
        .into_iter()
        .any(|rect| frame.rect_to_frame(rect).contains(x, y))
}

pub(crate) fn current_sidebar_view_hit(
    platform: &PlatformState,
    renderer: &RendererState,
    screen: &GameScreen,
    match_state: &MatchState,
    persistence: &PersistenceState,
) -> bool {
    sidebar_view_hit(
        crate::app::state::sidebar_frame(
            platform,
            persistence,
            renderer,
            screen,
            &match_state.match_presentation.sidebar_layout_spec,
        ),
        match_state.input.cursor_x,
        match_state.input.cursor_y,
    )
}

fn sidebar_view_hit(frame: crate::ui::sidebar::SidebarFrame, cursor_x: f32, cursor_y: f32) -> bool {
    // The bottom command-bar surface owns its spacer and unused slots too,
    // even when the bar is closed (#2627). Reuse its frame-space bounds so
    // world cursor queries stop at the same boundary as drawing and clicks.
    let (x, y, w, h) = frame.strip();
    let strip_rect = crate::ui::sidebar::Rect {
        x: x as f32,
        y: y as f32,
        w: w as f32,
        h: h as f32,
    };
    // The sidebar's zone is shifted 10 pixels toward the battlefield (left
    // for the original's column on the right) and stops 10 pixels short of
    // both its ends.
    use crate::ui::sidebar::{Edge, Rect};
    let (x, y, w, h) = frame.column();
    let (x, y, w, h) = (x as f32, y as f32, w as f32, h as f32);
    let (x, y, w, h) = match frame.places().side {
        Edge::Left => (x + 10.0, y + 10.0, w, h - 20.0),
        Edge::Right => (x - 10.0, y + 10.0, w, h - 20.0),
        Edge::Top => (x + 10.0, y + 10.0, w - 20.0, h),
        Edge::Bottom => (x + 10.0, y - 10.0, w - 20.0, h),
    };
    let panel_rect = Rect { x, y, w, h };
    strip_rect.contains(cursor_x, cursor_y) || panel_rect.contains(cursor_x, cursor_y)
}

/// Map a SuperWeaponType `Action=` INI string to its targeting cursor.
///
/// Action strings come from `[SWType] Action=` in rulesmd.ini. Cursor
/// frame ranges are pre-loaded in `render/cursor_atlas.rs`.
///
/// Returns `None` for any unrecognized string. Caller should fall back to
/// `CursorId::Default`.
pub(crate) fn super_weapon_cursor_id(action: &str) -> Option<CursorId> {
    match action {
        "Attack" => Some(CursorId::Attack),
        "Nuke" => Some(CursorId::Nuke),
        "ChronoSphere" => Some(CursorId::Chronosphere),
        "ChronoWarp" => Some(CursorId::Chronosphere),
        "IronCurtain" => Some(CursorId::IronCurtain),
        "LightningStorm" => Some(CursorId::LightningStorm),
        "ParaDrop" => Some(CursorId::Paradrop),
        "AmerParaDrop" => Some(CursorId::Paradrop),
        "PsychicDominator" => Some(CursorId::PsychicDominator),
        "SpyPlane" => Some(CursorId::SpyPlane),
        "GeneticConverter" => Some(CursorId::GeneticMutator),
        "ForceShield" => Some(CursorId::ForceShield),
        "PsychicReveal" => Some(CursorId::PsychicReveal),
        // VERA's Tiberian Sun Ion Cannon action (Firestorm 2.0 action 37).
        // RESIDUAL: Firestorm's own ion cursor art is not in YR's mouse
        // shapes, so it aims with the Attack cursor.
        "IonCannon" => Some(CursorId::Attack),
        _ => None,
    }
}

/// `cursor_confined` clips the OS pointer to the window rectangle ('s
/// edge-scroll lock), so it cannot leave the game while the player scrolls the
/// map. The clip needs the game in front: a window that starts behind the
/// launching terminal never receives a focus edge, so an unconditional
/// `ClipCursor` would trap the pointer inside a window the player cannot see.
/// The OS drops the clip on focus loss (alt-tab), so callers re-apply this on
/// every focus regain. A platform that cannot confine (some Wayland setups)
/// logs and leaves the cursor free rather than failing the frame.
pub(crate) fn apply_cursor_confinement(platform: &mut PlatformState) {
    apply_cursor_confinement_impl(platform, true);
}

/// Keep the player's cursor-lock choice alive every frame clips
/// continuously). `ClipCursor` is a *system-wide* setting the OS drops on
/// focus loss or the Windows key, so a one-shot apply silently stops working
/// mid-session. While the lock is on and the window is focused we re-assert the
/// clip each frame; while it is in the background we leave the pointer alone so
/// we never trap it inside another application. A cleared lock always releases.
/// Silent (no per-frame log spam), and a no-op once the OS clip already matches
/// what the player chose, so re-asserting per frame issues no `ClipCursor` call.
pub(crate) fn reassert_cursor_confinement(platform: &mut PlatformState) {
    if !platform.window_active && platform.cursor_confined {
        // Backgrounded: don't fight other apps; Focused(false) already released.
        return;
    }
    apply_cursor_confinement_impl(platform, false);
}

/// The OS pointer clip this thread currently holds, as `(left, top, right,
/// bottom)` in screen pixels, or `None` when the pointer is free.
/// `ClipCursor(NULL)` does not clear the clip to nothing: it resets it to the
/// window station's desktop, which is the virtual-screen union, so that value
/// reads back as "free".
#[cfg(target_os = "windows")]
fn current_cursor_clip() -> Option<(i32, i32, i32, i32)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClipCursor, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `rect` is a live local RECT for GetClipCursor to write; the
    // metric reads take no pointers.
    unsafe {
        if GetClipCursor(&mut rect) == 0 {
            return None;
        }
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let right = left + GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let bottom = top + GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if (rect.left, rect.top, rect.right, rect.bottom) == (left, top, right, bottom) {
            None
        } else {
            Some((rect.left, rect.top, rect.right, rect.bottom))
        }
    }
}

/// Whether the player's lock should hold the OS pointer right now. The clip is
/// a system-wide setting, so it may only stand while the game window owns the
/// foreground; a window launched behind the caller must leave the pointer free.
/// The browser holds no pointer.
#[cfg(not(all(feature = "wasm", target_arch = "wasm32", target_os = "unknown")))]
fn cursor_clip_wanted(cursor_confined: bool, window_foreground: bool) -> bool {
    cursor_confined && window_foreground
}

fn apply_cursor_confinement_impl(platform: &mut PlatformState, verbose: bool) {
    // Windows: clip to the client rectangle with the Win32 ClipCursor API.
    // winit's own grab path is deliberately not used here: `refresh_os_cursor`
    // clips a hidden cursor to a one-pixel box at the client centre
    // (winit window_state.rs, to keep the pointer off the taskbar), and VERA
    // hides the OS arrow whenever it draws mouse.shp, so `CursorGrabMode::Confined`
    // pins the pointer in place instead. Clipping the client rect directly is the
    // reliable form of the same thing.
    #[cfg(target_os = "windows")]
    {
        use raw_window_handle::RawWindowHandle;
        use std::ffi::c_void;
        use windows_sys::Win32::Foundation::{POINT, RECT};
        use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            ClipCursor, GetClientRect, GetForegroundWindow,
        };
        let handle = match platform.window.window_handle() {
            Ok(h) => h,
            Err(err) => {
                if verbose {
                    log::warn!("cursor confinement: no window handle ({err})");
                }
                platform.pointer_held = false;
                return;
            }
        };
        let RawWindowHandle::Win32(w) = handle.as_raw() else {
            platform.pointer_held = false;
            return;
        };
        let hwnd = w.hwnd.get() as *mut c_void;
        // The z-order truth: winit need not deliver a focus edge to a window
        // that starts behind its launcher, which would leave
        // `window_active` at its "starts true" default and trap the pointer
        // inside a window the player cannot see.
        // SAFETY: GetForegroundWindow takes no arguments; only its handle is compared.
        let window_foreground = unsafe { GetForegroundWindow() } == hwnd;
        let mut rect: RECT = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `hwnd` is winit's live window, and `rect`, `tl` and `br` are
        // live locals the calls write.
        unsafe {
            // Clip the *client* area, not the whole window: GetWindowRect would
            // include the title bar and the resize border, so the pointer could
            // still wander onto them. GetClientRect gives the drawable region in
            // window-local coords; ClientToScreen maps its corners into screen
            // space for ClipCursor. Both are in the same DPI-aware physical
            // pixels, so the rect matches what ClipCursor expects.
            GetClientRect(hwnd, &mut rect);
            let mut tl = POINT {
                x: rect.left,
                y: rect.top,
            };
            let mut br = POINT {
                x: rect.right,
                y: rect.bottom,
            };
            ClientToScreen(hwnd, &mut tl);
            ClientToScreen(hwnd, &mut br);
            // Clip to the *exact* client rectangle — do NOT inset. The game's
            // edge-scroll trigger is a one-pixel at-edge band (camera.rs
            // `edge_scroll_intent`: `x<=0 || x>=view_w-1 || y<=0 || y>=view_h-1`),
            // so the pointer must be able to reach the outer pixel
            // (x=0 / x=view_w-1). Insetting even 1px pins the pointer at
            // [1, view_w-2] and silently kills edge scrolling on all four sides.
            // The system arrow the clip edge used to expose is not suppressed
            // here. The OS arrow image has one owner,
            // `show_os_cursor_only_without_game_cursor`, and nothing re-asserts an
            // arrow inside the client area: Winit registers the window class with
            // a null cursor, so `DefWindowProc` has no arrow to restore for a
            // client hit. The validity check below still guards tiny windows from
            // an inverted rect.
            let clip = RECT {
                left: tl.x,
                top: tl.y,
                right: br.x,
                bottom: br.y,
            };
            // A not-yet-laid-out window reports a zero/empty client; clipping to
            // it would pin the pointer in place ("mouse won't move"), so defer
            // until the window has real geometry. The per-frame reassert picks it
            // up automatically once the window is sized.
            if clip.right <= clip.left || clip.bottom <= clip.top {
                if verbose {
                    log::info!(
                        "cursor confinement: client rect not ready ({},{},{},{}), deferring",
                        clip.left,
                        clip.top,
                        clip.right,
                        clip.bottom
                    );
                }
                platform.pointer_held = false;
                return;
            }
            // Only issue a call when the clip actually changes. Re-issuing
            // `ClipCursor` on a steady frame floods the queue with
            // `WM_MOUSEMOVE` (winit guards the same way in `refresh_os_cursor`),
            // and each spurious move re-runs the enter/leave bookkeeping that
            // decides who owns the pointer image.
            let wanted = if cursor_clip_wanted(platform.cursor_confined, window_foreground) {
                Some((clip.left, clip.top, clip.right, clip.bottom))
            } else {
                None
            };
            if current_cursor_clip() == wanted {
                platform.pointer_held = wanted.is_some();
                return;
            }
            if verbose {
                log::info!(
                    "cursor confinement: clipping to client ({},{},{},{}) confined={} foreground={}",
                    clip.left,
                    clip.top,
                    clip.right,
                    clip.bottom,
                    platform.cursor_confined,
                    window_foreground
                );
            }
            let ok = if wanted.is_some() {
                ClipCursor(&clip)
            } else {
                ClipCursor(std::ptr::null())
            };
            if ok == 0 && verbose {
                log::warn!("cursor confinement: ClipCursor failed");
            }
            platform.pointer_held = wanted.is_some() && ok != 0;
        }
    }
    // macOS: winit 0.30 refuses a Confined grab there, so the lock is VERA's
    // own: `hold_pointer_in_window` puts the pointer back each time it
    // leaves the client area of the active window.
    #[cfg(target_os = "macos")]
    {
        let _ = verbose;
        platform.pointer_held =
            cursor_clip_wanted(platform.cursor_confined, platform.window_active);
    }
    // The browser holds no pointer: winit cannot confine one there, and its
    // release calls `document.exitPointerLock`, which iOS WebKit lacks, so the
    // call threw through every frame and the page stayed black.
    #[cfg(all(feature = "wasm", target_arch = "wasm32", target_os = "unknown"))]
    {
        let _ = verbose;
        platform.pointer_held = false;
    }
    // Other platforms: use winit's Confined grab. On X11 this confines the
    // pointer to the window; on pure Wayland cursor confinement is unsupported
    // and set_cursor_grab returns an error, which we log and tolerate so the
    // frame is never blocked.
    #[cfg(not(any(
        target_os = "windows",
        target_os = "macos",
        all(feature = "wasm", target_arch = "wasm32", target_os = "unknown")
    )))]
    {
        use winit::window::CursorGrabMode;
        // Other backends expose focus through winit's activation edges; a
        // backgrounded window must leave the pointer free for other apps.
        let wanted = cursor_clip_wanted(platform.cursor_confined, platform.window_active);
        let mode = if wanted {
            CursorGrabMode::Confined
        } else {
            CursorGrabMode::None
        };
        let grabbed = platform.window.set_cursor_grab(mode);
        if let Err(err) = &grabbed {
            if verbose {
                log::warn!("cursor confinement unavailable on this platform: {err:#}");
            }
        }
        platform.pointer_held = wanted && grabbed.is_ok();
    }
}

/// Show or hide the system arrow over the window. On macOS winit hides it
/// only through the window's cursor rectangle, which AppKit applies while the
/// window is key and the pointer has moved since, so after a focus change, a
/// full-screen switch or a visit to the title bar the arrow can stand next to
/// mouse.shp; the app-wide `NSCursor` hide holds it hidden regardless.
/// Presentation-only.
pub(crate) fn set_os_cursor_visible(platform: &mut PlatformState, visible: bool) {
    platform.os_cursor_visible = Some(visible);
    platform.window.set_cursor_visible(visible);
    #[cfg(target_os = "macos")]
    super::mac_pointer::set_arrow_hidden(!visible);
}

/// The macOS half of the cursor lock, for a pointer that just left the client
/// area: put it back on the nearest point inside and move the game's cursor
/// there, so edge scrolling keeps reading the edge. An active full-screen
/// window below a camera housing does the same for the strip beside the
/// housing, lock or no lock: the pointer would otherwise pass the one row that
/// scrolls north and stand on black, out of the game's sight. True when it
/// did; false when nothing holds the pointer (the lock is off and it left
/// another way, the window is not active, or the platform clips the pointer
/// itself). Presentation-only.
pub(crate) fn hold_pointer_in_window(
    platform: &PlatformState,
    renderer: &RendererState,
    screen: &GameScreen,
    input: &mut MatchInputState,
) -> bool {
    #[cfg(target_os = "macos")]
    {
        let Some(pointer) = super::mac_pointer::pointer_in_view(&platform.window) else {
            return false;
        };
        let beside_housing = platform.window_active
            && pointer.in_strip_above(super::mac_pointer::strip_above_full_screen(
                &platform.window,
            ));
        if !platform.pointer_held && !beside_housing {
            return false;
        }
        let (x, y) = pointer.nearest_inside();
        let position = winit::dpi::LogicalPosition::new(x, y);
        if platform.window.set_cursor_position(position).is_err() {
            return false;
        }
        let physical = position.to_physical::<f64>(platform.window.scale_factor());
        crate::app::state::set_cursor_from_window(
            platform,
            renderer,
            screen,
            input,
            physical.x as f32,
            physical.y as f32,
        );
        true
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (platform, renderer, screen, input);
        false
    }
}

/// Re-read whether the pointer is over the client area when the window
/// becomes active. macOS reports leaving and entering only on movement, so a
/// window activated with the pointer elsewhere (a Dock click, Cmd-Tab) would
/// otherwise keep the last answer and hide the arrow away from the game.
pub(crate) fn refresh_pointer_in_client(platform: &mut PlatformState) {
    #[cfg(target_os = "macos")]
    if let Some(pointer) = super::mac_pointer::pointer_in_view(&platform.window) {
        platform.pointer_in_client = pointer.inside();
    }
    #[cfg(not(target_os = "macos"))]
    let _ = platform;
}

/// Drop the OS cursor clip entirely. Called on focus loss so alt-tab releases
/// the pointer instead of leaving it trapped over the game window (
/// behaviour). Presentation-only.
pub(crate) fn release_cursor_confinement(platform: &mut PlatformState) {
    platform.pointer_held = false;
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::ClipCursor;
        // SAFETY: a null rectangle is ClipCursor's documented release.
        unsafe {
            ClipCursor(std::ptr::null());
        }
    }
    // The browser holds none (`apply_cursor_confinement_impl`).
    #[cfg(not(any(
        target_os = "windows",
        all(feature = "wasm", target_arch = "wasm32", target_os = "unknown")
    )))]
    {
        // Best-effort: releasing an already-free grab can error on some
        // compositors (pure Wayland), which we tolerate so the per-frame
        // re-assert path never spams the log.
        let _ = platform
            .window
            .set_cursor_grab(winit::window::CursorGrabMode::None);
    }
}

/// Lock the cursor again on a click over the active window's client area,
/// when the player's Lock Cursor choice is on but the lock key freed it.
/// Presentation-only.
pub(crate) fn relock_cursor_on_click(
    platform: &mut PlatformState,
    options_profile: &RetailOptionsProfile,
) {
    if options_profile.lock_cursor && !platform.cursor_confined && platform.owns_pointer() {
        platform.cursor_confined = true;
        apply_cursor_confinement(platform);
    }
}

/// Flip the window cursor lock  and re-apply it immediately.
/// Bound to the runtime cursor-lock hotkey; never part of the sim or replay.
pub(crate) fn toggle_cursor_confinement(platform: &mut PlatformState) {
    platform.cursor_confined = !platform.cursor_confined;
    apply_cursor_confinement(platform);
    log::info!(
        "cursor confinement {}",
        if platform.cursor_confined {
            "enabled"
        } else {
            "disabled"
        }
    );
}

#[cfg(all(test, tests_app_input_a_c))]
mod tests {
    use super::super_weapon_cursor_id;
    use crate::app::types::{CursorFeedbackKind, CursorId};
    use crate::sim::seat_cursor::{
        ActionDistanceTarget, HoverTargetKind, HoverTargetKindWithId, select_best_for_action,
    };
    use crate::rules::ini_parser::IniFile;
    use crate::rules::ruleset::RuleSet;
    use crate::sim::world::Simulation;

    /// A window launched behind its caller never sees a focus edge; the lock
    /// must not hold the system pointer inside that non-foreground window.
    #[test]
    fn cursor_clip_stands_only_while_the_game_is_in_front() {
        assert!(super::cursor_clip_wanted(true, true));
        assert!(!super::cursor_clip_wanted(true, false));
        assert!(!super::cursor_clip_wanted(false, true));
        assert!(!super::cursor_clip_wanted(false, false));
    }

    #[test]
    fn command_bar_blocks_world_cursor_across_the_whole_strip() {
        let frame = crate::ui::sidebar::SidebarFrame::native(800, 600);
        // Both open and closed bars retain the bottom surface, including the
        // spacer and unused command slots, not just the live button gadgets.
        assert!(super::sidebar_view_hit(frame, 1.0, 568.0));
        assert!(super::sidebar_view_hit(frame, 300.0, 580.0));
        assert!(super::sidebar_view_hit(frame, 580.0, 599.0));
        assert!(!super::sidebar_view_hit(frame, 300.0, 567.0));
        assert!(!super::sidebar_view_hit(frame, 300.0, 600.0));
    }

    #[test]
    fn command_bar_cursor_boundary_tracks_sidebar_scale() {
        let frame = crate::ui::sidebar::SidebarFrame::new(1280, 720, 150);
        assert!(super::sidebar_view_hit(frame, 300.0, 672.0));
        assert!(!super::sidebar_view_hit(frame, 300.0, 671.0));
        assert!(super::sidebar_view_hit(frame, 300.0, 719.0));
        assert!(!super::sidebar_view_hit(frame, 300.0, 720.0));
    }

    /// NoIvanBomb (0x36) draws NoMove's row 19 but stays its own action,
    /// which the radar's keep table drops ([`crate::app::input::radar`]).
    #[test]
    fn a_refused_ivan_bomb_draws_the_no_move_row() {
        let refused_ivan =
            CursorFeedbackKind::from(crate::sim::seat_cursor::ivan_attack_feedback(crate::sim::seat_cursor::CursorAction::EnemyUnit, true, || true));
        assert_eq!(refused_ivan, CursorFeedbackKind::NoIvanBomb);
        assert_eq!(
            super::cursor_id_for_feedback(refused_ivan),
            Some(CursorId::NoMove)
        );
    }

    #[test]
    fn unit_delivery_superweapon_custom_action_uses_existing_paradrop_cursor() {
        let _ares = crate::rules::ares_switch::read_ares_way(true);
        let rules = crate::rules::ruleset::RuleSet::from_ini_with_fixed_art_for_test(
            &crate::rules::ini_parser::IniFile::from_str(
                "[SuperWeaponTypes]\n0=Delivery\n[Delivery]\nType=UnitDelivery\nAction=Custom\n",
            ),
            &crate::rules::ini_parser::IniFile::empty(),
        )
        .unwrap();
        let action = rules
            .super_weapon("Delivery")
            .unwrap()
            .action
            .as_deref()
            .unwrap();
        assert_eq!(super_weapon_cursor_id(action), Some(CursorId::Paradrop));
    }

    /// Rules for the cell-action and best-object contracts: one plain armed
    /// tank, one unarmed truck, one unit armed only through `Secondary=`.
    fn cell_action_rules() -> RuleSet {
        let ini = IniFile::from_str(
            "[InfantryTypes]\n\
             [VehicleTypes]\n\
             0=MTNK\n\
             1=TRUCKA\n\
             2=SREF\n\
             [AircraftTypes]\n\
             [BuildingTypes]\n\
             [MTNK]\n\
             Strength=300\n\
             Primary=105mm\n\
             [TRUCKA]\n\
             Strength=150\n\
             [SREF]\n\
             Strength=200\n\
             Secondary=105mm\n\
             [WeaponTypes]\n\
             0=105mm\n\
             [105mm]\n\
             Damage=60\n\
             Range=5\n",
        );
        RuleSet::from_ini(&ini).expect("cell action rules")
    }

    fn stationary_attack_fixture() -> (Simulation, RuleSet, u64) {
        stationary_attack_fixture_with_overrides("")
    }

    fn stationary_attack_fixture_with_overrides(extra: &str) -> (Simulation, RuleSet, u64) {
        // Keep overrides in the same physical body. Appending a second
        // [TANK] is not a rules layer and does not replace its first body.
        let rules = RuleSet::from_ini(&crate::sim::arena_fixture::clear_ground_ini(
            &(r#"
[InfantryTypes]
0=GI
[VehicleTypes]
0=TANK
[BuildingTypes]
0=TOWER
1=HOUSE
[TANK]
Strength=300
Primary=GUN
Secondary=LONG
Speed=6
SpeedType=Track
MovementZone=Normal
Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}
[TOWER]
Strength=500
Primary=GUN
Foundation=1x1
[HOUSE]
Strength=500
CanBeOccupied=yes
CanOccupyFire=yes
MaxNumberOccupants=10
Foundation=2x2
[GI]
Strength=100
Speed=4
SpeedType=Foot
MovementZone=Normal
Locomotor={4A582744-9839-11d1-B709-00A024DDAFD1}
Primary=GUN
OccupyWeapon=GUN
Occupier=yes
[GUN]
Damage=60
Range=5
Projectile=SHOT
Warhead=AP
[LONG]
Damage=60
Range=30
Projectile=SHOT
Warhead=AP
[SHOT]
AG=yes
AA=no
Inviso=yes
SubjectToElevation=no
[Warheads]
0=AP
[AP]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
"#
            .replacen("[TANK]\n", &format!("[TANK]\n{extra}"), 1)),
        ))
        .unwrap();
        let mut sim = Simulation::new();
        sim.resolve_type_handles(&rules);
        let tank = sim
            .spawn_object("TANK", "Americans", 2, 2, 0, &rules)
            .unwrap();
        sim.session_mut_for_test().set_game_mode(
            crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true),
        );
        let house = Some(sim.entities().get(tank).unwrap().owner());
        sim.session_mut_for_test().set_current_house_for_test(house);
        // Later objects use ordinary Unlimbo: supply clear rules, playfield,
        // terrain and navigation through the shared component-arena owner.
        crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
        (sim, rules, tank)
    }

    #[test]
    fn bunker_attack_actions_follow_native_entry_and_display_corpus() {
        use crate::sim::seat_interface::{AttackAction, armed_action, attack_action};
        use crate::sim::combat::TargetKind;
        use crate::sim::docking::bunker_link::BunkerLink;
        let corpus: serde_json::Value = serde_json::from_str(crate::test_fixture::text(
            "tools/spatial_oracle/bunker_attack_action.json",
        ))
        .unwrap();
        for row in corpus["rows"]
            .as_array()
            .unwrap()
            .iter()
            .chain(corpus["display_controls"].as_array().unwrap())
        {
            let case = &row["input"];
            let (mut sim, rules, actor) = stationary_attack_fixture();
            if case["installed"].as_bool().unwrap() {
                sim.entity_mut_for_test(actor)
                    .unwrap()
                    .bunker
                    .set_bunker_link_for_test(BunkerLink::Installed(99));
            }
            // Active rearm never belongs to WhatAction's control/range gate.
            sim.entity_mut_for_test(actor)
                .unwrap()
                .seldom
                .rearm_timer
                .set_for_test(crate::sim::timer::CdTimer::started(0, 999));
            let x = if case["in_range"].as_bool().unwrap() {
                4
            } else {
                20
            };
            let target = if case["route"] == "cell" {
                TargetKind::Cell(x, 2)
            } else {
                let owner = if case["relation"] == "own" {
                    "Americans"
                } else {
                    "Soviets"
                };
                TargetKind::Entity(sim.spawn_object("TANK", owner, x, 2, 0, &rules).unwrap())
            };
            let expected = match row["action"].as_u64().unwrap() {
                0 => AttackAction::None,
                5 => AttackAction::Attack,
                7 => AttackAction::Select,
                other => panic!("unsupported original action {other}"),
            };
            let action = if case["ctrl"] == false {
                attack_action(&sim, &rules, actor, &target, false, None)
            } else {
                armed_action(&sim, &rules, actor, &target, true, None).unwrap()
            };
            assert_eq!(action, expected, "native input {case}");
            if case["ctrl"] != false {
                let selected_count =
                    usize::try_from(row["cursor"]["output"]["selected_count"].as_u64().unwrap())
                        .unwrap();
                let feedback =
                    crate::sim::seat_cursor::force_fire_feedback(&sim, &(&sim).control_projection(), &vec![actor; selected_count], actor, &target, selected_count, Some(&rules), None).map(|kind| kind.map(CursorFeedbackKind::from))
                        .unwrap_or_else(|| {
                            Some(CursorFeedbackKind::from(crate::sim::seat_cursor::empty_cell_cursor(
                                &sim, &(&sim).control_projection(),
                                Some(&rules),
                                sim.session().current_house(),
                                Some(actor),
                                (x, 2),
                                crate::sim::seat_interface::OrderModifier::ForceFire,
                                crate::sim::seat_cursor::OrderMode::Move,
                                true,
                            )))
                        });
                let cursor = feedback
                    .and_then(super::cursor_id_for_feedback)
                    .unwrap_or(CursorId::Default);
                let expected_cursor = match row["cursor"]["output"]["cursor_row"].as_u64().unwrap()
                {
                    0 => CursorId::Default,
                    17 => CursorId::Select,
                    20 => CursorId::Attack,
                    21 => CursorId::AttackOutOfRange,
                    other => panic!("unsupported native cursor {other}"),
                };
                assert_eq!(cursor, expected_cursor, "native input {case}");
            }
        }
    }

    #[test]
    fn bunker_attack_unit_postprocessing_matches_native_caller_controls() {
        use crate::sim::seat_interface::{AttackAction, armed_action};
        use crate::sim::combat::TargetKind;
        let corpus: serde_json::Value = serde_json::from_str(crate::test_fixture::text(
            "tools/spatial_oracle/bunker_attack_action.json",
        ))
        .unwrap();
        let rows = corpus["postprocess_rows"].as_array().unwrap();
        assert_eq!(rows.len(), 24);
        for row in rows {
            let case = &row["input"];
            // Native wrapper fixture supplies slot0. Weapon selection itself
            // has its own corpus; this makes that seam explicit in Rust.
            let extra = format!(
                "Harvester={}\nIsSimpleDeployer={}\nDeployFire={}\nDeployFireWeapon=0\n",
                case["harvester"].as_bool().unwrap_or(false),
                case["simple_deployer"].as_bool().unwrap_or(false),
                case["deploy_fire"].as_bool().unwrap_or(false)
            );
            let (mut sim, rules, actor) = stationary_attack_fixture_with_overrides(&extra);
            let kind = rules.object("TANK").unwrap();
            assert_eq!(kind.harvester, case["harvester"].as_bool().unwrap_or(false));
            assert_eq!(
                kind.is_simple_deployer,
                case["simple_deployer"].as_bool().unwrap_or(false)
            );
            assert_eq!(
                kind.deploy_fire,
                case["deploy_fire"].as_bool().unwrap_or(false)
            );
            sim.entity_mut_for_test(actor)
                .unwrap()
                .set_unit_simple_deploy_for_test(
                    case["deployed"].as_bool().unwrap_or(false),
                    false,
                    false,
                );
            assert_eq!(
                sim.entities().get(actor).unwrap().is_fully_deployed(),
                case["deployed"].as_bool().unwrap_or(false)
            );
            let x = if case["in_range"].as_bool().unwrap() {
                4
            } else {
                20
            };
            if let Some(land_type) = case["land_type"].as_u64() {
                // Native Cell+EC is retained as 0 (clear) or 5 (ore).
                sim.resolved_terrain_mut_for_test()
                    .as_mut()
                    .unwrap()
                    .cell_mut_for_test(x, 2)
                    .unwrap()
                    .land_type = u8::try_from(land_type).unwrap();
            }
            let target = if case["route"] == "cell" {
                TargetKind::Cell(x, 2)
            } else {
                TargetKind::Entity(
                    sim.spawn_object("TANK", "Soviets", x, 2, 0, &rules)
                        .unwrap(),
                )
            };
            let expected = match row["action"].as_u64().unwrap() {
                2 => AttackAction::NoMove,
                5 => AttackAction::Attack,
                other => panic!("native action {other}"),
            };
            assert_eq!(
                armed_action(&sim, &rules, actor, &target, true, None),
                Some(expected),
                "{case}"
            );
            let feedback =
                crate::sim::seat_cursor::force_fire_feedback(&sim, &(&sim).control_projection(), &[actor], actor, &target, 1, Some(&rules), None).map(|kind| kind.map(CursorFeedbackKind::from)).unwrap();
            let cursor = feedback
                .and_then(super::cursor_id_for_feedback)
                .unwrap_or(CursorId::Default);
            let expected_cursor = match row["cursor"]["output"]["cursor_row"].as_u64().unwrap() {
                19 => super::cursor_id_for_feedback(CursorFeedbackKind::Invalid).unwrap(),
                20 => CursorId::Attack,
                21 => CursorId::AttackOutOfRange,
                other => panic!("native cursor {other}"),
            };
            assert_eq!(cursor, expected_cursor, "{case}");
        }
    }

    #[test]
    fn attack_cursor_missing_cell_queries_preserve_simulation_dummy_and_hash() {
        use crate::map::resolved_terrain::ResolvedTerrainGrid;
        use crate::sim::combat::{TargetKind, in_range, line_of_fire::LineOfFireInputs};

        // An AA projectile: at this height a ground-only shot is ILLEGAL
        // (T38, `0x006FC705`), and the cursor then asks no range. With it,
        // What_Action's GetFireError and the cursor's range query both read
        // the missing cells.
        let rules = RuleSet::from_ini(&IniFile::from_str(
            "[VehicleTypes]\n0=MTNK\n[MTNK]\nStrength=300\nPrimary=105mm\n\
             [105mm]\nDamage=60\nRange=5\nProjectile=Flak\n[Flak]\nAA=yes\n",
        ))
        .unwrap();
        let mut sim = Simulation::new();
        sim.resolve_type_handles(&rules);
        let actor_id = sim
            .spawn_object("MTNK", "Americans", 2, 2, 0, &rules)
            .expect("tank spawned");
        // The attack rung is a human player's (`0x007003ED`).
        sim.session_mut_for_test().set_game_mode(
            crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true),
        );
        let house = Some(sim.entities().get(actor_id).unwrap().owner());
        sim.session_mut_for_test().set_current_house_for_test(house);
        let target_id = sim
            .spawn_object("MTNK", "Soviets", 3, 2, 0, &rules)
            .expect("enemy target");
        // Both live objects deliberately miss this allocated map. Their exact
        // Z and marked state force source +54 and target +50/+54 to read the
        // native fallback Cell rather than bypassing the query as limbo objects.
        for id in [actor_id, target_id] {
            let entity = sim.entity_mut_for_test(id).unwrap();
            entity.position.set_exact_z_leptons_for_test(Some(900));
            entity.lifecycle.set_cell_marked_for_test(true);
        }
        let mut retained_cell = crate::map::resolved_terrain::test_flat_cell(0, 0);
        // A bridge anchor retaining Dummy makes its requested coordinate a
        // deterministic future input. World hashing intentionally omits that
        // transient coordinate when no Bullet or bridge anchor retains it.
        retained_cell.bridge_facts.native_anchor =
            Some(crate::map::cell_index::NativeCellIdentity::Dummy);
        sim.install_resolved_terrain_for_new_map(ResolvedTerrainGrid::from_cells(
            1,
            1,
            vec![retained_cell],
        ));
        let dummy = sim.effective_shared_cell_dummy();
        dummy.stamp_coord(111, -222);
        dummy.set_level_slope(2, 1);
        dummy.test_set_land_type(4);
        dummy.test_set_retained_bridge_flags(0x1180);
        let initial = dummy.snapshot();
        let initial_hash = sim.state_hash();
        let hover = HoverTargetKindWithId {
            kind: HoverTargetKind::EnemyUnit,
            stable_id: target_id,
        };
        for _ in 0..3 {
            assert_eq!(
                CursorFeedbackKind::from(crate::sim::seat_cursor::capability_cursor_for_hover(
                    &sim, &(&sim).control_projection(),
                    &[actor_id],
                    Some(actor_id),
                    &hover,
                    Some(&rules),
                    None,
                    crate::sim::seat_interface::OrderModifier::Normal,
                    false,
                    false,
                    &mut Default::default(),
                )),
                CursorFeedbackKind::EnemyUnit,
            );
            assert_eq!(
                dummy.snapshot(),
                initial,
                "cursor must not stamp canonical Dummy"
            );
            assert_eq!(dummy.land_type(), 4);
            assert_eq!(
                sim.state_hash(),
                initial_hash,
                "input probing must not change simulation"
            );
        }

        // The ordinary simulation wrappers must still perform these same
        // lookups canonically. This also proves the fixture really reaches
        // missing-cell source and target reads instead of an early return.
        let terrain = sim.resolved_terrain().unwrap();
        let actor = sim.entities().get(actor_id).unwrap();
        let target = TargetKind::Entity(target_id);
        let weapon = rules.weapon("105mm").unwrap();
        let source = in_range::fire_source_coords(
            actor,
            &target,
            weapon,
            sim.entities(),
            sim.terrain_objects(),
            terrain,
            (&rules, sim.interner()),
        )
        .unwrap();
        assert_eq!(dummy.snapshot().coord, (2, 2));
        assert!(in_range::compute_in_range(
            actor,
            source,
            &target,
            weapon,
            &rules,
            sim.interner(),
            sim.entities(),
            sim.terrain_objects(),
            terrain,
            &LineOfFireInputs::terrain_only(),
        ));
        // InRange's final source-cell bridge query6F7601 follows the
        // target height/ground queries, restoring the source's Dummy XY.
        assert_eq!(dummy.snapshot().coord, (2, 2));
        assert_ne!(sim.state_hash(), initial_hash);
    }

    /// A berserk object scores 0 (`0x00535435`), below even an unarmed one,
    /// however near it is.
    #[test]
    fn a_berserk_unit_ranks_below_every_calm_one() {
        let rules = cell_action_rules();
        let mut sim = Simulation::new();
        sim.resolve_type_handles(&rules);

        let tank = sim
            .spawn_object("MTNK", "Americans", 9, 10, 0, &rules)
            .expect("near tank");
        let truck = sim
            .spawn_object("TRUCKA", "Americans", 2, 2, 0, &rules)
            .expect("far unarmed truck");
        let best = |sim: &Simulation| {
            select_best_for_action(
                sim,
                &[tank, truck],
                ActionDistanceTarget::CellCentre(10, 10),
                Some(&rules),
            )
        };
        assert_eq!(best(&sim), Some(tank));
        sim.entity_mut_for_test(tank)
            .unwrap()
            .berserk
            .set_active_for_test(true);
        assert_eq!(best(&sim), Some(truck));
    }

    /// Only a positive `GetWeaponDamageValue(-1)` reaches score 5
    /// (`0x00535493`); an armed unit whose weapon heals stays at 4.
    #[test]
    fn a_healing_weapon_stays_below_a_damaging_one() {
        let rules = RuleSet::from_ini(&IniFile::from_str(
            "[VehicleTypes]\n0=MTNK\n1=MEND\n\
             [MTNK]\nStrength=300\nPrimary=105mm\n\
             [MEND]\nStrength=300\nPrimary=Fix\n\
             [WeaponTypes]\n0=105mm\n1=Fix\n\
             [105mm]\nDamage=60\nRange=5\n\
             [Fix]\nDamage=-30\nRange=5\n",
        ))
        .expect("healer rules");
        let mut sim = Simulation::new();
        sim.resolve_type_handles(&rules);

        let mender = sim
            .spawn_object("MEND", "Americans", 9, 10, 0, &rules)
            .expect("near mender");
        let tank = sim
            .spawn_object("MTNK", "Americans", 2, 2, 0, &rules)
            .expect("far tank");
        let best = select_best_for_action(
            &sim,
            &[mender, tank],
            ActionDistanceTarget::CellCentre(10, 10),
            Some(&rules),
        );
        assert_eq!(best, Some(tank));
    }

    /// Native51E551/51FA75: friendship does not gate the terminal hut arm.
    /// Display4AAE90 maps action29 to Repair row33 and action32 to NoRepair
    /// row35. The complete query and caller goldens live in spatial_oracle.
    #[test]
    fn engineer_hut_cursor_uses_native_repair_rows_for_all_relations() {
        let rules = RuleSet::from_ini(&crate::sim::arena_fixture::clear_ground_ini(
            "[InfantryTypes]\n0=ENGINEER\n[BuildingTypes]\n0=CABHUT\n\
             [ENGINEER]\nStrength=75\nEngineer=yes\nC4=yes\n\
             [CABHUT]\nStrength=200\nFoundation=1x1\nBridgeRepairHut=yes\nCanC4=yes\nRepairable=yes\nCapturable=yes\n",
        )).unwrap();
        let native: serde_json::Value = serde_json::from_str(crate::test_fixture::text(
            "tools/spatial_oracle/engineer_bridge_cursor_caller.json",
        ))
        .unwrap();
        for relation in ["hostile", "allied", "self"] {
            for collapsed in [false, true] {
                let mut sim = Simulation::with_seed(0x587410);
                sim.resolve_type_handles(&rules);
                sim.session_mut_for_test().set_game_mode(
                    crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true),
                );
                let house = Some(sim.intern("Americans"));
                sim.session_mut_for_test().set_current_house_for_test(house);
                // The ordinary Infantry Unlimbo query reads the native
                // Clear/Foot speed row before this cursor-only observation.
                let mut terrain = crate::map::resolved_terrain::test_flat_ground_grid(20);
                terrain.test_set_high_bridge_set_starts(Some(100), Some(200));
                sim.install_resolved_terrain_for_new_map(terrain);
                for y in 9..=11 {
                    sim.overlay_cell_mut_for_test(12, y).overlay_id =
                        Some(if collapsed { 0xE7 } else { 0xD4 });
                }
                *sim.bridge_state_mut_for_test() =
                    Some(crate::sim::bridge_state::BridgeRuntimeState::default());
                crate::sim::arena_fixture::supply_native_map(&mut sim);
                let owner = if relation == "self" {
                    "Americans"
                } else {
                    "Soviets"
                };
                let engineer = sim
                    .spawn_object("ENGINEER", "Americans", 8, 10, 0, &rules)
                    .unwrap();
                let hut = sim
                    .spawn_object("CABHUT", owner, 10, 10, 0, &rules)
                    .unwrap();
                // A damaged friendly hut and a capturable hostile hut must
                // still terminate this branch instead of taking those fallbacks.
                sim.entity_mut_for_test(hut)
                    .unwrap()
                    .health
                    .set_for_test(150);
                if relation == "allied" {
                    sim.house_alliances_mut_for_test()
                        .entry("AMERICANS".into())
                        .or_default()
                        .insert("SOVIETS".into());
                }
                let kind = if relation == "hostile" {
                    HoverTargetKind::EnemyStructure
                } else {
                    HoverTargetKind::FriendlyStructure
                };
                let before = sim.state_hash();
                let rng = (
                    sim.scenario_rng().logical_state(),
                    sim.main_rng().logical_state(),
                    sim.mapgen_rng().logical_state(),
                );
                let actual = CursorFeedbackKind::from(crate::sim::seat_cursor::capability_cursor_for_hover(
                    &sim, &(&sim).control_projection(),
                    &[engineer],
                    Some(engineer),
                    &HoverTargetKindWithId {
                        kind,
                        stable_id: hut,
                    },
                    Some(&rules),
                    None,
                    crate::sim::seat_interface::OrderModifier::Normal,
                    false,
                    false,
                    &mut Default::default(),
                ));
                let row = native["actions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|row| {
                        row["input"]["route"] == "object"
                            && row["input"]["name"]
                                == format!(
                                    "{relation}_{}",
                                    if collapsed { "True" } else { "False" }
                                )
                    })
                    .unwrap();
                assert_eq!(row["output"]["action"], if collapsed { 29 } else { 32 });
                assert_eq!(
                    actual,
                    CursorFeedbackKind::RepairAction(collapsed),
                    "{relation} collapsed={collapsed}"
                );
                assert_eq!(
                    super::cursor_id_for_feedback(actual),
                    Some(if collapsed {
                        CursorId::Repair
                    } else {
                        CursorId::NoRepair
                    })
                );
                assert_eq!(
                    sim.state_hash(),
                    before,
                    "hover must leave gameplay state untouched"
                );
                assert_eq!(
                    (
                        sim.scenario_rng().logical_state(),
                        sim.main_rng().logical_state(),
                        sim.mapgen_rng().logical_state()
                    ),
                    rng
                );
            }
        }
    }
}

#[cfg(all(test, tests_app_input_a_c))]
mod cursor_attack_support_tests {

    use crate::app::types::CursorFeedbackKind;

    /// SetCursorFromAction (`0x004AAE90`) has no case for a healing Unit's
    /// AttackSupport (0x3B): Ctrl over the ground shows the arrow.
    #[test]
    fn retail_engineer_ifv_ctrl_over_the_ground_shows_the_arrow() {
        let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
            return;
        };
        let rules = &retail.rules;
        let (sim, ifv, _) =
            crate::app::input::context_order::retail_ifv_repair_tests::repair_ifv(rules);
        assert_eq!(
            crate::sim::seat_cursor::force_fire_feedback(
                &sim, &(&sim).control_projection(),
                &[ifv],
                ifv,
                &crate::sim::combat::TargetKind::Cell(16, 19),
                1,
                Some(rules),
                None,
            ).map(|kind| kind.map(CursorFeedbackKind::from)),
            Some(Some(CursorFeedbackKind::Default))
        );
    }
}

#[cfg(all(test, tests_app_input_a_c))]
mod cursor_animation_tests {
    use super::CursorAnimation;
    use crate::sim::seat_cursor::HoverTargetKindWithId;
    use crate::app::types::{CursorFeedbackKind, CursorId};
    use crate::sim::seat_cursor::{HoverTargetKind};

    /// Retail interval for every animated cursor row: rate 4 x 16 ms.
    const INTERVAL_MS: u64 = 64;

    /// One frame per elapsed interval, and exactly one — a long stall does not
    /// skip ahead.
    #[test]
    fn animation_advances_one_frame_per_interval_and_never_skips() {
        let mut anim = CursorAnimation::new();
        anim.advance(CursorId::Move, 10, INTERVAL_MS, 0);
        assert_eq!(anim.advance(CursorId::Move, 10, INTERVAL_MS, 63), 0);
        // The redraw gate's deadline: the draw that steps the frame.
        assert_eq!(anim.next_step_ms, Some(64));
        assert_eq!(anim.advance(CursorId::Move, 10, INTERVAL_MS, 64), 1);
        assert_eq!(anim.next_step_ms, Some(128));
        // A 1-second stall still yields a single step; the timer restarts in
        // the bucket of the stalled draw (1_064 ms is bucket 66).
        assert_eq!(anim.advance(CursorId::Move, 10, INTERVAL_MS, 1_064), 2);
        assert_eq!(anim.next_step_ms, Some(1_120));
    }

    /// The cursor timer counts `timeGetTime() >> 4` buckets
    /// (`WallClock__Get16msBucket` `0x006C8C40`): a shape set 15 ms into
    /// bucket 0 runs out at bucket 4, 49 ms later, not 64.
    #[test]
    fn animation_timer_counts_sixteen_millisecond_buckets() {
        let mut anim = CursorAnimation::new();
        anim.advance(CursorId::Move, 10, INTERVAL_MS, 15);
        assert_eq!(anim.next_step_ms, Some(64));
        assert_eq!(anim.advance(CursorId::Move, 10, INTERVAL_MS, 63), 0);
        assert_eq!(anim.advance(CursorId::Move, 10, INTERVAL_MS, 64), 1);
    }

    #[test]
    fn animation_wraps_at_the_end_of_the_sequence() {
        let mut anim = CursorAnimation::new();
        anim.advance(CursorId::Attack, 5, INTERVAL_MS, 0);
        for step in 1..=4 {
            assert_eq!(
                anim.advance(CursorId::Attack, 5, INTERVAL_MS, step * INTERVAL_MS),
                step as usize
            );
        }
        assert_eq!(
            anim.advance(CursorId::Attack, 5, INTERVAL_MS, 5 * INTERVAL_MS),
            0
        );
    }

    /// The clause a process-global phase cannot express: switching cursor
    /// restarts the new sequence at frame 0 rather than dropping into whatever
    /// phase the shared clock happened to be in.
    #[test]
    fn changing_cursor_restarts_the_sequence() {
        let mut anim = CursorAnimation::new();
        anim.advance(CursorId::Move, 10, INTERVAL_MS, 0);
        assert_eq!(
            anim.advance(CursorId::Move, 10, INTERVAL_MS, 3 * INTERVAL_MS),
            1
        );
        assert_eq!(
            anim.advance(CursorId::Attack, 5, INTERVAL_MS, 3 * INTERVAL_MS),
            0
        );
        // And going back restarts again rather than resuming.
        assert_eq!(
            anim.advance(CursorId::Move, 10, INTERVAL_MS, 3 * INTERVAL_MS),
            0
        );
    }

    /// A rate-0 row is static however much time passes.
    #[test]
    fn static_rows_never_advance() {
        let mut anim = CursorAnimation::new();
        anim.advance(CursorId::IronCurtain, 5, 0, 0);
        assert_eq!(anim.advance(CursorId::IronCurtain, 5, 0, 10_000), 0);
        assert_eq!(
            anim.next_step_ms, None,
            "nothing for the redraw gate to wait on"
        );
    }

    /// Harvest shares cursor row 21 with an out-of-range attack, and is not the
    /// attack-move reticle VERA used to show.
    #[test]
    fn harvest_feedback_maps_to_cursor_row_twenty_one() {
        assert_eq!(
            super::cursor_id_for_feedback(CursorFeedbackKind::Harvest),
            Some(CursorId::AttackOutOfRange)
        );
        assert_ne!(
            super::cursor_id_for_feedback(CursorFeedbackKind::Harvest),
            Some(CursorId::AttackMove)
        );
    }

    /// The empty-selection hover answer is row 17 (Select), the same row the
    /// with-selection friendly hover uses — DetermineAction's no-selection arm
    /// (`0x00692610`) answers action 7 with no ownership test, so it is its own
    /// feedback kind rather than FriendlyUnit's.
    #[test]
    fn empty_selection_hover_maps_to_the_select_row() {
        let hover = |kind| HoverTargetKindWithId { kind, stable_id: 1 };
        assert_eq!(
            crate::sim::seat_cursor::no_selection_cursor(Some(&hover(HoverTargetKind::FriendlyUnit))),
            Some(crate::sim::seat_cursor::CursorAction::Select)
        );
        assert_eq!(
            crate::sim::seat_cursor::no_selection_cursor(Some(&hover(HoverTargetKind::EnemyUnit))),
            Some(crate::sim::seat_cursor::CursorAction::Select),
            "the no-selection arm carries no ownership test"
        );
        assert_eq!(
            crate::sim::seat_cursor::no_selection_cursor(Some(&hover(HoverTargetKind::FriendlyStructure))),
            Some(crate::sim::seat_cursor::CursorAction::Select)
        );
        assert_eq!(
            crate::sim::seat_cursor::no_selection_cursor(Some(&hover(HoverTargetKind::EnemyStructure))),
            Some(crate::sim::seat_cursor::CursorAction::Select)
        );
        assert_eq!(
            crate::sim::seat_cursor::no_selection_cursor(None),
            None,
            "no object under the cursor keeps the default arrow"
        );
        assert_eq!(
            super::cursor_id_for_feedback(CursorFeedbackKind::Select),
            Some(CursorId::Select)
        );
    }

    // Native query and object-route admission are now compared through the
    // shared587410 owner and engineer_bridge_cursor_caller corpus. Minimap
    // hover, full base WhatAction/modifiers and final SHP drawing remain
    // outside this tactical object-route comparison.
}

#[cfg(all(test, tests_app_input_a_c))]
#[path = "cursor_contract_tests.rs"]
mod contract_tests;
