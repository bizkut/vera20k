//! The seat's score (RFC 0002 section 13, `Score`): the house's own counters
//! (`Economy`, `MatchStatistics`, power), and the server's bookkeeping from
//! the frames it runs. The bookkeeping is derived from each frame's output:
//! no simulation state, never hashed.
//!
//! Hits and kills are the seat's when the forwarded record says so at the
//! moment they happened: its subject's house (`ClientSimEvent::house`) or its
//! `other` object's house (`ClientSimEvent::other_house`), whatever becomes of
//! either object later in the frame. Damage is the `TakeDamage` record's
//! settled damage (RFC 0001 appendix 4.3: clamped to the health before the
//! hit). The values of kills and losses are prices (`HouseState::price_of`,
//! native `TechnoTypeClass::Cost_Of @ 0x00711F00`) to the dead object's own
//! house, of the deaths the seat saw: its own objects', and those its
//! objects killed that it could read the frame before (the event stream's
//! memory, [`EventState::seen_before`]).

use std::collections::VecDeque;

use vera20k_core::headless_scenario::HeadlessScenario;
use vera20k_core::map::entities::EntityCategory;
use vera20k_core::rules::object_type::ObjectCategory;
use vera20k_core::sim::ext_modules::client_reads::ClientView;
use vera20k_core::sim::ext_modules::{ClientOutbox, house_ref};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::production::{build_options_for_owner, queue_view_for_owner};
use vera20k_wasm_ext::triggers::{EVENT_KILLED, EVENT_TAKE_DAMAGE};

use super::events::{
    EventState, RECORD_KIND, RECORD_SUBJECT, RECORD_VALUE, i32_at, i64_at, u64_at,
};
use super::observe::{read, type_name};
use super::player::{idle_factories, idle_harvesters};
use super::{Reader, seat_view};
use crate::proto;

/// Frames in a game minute: 60 game seconds of 15 frames.
const GAME_MINUTE_FRAMES: u64 = 900;

/// The server's score bookkeeping for one seat since its match started.
#[derive(Default, Clone)]
pub(crate) struct ScoreBook {
    killed_value_units: i64,
    killed_value_structures: i64,
    lost_value_units: i64,
    lost_value_structures: i64,
    damage_dealt: i64,
    damage_taken: i64,
    low_power_frames: u64,
    idle_factory_frames: u64,
    idle_harvester_frames: u64,
    /// Admitted and executed actions in all, and the frames of those in the
    /// last game minute, oldest first.
    admitted: u64,
    executed: u64,
    recent_admitted: VecDeque<u64>,
    recent_executed: VecDeque<u64>,
}

impl ScoreBook {
    /// `count` actions were admitted at issue on frame `game_loop`.
    pub(crate) fn admitted(&mut self, count: usize, game_loop: u64) {
        self.admitted += count as u64;
        self.recent_admitted
            .extend(std::iter::repeat_n(game_loop, count));
    }

    /// The bookkeeping of the frame just run, which reached `game_loop`.
    /// `events` still holds what the seat read at the previous frame: call
    /// this before the event stream reads the new frame.
    pub(crate) fn frame(
        &mut self,
        scenario: &HeadlessScenario,
        seat: u32,
        outbox: &ClientOutbox,
        events: &EventState,
        executed: usize,
        game_loop: u64,
    ) {
        let sim = scenario.sim();
        let rules = &scenario.runtime.resources.rules;
        let view = seat_view(scenario, Reader::Seat(seat));
        let seat_ref = house_ref(seat as usize);
        let Some(house) = sim.houses().order().get(seat as usize).copied() else {
            return;
        };
        self.executed += executed as u64;
        self.recent_executed
            .extend(std::iter::repeat_n(game_loop, executed));
        let horizon = game_loop.saturating_sub(GAME_MINUTE_FRAMES);
        for recent in [&mut self.recent_admitted, &mut self.recent_executed] {
            while recent.front().is_some_and(|&frame| frame <= horizon) {
                recent.pop_front();
            }
        }

        for event in &outbox.sim_events {
            let record = &event.record;
            let own_subject = event.house == seat_ref;
            let by_seat = !own_subject && event.other_house == seat_ref;
            match i32_at(record, RECORD_KIND) {
                EVENT_TAKE_DAMAGE => {
                    let damage = i64_at(record, RECORD_VALUE).max(0);
                    if own_subject {
                        self.damage_taken += damage;
                    } else if by_seat {
                        self.damage_dealt += damage;
                    }
                }
                EVENT_KILLED => {
                    if !own_subject && !by_seat {
                        continue;
                    }
                    let Some((owner, type_ref)) =
                        events.seen_before(u64_at(record, RECORD_SUBJECT))
                    else {
                        continue;
                    };
                    let Some((value, building)) = price(scenario, &view, owner, type_ref) else {
                        continue;
                    };
                    match (own_subject, building) {
                        (true, false) => self.lost_value_units += value,
                        (true, true) => self.lost_value_structures += value,
                        (false, false) => self.killed_value_units += value,
                        (false, true) => self.killed_value_structures += value,
                    }
                }
                _ => {}
            }
        }

        if read(&view, seat_ref, "LowPower").is_some_and(|low| low != 0) {
            self.low_power_frames += 1;
        }
        let owner = sim.interner().try_resolve(house).unwrap_or_default();
        if let Some(state) = sim.houses().get(&house) {
            let queued = queue_view_for_owner(sim, rules, owner);
            let options = build_options_for_owner(sim, rules, owner);
            self.idle_factory_frames +=
                u64::try_from(idle_factories(state.tracking(), &queued, &options)).unwrap_or(0);
        }
        self.idle_harvester_frames +=
            u64::try_from(idle_harvesters(scenario, &view, house)).unwrap_or(0);
    }

