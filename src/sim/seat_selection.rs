//! Seat-facing selection policy: point, band, Shift, type select, next and
//! previous, combatants, health and veterancy navigation.
//!
//! Moved from `app/input/{entity_pick,dispatch/selection,
//! selection_navigation}.rs` (RFC 0002 E10, phase 5). Native addresses:
//! `ObjectClass::Select @ 0x005F4520`, `ObjectClass::Deselect @ 0x005F44A0`,
//! `TechnoClass::Select @ 0x006FBFA0`, Next/Previous `0x00536610/0x00536A80`,
//! combatants `0x00732280`, health `0x00733380`, veterancy `0x007336C0`.
//! The windowed client and an OFFLINE API seat still commit every mutation as
//! the simulation's `Command::Select`; a LOCKSTEP API seat keeps its selection
//! in `SeatSelection` and commits nothing. This module never owns state.
//!
//! ## Dependency rules
//! - Part of sim/; no window, GPU or audio.

use crate::map::entities::EntityCategory;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::health_category;
use crate::sim::entity_store::EntityStore;
use crate::sim::intern::InternedId;
use crate::sim::seat_cursor::no_selection_refuses_select;
use crate::sim::seat_pick::{
    HouseStates, PickSource, band_rect_contains_drawn_object, first_selected_is_players,
    is_drawn_for_local_owner, is_local_band_candidate, pick_entity_at_point,
    selection_dynamic_prefix, static_selection_gate, type_is_selectable,
};
use crate::sim::vision::FogState;
use crate::sim::world::ControlProjection;
use std::collections::{HashSet, VecDeque};

/// Health733380 and Veterancy7336C0 share a retained source vector but keep
/// independent last categories and restore distinct selection modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CategoryNavigationKind {
    Health,
    Veterancy,
}

/// Ordered calls into the native selection vector. `clear` runs first,
/// `deselect` removes exact members without disturbing survivors, and `select`
/// is consumed in source encounter order (the insertion policy is owned by
/// [`resolve_selection_mutation`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectionMutation {
    pub clear: bool,
    pub deselect: Vec<u64>,
    pub select: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeSelectTapResult {
    pub mutation: SelectionMutation,
    pub outcome: TypeSelectOutcome,
    pub across_map: bool,
}

/// Localized HUD outcomes emitted by the native TypeSelect action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeSelectOutcome {
    Empty,
    Map,
    Screen,
}

impl TypeSelectOutcome {
    pub const fn csf_key(self) -> &'static str {
        match self {
            Self::Empty => "MSG:NothingSelected",
            Self::Map => "MSG:SelAcrossMap",
            Self::Screen => "MSG:SelAcrossScreen",
        }
    }
}

/// EntityStore keys are monotonic object identities, hence creation order.
pub fn map_entity_creation_order(entities: &EntityStore) -> Vec<u64> {
    entities.values().map(|entity| entity.stable_id()).collect()
}

pub fn compute_click_selection_snapshot(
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
    compute_click_selection_snapshot_with_playfield(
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
        false,
        None,
    )
}

pub fn compute_click_selection_snapshot_with_playfield(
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
    let entities = source.entities();
    let Some(picked_sid) = pick_entity_at_point(
        source,
        encounter_order,
        fog,
        local_owner,
        world_x,
        world_y,
        interner,
        terrain,
    ) else {
        // Non-shift click clears selection; shift-click with no hit keeps it.
        return if additive || current_selection.is_empty() {
            None
        } else {
            Some(SelectionMutation {
                clear: true,
                ..Default::default()
            })
        };
    };

    let picked = entities.get(picked_sid)?;
    let type_str = interner.map_or("", |i| i.resolve(picked.type_ref()));
    // A nonempty selection delegates to WhatActionOnObject; its source/target
    // and modifier gates differ. Don't apply the no-selection leaf to that
    // path or forced/type selection.
    let player = local_owner.and_then(|owner| interner.and_then(|i| i.get(owner)));
    let admitted = (!current_selection.is_empty()
        || !no_selection_refuses_select(picked, fog, player))
        && static_selection_gate(picked, type_str, rules, require_playfield_membership);
    // A shift-click adds when the selection it is joining is the local player's,
    // whatever was clicked. The native toggle-select arm (action 8,
    // `cmp ebx, 8` at 0x004ABD24; the ordinary ACTION_SELECT arm at
    // 0x004ABDC5..0x004ABE4A is the one that clears first) asks
    // `HouseClass__IsHumanPlayer(CurrentObjects[0]->Owner)` — 0x004ABD42 loads
    // `CurrentObjects[0]`, calls its owner virtual `+0x3C`, and 0x004ABD50 calls
    // 0x0050B6F0 (`house == g_PlayerPtr` in a nonzero game mode, 0x0050B716;
    // the House's IsHuman/PlayerControl bytes in a campaign, 0x0050B6F9 and
    // 0x0050B703); a false answer at 0x004ABD57 jumps to the replace path. It
    // is a test on what is ALREADY selected, never on whether the clicked
    // object matches it.
    //
    // Enemy clicks genuinely reach this arm. `TechnoClass__What_Action_OnObject`
    // 0x006FFEC0 short-circuits to toggle-select (`mov eax, 8` at 0x00700107)
    // whenever the
    // Shift pair `DAT_00A8EC08`/`0C` is down and the Ctrl pair is not — gated on
    // `IsHumanPlayer` of the SELECTED object's owner `[ESI+0x21C]`, with no test
    // on the clicked object at all.
    //
    // That first test is only half the decision. The arm's add branch calls the
    // clicked object's vtable `+0x14C` Select (`TechnoClass__Select`
    // 0x006FBFA0, 0x004ABDBA), whose `ObjectClass__Select` 0x005F4520 runs
    // `Unselect_All_With_Mode_Reset` 0x0048DC90 (0x005F45AF..0x005F45F8) when
    // the new object is not the player's. The selection ledger owns that Select
    // (`resolve_selection_mutation`): shift-clicking an enemy while your own
    // army is selected drains the army and leaves the enemy alone selected,
    // and an enemy that Select refuses leaves the army selected.
    // Residual: a pick this gate refuses answers no snapshot, so it starts no
    // action-line timer; native starts it after the toggle arm (0x004ABFAE).
    // Visible only as a missing line flash on such a refused Shift-click.
    //
    // VERA-internal: gamemd always has a `g_PlayerPtr`, so it has no answer for
    // "the local house is unknown". Sandbox and test callers pass no owner, and
    // those keep the ordinary add/toggle rather than being forced down the
    // replace path. gamemd equivalent UNCHECKED because the state cannot arise —
    // both production call sites always pass a resolved owner and interner.
    let selection_is_local =
        first_selected_is_players(source, current_selection, local_owner, interner);

    if !additive || current_selection.is_empty() || !selection_is_local {
        return Some(SelectionMutation {
            clear: true,
            select: admitted.then_some(picked_sid).into_iter().collect(),
            ..Default::default()
        });
    }
    if current_selection.contains(&picked_sid) {
        Some(SelectionMutation {
            deselect: vec![picked_sid],
            ..Default::default()
        })
    } else {
        admitted.then(|| SelectionMutation {
            select: vec![picked_sid],
            ..Default::default()
        })
    }
}

