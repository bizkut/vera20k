//! What happened since the seat's last observation (RFC 0002 section 7,
//! "Events"): the simulation events RFC 0001 section 10 forwards to a
//! player's client modules (`Commanded`, `OrderRefused`, `TakeDamage`,
//! `Killed`, `Birth`, `AttackedBy`), each death the seat saw of another
//! house's object (`SeenDied`), and ownership changes of its own or seen
//! objects (`OwnerChanged`).
//!
//! The forwarded records come from the simulation's client outbox
//! (`sim::ext_modules::client_outbox`, [`enable`] switches forwarding on)
//! and are read for one player by the outbox's own filter
//! ([`ClientOutbox::player_record`]), the single owner of the rule that an
//! `other` the player cannot see is zeroed. A spectator's whole-map reader
//! is not a seat and gets no events.
//!
//! `SeenDied` keeps what the screen keeps: the victim was one the seat's
//! read gate listed at the previous frame (`client_reads::sees_object`),
//! and the cell the simulation reports it died on is one the seat's screen
//! shows now (`client_reads::cell_in_sight`). `OwnerChanged` compares the
//! gate's `Owner` of each object the seat reads with the previous frame's;
//! an object that left the seat's sight is forgotten, so its capture under
//! fog is never reported.
//!
//! Sequence numbers are assigned by [`super::reports`]; every event here
//! carries 0.

use std::collections::BTreeSet;

use vera20k_core::headless_scenario::HeadlessScenario;
use vera20k_core::sim::ext_modules::ClientOutbox;
use vera20k_core::sim::ext_modules::client_reads::{self, ClientView};
use vera20k_core::sim::ext_modules::house_ref;
use vera20k_core::sim::world::Simulation;
use vera20k_wasm_ext::triggers::{
    EVENT_ATTACKED_BY, EVENT_BIRTH, EVENT_COMMANDED, EVENT_KILLED, EVENT_ORDER_REFUSED,
    EVENT_TAKE_DAMAGE,
};
use vera20k_wasm_ext::{EventRecord, Status, property_id};

use crate::proto;

use super::observe::{alliance, cell_reference, house_index, read, type_name};
use super::{Reader, seat_view};

/// `EventRecord` offsets (appendix "Fixed layouts").
pub(super) const RECORD_KIND: usize = 4;
pub(super) const RECORD_SUBJECT: usize = 24;
pub(super) const RECORD_OTHER: usize = 32;
const RECORD_CELL: usize = 64;
pub(super) const RECORD_VALUE: usize = 72;
const RECORD_VALUE2: usize = 80;
const RECORD_X: usize = 96;
const RECORD_Y: usize = 100;

/// One object the seat could read at the previous call.
#[derive(Clone)]
struct SeenObject {
    /// The object's tag; entries are ascending by it.
    tag: u64,
    /// The house index the gate's `Owner` reads (a disguise's worn house).
    owner: u32,
    /// The gate's `Type` reference, for a death the seat saw.
    type_ref: i64,
}

/// What the seat's events need from one frame to the next.
#[derive(Default, Clone)]
pub(crate) struct EventState {
    /// The objects the seat could read at the previous call, ascending by
    /// tag. An object that leaves the seat's sight is forgotten, as the
    /// screen forgets it for this purpose.
    seen: Vec<SeenObject>,
    /// The call's own reading, swapped with `seen`; its allocation is the
    /// previous call's, so a quiet frame allocates nothing per object.
    scratch: Vec<SeenObject>,
    /// The gate's answers for one object, reused across objects.
    answers: Vec<(i64, Status)>,
}

impl EventState {
    /// The house index and gate `Type` reference of object `tag` as the seat
    /// read it at the previous call, if it could.
    pub(crate) fn seen_before(&self, tag: u64) -> Option<(u32, i64)> {
        seen_object(&self.seen, tag).map(|object| (object.owner, object.type_ref))
    }
}

/// The entry for `tag` in an ascending `seen` list.
fn seen_object(seen: &[SeenObject], tag: u64) -> Option<&SeenObject> {
    seen.binary_search_by_key(&tag, |object| object.tag)
        .ok()
        .map(|index| &seen[index])
}

