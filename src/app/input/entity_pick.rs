//! Client adapters for the seat's picking and selection policy.
//!
//! The point pick, band-box rule and selection policy live in
//! `sim::seat_pick` and `sim::seat_selection` (RFC 0002 E10). This module keeps
//! what only the windowed client can supply: the prepared presentation sample
//! (last painted anchors, the frame's spans) and the cursor's input gate.
//!
//! ## Dependency rules
//! - Part of the app layer — may depend on everything.

use crate::app::PlatformState;
use crate::app::frontend::state::FrontendState;
use crate::app::match_runtime::state::MatchState;
use crate::app::presentation::unit_motion::UnitMotion;
use crate::map::entities::EntityCategory;
use crate::rules::ruleset::RuleSet;
use crate::sim::entity_store::EntityStore;
use crate::sim::intern::InternedId;
use crate::sim::occupancy::CellObjectMember;
use crate::sim::seat_cursor::{HoverObject, HoverTargetKindWithId};
use crate::sim::seat_pick::{PickFrame, PickSource, PickWorld};
use crate::sim::seat_selection::{
    SelectionMutation, TypeSelectTapResult,
};
use crate::sim::vision::FogState;
use crate::sim::world::ControlProjection;

#[derive(Clone, Copy)]
pub(crate) struct PresentedWorld<'a> {
    pub sim: &'a crate::sim::world::Simulation,
    pub rules: Option<&'a RuleSet>,
    pub unit_motion: Option<&'a UnitMotion>,
    /// [`crate::app::presentation::instances::translucent_fog_viewer`].
    pub translucent_viewer: Option<InternedId>,
}
impl PickSource for PresentedWorld<'_> {
    fn terrain(&self) -> Option<&crate::map::resolved_terrain::ResolvedTerrainGrid> {
        self.sim.resolved_terrain()
    }
    fn painted_anchor(&self, id: u64) -> Option<[f32; 2]> {
        self.unit_motion?.painted_anchor(id)
    }
    fn type_invisible(&self, entity: &crate::sim::game_entity::GameEntity) -> bool {
        self.rules
            .and_then(|rules| self.sim.object_type(entity.type_ref(), rules))
            .is_some_and(|object| object.invisible)
    }
    fn invisible_in_game_building(&self, entity: &crate::sim::game_entity::GameEntity) -> bool {
        entity.category() == EntityCategory::Structure
            && self
                .rules
                .and_then(|rules| self.sim.object_type(entity.type_ref(), rules))
                .is_some_and(|object| object.invisible_in_game)
    }
    fn entities(&self) -> &EntityStore {
        self.sim.entities()
    }
    fn screen_position(&self, entity: &crate::sim::game_entity::GameEntity) -> (f32, f32) {
        if let Some([x, y]) = self.painted_anchor(entity.stable_id()) {
            return (x, y);
        }
        let (x, y) = crate::sim::visual_position::screen_position(entity);
        (x, y - f32::from(entity.ion_blast_lift_pixels()))
    }
    fn first_ground_cell_object(&self, cell: (u16, u16)) -> Option<CellObjectMember> {
        self.sim.first_ground_cell_object(cell)
    }
    fn fog_of_war_cell_building(&self, cell: (u16, u16)) -> Option<u64> {
        <&crate::sim::world::Simulation as PickSource>::fog_of_war_cell_building(&self.sim, cell)
    }
    fn conceals(&self, entity: &crate::sim::game_entity::GameEntity) -> bool {
        self.translucent_viewer.is_some_and(|viewer| {
            crate::sim::seat_pick::translucent_fog_conceals(
                self.sim,
                viewer,
                &entity.position,
                entity.owner(),
            )
        })
    }
    fn selection_control(&self) -> Option<ControlProjection<'_>> {
        Some(self.sim.control_projection())
    }
}
impl PickWorld for PresentedWorld<'_> {
    fn simulation(&self) -> &crate::sim::world::Simulation {
        self.sim
    }
    fn rules(&self) -> Option<&RuleSet> {
        self.rules
    }
}
pub(crate) fn presented<'a>(
    platform: &'a PlatformState,
    frontend: &'a FrontendState,
    match_state: &'a MatchState,
    sim: &'a crate::sim::world::Simulation,
) -> PresentedWorld<'a> {
    PresentedWorld {
        sim,
        rules: crate::app::state::active_rules(frontend, match_state),
        unit_motion: Some(&match_state.match_presentation.unit_motion),
        translucent_viewer: crate::app::presentation::instances::translucent_fog_viewer(
            platform,
            match_state,
            sim,
        ),
    }
}