/// BandBox_LeftUp's toggle arm (action 8) runs only while the first selected
/// object's House passes IsHumanPlayer (`0x004ABD35..0x004ABD57`,

pub fn compute_box_selection_snapshot(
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
    houses: Option<&HouseStates>,
    interner: Option<&crate::sim::intern::StringInterner>,
) -> Option<SelectionMutation> {
    compute_box_selection_snapshot_with_playfield(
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
        false,
    )
}

pub fn compute_box_selection_snapshot_with_playfield(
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
    houses: Option<&HouseStates>,
    interner: Option<&crate::sim::intern::StringInterner>,
    require_playfield_membership: bool,
) -> Option<SelectionMutation> {
    if !band_rect_contains_drawn_object(source, preflight_order, min_x, min_y, max_x, max_y) {
        return None;
    }
    let candidates = entities_in_rect(
        source,
        encounter_order,
        fog.map(|(fog, _)| fog),
        local_owner,
        min_x,
        min_y,
        max_x,
        max_y,
        rules,
        houses,
        interner,
        require_playfield_membership,
    );
    if additive {
        // The native band callback only ever calls Select — there is no Deselect
        // anywhere on this path, and the shift branch merely skips the clear. So
        // a shift drag across units already in the group keeps them.
        let candidates: Vec<u64> = candidates
            .into_iter()
            .filter(|sid| !current_selection.contains(sid))
            .collect();
        if candidates.is_empty() {
            return None;
        }
        return Some(SelectionMutation {
            select: candidates,
            ..Default::default()
        });
    }
    Some(SelectionMutation {
        clear: true,
        select: candidates,
        ..Default::default()
    })
}

pub fn compute_type_select_tap_with_playfield(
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
    let entities = source.entities();
    let control = source.selection_control();
    let mut mutation = SelectionMutation::default();
    let mut selected = current_selection.to_vec();
    if selected.len() == 1 {
        // `Tactical::Unselect_If_Not_Owned @ 0x006DA770`.
        let nonlocal = entities.get(selected[0]).is_some_and(|entity| {
            !type_select_owner_admits(control.as_ref(), local_owner, entity, interner)
        });
        if nonlocal {
            mutation.deselect.push(selected[0]);
            selected.clear();
        }
    }

    let mut seeds: Vec<TypeSelectionSeed> = Vec::new();
    for id in selected.iter().copied() {
        let Some(entity) = entities.get(id) else {
            continue;
        };
        push_type_select_entity_seeds(&mut seeds, entity, rules, interner);
    }
    if seeds.is_empty() {
        // `TypeSelectCommand::ExecuteTap @ 0x00732950` has no seedless return:
        // no screen object matches, so the scope byte B0FE64 turns to the map
        // (0x00732AAD), and a held-T click or band that follows selects across
        // the map (`TypeSelect__SelectExactTypeBatch` reads it at 0x007327D3).
        return TypeSelectTapResult {
            mutation,
            outcome: TypeSelectOutcome::Empty,
            across_map: true,
        };
    }

    if !across_map {
        let visible = type_select_candidates(
            source,
            control.as_ref(),
            screen_order,
            &seeds,
            fog,
            local_owner,
            rules,
            interner,
            true,
            require_playfield_membership,
        );
        if visible.iter().any(|id| !selected.contains(id)) {
            mutation.select.extend(type_select_final_admissions(
                entities,
                &visible,
                rules,
                interner,
                require_playfield_membership,
            ));
            return TypeSelectTapResult {
                mutation,
                outcome: TypeSelectOutcome::Screen,
                across_map: false,
            };
        }
    }

    let map_candidates = type_select_candidates(
        source,
        control.as_ref(),
        map_order,
        &seeds,
        None,
        local_owner,
        rules,
        interner,
        false,
        require_playfield_membership,
    );
    mutation.select.extend(type_select_final_admissions(
        entities,
        &map_candidates,
        rules,
        interner,
        require_playfield_membership,
    ));
    TypeSelectTapResult {
        mutation,
        outcome: TypeSelectOutcome::Map,
        across_map: true,
    }
}

/// Ares GetSelectionGroupID1003DB30/1003DB50 and strcmpi10003990, used by
/// IDMatches732C30 ->1004A490, click/band4ABD6C..4ABE58 ->10041760 and
/// PlayerOwnedAliveAndNamed7327AA ->10041CD0. The rules owner provides the
/// same key for all these callers; ownership, scope and admission stay here.
type TypeSelectionSeed = (InternedId, EntityCategory);

fn type_selection_matches(
    left: TypeSelectionSeed,
    right: TypeSelectionSeed,
    rules: Option<&RuleSet>,
    interner: Option<&crate::sim::intern::StringInterner>,
) -> bool {
    if let (Some(rules), Some(interner)) = (rules, interner)
        && rules.ares()
    {
        return rules
            .type_selection_key(left.1.into(), interner.resolve(left.0))
            .eq_ignore_ascii_case(
                rules.type_selection_key(right.1.into(), interner.resolve(right.0)),
            );
    }
    left.0 == right.0
}

fn push_type_select_seed(
    seeds: &mut Vec<TypeSelectionSeed>,
    seed: TypeSelectionSeed,
    rules: Option<&RuleSet>,
    interner: Option<&crate::sim::intern::StringInterner>,
) {
    if !seeds
        .iter()
        .any(|&existing| type_selection_matches(existing, seed, rules, interner))
    {
        seeds.push(seed);
    }
}

/// One object's TypeSelect seeds: its exact `(type, category)` and, while
/// `General/TypeSelectUseDeploy` admits it, the types it deploys into and
/// undeploys into (`TypeSelectCommand::ExecuteTap @ 0x00732950` seeds the walk
/// this way). Shared by the T tap and VERA's right-click-orders double-click.
fn push_type_select_entity_seeds(
    seeds: &mut Vec<TypeSelectionSeed>,
    entity: &crate::sim::game_entity::GameEntity,
    rules: Option<&RuleSet>,
    interner: Option<&crate::sim::intern::StringInterner>,
) {
    let own = interner.map_or("", |i| i.resolve(entity.type_ref()));
    push_type_select_seed(
        seeds,
        (entity.type_ref(), entity.category()),
        rules,
        interner,
    );
    if rules.is_none_or(RuleSet::type_select_uses_deploy)
        && let Some(object) = rules.and_then(|r| r.object(own))
    {
        if let Some(deploys_into) = object.deploys_into.as_deref()
            && let Some(type_ref) = interner.and_then(|i| i.get(deploys_into))
        {
            push_type_select_seed(
                seeds,
                (type_ref, EntityCategory::Structure),
                rules,
                interner,
            );
        }
        if let Some(undeploys_into) = object.undeploys_into.as_deref()
            && let Some(type_ref) = interner.and_then(|i| i.get(undeploys_into))
        {
            push_type_select_seed(seeds, (type_ref, EntityCategory::Unit), rules, interner);
        }
    }
}