    /// The seat's `Score` now. `frames` is the frames the match has run.
    pub(crate) fn score(
        &self,
        scenario: &HeadlessScenario,
        seat: u32,
        frames: u64,
    ) -> proto::Score {
        let sim = scenario.sim();
        let rules = &scenario.runtime.resources.rules;
        let view = seat_view(scenario, Reader::Seat(seat));
        let seat_ref = house_ref(seat as usize);
        let state = sim
            .houses()
            .order()
            .get(seat as usize)
            .and_then(|id| sim.houses().get(id));
        let (army_value, structure_value) = state.map_or((0, 0), |state| {
            let tracking = state.tracking();
            let mut values = (0i64, 0i64);
            for object in rules.all_objects() {
                let Some(type_id) = sim.interner().get(&object.id) else {
                    continue;
                };
                let (category, total) = match object.category {
                    ObjectCategory::Infantry => (EntityCategory::Infantry, &mut values.0),
                    ObjectCategory::Vehicle => (EntityCategory::Unit, &mut values.0),
                    ObjectCategory::Aircraft => (EntityCategory::Aircraft, &mut values.0),
                    ObjectCategory::Building => (EntityCategory::Structure, &mut values.1),
                };
                let count = tracking.owned_count(category, type_id);
                if count > 0 {
                    *total += i64::from(count) * i64::from(state.price_of(rules, object));
                }
            }
            values
        });
        let per_minute = |count: u64, over: u64| {
            if over == 0 {
                0.0
            } else {
                (count as f64 * GAME_MINUTE_FRAMES as f64 / over as f64) as f32
            }
        };
        let recent_frames = frames.min(GAME_MINUTE_FRAMES);
        let house_value = |name: &str| read(&view, seat_ref, name).unwrap_or(0);
        proto::Score {
            // A mini-game map names its game in `[VeraMiniGame]`
            // (`sdk/examples/minigames`); its module keeps the score.
            score_type: if scenario.map.ini.section("VeraMiniGame").is_some() {
                proto::ScoreType::Curriculum as i32
            } else {
                proto::ScoreType::Economy as i32
            },
            score: state.map_or(0, |state| i64::from(state.economy().score())),
            kills: state.map_or(0, |state| i64::from(state.stats().kills())),
            units_lost: state.map_or(0, |state| i64::from(state.stats().units_lost())),
            buildings_lost: state.map_or(0, |state| i64::from(state.stats().buildings_lost())),
            built: state.map_or(0, |state| i64::from(state.stats().built())),
            credits: house_value("Money"),
            spent_credits: state.map_or(0, |state| i64::from(state.economy().spent_credits())),
            army_value,
            structure_value,
            killed_value_units: self.killed_value_units,
            killed_value_structures: self.killed_value_structures,
            lost_value_units: self.lost_value_units,
            lost_value_structures: self.lost_value_structures,
            damage_dealt: self.damage_dealt,
            damage_taken: self.damage_taken,
            power_output: house_value("PowerOutput"),
            power_drain: house_value("PowerDrain"),
            low_power_frames: self.low_power_frames,
            idle_factory_frames: self.idle_factory_frames,
            idle_harvester_frames: self.idle_harvester_frames,
            apm: per_minute(self.admitted, frames),
            epm: per_minute(self.executed, frames),
            current_apm: per_minute(self.recent_admitted.len() as u64, recent_frames),
            current_epm: per_minute(self.recent_executed.len() as u64, recent_frames),
        }
    }
}