/// The presentation frame's spans, in Tactical's encounter order, for the
/// core pick.
pub(crate) fn pick_frame(
    frame: &crate::app::presentation::frame::PresentationFrame,
    sim: &crate::sim::world::Simulation,
) -> PickFrame {
    use crate::app::presentation::display_members::ObjectKind;
    let mut order = Vec::new();
    let mut spans = Vec::new();
    for member in frame.display_members(sim).objects() {
        if let ObjectKind::Record { span, .. } = member.kind {
            order.push(member.id);
            spans.push(span);
        }
    }
    PickFrame::new(order, spans)
}

/// The core point pick without a prepared frame: the live Display order.
pub(crate) fn hover_object_at_point(
    source: impl PickWorld,
    world_x: f32,
    world_y: f32,
    local_owner: &str,
    ignore_visibility: bool,
) -> Option<HoverObject> {
    crate::sim::seat_pick::hover_object_at_point(
        source,
        None,
        world_x,
        world_y,
        local_owner,
        ignore_visibility,
    )
}

/// [`hover_object_at_point`] with the frame's spans.
pub(crate) fn hover_target_at_point(
    source: impl PickWorld,
    world_x: f32,
    world_y: f32,
    local_owner: &str,
    ignore_visibility: bool,
) -> Option<HoverTargetKindWithId> {
    crate::sim::seat_pick::hover_target_at_point(
        source,
        None,
        world_x,
        world_y,
        local_owner,
        ignore_visibility,
    )
}

/// [`hover_object_at_point`] at the cursor for the local player: the one
/// TacticalPick of a frame, whose target both the cursor's action and the
/// hover health bar read. With the world home the frame is the home
/// world's, so the pick asks only the objects near the cursor.
pub(crate) fn cursor_hover_object(
    platform: &PlatformState,
    frontend: &FrontendState,
    match_state: &MatchState,
) -> Option<HoverObject> {
    let host = &match_state.sim_runtime;
    let sim = &host.runtime()?.simulation;
    let frame = (!host.is_lent()).then(|| host.frame()).flatten();
    let owner = crate::app::input::commands::preferred_local_owner_name(match_state)?;
    let (world_x, world_y) = crate::app::match_runtime::sim_tick::screen_point_to_world(
        &match_state.input,
        match_state.input.cursor_x,
        match_state.input.cursor_y,
    );
    tactical_hover_object_at_point(
        presented(platform, frontend, match_state, sim),
        frame,
        world_x,
        world_y,
        &owner,
        match_state.sandbox_full_visibility,
        crate::app::input::campaign_input::is_locked(match_state),
    )
}

/// Live tactical hover admission, separate from raw geometric picking.
/// ScrollClass::UpdateMouseScrolling (0x00692F30, gate 0x00692F3D) skips
/// TacticalPick while input is locked. All frame hover consumers share this
/// gate, including health bars, even while the hidden pointer keeps moving.
/// Native Display (0x004AAEEC) sets Techno+0x431 and Techno AI (0x006F9E65)
/// clears it. This immediate suppression does not retain that old flag until
/// its object's next AI visit; lock/pause transition timing remains a residual.
fn tactical_hover_object_at_point(
    source: impl PickWorld,
    frame: Option<&crate::app::presentation::frame::PresentationFrame>,
    world_x: f32,
    world_y: f32,
    local_owner: &str,
    ignore_visibility: bool,
    input_locked: bool,
) -> Option<HoverObject> {
    if input_locked {
        return None;
    }
    let pick_frame = frame.map(|frame| pick_frame(frame, source.simulation()));
    crate::sim::seat_pick::hover_object_at_point(
        source,
        pick_frame.as_ref(),
        world_x,
        world_y,
        local_owner,
        ignore_visibility,
    )
}

pub(crate) fn band_rect_contains_drawn_object(
    source: impl PickSource,
    encounter_order: &[u64],
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
) -> bool {
    crate::sim::seat_pick::band_rect_contains_drawn_object(
        source,
        encounter_order,
        min_x,
        min_y,
        max_x,
        max_y,
    )
}