/// Turns on simulation event forwarding for this match (RFC 0001 section
/// 10): event sites then build the `SimEvent` payloads, which reach only
/// the client outbox. Building one changes no simulation state
/// ([`Simulation::set_client_event_forwarding`]), so the match plays the
/// same with or without it.
pub(crate) fn enable(scenario: &mut HeadlessScenario) {
    scenario
        .runtime
        .simulation
        .set_client_event_forwarding(true);
}

/// The frame's events for `seat` (RFC 0002 section 7, "Events"): the
/// forwarded records of its house, then the deaths it saw of other houses'
/// objects and the ownership changes of the objects it reads, each with
/// `game_loop`.
pub(crate) fn frame_events(
    state: &mut EventState,
    scenario: &HeadlessScenario,
    seat: u32,
    outbox: &ClientOutbox,
    game_loop: u64,
) -> Vec<proto::Event> {
    let view = seat_view(scenario, Reader::Seat(seat));
    let mut events = Vec::new();
    // A retained hull can record its kill again with another attacker; one
    // death is one event.
    let mut died = BTreeSet::new();
    for event in &outbox.sim_events {
        let record = outbox.player_record(&view, event);
        if event.house == view.viewer.house {
            if let Some(decoded) = decode(&record, &view, &state.seen, game_loop) {
                events.push(decoded);
            }
        } else if i32_at(&record, RECORD_KIND) == EVENT_KILLED {
            let subject = u64_at(&record, RECORD_SUBJECT);
            if died.insert(subject)
                && let Some(decoded) = seen_died(&record, &view, &state.seen, game_loop)
            {
                events.push(decoded);
            }
        }
    }
    seen_now(
        scenario.sim(),
        &view,
        &mut state.scratch,
        &mut state.answers,
    );
    for now in &state.scratch {
        let Some(before) = seen_object(&state.seen, now.tag) else {
            continue;
        };
        if before.owner == now.owner {
            continue;
        }
        events.push(proto::Event {
            sequence: 0,
            game_loop,
            kind: proto::EventKind::OwnerChanged as i32,
            subject: now.tag,
            other: None,
            // The schema has one owner field; the previous owner is not in
            // it. A consumer has the previous observations.
            value: -1,
            value2: -1,
            cell: read(&view, now.tag as i64, "Cell").and_then(cell_reference),
            unit_type: type_name(&view, now.type_ref).unwrap_or_default(),
            owner: Some(now.owner),
        });
    }
    std::mem::swap(&mut state.seen, &mut state.scratch);
    events
}

/// One forwarded record of the seat's house as the protocol's `Event`, or
/// `None` for a kind RFC 0002 does not report (`Fire`, `FatalDamage`, ...).
fn decode(
    record: &[u8; EventRecord::SIZE],
    view: &ClientView<'_>,
    seen: &[SeenObject],
    game_loop: u64,
) -> Option<proto::Event> {
    let kind = match i32_at(record, RECORD_KIND) {
        EVENT_COMMANDED => proto::EventKind::Commanded,
        EVENT_ORDER_REFUSED => proto::EventKind::OrderRefused,
        EVENT_TAKE_DAMAGE => proto::EventKind::TakeDamage,
        EVENT_KILLED => proto::EventKind::Killed,
        EVENT_BIRTH => proto::EventKind::Birth,
        EVENT_ATTACKED_BY => proto::EventKind::AttackedBy,
        _ => return None,
    };
    let subject = u64_at(record, RECORD_SUBJECT);
    let unit_type = if kind == proto::EventKind::Killed {
        seen_object(seen, subject)
            .and_then(|object| type_name(view, object.type_ref))
            .unwrap_or_default()
    } else {
        String::new()
    };
    Some(proto::Event {
        sequence: 0,
        game_loop,
        kind: kind as i32,
        subject,
        other: nonzero(u64_at(record, RECORD_OTHER)),
        value: i64_at(record, RECORD_VALUE),
        value2: i64_at(record, RECORD_VALUE2),
        cell: record_cell(record),
        unit_type,
        owner: None,
    })
}

