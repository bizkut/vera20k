//! The seat's house as its sidebar and score show it (RFC 0002 section 7,
//! `PlayerCommon` and `PlayerRaw`): house values through the read gate, and
//! the seat's own sidebar projections from the engine's public owners.
//!
//! `idle_harvesters` and `idle_factories` have no native button; the server
//! derives both (their rules are on [`idle_harvesters`] and
//! [`idle_factory_kinds`]).

use vera20k_core::headless_scenario::HeadlessScenario;
use vera20k_core::map::entities::EntityCategory;
use vera20k_core::rules::ruleset::SideIdx;
use vera20k_core::sim::ext_modules::client_reads::{self, ClientView};
use vera20k_core::sim::ext_modules::house_ref;
use vera20k_core::sim::house_tracking::{FactorySlot, HouseTracking};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::production::{
    BuildDisabledReason, BuildOption, BuildQueueState, ProductionCategory, QueueItemView,
    build_options_for_owner, queue_view_for_owner, ready_buildings_for_owner,
};
use vera20k_core::sim::radar;
use vera20k_core::sim::superweapon::{
    SuperTimerView, ares_timer_visible, super_timer_views, superweapon_views_for_owner,
};
use vera20k_wasm_ext::{FACTORY_KINDS, NAME_COUNTRY, Status};

use super::observe::{alliance, clamp_i32, read, type_name, type_reference};
use crate::proto;

/// The seat's house: what its sidebar and the in-game Diplomacy screen show.
pub(super) fn player_common(
    scenario: &HeadlessScenario,
    view: &ClientView<'_>,
    player_id: u32,
) -> proto::PlayerCommon {
    let house = house_ref(player_id as usize);
    let value = |name: &str| read(view, house, name).unwrap_or(0);
    let country = read(view, house, "Country")
        .and_then(|reference| {
            let (kind, id) = type_reference(reference)?;
            if kind != NAME_COUNTRY {
                return None;
            }
            match client_reads::name_of(view, NAME_COUNTRY, i32::try_from(id).ok()?) {
                Ok((name, Status::Ok)) if !name.is_empty() => Some(name),
                _ => None,
            }
        })
        .unwrap_or_default();
    // The gate has no `Side`, `Kills` or `Losses` reader yet (RFC 0001
    // appendix 7.5 marks them `later`). They are the seat's own house's, which
    // its sidebar art and Diplomacy screen show, so they come from the house's
    // owner: `HouseClass::Side` (`+0x0C`, via the country's `Side=`) and the
    // score counters `MatchStatistics::{kills, losses}`.
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let house_id = sim.houses().order().get(player_id as usize).copied();
    let state = house_id.and_then(|id| sim.houses().get(&id));
    let side = state
        .and_then(|state| u8::try_from(state.side_index()).ok())
        .and_then(|index| rules.side_name(SideIdx(index)))
        .unwrap_or_default()
        .to_owned();
    let stats = state.map(|state| *state.stats()).unwrap_or_default();
    // The house's color is its launch row's (`Game_GetLinkedColor
    // @ 0x0069A310` from the slot's lobby priority), which the session owns;
    // `Session` fills `color` from the launch it built.
    let color = String::new();
    // `HouseClass::Has_Radar @ 0x00508DF0` for the seat's own house.
    let radar_online = house_id.is_some_and(|id| {
        let owner = sim.interner().try_resolve(id).unwrap_or_default();
        radar::has_radar_for_owner(sim, rules, owner)
    });
    let spent_credits = state.map_or(0, |state| {
        clamp_i32(i64::from(state.economy().spent_credits()))
    });
    proto::PlayerCommon {
        player_id,
        credits: clamp_i32(value("Money")),
        power_output: clamp_i32(value("PowerOutput")),
        power_drain: clamp_i32(value("PowerDrain")),
        low_power: value("LowPower") != 0,
        tech_level: clamp_i32(value("TechLevel")),
        kills: i32::try_from(stats.kills()).unwrap_or(i32::MAX),
        losses: i32::try_from(stats.losses()).unwrap_or(i32::MAX),
        country,
        side,
        color,
        spent_credits,
        radar_online,
        units_lost: i32::try_from(stats.units_lost()).unwrap_or(i32::MAX),
        buildings_lost: i32::try_from(stats.buildings_lost()).unwrap_or(i32::MAX),
        built: i32::try_from(stats.built()).unwrap_or(i32::MAX),
        units_killed: i32::try_from(stats.units_killed()).unwrap_or(i32::MAX),
        buildings_killed: i32::try_from(stats.buildings_killed()).unwrap_or(i32::MAX),
    }
}