/// The price of an object of type `type_ref` (a gate `Type` reference) to the
/// house at `owner`, and whether it is a building.
fn price(
    scenario: &HeadlessScenario,
    view: &ClientView<'_>,
    owner: u32,
    type_ref: i64,
) -> Option<(i64, bool)> {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let object = rules.object(&type_name(view, type_ref)?)?;
    let house: InternedId = *sim.houses().order().get(owner as usize)?;
    let value = match sim.houses().get(&house) {
        Some(state) => state.price_of(rules, object),
        None => rules.cost_of(object, None),
    };
    Some((
        i64::from(value),
        object.category == ObjectCategory::Building,
    ))
}

#[cfg(test)]
mod tests {
    use vera20k_core::map::entities::EntityCategory;
    use vera20k_core::sim::ext_modules::{ClientOutbox, ClientSimEvent, house_ref};
    use vera20k_wasm_ext::EventRecord;
    use vera20k_wasm_ext::triggers::{EVENT_KILLED, EVENT_TAKE_DAMAGE};

    use super::ScoreBook;
    use crate::raw::events::{EventState, frame_events};
    use crate::raw::fixture;

    /// A forwarded record of `kind` for `house`'s object `subject`, by
    /// `other`, which belonged to `other_house` when it happened.
    fn event(
        kind: i32,
        house: usize,
        subject: u64,
        (other, other_house): (u64, usize),
        value: i64,
    ) -> ClientSimEvent {
        let record = EventRecord {
            subject: subject as i64,
            other: other as i64,
            value,
            ..EventRecord::empty(kind)
        };
        ClientSimEvent {
            house: house_ref(house),
            record: record.to_bytes(),
            other_house: house_ref(other_house),
        }
    }

    /// A frame's forwarded records score the seat's damage dealt and taken,
    /// by who held the objects when it happened, and the seat's own death at
    /// the price its house paid.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_frame_scores_damage_both_ways_and_the_price_of_a_loss() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            fixture::run(&mut scenario, 1);
            let sim = scenario.sim();
            let houses = sim.houses().order().to_vec();
            let first_unit = |house| sim.entities().owned_ids(house, EntityCategory::Unit)[0];
            let (own, enemy) = (first_unit(houses[0]), first_unit(houses[1]));
            let rules = &scenario.runtime.resources.rules;
            let own_type = sim
                .interner()
                .try_resolve(sim.entities().get(own).expect("the seat's unit").type_ref())
                .expect("a type name");
            let price = sim
                .houses()
                .get(&houses[0])
                .expect("the seat's house")
                .price_of(rules, rules.object(own_type).expect("the unit's type"));

            let mut book = ScoreBook::default();
            let mut events = EventState::default();
            frame_events(&mut events, &scenario, 0, &ClientOutbox::default(), 1);
            let outbox = ClientOutbox {
                notifies: Vec::new(),
                sim_events: vec![
                    event(EVENT_TAKE_DAMAGE, 1, enemy, (own, 0), 40),
                    event(EVENT_TAKE_DAMAGE, 0, own, (enemy, 1), 25),
                    // Damage between two other houses' objects is not the
                    // seat's.
                    event(EVENT_TAKE_DAMAGE, 1, enemy, (enemy, 1), 99),
                    // An attacker that was the seat's when it fired counts,
                    // though nothing of it is left after the frame.
                    event(EVENT_TAKE_DAMAGE, 1, enemy, (u64::MAX >> 20, 0), 7),
                    event(EVENT_KILLED, 0, own, (enemy, 1), -1),
                ],
            };
            book.frame(&scenario, 0, &outbox, &events, 0, 2);
            let score = book.score(&scenario, 0, 2);
            assert_eq!(score.damage_dealt, 47);
            assert_eq!(score.damage_taken, 25);
            assert_eq!(score.lost_value_units, i64::from(price));
            assert_eq!(score.killed_value_units, 0);
        });
    }
}