/// `SeenDied` for a `Killed` record of another house: the seat listed the
/// victim at the previous frame and its death cell is in the seat's sight
/// now.
fn seen_died(
    record: &[u8; EventRecord::SIZE],
    view: &ClientView<'_>,
    seen: &[SeenObject],
    game_loop: u64,
) -> Option<proto::Event> {
    let subject = u64_at(record, RECORD_SUBJECT);
    let before = seen_object(seen, subject)?;
    let cell = record_cell(record)?;
    // The screen shows an ally's objects whatever the fog, so its death is
    // reported wherever it happened; another house's needs the death cell in
    // sight now, or the seat never saw the death. Only a death cell in sight
    // is reported: a cell under fog stays the seat's own memory.
    let in_sight = u16::try_from(cell.x)
        .ok()
        .zip(u16::try_from(cell.y).ok())
        .is_some_and(|(x, y)| client_reads::cell_in_sight(view, x, y));
    let allied = read(view, house_ref(before.owner as usize), "Relation").and_then(alliance)
        == Some(proto::Alliance::Ally as i32);
    if !allied && !in_sight {
        return None;
    }
    Some(proto::Event {
        sequence: 0,
        game_loop,
        kind: proto::EventKind::SeenDied as i32,
        subject,
        other: nonzero(u64_at(record, RECORD_OTHER)),
        value: i64_at(record, RECORD_VALUE),
        value2: i64_at(record, RECORD_VALUE2),
        cell: in_sight.then_some(cell),
        unit_type: type_name(view, before.type_ref).unwrap_or_default(),
        owner: None,
    })
}

/// Fills `seen` with every object the seat can read now, ascending by tag:
/// the gate's `Owner` and `Type` answer only for objects its screen shows
/// (RFC 0002 section 6). Both come from one gate read, which decides the
/// object's sight once.
fn seen_now(
    sim: &Simulation,
    view: &ClientView<'_>,
    seen: &mut Vec<SeenObject>,
    answers: &mut Vec<(i64, Status)>,
) {
    seen.clear();
    let (Some(owner_id), Some(type_id)) = (property_id("Owner"), property_id("Type")) else {
        return;
    };
    let props = [owner_id, type_id];
    for entity in sim.entities().values_sorted() {
        if !entity.is_alive() {
            continue;
        }
        let tag = entity.stable_id();
        if client_reads::get_many(view, tag as i64, &props, answers).is_err() {
            continue;
        }
        let &[(owner, Status::Ok), (type_ref, Status::Ok)] = answers.as_slice() else {
            continue;
        };
        let Some(owner) = house_index(owner) else {
            continue;
        };
        seen.push(SeenObject {
            tag,
            owner,
            type_ref,
        });
    }
}

/// The record's cell: the packed cell reference, or the subject's lepton
/// position for an event raised there (`Killed`, `TakeDamage`).
fn record_cell(record: &[u8; EventRecord::SIZE]) -> Option<proto::CellPoint> {
    let reference = i64_at(record, RECORD_CELL);
    if reference != 0 {
        return cell_reference(reference);
    }
    let x = i32_at(record, RECORD_X);
    let y = i32_at(record, RECORD_Y);
    if x < 0 || y < 0 {
        return None;
    }
    Some(proto::CellPoint {
        x: u32::try_from(x / 256).ok()?,
        y: u32::try_from(y / 256).ok()?,
    })
}

fn nonzero(value: u64) -> Option<u64> {
    (value != 0).then_some(value)
}

pub(super) fn i32_at(record: &[u8; EventRecord::SIZE], at: usize) -> i32 {
    i32::from_le_bytes(record[at..at + 4].try_into().unwrap_or_default())
}

pub(super) fn u64_at(record: &[u8; EventRecord::SIZE], at: usize) -> u64 {
    u64::from_le_bytes(record[at..at + 8].try_into().unwrap_or_default())
}