fn type_select_candidates(
    source: impl PickSource,
    control: Option<&ControlProjection<'_>>,
    source_order: &[u64],
    seeds: &[TypeSelectionSeed],
    fog: Option<(&FogState, &crate::map::houses::HouseAllianceMap)>,
    local_owner: Option<&str>,
    rules: Option<&RuleSet>,
    interner: Option<&crate::sim::intern::StringInterner>,
    screen_only: bool,
    require_playfield_membership: bool,
) -> Vec<u64> {
    let entities = source.entities();
    let local_owner_id = local_owner.and_then(|owner| interner.and_then(|i| i.get(owner)));
    source_order
        .iter()
        .filter_map(|id| {
            let entity = entities.get(*id)?;
            let owner = interner.map_or("", |i| i.resolve(entity.owner()));
            let type_id = interner.map_or("", |i| i.resolve(entity.type_ref()));
            if !entity.lifecycle.object_alive()
                || !type_select_owner_admits(control, local_owner, entity, interner)
                || !seeds.iter().any(|&seed| {
                    type_selection_matches(
                        seed,
                        (entity.type_ref(), entity.category()),
                        rules,
                        interner,
                    )
                })
                || (screen_only
                    && entity.category() != EntityCategory::Structure
                    && !is_drawn_for_local_owner(
                        fog,
                        local_owner,
                        owner,
                        entity,
                        local_owner_id,
                        source.terrain(),
                    ))
            {
                return None;
            }
            let dynamic = selection_dynamic_prefix(entity, entities, rules, interner)
                && type_is_selectable(type_id, rules)
                && (!require_playfield_membership || entity.in_playfield());
            // The ID match's independent building arm (732C61..732C83)
            // admits UndeploysInto even when the dynamic virtual refuses it.
            let structure_admission = entity.category() == EntityCategory::Structure
                && rules.is_some_and(|rules| rules.structure_type_selectable(type_id));
            (dynamic || structure_admission).then_some(*id)
        })
        .collect()
}

/// The owner arm of the T key's predicates, asked of the object's House
/// ([ControlProjection::can_select]). A world without a local player
/// keeps every owner, as the headless fixtures always have; a source without
/// a house table falls back to exact local-owner identity.
fn type_select_owner_admits(
    control: Option<&ControlProjection<'_>>,
    local_owner: Option<&str>,
    entity: &crate::sim::game_entity::GameEntity,
    interner: Option<&crate::sim::intern::StringInterner>,
) -> bool {
    local_owner.is_none_or(|local| {
        control
            .map(|control| control.can_select(entity.owner()))
            .unwrap_or_else(|| {
                interner
                    .map_or("", |i| i.resolve(entity.owner()))
                    .eq_ignore_ascii_case(local)
            })
    })
}

fn type_select_final_admissions(
    entities: &EntityStore,
    candidates: &[u64],
    rules: Option<&RuleSet>,
    interner: Option<&crate::sim::intern::StringInterner>,
    require_playfield_membership: bool,
) -> Vec<u64> {
    candidates
        .iter()
        .copied()
        .filter(|id| {
            entities.get(*id).is_some_and(|entity| {
                let type_id = interner.map_or("", |i| i.resolve(entity.type_ref()));
                static_selection_gate(entity, type_id, rules, require_playfield_membership)
            })
        })
        .collect()
}

pub fn compute_type_select_click_mutation_with_playfield(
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
    let Some(clicked) = source.entities().get(clicked_id) else {
        return SelectionMutation::default();
    };
    let clicked_type = (clicked.type_ref(), clicked.category());
    let control = source.selection_control();
    let additive = additive
        && (current_selection.is_empty()
            || first_selected_is_players(source, current_selection, local_owner, interner));
    if additive && current_selection.contains(&clicked_id) {
        return SelectionMutation {
            deselect: matching_type_group(
                source,
                control.as_ref(),
                scope_order,
                clicked_type,
                local_owner,
                rules,
                interner,
                false,
                require_playfield_membership,
            )
            .into_iter()
            .filter(|id| current_selection.contains(id))
            .collect(),
            ..Default::default()
        };
    }
    SelectionMutation {
        clear: !additive,
        select: matching_type_group(
            source,
            control.as_ref(),
            scope_order,
            clicked_type,
            local_owner,
            rules,
            interner,
            true,
            require_playfield_membership,
        ),
        ..Default::default()
    }
}

/// VERA right-click orders: a double-click on an object selects every object
/// of its type that the local player controls and that the screen currently
/// shows, the T key's screen pass applied to the object under the cursor
/// instead of the current selection.
///
/// `None` unless the click found an object the local player controls and the
/// selection gates admit, so ground, an enemy and a refused object all keep
/// the ordinary click's meaning. There is no map fallback: a type with one
/// on-screen member keeps just that member selected, where the T tap would
/// widen the scope to the whole map. VERA-only, reached only under the
/// `RightClickOrders` option.
pub fn compute_double_click_type_select_with_playfield(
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
    let clicked_id = pick_entity_at_point(
        source,
        click_order,
        fog.map(|(fog, _)| fog),
        local_owner,
        world_x,
        world_y,
        interner,
        terrain,
    )?;
    let entities = source.entities();
    let control = source.selection_control();
    let clicked = entities.get(clicked_id)?;
    if !type_select_owner_admits(control.as_ref(), local_owner, clicked, interner) {
        return None;
    }
    let type_id = interner.map_or("", |i| i.resolve(clicked.type_ref()));
    if !static_selection_gate(clicked, type_id, rules, require_playfield_membership) {
        return None;
    }
    let mut seeds = Vec::new();
    push_type_select_entity_seeds(&mut seeds, clicked, rules, interner);
    let visible = type_select_candidates(
        source,
        control.as_ref(),
        screen_order,
        &seeds,
        fog,
        local_owner,
        rules,
        interner,
        true,
        require_playfield_membership,
    );
    let select = type_select_final_admissions(
        entities,
        &visible,
        rules,
        interner,
        require_playfield_membership,
    );
    if select.is_empty() {
        // Never let a double-click select less than its first click would.
        return None;
    }
    Some(SelectionMutation {
        clear: true,
        select,
        ..Default::default()
    })
}