/// The seat's own sidebar and score projections, from the engine's public
/// owners (production views, build options, ready buildings, superweapons,
/// timers, relations) and `HouseTracking`'s type counts.
pub(super) fn player_raw(
    scenario: &HeadlessScenario,
    view: &ClientView<'_>,
    player_id: u32,
) -> proto::PlayerRaw {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let house_value = house_ref(player_id as usize);
    let house = sim.houses().order().get(player_id as usize).copied();
    let owner = house.map_or("", |id| sim.interner().try_resolve(id).unwrap_or_default());
    let tracking = house
        .and_then(|id| sim.houses().get(&id))
        .map(|state| state.tracking());
    let timers = superweapon_timers(scenario);
    let queued = queue_view_for_owner(sim, rules, owner);
    let options = build_options_for_owner(sim, rules, owner);

    let production = production(scenario, view, house_value, house, &queued);
    let idle_factories = tracking.map_or(0, |tracking| {
        idle_factory_kinds(tracking, &queued, &options)
    });
    let build_options = options
        .into_iter()
        .filter_map(|option| {
            let type_name = sim.interner().try_resolve(option.type_id)?;
            Some(proto::BuildOption {
                r#type: type_name.to_owned(),
                enabled: option.enabled,
                cost: option.cost,
                at_build_limit: option.at_build_limit,
                reason: disabled_reason(option.reason),
                factory_kind: factory_kind(option.queue_category)
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect();
    let ready_buildings = ready_buildings_for_owner(sim.interner(), sim.production(), rules, owner)
        .into_iter()
        .filter_map(|ready| sim.interner().try_resolve(ready.type_id).map(str::to_owned))
        .collect();
    let superweapons = house
        .map(|id| superweapon_views_for_owner(sim, rules, &id))
        .unwrap_or_default()
        .into_iter()
        .map(|superweapon| {
            let recharge_frames = timers
                .iter()
                .find(|timer| {
                    Some(timer.owner()) == house && timer.sw_type() == superweapon.type_id
                })
                .map_or(0, |timer| timer.recharge_frames());
            proto::SuperWeaponState {
                r#type: superweapon.display_name,
                ready: superweapon.is_ready,
                charge_percent: clamp_i32((superweapon.progress * 100.0).round() as i64),
                recharge_frames,
                suspended: !superweapon.is_online,
            }
        })
        .collect();
    let relations = (0..sim.houses().order().len())
        .filter_map(|index| {
            let alliance = alliance(read(view, house_ref(index), "Relation")?)?;
            Some(proto::Relation {
                player_id: index as u32,
                alliance,
            })
        })
        .collect();
    let type_counts = house.map_or_else(Vec::new, |house| type_counts(scenario, house));
    let category_counts = tracking.map_or_else(Vec::new, category_counts);
    let factories = tracking.map_or_else(Vec::new, factory_counts);
    let (harvesters, refineries) = tracking.map_or((0, 0), |tracking| {
        (
            tracking.resource_gatherers(),
            tracking.resource_destinations(),
        )
    });
    let idle_harvesters = house.map_or(0, |id| idle_harvesters(scenario, view, id));
    proto::PlayerRaw {
        camera: None,
        production,
        build_options,
        ready_buildings,
        superweapons,
        superweapon_timers: timers
            .into_iter()
            .filter_map(|timer| {
                Some(proto::SuperWeaponTimer {
                    player_id: sim.houses().index_of(timer.owner())? as u32,
                    r#type: sim.interner().try_resolve(timer.sw_type())?.to_owned(),
                    frames_left: timer.frames_left(),
                })
            })
            .collect(),
        relations,
        type_counts,
        category_counts,
        factories,
        harvesters,
        refineries,
        idle_harvesters,
        idle_factories,
    }
}

/// The protocol's factory kinds with their production categories, in the
/// game's kind order (RFC 0001 appendix 7.5, `FACTORY_KINDS`). `Ship` is
/// RFC 0001's `Naval` slot.
const FACTORY_TABLE: [(ProductionCategory, &str); 6] = [
    (ProductionCategory::Building, FACTORY_KINDS[0]),
    (ProductionCategory::Defense, FACTORY_KINDS[1]),
    (ProductionCategory::Infantry, FACTORY_KINDS[2]),
    (ProductionCategory::Vehicle, FACTORY_KINDS[3]),
    (ProductionCategory::Ship, FACTORY_KINDS[4]),
    (ProductionCategory::Aircraft, FACTORY_KINDS[5]),
];

/// One row for each `Factory.<Kind>` in the game's kind order: the type in
/// production, its progress and ready flag through the gate, the queued types
/// behind it from `queue_view_for_owner`, and the factory's own `+0x70`
/// suspension and producing building from `FactoryRegistry`.
fn production(
    scenario: &HeadlessScenario,
    view: &ClientView<'_>,
    house: i64,
    owner: Option<InternedId>,
    queued: &[QueueItemView],
) -> Vec<proto::Production> {
    let sim = scenario.sim();
    FACTORY_TABLE
        .iter()
        .map(|&(category, kind)| {
            let property = |field: &str| read(view, house, &format!("Factory.{kind}.{field}"));
            let type_name = property("Type")
                .and_then(|reference| type_name(view, reference))
                .unwrap_or_default();
            let factory_view =
                owner.and_then(|id| sim.production().factories().owner_view(id, category));
            // `CameoFactoryStatus::is_on_hold`: not ready, a held object, and
            // the linked Factory stopped (`Factory+0x70`, `is_running`). A cash
            // stall keeps its rate and draws no HOLD label.
            let held = factory_view.as_ref().is_some_and(|factory_view| {
                factory_view.object.is_some()
                    && factory_view.complete_object().is_none()
                    && !factory_view.is_running()
            });
            let factory =
                owner.and_then(|id| sim.production().factories().building_holder(id, category));
            let queued = queued
                .iter()
                .filter(|item| item.queue_category == category)
                .filter(|item| matches!(item.state, BuildQueueState::Queued))
                .filter_map(|item| sim.interner().try_resolve(item.type_id).map(str::to_owned))
                .collect();
            proto::Production {
                factory_kind: kind.to_owned(),
                r#type: type_name,
                progress_percent: clamp_i32(property("Progress").unwrap_or(0)),
                ready: property("Ready").is_some_and(|value| value != 0),
                queued,
                held,
                factory,
            }
        })
        .collect()
}

/// The protocol's factory kind name for a production category.
fn factory_kind(category: ProductionCategory) -> Option<&'static str> {
    FACTORY_TABLE
        .iter()
        .find(|&&(row, _)| row == category)
        .map(|&(_, kind)| kind)
}

fn disabled_reason(reason: Option<BuildDisabledReason>) -> String {
    match reason {
        None => String::new(),
        Some(BuildDisabledReason::NoFactory) => "NoFactory".to_owned(),
        Some(BuildDisabledReason::CannotBuild) => "CannotBuild".to_owned(),
        Some(BuildDisabledReason::NoReadyFactory) => "NoReadyFactory".to_owned(),
        Some(BuildDisabledReason::AtBuildLimit) => "AtBuildLimit".to_owned(),
    }
}

/// The seat's objects by category: owned and, of those, on the map. Both are
/// the `CounterClass` sums of `HouseTracking`'s per-type maps (`+0x5500`,
/// `+0x5514`, `+0x5528`, `+0x553C` and `+0x5550`, `+0x5564`, `+0x5578`,
/// `+0x558C`), so a client summing `type_counts` by category gets the same
/// numbers.
fn category_counts(tracking: &HouseTracking) -> Vec<proto::CategoryCount> {
    [
        (EntityCategory::Infantry, proto::UnitCategory::Infantry),
        (EntityCategory::Unit, proto::UnitCategory::Vehicle),
        (EntityCategory::Aircraft, proto::UnitCategory::Aircraft),
        (EntityCategory::Structure, proto::UnitCategory::Building),
    ]
    .into_iter()
    .map(|(category, reported)| proto::CategoryCount {
        category: reported as i32,
        owned: tracking.owned_category_total(category),
        on_map: tracking.active_category_total(category),
    })
    .collect()
}

/// The House's factory counters (`HouseClass+0x5378..+0x5388`,
/// `HouseTracking::factory_count`) as protocol kind rows, in the game's kind
/// order. `Defense` has no counter of its own: a defense producer is a
/// `BuildingType` factory (`FactorySlot::of`), counted under `Building`.
fn factory_counts(tracking: &HouseTracking) -> Vec<proto::FactoryCount> {
    const SLOTS: [(&str, FactorySlot); 5] = [
        (FACTORY_KINDS[0], FactorySlot::Building),
        (FACTORY_KINDS[2], FactorySlot::Infantry),
        (FACTORY_KINDS[3], FactorySlot::Vehicle),
        (FACTORY_KINDS[4], FactorySlot::Naval),
        (FACTORY_KINDS[5], FactorySlot::Aircraft),
    ];
    SLOTS
        .into_iter()
        .map(|(kind, slot)| proto::FactoryCount {
            factory_kind: kind.to_owned(),
            count: tracking.factory_count(slot),
        })
        .collect()
}

/// The seat's idle factory kinds: the seat owns a factory of the kind
/// (`HouseTracking::factory_count`), has nothing in production for it
/// (`queue_view_for_owner` lists no head or queue entry), and could start
/// something the rules admit now (`BuildOption::enabled`). RFC 0002 section
/// 7 has no native button for this, so the server derives it: SC2's
/// idle-worker count has no counterpart. Each kind comes with its factory
/// count: a kind's factories all work on its one queue, so all of them idle
/// together.
fn idle_factory_slots<'a>(
    tracking: &'a HouseTracking,
    queued: &'a [QueueItemView],
    options: &'a [BuildOption],
) -> impl Iterator<Item = i32> + 'a {
    const KINDS: [(FactorySlot, ProductionCategory); 5] = [
        (FactorySlot::Building, ProductionCategory::Building),
        (FactorySlot::Infantry, ProductionCategory::Infantry),
        (FactorySlot::Vehicle, ProductionCategory::Vehicle),
        (FactorySlot::Naval, ProductionCategory::Ship),
        (FactorySlot::Aircraft, ProductionCategory::Aircraft),
    ];
    KINDS.into_iter().filter_map(move |(slot, category)| {
        let count = tracking.factory_count(slot);
        (count > 0
            && !queued.iter().any(|item| item.queue_category == category)
            && options
                .iter()
                .any(|option| option.queue_category == category && option.enabled))
        .then_some(count)
    })
}

/// How many of the seat's factory kinds are idle, for `idle_factories`.
pub(super) fn idle_factory_kinds(
    tracking: &HouseTracking,
    queued: &[QueueItemView],
    options: &[BuildOption],
) -> i32 {
    idle_factory_slots(tracking, queued, options).count() as i32
}

/// How many of the seat's factories are idle, for the score's
/// `idle_factory_frames`: every factory of an idle kind.
pub(super) fn idle_factories(
    tracking: &HouseTracking,
    queued: &[QueueItemView],
    options: &[BuildOption],
) -> i32 {
    idle_factory_slots(tracking, queued, options).sum()
}

/// The seat's harvesters doing nothing, for `idle_harvesters`.
///
/// Native has no idle counter; the server derives it. A harvester is an
/// on-map object of the House whose type is `ResourceGatherer=` (the same flag
/// `HouseTracking::resource_gatherers`, `HouseClass+0x158`, counts). It is idle
/// when its own `Mission` property reads the native no-mission sentinel
/// (255), `Sleep` (0), `Stop` (13) or `Guard` (5): a harvester in `Harvest`,
/// `Return`, `Move`, `Attack` or another mission is working. The object ids
/// come from the House's owned-object index; each mission comes through the
/// read gate.
pub(super) fn idle_harvesters(
    scenario: &HeadlessScenario,
    view: &ClientView<'_>,
    house: InternedId,
) -> i32 {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    // The House's own gatherer count is the cheapest zero test: no harvester
    // means no owned-unit walk.
    if sim
        .houses()
        .get(&house)
        .is_none_or(|state| state.tracking().resource_gatherers() == 0)
    {
        return 0;
    }
    sim.entities()
        .owned_ids(house, EntityCategory::Unit)
        .iter()
        .filter_map(|&id| sim.entities().get(id))
        .filter(|entity| !entity.in_limbo())
        .filter(|entity| {
            sim.interner()
                .object_type_in_category(entity.type_ref(), entity.category().into(), rules)
                .is_some_and(|object| object.resource_gatherer)
        })
        .filter(|entity| match i64::try_from(entity.stable_id()) {
            Ok(reference) => {
                matches!(read(view, reference, "Mission"), Some(255 | 0 | 13 | 5))
            }
            Err(_) => false,
        })
        .count() as i32
}

/// The seat's own objects by type, as `HouseTracking` counts them
/// (`HouseClass+0x5500`, `+0x5514`, `+0x5528`, `+0x553C`).
fn type_counts(scenario: &HeadlessScenario, house: InternedId) -> Vec<proto::TypeCount> {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let Some(state) = sim.houses().get(&house) else {
        return Vec::new();
    };
    let tracking = state.tracking();
    let mut counts = Vec::new();
    for object in rules.all_objects() {
        let Some(type_id) = sim.interner().get(&object.id) else {
            continue;
        };
        let category = match object.category {
            vera20k_core::rules::object_type::ObjectCategory::Infantry => EntityCategory::Infantry,
            vera20k_core::rules::object_type::ObjectCategory::Vehicle => EntityCategory::Unit,
            vera20k_core::rules::object_type::ObjectCategory::Aircraft => EntityCategory::Aircraft,
            vera20k_core::rules::object_type::ObjectCategory::Building => EntityCategory::Structure,
        };
        let count = tracking.owned_count(category, type_id);
        if count != 0 {
            counts.push(proto::TypeCount {
                r#type: object.id.clone(),
                count,
            });
        }
    }
    counts
}

/// The on-screen superweapon timers the seat sees: `super_timer_views`,
/// filtered as the timer dock filters them (Ares `SW.TimerVisibility` when
/// the rules are read the Ares way, and a campaign type still at its full
/// recharge).
fn superweapon_timers(scenario: &HeadlessScenario) -> Vec<SuperTimerView> {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let campaign = !sim.session().game_mode_nonzero();
    super_timer_views(sim, rules)
        .into_iter()
        .filter(|timer| {
            !(campaign && timer.on_hold() && timer.frames_left() == timer.recharge_frames())
        })
        .filter(|timer| {
            !rules.ares_form()
                || ares_timer_visible(
                    sim.interner(),
                    sim.session(),
                    sim.house_alliances(),
                    rules,
                    *timer,
                )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto;
    use crate::proto::action_raw_order::{Target as RawTarget, Value as RawValue};
    use crate::raw::act::check_actions;
    use crate::raw::{Reader, fixture, seat_view};
    use vera20k_core::headless_scenario::{HeadlessScenario, SIM_TICK_MS};
    use vera20k_core::sim::command::{Command, CommandEnvelope, CommandRefusal};
    use vera20k_core::sim::production::{
        placement_preview_for_owner_with_overlays, ready_buildings_for_owner,
    };
    use vera20k_core::sim::world::{FrameEffects, TickLane};

    /// The seat's common and raw house views at this frame.
    fn read_player(scenario: &HeadlessScenario) -> (proto::PlayerCommon, proto::PlayerRaw) {
        let view = seat_view(scenario, Reader::Seat(0));
        (
            player_common(scenario, &view, 0),
            player_raw(scenario, &view, 0),
        )
    }

    /// One command-table row as the test writes it (RFC 0001 appendix 8.3).
    fn action(
        id: u32,
        command: u32,
        unit_tags: Vec<u64>,
        value: Option<RawValue>,
        target: Option<RawTarget>,
    ) -> proto::Action {
        proto::Action {
            action_id: id,
            camera_revision: 0,
            action: Some(proto::action::Action::Order(proto::ActionRawOrder {
                command,
                unit_tags,
                target,
                value,
            })),
        }
    }

    /// Issue the action, seal it, and run the next frame with the receiver's
    /// verdict observed.
    fn run_action(
        scenario: &mut HeadlessScenario,
        action: proto::Action,
    ) -> Vec<(Command, Result<(), CommandRefusal>)> {
        let checked = check_actions(scenario, 0, &[action]).expect("the action is admitted");
        let house = scenario.sim().houses().order()[0];
        let tick = scenario.sim().session().tick() + 1;
        let envelopes: Vec<CommandEnvelope> = checked
            .iter()
            .flat_map(|checked| {
                checked
                    .commands
                    .iter()
                    .cloned()
                    .map(|command| CommandEnvelope::new(house, tick, command))
            })
            .collect();
        let mut seen = Vec::new();
        // The command step that takes this tick's commands may be the next
        // frame's.
        let frames: [&[CommandEnvelope]; 2] = [&envelopes, &[]];
        for commands in frames {
            if !seen.is_empty() {
                break;
            }
            let mut observer =
                |envelope: &CommandEnvelope,
                 _from_player: bool,
                 outcome: Result<(), CommandRefusal>| {
                    seen.push((envelope.payload.clone(), outcome));
                };
            let mut effects = FrameEffects::default().with_command_outcome(&mut observer);
            scenario
                .runtime
                .advance_frame(commands, SIM_TICK_MS, TickLane::Ordinary, &mut effects)
                .expect("the frame finishes");
        }
        seen
    }

    /// A cell beside the seat's construction yard that admits `type_name`.
    fn placement_cell(
        scenario: &HeadlessScenario,
        house: InternedId,
        type_name: &str,
    ) -> (u16, u16) {
        let sim = scenario.sim();
        let rules = &scenario.runtime.resources.rules;
        let owner = sim.interner().resolve(house).to_owned();
        let (cx, cy) = sim
            .entities()
            .values_sorted()
            .find(|entity| {
                entity.owner() == house && sim.interner().resolve(entity.type_ref()) == "GACNST"
            })
            .map(|entity| (entity.position.rx(), entity.position.ry()))
            .expect("the house has a construction yard");
        let overlays = Some(rules.overlay_registry());
        for dy in 0..=32u16 {
            for dx in 0..=32u16 {
                let x = cx.saturating_sub(16).saturating_add(dx);
                let y = cy.saturating_sub(16).saturating_add(dy);
                let Some(preview) = placement_preview_for_owner_with_overlays(
                    sim,
                    rules,
                    sim.session().current_house(),
                    &owner,
                    type_name,
                    x,
                    y,
                    overlays,
                ) else {
                    continue;
                };
                if preview.valid && preview.in_build_area {
                    return (x, y);
                }
            }
        }
        panic!("no cell beside the base admits {type_name}");
    }

    fn production_row<'a>(raw: &'a proto::PlayerRaw, kind: &str) -> &'a proto::Production {
        raw.production
            .iter()
            .find(|row| row.factory_kind == kind)
            .expect("a row per factory kind")
    }

    fn factory_count(raw: &proto::PlayerRaw, kind: &str) -> i32 {
        raw.factories
            .iter()
            .find(|row| row.factory_kind == kind)
            .expect("a row per factory counter")
            .count
    }

    /// Produce and place one building through the game's own receiver, with
    /// `action_id`s from `first_id`.
    fn build_and_place(
        scenario: &mut HeadlessScenario,
        house: InternedId,
        type_name: &str,
        first_id: u32,
    ) -> bool {
        let type_id = scenario
            .sim()
            .interner()
            .get(type_name)
            .expect("a retail type");
        let mut queued = false;
        for id in first_id..first_id + 900 {
            let seen = run_action(
                scenario,
                action(
                    id,
                    9,
                    Vec::new(),
                    Some(RawValue::Type(type_name.to_owned())),
                    None,
                ),
            );
            if seen.iter().any(|(_, outcome)| outcome.is_ok()) {
                queued = true;
                break;
            }
        }
        if !queued {
            return false;
        }
        let ready = |scenario: &HeadlessScenario| {
            let sim = scenario.sim();
            ready_buildings_for_owner(
                sim.interner(),
                sim.production(),
                &scenario.runtime.resources.rules,
                sim.interner().resolve(house),
            )
            .iter()
            .any(|ready| ready.type_id == type_id)
        };
        let mut frames = 0;
        while !ready(scenario) {
            fixture::run(scenario, 1);
            frames += 1;
            if frames >= 4000 {
                return false;
            }
        }
        let (px, py) = placement_cell(scenario, house, type_name);
        let seen = run_action(
            scenario,
            action(
                first_id + 900,
                12,
                Vec::new(),
                Some(RawValue::Type(type_name.to_owned())),
                Some(RawTarget::Cell(proto::CellPoint {
                    x: u32::from(px),
                    y: u32::from(py),
                })),
            ),
        );
        seen.iter().any(|(_, outcome)| outcome.is_ok())
    }

    /// The seat's category counts are its starting objects; a barracks gives
    /// it an idle infantry factory, and a suspended queue reports held.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn house_counts_and_idle_projection() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let house = scenario.sim().houses().order()[0];
            let (common, raw) = read_player(&scenario);

            assert_eq!(common.player_id, 0);
            assert_eq!(common.spent_credits, 0, "nothing has been spent yet");

            // Owned and on-map counts are the seat's starting objects.
            let start = scenario.sim();
            for (category, reported) in [
                (EntityCategory::Infantry, proto::UnitCategory::Infantry),
                (EntityCategory::Unit, proto::UnitCategory::Vehicle),
                (EntityCategory::Aircraft, proto::UnitCategory::Aircraft),
                (EntityCategory::Structure, proto::UnitCategory::Building),
            ] {
                let live = start
                    .entities()
                    .values()
                    .filter(|entity| entity.owner() == house && entity.category() == category);
                let (owned, on_map) = live.fold((0, 0), |(owned, on_map), entity| {
                    let on_map = if entity.in_limbo() {
                        on_map
                    } else {
                        on_map + 1
                    };
                    (owned + 1, on_map)
                });
                let row = raw
                    .category_counts
                    .iter()
                    .find(|row| row.category == reported as i32)
                    .expect("a row per category");
                assert_eq!(row.owned, owned, "{category:?} owned");
                assert_eq!(row.on_map, on_map, "{category:?} on map at frame 0");
            }
            assert!(
                raw.category_counts
                    .iter()
                    .any(|row| row.category == proto::UnitCategory::Vehicle as i32 && row.owned > 0),
                "the seat starts with its MCV"
            );

            // Deploy the MCV; the yard becomes a Building factory.
            let mcv = start
                .entities()
                .values_sorted()
                .find(|entity| {
                    entity.owner() == house && start.interner().resolve(entity.type_ref()) == "AMCV"
                })
                .map(|entity| entity.stable_id())
                .expect("the seat starts with an MCV");
            let seen = run_action(&mut scenario, action(1, 6, vec![mcv], None, None));
            assert!(
                seen.iter().any(|(_, outcome)| outcome.is_ok()),
                "the MCV deploys"
            );
            let yard_stands = |scenario: &HeadlessScenario| {
                scenario.sim().entities().values_sorted().any(|entity| {
                    entity.owner() == house
                        && scenario.sim().interner().resolve(entity.type_ref()) == "GACNST"
                })
            };
            let mut waited = 0;
            while !yard_stands(&scenario) && waited < 600 {
                fixture::run(&mut scenario, 1);
                waited += 1;
            }
            assert!(yard_stands(&scenario), "the yard stands after the deploy");

            // A power plant, then a barracks: GAPILE's `Prerequisite=POWER`.
            assert!(
                build_and_place(&mut scenario, house, "GAPOWR", 100),
                "the power plant is produced and placed"
            );
            assert!(
                build_and_place(&mut scenario, house, "GAPILE", 2000),
                "the barracks is produced and placed"
            );
            // Let the placed building open and settle into House tracking.
            fixture::run(&mut scenario, 30);

            let (_, raw) = read_player(&scenario);
            assert_eq!(
                factory_count(&raw, FACTORY_KINDS[2]),
                1,
                "the barracks is the seat's infantry factory"
            );
            let infantry = production_row(&raw, FACTORY_KINDS[2]);
            assert!(
                infantry.r#type.is_empty(),
                "nothing is in the infantry queue after placement"
            );
            assert!(
                raw.idle_factories > 0,
                "an owned factory with something buildable is idle"
            );

            // Queue an infantry type; then suspend it, the sidebar's HOLD.
            let mut queued = false;
            for id in 5000..=5900 {
                let seen = run_action(
                    &mut scenario,
                    action(
                        id,
                        9,
                        Vec::new(),
                        Some(RawValue::Type("E1".to_owned())),
                        None,
                    ),
                );
                if seen.iter().any(|(_, outcome)| outcome.is_ok()) {
                    queued = true;
                    break;
                }
            }
            assert!(queued, "the barracks accepted E1");
            let mut started = 0;
            loop {
                let (_, raw) = read_player(&scenario);
                if !production_row(&raw, FACTORY_KINDS[2]).r#type.is_empty() {
                    break;
                }
                fixture::run(&mut scenario, 1);
                started += 1;
                assert!(started < 300, "E1 never entered the infantry factory");
            }
            let seen = run_action(
                &mut scenario,
                action(
                    5901,
                    10,
                    Vec::new(),
                    Some(RawValue::Type("E1".to_owned())),
                    None,
                ),
            );
            assert!(
                seen.iter().any(|(_, outcome)| outcome.is_ok()),
                "the infantry build suspends"
            );
            fixture::run(&mut scenario, 1);
            let (_, raw) = read_player(&scenario);
            assert!(
                production_row(&raw, FACTORY_KINDS[2]).held,
                "the suspended queue reports held"
            );
        });
    }
}