#[cfg(test)]
pub(crate) fn compute_click_selection_snapshot(
    entities: &EntityStore,
    encounter_order: &[u64],
    current_selection: &[u64],
    fog: Option<&FogState>,
    local_owner: Option<&str>,
    world_x: f32,
    world_y: f32,
    additive: bool,
    rules: Option<&RuleSet>,
    interner: Option<&crate::sim::intern::StringInterner>,
) -> Option<SelectionMutation> {
    crate::sim::seat_selection::compute_click_selection_snapshot(
        entities,
        encounter_order,
        current_selection,
        fog,
        local_owner,
        world_x,
        world_y,
        additive,
        rules,
        interner,
    )
}

pub(crate) fn compute_click_selection_snapshot_with_playfield(
    source: impl PickSource,
    encounter_order: &[u64],
    current_selection: &[u64],
    fog: Option<&FogState>,
    local_owner: Option<&str>,
    world_x: f32,
    world_y: f32,
    additive: bool,
    rules: Option<&RuleSet>,
    interner: Option<&crate::sim::intern::StringInterner>,
    require_playfield_membership: bool,
    terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
) -> Option<SelectionMutation> {
    crate::sim::seat_selection::compute_click_selection_snapshot_with_playfield(
        source,
        encounter_order,
        current_selection,
        fog,
        local_owner,
        world_x,
        world_y,
        additive,
        rules,
        interner,
        require_playfield_membership,
        terrain,
    )
}

#[cfg(test)]
pub(crate) fn compute_box_selection_snapshot(
    entities: &EntityStore,
    preflight_order: &[u64],
    encounter_order: &[u64],
    current_selection: &[u64],
    fog: Option<(&FogState, &crate::map::houses::HouseAllianceMap)>,
    local_owner: Option<&str>,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    additive: bool,
    rules: Option<&RuleSet>,
    houses: Option<&crate::sim::houses::Houses>,
    interner: Option<&crate::sim::intern::StringInterner>,
) -> Option<SelectionMutation> {
    crate::sim::seat_selection::compute_box_selection_snapshot(
        entities,
        preflight_order,
        encounter_order,
        current_selection,
        fog,
        local_owner,
        min_x,
        min_y,
        max_x,
        max_y,
        additive,
        rules,
        houses,
        interner,
    )
}

pub(crate) fn compute_box_selection_snapshot_with_playfield(
    source: impl PickSource,
    preflight_order: &[u64],
    encounter_order: &[u64],
    current_selection: &[u64],
    fog: Option<(&FogState, &crate::map::houses::HouseAllianceMap)>,
    local_owner: Option<&str>,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    additive: bool,
    rules: Option<&RuleSet>,
    houses: Option<&crate::sim::houses::Houses>,
    interner: Option<&crate::sim::intern::StringInterner>,
    require_playfield_membership: bool,
) -> Option<SelectionMutation> {
    crate::sim::seat_selection::compute_box_selection_snapshot_with_playfield(
        source,
        preflight_order,
        encounter_order,
        current_selection,
        fog,
        local_owner,
        min_x,
        min_y,
        max_x,
        max_y,
        additive,
        rules,
        houses,
        interner,
        require_playfield_membership,
    )
}

pub(crate) fn compute_type_select_tap_with_playfield(
    source: impl PickSource,
    screen_order: &[u64],
    map_order: &[u64],
    current_selection: &[u64],
    fog: Option<(&FogState, &crate::map::houses::HouseAllianceMap)>,
    local_owner: Option<&str>,
    rules: Option<&RuleSet>,
    interner: Option<&crate::sim::intern::StringInterner>,
    across_map: bool,
    require_playfield_membership: bool,
) -> TypeSelectTapResult {
    crate::sim::seat_selection::compute_type_select_tap_with_playfield(
        source,
        screen_order,
        map_order,
        current_selection,
        fog,
        local_owner,
        rules,
        interner,
        across_map,
        require_playfield_membership,
    )
}