pub fn compute_type_select_box_mutation_with_playfield(
    source: impl PickSource,
    screen_order: &[u64],
    scope_order: &[u64],
    current_selection: &[u64],
    _fog: Option<&FogState>,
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
    let entities = source.entities();
    let mut represented_types = Vec::new();
    for &id in screen_order {
        let Some(entity) = entities.get(id) else {
            continue;
        };
        let (sx, sy) = source.screen_position(entity);
        if !entity.lifecycle.object_alive()
            || sx < min_x
            || sx > max_x
            || sy < min_y
            || sy > max_y
            || source.conceals(entity)
        {
            continue;
        }
        push_type_select_seed(
            &mut represented_types,
            (entity.type_ref(), entity.category()),
            rules,
            interner,
        );
    }

    let control = source.selection_control();
    let mut select = Vec::new();
    for type_ref in represented_types {
        select.extend(matching_type_group(
            source,
            control.as_ref(),
            scope_order,
            type_ref,
            local_owner,
            rules,
            interner,
            true,
            require_playfield_membership,
        ));
    }
    select.retain(|id| !additive || !current_selection.contains(id));
    SelectionMutation {
        clear: !additive,
        select,
        ..Default::default()
    }
}

fn matching_type_group(
    source: impl PickSource,
    control: Option<&ControlProjection<'_>>,
    source_order: &[u64],
    type_ref: TypeSelectionSeed,
    local_owner: Option<&str>,
    rules: Option<&RuleSet>,
    interner: Option<&crate::sim::intern::StringInterner>,
    selecting: bool,
    require_playfield_membership: bool,
) -> Vec<u64> {
    source_order
        .iter()
        .filter_map(|id| {
            let entity = source.entities().get(*id)?;
            let type_id = interner.map_or("", |i| i.resolve(entity.type_ref()));
            if !entity.lifecycle.object_alive()
                || entity.lifecycle.in_limbo()
                || !type_selection_matches(
                    (entity.type_ref(), entity.category()),
                    type_ref,
                    rules,
                    interner,
                )
                || !type_select_owner_admits(control, local_owner, entity, interner)
                || (selecting
                    && !static_selection_gate(entity, type_id, rules, require_playfield_membership))
            {
                return None;
            }
            Some(*id)
        })
        .collect()
}