pub(super) fn i64_at(record: &[u8; EventRecord::SIZE], at: usize) -> i64 {
    i64::from_le_bytes(record[at..at + 8].try_into().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use vera20k_core::headless_scenario::SIM_TICK_MS;
    use vera20k_core::sim::command::CommandEnvelope;
    use vera20k_core::sim::ext_modules::ClientSimEvent;
    use vera20k_core::sim::world::{FrameEffects, TickLane};

    use crate::raw::{act, fixture};

    use super::*;

    /// One frame with `commands`, then the events it produced.
    fn frame(
        scenario: &mut HeadlessScenario,
        state: &mut EventState,
        commands: &[CommandEnvelope],
    ) -> Vec<proto::Event> {
        scenario
            .runtime
            .advance_frame(
                commands,
                SIM_TICK_MS,
                TickLane::Ordinary,
                &mut FrameEffects::default(),
            )
            .expect("the frame finishes");
        let outbox = scenario.runtime.simulation.take_client_outbox();
        let reached = u64::from(scenario.sim().session().tick());
        frame_events(state, scenario, 0, &outbox, reached)
    }

    /// One frame, collecting its events and checking that a death it
    /// reports was of an object the seat read at the previous frame.
    fn step(
        scenario: &mut HeadlessScenario,
        state: &mut EventState,
        before: &mut BTreeSet<u64>,
        commands: &[CommandEnvelope],
        events: &mut Vec<proto::Event>,
    ) {
        let frame = frame(scenario, state, commands);
        for event in &frame {
            if event.kind == proto::EventKind::SeenDied as i32 {
                assert!(
                    before.contains(&event.subject),
                    "a death of an object the seat did not see was reported"
                );
            }
        }
        events.extend(frame);
        *before = readable_tags(scenario);
    }

    /// The event kinds RFC 0002 reports about the seat's own objects.
    fn own_kind(kind: i32) -> bool {
        [
            proto::EventKind::Commanded,
            proto::EventKind::OrderRefused,
            proto::EventKind::TakeDamage,
            proto::EventKind::Killed,
            proto::EventKind::Birth,
            proto::EventKind::AttackedBy,
        ]
        .iter()
        .any(|own| *own as i32 == kind)
    }

    /// The seat's commands for one admitted action.
    fn commands_for(scenario: &HeadlessScenario, action: proto::Action) -> Vec<CommandEnvelope> {
        let checked = act::check_actions(scenario, 0, &[action]).expect("the action is admitted");
        let house = scenario.sim().houses().order()[0];
        let tick = scenario.sim().session().tick() + 1;
        checked
            .iter()
            .flat_map(|checked| {
                checked
                    .commands
                    .iter()
                    .cloned()
                    .map(|command| CommandEnvelope::new(house, tick, command))
            })
            .collect()
    }

    /// The seat's MCV.
    fn mcv(scenario: &HeadlessScenario) -> u64 {
        let sim = scenario.sim();
        let house = sim.houses().order()[0];
        sim.entities()
            .values_sorted()
            .find(|entity| {
                entity.owner() == house && sim.interner().resolve(entity.type_ref()) == "AMCV"
            })
            .expect("the seat starts with an MCV")
            .stable_id()
    }

    /// The seat's construction yard, once its MCV deployed.
    fn construction_yard(scenario: &HeadlessScenario) -> Option<u64> {
        let sim = scenario.sim();
        let house = sim.houses().order()[0];
        sim.entities()
            .values_sorted()
            .find(|entity| {
                entity.owner() == house && sim.interner().resolve(entity.type_ref()) == "GACNST"
            })
            .map(|entity| entity.stable_id())
    }

    /// Every object tag the seat's screen shows now.
    fn readable_tags(scenario: &HeadlessScenario) -> BTreeSet<u64> {
        let view = seat_view(scenario, Reader::Seat(0));
        let sim = scenario.sim();
        sim.entities()
            .values_sorted()
            .filter(|entity| {
                entity.is_alive() && client_reads::sees_object(&view, entity.stable_id() as i64)
            })
            .map(|entity| entity.stable_id())
            .collect()
    }

    /// A foreign object the seat cannot read now.
    fn unreadable_foreign(scenario: &HeadlessScenario) -> u64 {
        let view = seat_view(scenario, Reader::Seat(0));
        let sim = scenario.sim();
        let house = sim.houses().order()[0];
        sim.entities()
            .values_sorted()
            .find(|entity| {
                entity.owner() != house
                    && !client_reads::sees_object(&view, entity.stable_id() as i64)
            })
            .map(|entity| entity.stable_id())
            // No foreign object is out of sight on this frame: a tag no
            // object has is just as unreadable to the gate.
            .unwrap_or(1 << 45)
    }

    /// The seat's own deployment reaches it as `Commanded` and the yard's
    /// `Birth`; no event is about a foreign object.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn own_deployment_forwards_commanded_and_birth() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            enable(&mut scenario);
            let seat_mcv = mcv(&scenario);
            let deploy = proto::Action {
                action_id: 1,
                camera_revision: 0,
                action: Some(proto::action::Action::Order(proto::ActionRawOrder {
                    command: 6,
                    unit_tags: vec![seat_mcv],
                    target: None,
                    value: None,
                })),
            };
            let commands = commands_for(&scenario, deploy);
            let mut state = EventState::default();
            let mut events = Vec::new();
            let mut before = readable_tags(&scenario);
            // The command step that takes this tick's commands may be the
            // next frame's.
            step(
                &mut scenario,
                &mut state,
                &mut before,
                &commands,
                &mut events,
            );
            step(&mut scenario, &mut state, &mut before, &[], &mut events);
            let mut yard = construction_yard(&scenario);
            for _ in 0..600 {
                if yard.is_some() {
                    break;
                }
                step(&mut scenario, &mut state, &mut before, &[], &mut events);
                yard = construction_yard(&scenario);
            }
            let yard = yard.expect("the MCV deployed into a construction yard");
            assert!(
                events
                    .iter()
                    .any(|event| event.kind == proto::EventKind::Commanded as i32
                        && event.subject == seat_mcv),
                "the seat's own order was forwarded"
            );
            assert!(
                events
                    .iter()
                    .any(|event| event.kind == proto::EventKind::Birth as i32
                        && event.subject == yard),
                "the seat's own building birth was forwarded"
            );

            let sim = scenario.sim();
            let house = sim.houses().order()[0];
            for event in &events {
                if !own_kind(event.kind) || event.subject == 0 {
                    continue;
                }
                let Some(entity) = sim.entities().get(event.subject) else {
                    continue;
                };
                assert_eq!(
                    entity.owner(),
                    house,
                    "event {} is about another house's object",
                    event.kind
                );
            }
        });
    }

    /// A `Killed` of the seat's unit carries the killer only when the seat
    /// can read it.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn killed_hides_a_killer_out_of_sight() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let seat_mcv = mcv(&scenario);
            let hidden = unreadable_foreign(&scenario);
            let killed = |other: u64| {
                let mut record = [0u8; EventRecord::SIZE];
                record[RECORD_KIND..RECORD_KIND + 4].copy_from_slice(&EVENT_KILLED.to_le_bytes());
                record[RECORD_SUBJECT..RECORD_SUBJECT + 8].copy_from_slice(&seat_mcv.to_le_bytes());
                record[RECORD_OTHER..RECORD_OTHER + 8].copy_from_slice(&other.to_le_bytes());
                record[40..48].copy_from_slice(&house_ref(0).to_le_bytes());
                ClientSimEvent {
                    house: house_ref(0),
                    record,
                    other_house: 0,
                }
            };
            let outbox = ClientOutbox {
                notifies: Vec::new(),
                sim_events: vec![killed(seat_mcv), killed(hidden)],
            };
            let events = frame_events(&mut EventState::default(), &scenario, 0, &outbox, 7);
            let reported: Vec<_> = events
                .iter()
                .filter(|event| event.kind == proto::EventKind::Killed as i32)
                .collect();
            assert_eq!(reported.len(), 2);
            assert_eq!(reported[0].other, Some(seat_mcv));
            assert_eq!(reported[1].other, None);
        });
    }
}