pub(crate) fn compute_type_select_click_mutation_with_playfield(
    source: impl PickSource,
    scope_order: &[u64],
    current_selection: &[u64],
    clicked_id: u64,
    additive: bool,
    local_owner: Option<&str>,
    rules: Option<&RuleSet>,
    interner: Option<&crate::sim::intern::StringInterner>,
    require_playfield_membership: bool,
) -> SelectionMutation {
    crate::sim::seat_selection::compute_type_select_click_mutation_with_playfield(
        source,
        scope_order,
        current_selection,
        clicked_id,
        additive,
        local_owner,
        rules,
        interner,
        require_playfield_membership,
    )
}

pub(crate) fn compute_double_click_type_select_with_playfield(
    source: impl PickSource,
    click_order: &[u64],
    screen_order: &[u64],
    fog: Option<(&FogState, &crate::map::houses::HouseAllianceMap)>,
    local_owner: Option<&str>,
    world_x: f32,
    world_y: f32,
    rules: Option<&RuleSet>,
    interner: Option<&crate::sim::intern::StringInterner>,
    require_playfield_membership: bool,
    terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
) -> Option<SelectionMutation> {
    crate::sim::seat_selection::compute_double_click_type_select_with_playfield(
        source,
        click_order,
        screen_order,
        fog,
        local_owner,
        world_x,
        world_y,
        rules,
        interner,
        require_playfield_membership,
        terrain,
    )
}

pub(crate) fn compute_type_select_box_mutation_with_playfield(
    source: impl PickSource,
    screen_order: &[u64],
    scope_order: &[u64],
    current_selection: &[u64],
    fog: Option<&FogState>,
    local_owner: Option<&str>,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    additive: bool,
    rules: Option<&RuleSet>,
    interner: Option<&crate::sim::intern::StringInterner>,
    require_playfield_membership: bool,
) -> SelectionMutation {
    crate::sim::seat_selection::compute_type_select_box_mutation_with_playfield(
        source,
        screen_order,
        scope_order,
        current_selection,
        fog,
        local_owner,
        min_x,
        min_y,
        max_x,
        max_y,
        additive,
        rules,
        interner,
        require_playfield_membership,
    )
}

pub(crate) fn pick_entity_at_point<'a>(
    source: impl PickSource,
    encounter_order: impl IntoIterator<Item = &'a u64>,
    fog: Option<&FogState>,
    local_owner: Option<&str>,
    world_x: f32,
    world_y: f32,
    interner: Option<&crate::sim::intern::StringInterner>,
    terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
) -> Option<u64> {
    crate::sim::seat_pick::pick_entity_at_point(
        source,
        encounter_order,
        fog,
        local_owner,
        world_x,
        world_y,
        interner,
        terrain,
    )
}

pub(crate) fn map_entity_creation_order(entities: &EntityStore) -> Vec<u64> {
    crate::sim::seat_selection::map_entity_creation_order(entities)
}

/// The core point picker over an explicit encounter order (test adapter; the
/// seat path uses [`crate::sim::seat_pick::pick_object_at_point`]).
#[cfg(all(test, tests_app_input_d_z))]
pub(crate) fn pick_object_at_point<'a>(
    source: impl PickSource,
    encounter_order: impl IntoIterator<Item = &'a u64>,
    fog: Option<&FogState>,
    player: Option<InternedId>,
    world_x: f32,
    world_y: f32,
    terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
) -> Option<CellObjectMember> {
    crate::sim::seat_pick::pick_object_at_point(
        source,
        encounter_order,
        fog,
        player,
        world_x,
        world_y,
        terrain,
    )
}


#[cfg(all(test, tests_app_input_d_z))]
#[path = "entity_pick_reveal_tests.rs"]
mod reveal_tests;

#[cfg(all(test, tests_app_input_d_z))]
#[path = "entity_pick_building_type_select_tests.rs"]
mod building_type_select_tests;

#[cfg(all(test, tests_app_input_d_z))]
#[path = "entity_pick_group_as_tests.rs"]
mod group_as_tests;

#[cfg(all(test, tests_app_input_d_z))]
#[path = "entity_pick_invisible_tests.rs"]
mod invisible_tests;

#[cfg(all(test, tests_app_input_d_z))]
#[path = "entity_pick_band_owner_tests.rs"]
mod band_owner_tests;

#[cfg(all(test, tests_app_input_d_z))]
#[path = "entity_pick_double_click_tests.rs"]
mod double_click_tests;