fn entities_in_rect(
    source: impl PickSource,
    encounter_order: &[u64],
    _fog: Option<&FogState>,
    local_owner: Option<&str>,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    rules: Option<&RuleSet>,
    _houses: Option<&HouseStates>,
    interner: Option<&crate::sim::intern::StringInterner>,
    require_playfield_membership: bool,
) -> Vec<u64> {
    let entities = source.entities();
    let control = source.selection_control();
    encounter_order
        .iter()
        .filter_map(|entity| {
            let entity = entities.get(*entity)?;
            // Rectangle first, the way the native walk does it: the per-object
            // filter only runs for objects the box actually covers.
            let (sx, sy) = source.screen_position(entity);
            if !(sx >= min_x && sx <= max_x && sy >= min_y && sy <= max_y) {
                return None;
            }
            let owner_str = interner.map_or("", |i| i.resolve(entity.owner()));
            let type_str = interner.map_or("", |i| i.resolve(entity.type_ref()));
            if !is_local_band_candidate(
                control.as_ref(),
                local_owner,
                owner_str,
                entity,
                type_str,
                rules,
                require_playfield_membership,
            ) {
                return None;
            }
            if !selection_dynamic_prefix(entity, entities, rules, interner) {
                return None;
            }
            Some(entity.stable_id())
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectDirection {
    Next,
    Previous,
}

/// Display4AA2B0/4AA380 walk retained Ground/Air/Top vectors, reversing
/// both the layer and member order for Previous. No navigation cache or sort.
/// Sim-scale deviation: the simulation keeps Ground unordered
/// (`DisplayLayers::submit`), so the walk visits Ground in that set's order
/// (submission order until a removal swaps a member) rather than gamemd's
/// roughly GetYSort-sorted vector.
pub fn next_object(
    sim: &crate::sim::world::Simulation,
    viewer: InternedId,
    rules: Option<&RuleSet>,
    control: &ControlProjection<'_>,
    anchor: Option<u64>,
    direction: ObjectDirection,
) -> Option<u64> {
    use crate::sim::world::display_layers::DisplayLayer;
    let layers = sim.display_layers();
    let ids = layers
        .members(DisplayLayer::GROUND)
        .iter()
        .chain(layers.members(DisplayLayer::AIR))
        .chain(layers.members(DisplayLayer::TOP))
        .copied();
    let eligible = |id| {
        let Some(entity) = sim.entities().get(id) else {
            return false;
        };
        crate::sim::seat_pick::is_seat_selectable_object(sim, viewer, control, rules, entity)
            && selection_dynamic_prefix(entity, sim.entities(), rules, Some(sim.interner()))
            && rules.is_some_and(|rules| sim.object_is_selectable(id, rules))
    };
    match direction {
        ObjectDirection::Next => after_anchor(ids, anchor, eligible),
        ObjectDirection::Previous => after_anchor(ids.rev(), anchor, eligible),
    }
}

fn after_anchor(
    ids: impl Iterator<Item = u64>,
    anchor: Option<u64>,
    mut eligible: impl FnMut(u64) -> bool,
) -> Option<u64> {
    let mut first = None;
    let mut passed_anchor = anchor.is_none();
    for id in ids {
        if !eligible(id) {
            continue;
        }
        first.get_or_insert(id);
        if passed_anchor {
            return Some(id);
        }
        passed_anchor = anchor == Some(id);
    }
    // Missing and ineligible anchors wrap just like the final eligible member.
    first
}

pub struct CombatantSelection {
    pub mutation: SelectionMutation,
    pub across_map: bool,
}

/// P732280, Health733380 and Y7336C0 share the A8B538 defeat guard:
/// House4FC1B0..4FC205 sets it only for PlayerPtr; session52DA94 and
/// cooperative setup5C38A8..5C3ABE clear it. The House defeat owner supplies
/// this state; input keeps no competing defeat flag.
pub fn selection_navigation_allowed(sim: &crate::sim::world::Simulation) -> bool {
    !sim.local_player_defeated()
}

/// The same defeat guard for a named seat.
pub fn selection_navigation_allowed_for(
    sim: &crate::sim::world::Simulation,
    house: InternedId,
) -> bool {
    !sim.houses()
        .get(&house)
        .is_some_and(|state| state.is_defeated())
}

/// P732280's local/alive collection precedes its combatant/dynamic screen
/// preflight. Final ObjectSelect admission remains in the shared ledger;
/// a refused Select can keep this call on-screen with no final members.
pub fn combatant_selection(
    sim: &crate::sim::world::Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    screen_order: &[u64],
    map_order: &[u64],
    selected: &[u64],
    replace: bool,
    mut across_map: bool,
) -> CombatantSelection {
    let mut mutation = SelectionMutation {
        clear: replace,
        ..Default::default()
    };
    let player_owned = |owner| control.can_select(owner);
    // Tactical6DA770 drops a lone non-player-controlled selection before
    // testing the shared mode. Deselect clears Follow but retains that mode.
    let dropped = selected.first().copied().filter(|id| {
        selected.len() == 1
            && sim
                .entities()
                .get(*id)
                .is_some_and(|entity| !player_owned(entity.owner()))
    });
    if let Some(id) = dropped {
        mutation.deselect.push(id);
    }
    // TypeSelect__AliveLocalOwnerPredicate732580 does not read Health,
    // Limbo, discovery or in-playfield state. These are not N/M candidates.
    let local_alive = |id: &u64| {
        sim.entities()
            .get(*id)
            .is_some_and(|entity| entity.lifecycle.object_alive() && player_owned(entity.owner()))
    };
    // Final7325C0 calls the existing dynamic13C prefix (which refuses the
    // offline latch +1C8) and Object138 owner.
    let combatant = |id: &u64| {
        sim.entities().get(*id).is_some_and(|entity| {
            entity.category() != EntityCategory::Structure
                && sim
                    .interner()
                    .object_type(entity.type_ref(), rules)
                    .is_some_and(|object| object.is_selectable_combatant)
                && selection_dynamic_prefix(
                    entity,
                    sim.entities(),
                    Some(rules),
                    Some(sim.interner()),
                )
                && sim.object_is_selectable(*id, rules)
        })
    };
    let screen: Vec<_> = if across_map {
        Vec::new()
    } else {
        screen_order.iter().copied().filter(local_alive).collect()
    };
    if !across_map {
        let selected: HashSet<_> = selected.iter().copied().collect();
        across_map = !screen
            .iter()
            .any(|id| combatant(id) && (dropped == Some(*id) || !selected.contains(id)));
    }
    let candidates = if across_map {
        map_order.iter().copied().filter(local_alive).collect()
    } else {
        screen
    };
    mutation.select = candidates.into_iter().filter(combatant).collect();
    CombatantSelection {
        mutation,
        across_map,
    }
}

#[derive(Debug, Default)]
pub struct CategoryNavigation {
    pub candidates: Vec<u64>,
    // Original845560/845564 start at -1. None retains that sentinel without
    // treating a forged continuing mode as a previously visited category.
    pub health_category: Option<u8>,
    pub veterancy_category: Option<u8>,
}

impl CategoryNavigation {
    /// Original733160 scans backward and stable-erases one last match. It
    /// changes neither category, selection mode nor the independent map byte.
    pub fn pointer_expired(&mut self, id: u64) {
        if let Some(index) = self
            .candidates
            .iter()
            .rposition(|candidate| *candidate == id)
        {
            self.candidates.remove(index);
        }
    }

    /// Read-only capture of the authoritative B0FE6C source and last categories.
    pub fn navigation_view(&self) -> (&[u64], Option<u8>, Option<u8>) {
        (
            &self.candidates,
            self.health_category,
            self.veterancy_category,
        )
    }

    pub fn clear(&mut self) {
        self.candidates.clear();
    }

    fn category(&self, kind: CategoryNavigationKind) -> Option<u8> {
        match kind {
            CategoryNavigationKind::Health => self.health_category,
            CategoryNavigationKind::Veterancy => self.veterancy_category,
        }
    }

    pub fn record_category(&mut self, kind: CategoryNavigationKind, category: u8) {
        debug_assert!(category < 3);
        match kind {
            CategoryNavigationKind::Health => self.health_category = Some(category),
            CategoryNavigationKind::Veterancy => self.veterancy_category = Some(category),
        }
    }

    /// Fresh entry snapshots before clearing and starts at critical/elite
    /// even with Shift. Continuing taps retain the vector and advance only
    /// this command's category. The caller records it after feedback.
    pub fn prepare(
        &mut self,
        kind: CategoryNavigationKind,
        continuing: bool,
        selected: Vec<u64>,
        visible: Vec<u64>,
    ) -> u8 {
        if continuing {
            self.category(kind).map_or(0, |category| (category + 1) % 3)
        } else {
            self.candidates = if selected.is_empty() {
                visible
            } else {
                selected
            };
            0
        }
    }
}

pub fn entity_navigation_category(
    sim: &crate::sim::world::Simulation,
    rules: &RuleSet,
    id: u64,
    kind: CategoryNavigationKind,
) -> Option<u8> {
    let entity = sim.entities().get(id)?;
    match kind {
        CategoryNavigationKind::Health => {
            let object = sim.interner().object_type(entity.type_ref(), rules)?;
            Some(health_category(
                entity.health.current(),
                object.strength,
                rules.general.condition_red,
                rules.general.condition_yellow,
            ))
        }
        // Y7336C0 calls750030 on live raw+150, never the announced-rank cache.
        CategoryNavigationKind::Veterancy => {
            Some(crate::sim::combat::veterancy::veterancy_level(entity.veterancy.raw()) as u8)
        }
    }
}

pub struct CategorySelection {
    pub mutation: SelectionMutation,
    pub category: u8,
    pub has_candidates: bool,
}

pub fn category_selection(
    sim: &crate::sim::world::Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    navigation: &mut CategoryNavigation,
    kind: CategoryNavigationKind,
    continuing: bool,
    screen_order: &[u64],
    selected: Vec<u64>,
    replace: bool,
) -> Option<CategorySelection> {
    // The A8B538 defeat guard reads the viewer's own house: the windowed
    // client's projection names PlayerPtr, a named API seat names its own
    // house. Re-checking the one local player here would refuse a surviving
    // seat while another house is defeated.
    if let Some(viewer) = control.local_command_house() {
        if !selection_navigation_allowed_for(sim, viewer) {
            return None;
        }
    } else if !selection_navigation_allowed(sim) {
        return None;
    }
    // Rust's typed GameEntity store represents the Techno abstract bit. The
    // selected source732050 has no Alive/owner/building gate. Screen731F70
    // applies7335F0 only when that selected source is empty.
    let selected: Vec<_> = selected
        .into_iter()
        .filter(|id| sim.entities().contains(*id))
        .collect();
    let visible = if !continuing && selected.is_empty() {
        screen_order
            .iter()
            .copied()
            .filter(|id| {
                sim.entities().get(*id).is_some_and(|entity| {
                    entity.lifecycle.object_alive()
                        && entity.category() != EntityCategory::Structure
                        && control.can_select(entity.owner())
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    let category = navigation.prepare(kind, continuing, selected, visible);
    let has_candidates = !navigation.candidates.is_empty();
    let mutation = SelectionMutation {
        clear: !continuing || replace,
        select: navigation
            .candidates
            .iter()
            .copied()
            .filter(|id| entity_navigation_category(sim, rules, *id, kind) == Some(category))
            .collect(),
        ..Default::default()
    };
    Some(CategorySelection {
        mutation,
        category,
        has_candidates,
    })
}

/// The selected objects, in entity-store order. The simulation owns only the
/// selected bit; a seat that has no local ledger (the API, a headless seat)
/// reads membership this way. The windowed client keeps its native vector
/// order in its input ledger and passes that instead.
pub fn selected_ids_in_store_order(sim: &crate::sim::world::Simulation) -> Vec<u64> {
    sim.entities()
        .values()
        .filter(|entity| entity.seldom.selection.is_selected())
        .map(|entity| entity.stable_id())
        .collect()
}

/// Object5F44A0/5F4520 effects on the immediate local selection ledger. This
/// is also the read-only native-comparison seam; the command receiver commits
/// the final membership through the same Simulation admission owner.
pub struct SelectionMutationEffects {
    pub ordered: Vec<u64>,
    pub successful_adds: Vec<u64>,
    /// The adds made by the first successful Select call, its planning
    /// expansion included.
    pub first_select_adds: usize,
    /// Whether the first Select call made (an object not already selected)
    /// succeeded; true when none was made.
    pub first_attempt_added: bool,
    pub follow_target: Option<u64>,
    pub native_selection_mode_reset: bool,
    /// Unselect_All ran: the mutation's clear, or a Select draining another
    /// selection (0x005F45F8).
    pub unselected_all: bool,
}

pub fn resolve_selection_mutation(
    sim: &crate::sim::world::Simulation,
    rules: Option<&RuleSet>,
    current: Vec<u64>,
    follow_target: Option<u64>,
    placement_armed: bool,
    planning_active: bool,
    mutation: &SelectionMutation,
) -> SelectionMutationEffects {
    resolve_selection_mutation_for(
        sim,
        rules,
        current,
        follow_target,
        placement_armed,
        planning_active,
        None,
        None,
        mutation,
    )
}

/// [`resolve_selection_mutation`] for a named seat: `viewer` answers
/// `TechnoClass::Select`'s gate for that house instead of PlayerPtr.
pub fn resolve_selection_mutation_for(
    sim: &crate::sim::world::Simulation,
    rules: Option<&RuleSet>,
    current: Vec<u64>,
    mut follow_target: Option<u64>,
    placement_armed: bool,
    planning_active: bool,
    viewer: Option<InternedId>,
    control: Option<&ControlProjection<'_>>,
    mutation: &SelectionMutation,
) -> SelectionMutationEffects {
    let deselected: HashSet<_> = mutation.deselect.iter().copied().collect();
    let mut native_selection_mode_reset = mutation.clear;
    let mut ordered: VecDeque<_> = current
        .into_iter()
        .filter(|id| {
            let remove = mutation.clear || deselected.contains(id);
            if remove {
                // Deselect's Follow clear precedes Select, even for a singleton
                // that will immediately be reselected. A final-set diff loses it.
                //5F44A0 itself retains SelectionMode; UnselectAll and a
                // successful new Select are the reset callers.
                if follow_target == Some(*id) {
                    follow_target = None;
                }
            }
            !remove
        })
        .collect();
    let mut members: HashSet<_> = ordered.iter().copied().collect();
    let mut successful_adds = Vec::new();
    let mut first_select_adds = 0;
    let mut first_attempt_added = None;
    let mut unselected_all = mutation.clear;
    // Every input Select is vt+0x14C, TechnoClass::Select (0x006FBFA0 in
    // each Techno vtable; click 0x004ABDBA/0x004ABE72, band 0x004AC2F1,
    // team 0x00731344/0x0073156C, the type, combatant, category and
    // next-object walks): its gate (`techno_select_admits`), then
    // ObjectClass::Select (0x005F4520, called only from 0x006FBFC7): the
    // admission against the newest ledger and placement and, into a
    // non-empty selection, Unselect_All (0x0048DC90 at 0x005F45F8,
    // `select_unselects_all`) against the ledger's first entry, whose
    // Deselects (0x005F44A0) release Follow, before the insert. So the
    // player's object drains another house's selection, and the reverse.
    // VERA-only residual: the trainer's Reveal Map lets the picker reach an
    // enemy the current house has not discovered, and this gate refuses it
    // (gamemd has no presentation-only reveal). Debug builds only.
    let mut select = |id: u64,
                      ordered: &mut VecDeque<u64>,
                      members: &mut HashSet<u64>,
                      adds: &mut Vec<u64>,
                      follow_target: &mut Option<u64>| {
        let select_gate = match viewer {
            Some(house) => sim.techno_select_admits_for(id, house),
            None => sim.techno_select_admits(id),
        };
        if placement_armed
            || members.contains(&id)
            || !select_gate
            || !rules.is_some_and(|rules| sim.can_select_object(id, rules))
        {
            return false;
        }
        let drains = match (control, ordered.front()) {
            (Some(control), Some(&first)) => sim.select_unselects_all_with(first, id, control),
            (None, Some(&first)) => sim.select_unselects_all(first, id),
            (_, None) => false,
        };
        if drains {
            unselected_all = true;
            for removed in ordered.drain(..) {
                members.remove(&removed);
                if *follow_target == Some(removed) {
                    *follow_target = None;
                }
            }
        }
        members.insert(id);
        adds.push(id);
        insert_selected_id(ordered, id, sim, rules);
        true
    };
    for &id in &mutation.select {
        let attempted = !members.contains(&id);
        let added = select(
            id,
            &mut ordered,
            &mut members,
            &mut successful_adds,
            &mut follow_target,
        );
        if attempted && first_attempt_added.is_none() {
            first_attempt_added = Some(added);
        }
        if !added {
            continue;
        }
        native_selection_mode_reset = true;
        // TechnoClass::Select ends with 0x00637840 (0x006FC020), whose one
        // port names the tail-node partners to Select (vt+0x14C) here; these
        // nested Selects do not expand again (AC4CF6). They run before the
        // band-box callback clears the voice latch (0x004AC2FB), so they
        // speak with their Select. A connect (0x0063AD50) can put another
        // house's object on the player's node; its Select drains the ledger
        // like any other.
        for member in sim.planning_select_partners(id, planning_active) {
            select(
                member,
                &mut ordered,
                &mut members,
                &mut successful_adds,
                &mut follow_target,
            );
        }
        if first_select_adds == 0 {
            first_select_adds = successful_adds.len();
        }
    }
    SelectionMutationEffects {
        ordered: ordered.into(),
        successful_adds,
        first_select_adds,
        first_attempt_added: first_attempt_added.unwrap_or(true),
        follow_target,
        native_selection_mode_reset,
        unselected_all,
    }
}

pub fn insert_selected_id(
    ordered: &mut VecDeque<u64>,
    id: u64,
    sim: &crate::sim::world::Simulation,
    rules: Option<&RuleSet>,
) {
    let positive_damage_primary = sim.entities().get(id).is_some_and(|entity| {
        let type_id = sim.interner().resolve(entity.type_ref());
        rules
            .and_then(|rules| rules.object(type_id))
            .and_then(|object| object.primary())
            .and_then(|weapon_id| rules.and_then(|rules| rules.weapon(weapon_id)))
            .is_some_and(|weapon| weapon.damage > 0)
    });
    insert_selected_id_by_role(ordered, id, positive_damage_primary);
}

// Active-retail ObjectClass::Select5F4520 reads type+C9C at5F461F,
// prepends at5F468C/5F469A, otherwise appends at5F470E. ReadINI715793..7157AE
// derives that byte from Primary(+898)->Damage(+A4)>0. No RNG/timer here;
// successful-add voices remain in candidate order outside this ordering helper.
pub fn insert_selected_id_by_role(
    ordered: &mut VecDeque<u64>,
    id: u64,
    positive_damage_primary: bool,
) {
    if positive_damage_primary {
        ordered.push_front(id);
    } else {
        ordered.push_back(id);
    }
}

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    use super::*;
    use crate::rules::ruleset::RuleSet;
    use crate::sim::world::Simulation;

    fn test_rules() -> RuleSet {
        RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
            "[InfantryTypes]\n0=E1\n[E1]\nStrength=100\n",
        ))
        .expect("test rules")
    }

    #[test]
    fn a_seat_keeps_delegated_units_with_its_own() {
        crate::test_fixture::on_game_stack(|| {
            use crate::sim::control_authority::{ControlGrant, ControlGrantLevel};
            use crate::sim::house_state::HouseState;
            use crate::sim::scenario_session::ScenarioGameMode;
            use crate::sim::world::{install_control_grants, install_session_mode};

            let rules = test_rules();
            let mut sim = Simulation::with_seed(31);
            let primary = sim.intern("Primary");
            let units = sim.intern("Units");
            let full = sim.intern("Full");
            for (index, house) in [primary, units, full].into_iter().enumerate() {
                sim.houses_mut_for_test().register(HouseState::new(
                    house,
                    index as u8,
                    None,
                    true,
                    0,
                    1,
                ));
            }
            sim.session_mut_for_test()
                .set_current_house_for_test(Some(units));
            install_session_mode(&mut sim.session, &mut sim.mapgen_rng, ScenarioGameMode::Lan);
            sim.session
                .install_shared_house_sources(vec![0, 0, 1, 2], Some(0));
            install_control_grants(
                &mut sim.session,
                &sim.houses,
                vec![
                    ControlGrant {
                        source: 1,
                        house: 1,
                        level: ControlGrantLevel::UnitsOnly,
                    },
                    ControlGrant {
                        source: 1,
                        house: 2,
                        level: ControlGrantLevel::FullControl,
                    },
                ],
            )
            .unwrap();
            let own = sim
                .spawn_object("E1", "Primary", 10, 10, 0, &rules)
                .unwrap();
            let delegated = sim.spawn_object("E1", "Units", 12, 10, 0, &rules).unwrap();
            let control =
                ControlProjection::for_seat(sim.session(), sim.houses(), primary, Some(1))
                    .expect("the seat's source");
            let mut selection = SeatSelection::default();
            selection.replace_for(&sim, primary, &control, [own, delegated]);
            assert_eq!(selection.ordered(), &[own, delegated]);
            let current = selection.members(&sim, primary, &control);
            let effects = resolve_selection_mutation_for(
                &sim,
                Some(&rules),
                current,
                None,
                false,
                false,
                Some(primary),
                Some(&control),
                &SelectionMutation {
                    clear: false,
                    select: vec![delegated],
                    ..Default::default()
                },
            );
            assert!(effects.ordered.contains(&own));
            assert!(effects.ordered.contains(&delegated));
            assert!(!effects.unselected_all, "a delegated add does not drain");
        });
    }

    #[test]
    fn a_dead_object_leaves_the_seats_selection() {
        crate::test_fixture::on_game_stack(|| {
            use crate::map::entities::EntityCategory;
            use crate::sim::combat::Health;
            use crate::sim::game_entity::GameEntity;
            use crate::sim::house_state::HouseState;

            let rules = test_rules();
            let mut sim = Simulation::new();
            let seat = sim.intern("Seat");
            sim.session_mut_for_test()
                .set_current_house_for_test(Some(seat));
            sim.houses_mut_for_test()
                .register(HouseState::new(seat, 0, None, true, 0, 10));
            let kind = sim.intern("E1");
            let mut entity = GameEntity::new_at_frame_zero_for_test(
                9,
                10,
                10,
                0,
                0,
                seat,
                Health::new(100),
                kind,
                EntityCategory::Unit,
                0,
                5,
                false,
            );
            entity.lifecycle.set_object_alive_for_test(true);
            entity.lifecycle.set_in_limbo_for_test(false);
            entity.set_in_playfield(true);
            sim.entities_mut_for_test().insert(entity);
            let mut selection = SeatSelection::default();
            {
                let control =
                    ControlProjection::for_seat(sim.session(), sim.houses(), seat, None).unwrap();
                selection.replace_for(&sim, seat, &control, [9]);
            }
            assert_eq!(selection.ordered(), &[9]);
            sim.entities_mut_for_test()
                .get_mut(9)
                .unwrap()
                .lifecycle
                .set_object_alive_for_test(false);
            let control =
                ControlProjection::for_seat(sim.session(), sim.houses(), seat, None).unwrap();
            assert!(selection.members(&sim, seat, &control).is_empty());
            selection.retain_valid(&sim, seat, &control);
            assert!(selection.ordered().is_empty());
        });
    }

    #[test]
    fn a_named_seat_reads_its_own_discovery_history() {
        crate::test_fixture::on_game_stack(|| {
            use crate::map::entities::EntityCategory;
            use crate::sim::combat::Health;
            use crate::sim::game_entity::GameEntity;
            use crate::sim::house_state::HouseState;

            let mut sim = Simulation::new();
            let local = sim.intern("Local");
            let seat = sim.intern("Seat");
            sim.session_mut_for_test()
                .set_current_house_for_test(Some(local));
            sim.houses_mut_for_test()
                .register(HouseState::new(local, 0, None, true, 0, 10));
            sim.houses_mut_for_test()
                .register(HouseState::new(seat, 1, None, true, 0, 10));
            let kind = sim.intern("E1");
            let mut entity = GameEntity::new_at_frame_zero_for_test(
                7,
                10,
                10,
                0,
                0,
                seat,
                Health::new(100),
                kind,
                EntityCategory::Unit,
                0,
                5,
                false,
            );
            entity.lifecycle.set_object_alive_for_test(true);
            entity.lifecycle.set_in_limbo_for_test(false);
            entity.set_in_playfield(true);
            entity
                .seldom
                .discovery
                .set_discovered_by_other_house_for_test(true);
            sim.entities_mut_for_test().insert(entity);
            let control = ControlProjection::for_seat(sim.session(), sim.houses(), seat, None)
                .expect("the seat is a human house");
            assert!(
                crate::sim::seat_pick::is_seat_selectable_object(
                    &sim,
                    seat,
                    &control,
                    None,
                    sim.entities().get(7).unwrap()
                ),
                "the seat's own discovery history admits the object although it is not the current house"
            );
        });
    }

    #[test]
    fn a_seat_without_a_ledger_reads_selected_bits_in_store_order() {
        crate::test_fixture::on_game_stack(|| {
            let rules = test_rules();
            let mut sim = Simulation::new();
            sim.resolve_type_handles(&rules);
            let first = sim.spawn_object("E1", "Player", 10, 10, 0, &rules).unwrap();
            let second = sim.spawn_object("E1", "Player", 12, 10, 0, &rules).unwrap();
            for id in [first, second] {
                sim.entities_mut_for_test()
                    .get_mut(id)
                    .unwrap()
                    .seldom
                    .selection
                    .set_selected_for_test(true);
            }
            assert_eq!(selected_ids_in_store_order(&sim), vec![first, second]);
        });
    }

    /// `P732280`, `Health733380` and `Y7336C0` gate on the viewer's own
    /// house: a named seat whose house survives keeps its category
    /// navigation while the session's one local player is defeated.
    #[test]
    fn category_navigation_checks_the_viewers_house_not_the_local_player() {
        crate::test_fixture::on_game_stack(|| {
            use crate::sim::house_state::HouseState;

            let rules = test_rules();
            let mut sim = Simulation::new();
            let local = sim.intern("Local");
            let seat = sim.intern("Seat");
            sim.session_mut_for_test()
                .set_current_house_for_test(Some(local));
            sim.houses_mut_for_test()
                .register(HouseState::new(local, 0, None, true, 0, 10));
            sim.houses_mut_for_test()
                .register(HouseState::new(seat, 1, None, true, 0, 10));
            sim.resolve_type_handles(&rules);
            let id = sim
                .spawn_object("E1", "Seat", 10, 10, 0, &rules)
                .expect("the seat's E1");
            sim.houses_mut_for_test()
                .get_mut(&local)
                .expect("the local house")
                .set_is_defeated_for_test(true);
            assert!(!selection_navigation_allowed(&sim));
            assert!(selection_navigation_allowed_for(&sim, seat));
            let control = ControlProjection::for_seat(sim.session(), sim.houses(), seat, None)
                .expect("the seat is a human house");
            let mut navigation = CategoryNavigation::default();
            let result = category_selection(
                &sim,
                &rules,
                &control,
                &mut navigation,
                CategoryNavigationKind::Health,
                false,
                &[id],
                vec![id],
                true,
            )
            .expect("the surviving seat navigates its own selection");
            assert!(result.has_candidates);
        });
    }

    #[test]
    fn type_select_without_a_seed_turns_to_the_map() {
        crate::test_fixture::on_game_stack(|| {
            let rules = test_rules();
            let mut sim = Simulation::new();
            sim.resolve_type_handles(&rules);
            let id = sim.spawn_object("E1", "Player", 10, 10, 0, &rules).unwrap();
            let result = compute_type_select_tap_with_playfield(
                &sim,
                &[id],
                &[id],
                &[],
                None,
                None,
                Some(&rules),
                Some(sim.interner()),
                false,
                false,
            );
            assert_eq!(result.outcome, TypeSelectOutcome::Empty);
            assert!(result.across_map);
            assert!(result.mutation.select.is_empty());
        });
    }
}

/// One seat's selection, owned by the seat interface rather than the shared
/// simulation. Order is the native current-objects order (the resolver's
/// insertion policy); membership is validated against the seat's control on
/// every read, so a dead, captured or otherwise lost object drops out without
/// a frame hook. The windowed client keeps its own ledger and `Command::Select`
/// adapter; an API seat holds this and never touches the sim's local byte.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SeatSelection {
    ordered: Vec<u64>,
    /// An `Unselect_All_With_Mode_Reset 0x0048DC90` ran since the owner last
    /// took it: its tail clears every beacon's selection (`0x0048DCB8`,
    /// `BeaconManagerClass 0x00431060`), which the seat's beacon owner
    /// follows ([`Self::take_unselected_all`]).
    unselected_all: bool,
}

impl SeatSelection {
    pub fn ordered(&self) -> &[u64] {
        &self.ordered
    }

    pub fn contains(&self, id: u64) -> bool {
        self.ordered.contains(&id)
    }

    /// Replace the owner with `ids`, de-duplicated in order.
    pub fn replace(&mut self, ids: impl IntoIterator<Item = u64>) {
        let mut seen = HashSet::new();
        self.ordered = ids.into_iter().filter(|id| seen.insert(*id)).collect();
    }

    /// Replace and immediately validate against the seat's control.
    pub fn replace_for(
        &mut self,
        sim: &crate::sim::world::Simulation,
        viewer: InternedId,
        control: &ControlProjection<'_>,
        ids: impl IntoIterator<Item = u64>,
    ) {
        self.replace(ids);
        self.retain_valid(sim, viewer, control);
    }

    /// The selection as this seat reads it now: alive, present, and still
    /// under the seat's control.
    pub fn members(
        &self,
        sim: &crate::sim::world::Simulation,
        viewer: InternedId,
        control: &ControlProjection<'_>,
    ) -> Vec<u64> {
        self.ordered
            .iter()
            .copied()
            .filter(|id| {
                sim.entities().get(*id).is_some_and(|entity| {
                    entity.lifecycle.object_alive()
                        && !entity.lifecycle.in_limbo()
                        && (entity.owner() == viewer || control.can_order(entity.owner()))
                })
            })
            .collect()
    }

    /// Drop objects this seat no longer controls, in place.
    pub fn retain_valid(
        &mut self,
        sim: &crate::sim::world::Simulation,
        viewer: InternedId,
        control: &ControlProjection<'_>,
    ) {
        let valid = self.members(sim, viewer, control);
        self.ordered = valid;
    }

    /// `Unselect_All`: the selection empties and the beacon tail is owed.
    pub fn clear(&mut self) {
        self.ordered.clear();
        self.unselected_all = true;
    }

    /// A resolved mutation's `SelectionMutationEffects::unselected_all`: the
    /// Unselect_All its clear or a draining Select ran.
    pub fn note_unselected_all(&mut self, unselected_all: bool) {
        self.unselected_all |= unselected_all;
    }

    /// Whether an Unselect_All ran since the last take, for the seat's
    /// beacon owner to clear its selection.
    pub fn take_unselected_all(&mut self) -> bool {
        std::mem::take(&mut self.unselected_all)
    }
}