#[cfg(all(test, tests_app_input_d_z))]
mod tests {
    use super::*;

    use crate::sim::combat::Health;
    use crate::sim::game_entity::GameEntity;
    use crate::sim::intern::StringInterner;

    #[test]
    fn locked_tactical_hover_cannot_repick_health_bars() {
        use crate::app::presentation::ui_overlays::{health_bar_drawable, health_hover_target};
        use crate::rules::ini_parser::IniFile;
        use crate::sim::world::Simulation;

        let rules = RuleSet::from_ini(&IniFile::from_str(
            "[BuildingTypes]\n0=VISIBLE\n[VISIBLE]\nStrength=100\n",
        ))
        .unwrap();
        let mut sim = Simulation::new();
        sim.resolve_type_handles(&rules);
        let first = sim
            .spawn_object("VISIBLE", "Player", 10, 10, 0, &rules)
            .unwrap();
        let second = sim
            .spawn_object("VISIBLE", "Player", 20, 20, 0, &rules)
            .unwrap();
        // The frame's records answer for its local player.
        let player = sim.interner().get("Player");
        sim.session_mut_for_test()
            .set_current_house_for_test(player);
        let frame = |sim: &Simulation| {
            crate::app::presentation::frame::PresentationFrame::of_test(sim, &rules)
        };
        let point = |sim: &Simulation, id| {
            crate::sim::visual_position::screen_position(sim.entities().get(id).unwrap())
        };
        let pick = |sim: &Simulation, id| {
            let (x, y) = point(sim, id);
            tactical_hover_object_at_point(
                sim,
                Some(&frame(sim)),
                x,
                y,
                "Player",
                true,
                sim.session().input_locked(),
            )
        };
        assert_eq!(health_hover_target(pick(&sim, first)), Some(first));
        sim.session_mut_for_test().set_input_locked_for_test(true);
        assert_eq!(pick(&sim, first), None);
        assert_eq!(
            pick(&sim, second),
            None,
            "hidden pointer cannot acquire another object"
        );
        assert!(!health_bar_drawable(
            &sim,
            frame(&sim).object(second).unwrap(),
            health_hover_target(pick(&sim, second)),
            Some("Player"),
            rules.ares(),
        ));
        sim.entity_mut_for_test(first)
            .unwrap()
            .seldom
            .selection
            .set_selected_for_test(true);
        assert!(
            health_bar_drawable(
                &sim,
                frame(&sim).object(first).unwrap(),
                health_hover_target(pick(&sim, first)),
                Some("Player"),
                rules.ares(),
            ),
            "the lock removes hover, not selected health bars"
        );
        let (x, y) = point(&sim, second);
        assert_eq!(
            health_hover_target(hover_object_at_point(&sim, x, y, "Player", true)),
            Some(second),
            "non-input geometric picking remains available",
        );
        sim.session_mut_for_test().set_input_locked_for_test(false);
        assert_eq!(
            health_hover_target(pick(&sim, second)),
            Some(second),
            "unlock uses the current point"
        );
    }

    fn item83_entity(
        id: u64,
        rx: u16,
        ry: u16,
        owner: InternedId,
        type_ref: InternedId,
        category: EntityCategory,
        selected: bool,
    ) -> GameEntity {
        let mut entity = GameEntity::new_at_frame_zero_for_test(
            id,
            rx,
            ry,
            0,
            0,
            owner,
            Health::new(100),
            type_ref,
            category,
            0,
            5,
            category == EntityCategory::Aircraft,
        );
        entity.lifecycle.set_object_alive_for_test(true);
        entity.lifecycle.set_in_limbo_for_test(false);
        entity.seldom.selection.set_selected_for_test(selected);
        entity
    }

    /// The pick asks its admission tests only of an object near enough to
    /// win; an object far from the point costs only its distance.
    #[test]
    fn a_pick_asks_admission_only_near_the_point() {
        use crate::sim::world::Simulation;

        #[derive(Clone, Copy)]
        struct Counting<'a> {
            sim: &'a Simulation,
            asked: &'a std::cell::Cell<u32>,
        }
        impl PickSource for Counting<'_> {
            fn entities(&self) -> &EntityStore {
                self.sim.entities()
            }
            fn conceals(&self, _entity: &GameEntity) -> bool {
                self.asked.set(self.asked.get() + 1);
                false
            }
        }

        let mut sim = Simulation::new();
        let viewer = sim.intern("viewer");
        let typ = sim.intern("INIT");
        for (id, rx) in [(1, 10), (2, 30), (3, 50)] {
            sim.entities_mut_for_test().insert(item83_entity(
                id,
                rx,
                10,
                viewer,
                typ,
                EntityCategory::Infantry,
                false,
            ));
        }
        let asked = std::cell::Cell::new(0);
        let source = Counting {
            sim: &sim,
            asked: &asked,
        };
        let (x, y) =
            crate::sim::visual_position::screen_position(sim.entities().get(1).unwrap());
        assert_eq!(
            pick_object_at_point(source, &[1, 2, 3], None, None, x, y, None),
            Some(CellObjectMember::Entity(1))
        );
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn hover_and_click_match_original_weighted_pick_and_encounter_ties() {
        use crate::sim::world::Simulation;

        // These points are declared native registration inputs, not a second
        // projection implementation. The ordinary retail scene is exercised
        // separately by the bunker entry regression.
        #[derive(Clone, Copy)]
        struct Registrations<'a> {
            sim: &'a Simulation,
            points: [(f32, f32); 2],
        }
        impl PickSource for Registrations<'_> {
            fn entities(&self) -> &EntityStore {
                self.sim.entities()
            }
            fn screen_position(&self, entity: &GameEntity) -> (f32, f32) {
                self.points[entity.stable_id() as usize - 1]
            }
        }
        impl PickWorld for Registrations<'_> {
            fn simulation(&self) -> &Simulation {
                self.sim
            }
        }

        let corpus = crate::test_fixture::json("tools/spatial_oracle/pointer_pick.json");
        for row in corpus["controls"].as_array().unwrap() {
            let mut sim = Simulation::new();
            let viewer = sim.intern("viewer");
            let typ = sim.intern("INIT");
            for id in [1, 2] {
                sim.entities_mut_for_test().insert(item83_entity(
                    id,
                    10,
                    10,
                    viewer,
                    typ,
                    EntityCategory::Infantry,
                    false,
                ));
            }
            let order: Vec<_> = row["registration_order"]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| value.as_u64().unwrap() + 1)
                .collect();
            for &id in &order {
                sim.resubmit_entity_display_for_test(id);
            }
            let point = |value: &serde_json::Value| {
                (
                    value[0].as_f64().unwrap() as f32,
                    value[1].as_f64().unwrap() as f32,
                )
            };
            let source = Registrations {
                sim: &sim,
                points: [point(&row["positions"][0]), point(&row["positions"][1])],
            };
            let (x, y) = point(&row["cursor"]);
            let expected = Some(row["picked"].as_u64().unwrap() + 1);
            assert_eq!(
                pick_entity_at_point(
                    source,
                    &order,
                    None,
                    Some("viewer"),
                    x,
                    y,
                    Some(sim.interner()),
                    None,
                ),
                expected,
                "click: {}",
                row["name"]
            );
            assert_eq!(
                hover_target_at_point(source, x, y, "viewer", true).map(|hover| hover.stable_id),
                expected,
                "hover: {}",
                row["name"]
            );
        }
    }

    /// With no registered object near the point, the pick is the head of the
    /// clicked cell's ground list (`0x006DA4B8..0x006DA4FB`): a unit standing
    /// beyond the ellipse, ahead of the building whose foundation it stands
    /// on (AddContent `0x0047E8A0` prepends it), or a Terrain object, which
    /// only the object pick returns.
    /// An empty selection, or a lone enemy the tap drops, leaves no seed, and
    /// the seedless tap turns the scope to the map (0x00732AAD).
    #[test]
    fn a_seedless_type_select_tap_turns_the_scope_to_the_map() {
        use crate::sim::world::Simulation;

        let mut sim = Simulation::new();
        let me = sim.intern("me");
        let enemy = sim.intern("enemy");
        let tank = sim.intern("HTNK");
        for (id, owner) in [(1, me), (2, enemy)] {
            sim.entities_mut_for_test().insert(item83_entity(
                id,
                10 + id as u16,
                10,
                owner,
                tank,
                EntityCategory::Unit,
                false,
            ));
        }
        for selection in [&[][..], &[2]] {
            let tap = compute_type_select_tap_with_playfield(
                sim.entities(),
                &[1, 2],
                &[1, 2],
                selection,
                None,
                Some("me"),
                None,
                Some(sim.interner()),
                false,
                false,
            );
            assert_eq!(tap.outcome, crate::sim::seat_selection::TypeSelectOutcome::Empty);
            assert!(tap.across_map, "selection {selection:?}");
        }
    }

    #[test]
    fn the_point_pick_falls_back_to_the_clicked_cells_ground_list_head() {
        use crate::sim::movement::locomotor::MovementLayer;
        use crate::sim::occupancy::CellListInsertion;
        use crate::sim::terrain_object::TerrainObjectState;
        use crate::sim::world::Simulation;

        let mut sim = Simulation::new();
        let viewer = sim.intern("viewer");
        let typ = sim.intern("HTNK");
        let building_type = sim.intern("GAPOWR");
        let unit = item83_entity(1, 10, 10, viewer, typ, EntityCategory::Unit, false);
        let (x, y) = crate::sim::visual_position::screen_position(&unit);
        sim.entities_mut_for_test().insert(unit);
        sim.entities_mut_for_test().insert(item83_entity(
            2,
            9,
            9,
            viewer,
            building_type,
            EntityCategory::Structure,
            false,
        ));
        for (id, insertion) in [
            (2, CellListInsertion::AppendBuilding),
            (1, CellListInsertion::PrependNonBuilding),
        ] {
            sim.occupancy_mut()
                .add(10, 10, id, MovementLayer::Ground, None, insertion);
        }
        sim.resubmit_entity_display_for_test(1);
        // dx = 20 scores 400, outside the anchor ellipse's 200.
        let (x, y) = (x + 20., y);
        assert_eq!(
            crate::app::match_runtime::sim_tick::world_point_to_cell(x, y, None),
            (10, 10)
        );
        let pick = |sim: &Simulation, x, y| {
            pick_entity_at_point(
                sim,
                &[2, 1],
                None,
                Some("viewer"),
                x,
                y,
                Some(sim.interner()),
                None,
            )
        };
        assert_eq!(pick(&sim, x, y), Some(1));
        assert_eq!(
            hover_target_at_point(&sim, x, y, "viewer", true).map(|hover| hover.stable_id),
            Some(1)
        );

        let tree_type = sim.intern("TREE01");
        let terrain = sim.terrain_objects_mut_for_test();
        terrain.cell_index_mut_for_test().insert((12, 12), 50);
        terrain
            .objects_mut_for_test()
            .insert(50, TerrainObjectState::for_test(50, tree_type, 12, 12));
        let half = crate::util::fixed_math::SimFixed::from_num(128);
        let (x, y) = crate::util::lepton::lepton_to_screen(12, 12, half, half, 0);
        assert_eq!(
            hover_object_at_point(&sim, x, y, "viewer", true),
            Some(HoverObject::Terrain(50))
        );
        assert_eq!(hover_target_at_point(&sim, x, y, "viewer", true), None);
        assert_eq!(pick(&sim, x, y), None);
    }

    #[test]
    fn mission_only_empty_selection_click_matches_native_flag_gate() {
        let rows: Vec<serde_json::Value> = serde_json::from_str(crate::test_fixture::text(
            "tools/spatial_oracle/aircraft_mission_only.json",
        ))
        .unwrap();
        let mut interner = StringInterner::new();
        let owner = interner.intern("Americans");
        let type_ref = interner.intern("PLANE");
        for row in rows {
            let mut entities = EntityStore::new();
            let mut plane =
                item83_entity(1, 10, 10, owner, type_ref, EntityCategory::Aircraft, false);
            if row["mission_only"].as_bool().unwrap() {
                plane.seldom.mission_only.mark();
            }
            let (x, y) = crate::sim::visual_position::screen_position(&plane);
            entities.insert(plane);
            let result = compute_click_selection_snapshot(
                &entities,
                &[1],
                &[],
                None,
                Some("Americans"),
                x,
                y,
                false,
                None,
                Some(&interner),
            )
            .unwrap();
            assert_eq!(!result.select.is_empty(), row["click_action"] == 7, "{row}");
        }
    }

    #[test]
    fn native_bunker_install_head_allows_tank_click_and_force_attack() {
        use crate::sim::command::Command;
        use crate::sim::docking::bunker_link::BunkerLink;
        use crate::sim::world::Simulation;
        use crate::util::fixed_math::SimFixed;

        let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
            return;
        };
        let native: serde_json::Value = serde_json::from_str(crate::test_fixture::text(
            "tools/spatial_oracle/locomotor_force_track.bunker_install.json",
        ))
        .unwrap();
        let row = native["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["input"]["name"] == "same_raw_cell")
            .unwrap();
        let mut sim = Simulation::new();
        let owner = sim.intern("Americans");
        let tank_type = sim.intern("LTNK");
        let bunker_type = sim.intern("NATBNK");
        let mut at = |id, type_ref, category, coords: &serde_json::Value| {
            let xyz: [i32; 3] = std::array::from_fn(|i| coords[i].as_i64().unwrap() as i32);
            let mut entity = item83_entity(
                id,
                (xyz[0] / 256) as u16,
                (xyz[1] / 256) as u16,
                owner,
                type_ref,
                category,
                false,
            );
            entity
                .position
                .set_sub_x_for_test(SimFixed::from_num(xyz[0] % 256));
            entity
                .position
                .set_sub_y_for_test(SimFixed::from_num(xyz[1] % 256));
            entity.position.set_exact_z_leptons_for_test(Some(xyz[2]));
            entity.set_in_playfield(true);
            sim.entities_mut_for_test().insert(entity);
        };
        at(
            2,
            bunker_type,
            EntityCategory::Structure,
            &row["input"]["building_location"],
        );
        at(
            1,
            tank_type,
            EntityCategory::Unit,
            &row["output"]["force_coordinate"],
        );
        at(
            3,
            tank_type,
            EntityCategory::Unit,
            &serde_json::json!([4352, 2816, 312]),
        );
        sim.entity_mut_for_test(1)
            .unwrap()
            .bunker
            .set_bunker_link_for_test(BunkerLink::Installed(2));
        sim.entity_mut_for_test(2)
            .unwrap()
            .bunker
            .set_bunker_occupant_for_test(Some(1));

        let pick = |sim: &Simulation, point: (f32, f32)| {
            pick_entity_at_point(
                sim.entities(),
                &[2, 1],
                None,
                Some("Americans"),
                point.0,
                point.1,
                Some(sim.interner()),
                sim.resolved_terrain(),
            )
        };
        // Original6D461A registers buildings before mobile drawing6D465F;
        // 6DA47C keeps the first equal score. Preserve that existing policy.
        // The native ForceTrack head is supplied as a parked pose here; this
        // checks its input consumers, not Drive Process completion/rendering.
        let native_position = sim.entities().get(1).unwrap().position;
        let point =
            crate::sim::visual_position::screen_position(sim.entities().get(1).unwrap());
        assert_eq!(pick(&sim, point), Some(1));
        sim.entity_mut_for_test(1).unwrap().position = sim.entities().get(2).unwrap().position;
        let old_point =
            crate::sim::visual_position::screen_position(sim.entities().get(1).unwrap());
        assert_eq!(
            pick(&sim, old_point),
            Some(2),
            "raw-location overlap reproduces the wrong pick"
        );
        sim.entity_mut_for_test(1).unwrap().position = native_position;
        let selection = compute_click_selection_snapshot_with_playfield(
            sim.entities(),
            &[2, 1],
            &[],
            None,
            Some("Americans"),
            point.0,
            point.1,
            false,
            Some(&retail.rules),
            Some(sim.interner()),
            true,
            sim.resolved_terrain(),
        )
        .unwrap();
        assert_eq!(selection.select, [1]);
        assert!(sim.apply_command(
            "Americans",
            &Command::Attack {
                attacker_id: selection.select[0],
                target_id: 3,
            },
            Some(&retail.rules)
        ));
        let tank = sim.entities().get(1).unwrap();
        assert_eq!(tank.bunker.link().installed_in(), Some(2));
        assert_eq!(
            tank.attack_target.target(),
            Some(crate::sim::combat::TargetKind::Entity(3))
        );
        assert_eq!(sim.entities().get(2).unwrap().bunker.occupant(), Some(1));
    }
}
