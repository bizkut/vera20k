//! What the simulation hands the client modules (`ui.wasm`, RFC 0001
//! section 10): notifications simulation modules send (`send_notify`) and
//! the simulation events forwarded as the client event `SimEvent`.
//!
//! The outbox is presentation output, like sounds: it is not saved, not
//! hashed and not in the checksum, and nothing in the simulation reads it.
//! The client (`app::ui_modules`) drains it with
//! [`Simulation::take_client_outbox`] after each frame and reads it through
//! [`ClientOutbox::player_events`]; that filter is also what the API's raw
//! events read, so a windowed module and an API seat can never disagree:
//! a notification for the player's house (or, with `to` 0, for observers),
//! events whose `house` is the player's, `other` zeroed when the player
//! cannot see it. While catching up the client drains and drops it
//! (RFC 11: notifications are suspended during catch-up).
//!
//! `SimEvent` kinds (RFC 10, "Simulation events"): `Commanded`,
//! `OrderRefused`, `TakeDamage`, `Killed`, `Birth` and `AttackedBy`. An
//! event site builds a payload only when
//! [`TriggerRuntime::module_listens`](crate::sim::trigger_runtime::TriggerRuntime::module_listens)
//! says so; with forwarding on, that is also true for these kinds, so the
//! check stays one test at every site and costs nothing without modules.
//! Forwarding is on once any simulation module is installed or restored
//! (all machines then build the same payloads), and the client turns it on
//! with [`Simulation::set_client_event_forwarding`] when the match has a
//! `ui.wasm` but no `rules.wasm`. Building a payload changes no simulation
//! state: an event no trigger takes reaches only the outbox. So whether a
//! machine forwards never changes what it simulates.
//!
//! Nobody may drain the outbox (headless runs, a server): it keeps at most
//! [`MAX_KEPT`] of each list and drops the oldest past that.

use vera20k_wasm_ext::EventRecord;
use vera20k_wasm_ext::client::Source;
use vera20k_wasm_ext::triggers::{
    EVENT_ATTACKED_BY, EVENT_BIRTH, EVENT_COMMANDED, EVENT_KILLED, EVENT_ORDER_REFUSED,
    EVENT_TAKE_DAMAGE,
};

use super::client_reads::{self, ClientView};
use super::{ModuleEvent, ModuleSource, house_ref};
use crate::rules::ruleset::RuleSet;
use crate::sim::ext_modules::ExtModules;
use crate::sim::trigger_runtime::TriggerRuntime;
use crate::sim::world::Simulation;

/// The event kinds `SimEvent` forwards (RFC 0001 section 10).
pub(crate) const CLIENT_FORWARDED_EVENTS: [i32; 6] = [
    EVENT_COMMANDED,
    EVENT_ORDER_REFUSED,
    EVENT_TAKE_DAMAGE,
    EVENT_KILLED,
    EVENT_BIRTH,
    EVENT_ATTACKED_BY,
];

/// Entries each list keeps while nobody drains it.
pub const MAX_KEPT: usize = 4096;

/// One `send_notify` (RFC 0001 section 10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientNotify {
    /// House handle whose players receive it; 0 for the observers.
    pub to: i64,
    /// The sending module's source.
    pub source: Source,
    /// The notification ID (`vera.notify`).
    pub id: i32,
    pub data: Vec<u8>,
}

/// One forwarded simulation event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientSimEvent {
    /// The house whose object is the subject, or the house a house event is
    /// for (`OrderRefused` without an actor: the issuer).
    pub house: i64,
    /// The `EventRecord` bytes. `other` (offset 32) is filled by the event
    /// site; [`ClientOutbox::player_events`] returns copies with it zeroed
    /// where the player cannot see that object. `trigger` and `holder` are 0.
    pub record: [u8; EventRecord::SIZE],
    /// The house reference of the record's `other` object when the event
    /// happened (0 for none, or when `other` is zeroed): who dealt a hit or
    /// a kill, whatever becomes of that object later in the frame. Not part
    /// of the record modules receive.
    pub other_house: i64,
}

/// The `other` reference inside an `EventRecord` (appendix "Fixed layouts").
const RECORD_OTHER: usize = 32;

/// `record` as `view`'s player reads it (RFC 0001 4.6): `other` is zeroed
/// when its object is not one this player can see, through the read gate
/// every other client read uses. The record's own values are already the
/// ones the player may know: an event is forwarded for its subject's house.
fn gated_record(view: &ClientView<'_>, record: [u8; EventRecord::SIZE]) -> [u8; EventRecord::SIZE] {
    let mut record = record;
    let other = i64::from_le_bytes(
        record[RECORD_OTHER..RECORD_OTHER + 8]
            .try_into()
            .unwrap_or_default(),
    );
    if other != 0 && !client_reads::sees_object(view, other) {
        record[RECORD_OTHER..RECORD_OTHER + 8].fill(0);
    }
    record
}

/// The frame output for client modules, oldest first.
#[derive(Debug, Default, Clone)]
pub struct ClientOutbox {
    pub notifies: Vec<ClientNotify>,
    pub sim_events: Vec<ClientSimEvent>,
}

impl ClientOutbox {
    pub fn is_empty(&self) -> bool {
        self.notifies.is_empty() && self.sim_events.is_empty()
    }

    /// `event`'s record as `view`'s player reads it (RFC 0001 4.6): `other`
    /// is zeroed when its object is not one this player can see, through the
    /// read gate every other client read uses.
    pub fn player_record(
        &self,
        view: &ClientView<'_>,
        event: &ClientSimEvent,
    ) -> [u8; EventRecord::SIZE] {
        gated_record(view, event.record)
    }

    /// The forwarded events `view`'s player receives (RFC 0001 "Simulation
    /// events"): those whose `house` is its own, each with `other` zeroed as
    /// [`Self::player_record`] says. A spectator receives none. Moved here
    /// from the windowed client (`app::ui_modules::local::outbox_events`),
    /// which now calls this, so client modules and API seats share one rule.
    pub fn player_events(&self, view: &ClientView<'_>) -> Vec<ClientSimEvent> {
        let viewer = view.viewer;
        if viewer.spectator || viewer.house == 0 {
            return Vec::new();
        }
        self.sim_events
            .iter()
            .filter(|event| event.house == viewer.house)
            .map(|event| {
                let record = gated_record(view, event.record);
                let other_house = if record[RECORD_OTHER..RECORD_OTHER + 8] == [0; 8] {
                    0
                } else {
                    event.other_house
                };
                ClientSimEvent {
                    house: event.house,
                    record,
                    other_house,
                }
            })
            .collect()
    }

    pub(super) fn push_notify(&mut self, notify: ClientNotify) {
        push_bounded(&mut self.notifies, notify);
    }

    pub(super) fn push_sim_event(&mut self, event: ClientSimEvent) {
        push_bounded(&mut self.sim_events, event);
    }
}

/// Appends `item`; past [`MAX_KEPT`] plus a quarter the oldest go, down to
/// [`MAX_KEPT`], so an undrained list costs amortized O(1) per entry.
fn push_bounded<T>(list: &mut Vec<T>, item: T) {
    list.push(item);
    if list.len() > MAX_KEPT + MAX_KEPT / 4 {
        let excess = list.len() - MAX_KEPT;
        list.drain(..excess);
    }
}

impl From<ModuleSource> for Source {
    fn from(source: ModuleSource) -> Self {
        match source {
            ModuleSource::Mod => Self::Mod,
            ModuleSource::Map => Self::Map,
        }
    }
}

impl Simulation {
    /// Takes what the frames since the last call left for client modules
    /// (see the module documentation).
    pub fn take_client_outbox(&mut self) -> super::ClientOutbox {
        take_client_outbox(&mut self.ext_modules)
    }
}

/// Takes what the frames since the last call left for client modules
/// (see the module documentation).
pub fn take_client_outbox(ext_modules: &mut ExtModules) -> super::ClientOutbox {
    std::mem::take(&mut ext_modules.client_outbox)
}

impl Simulation {
    /// Whether event sites build `SimEvent` payloads for client modules.
    /// On once a simulation module is installed or restored; the client
    /// turns it on for a match with only client modules. Never changes
    /// what the simulation computes.
    pub fn set_client_event_forwarding(&mut self, on: bool) {
        set_client_event_forwarding(&mut self.trigger_runtime, on)
    }
}

/// Whether event sites build `SimEvent` payloads for client modules.
/// On once a simulation module is installed or restored; the client
/// turns it on for a match with only client modules. Never changes
/// what the simulation computes.
pub fn set_client_event_forwarding(triggers: &mut TriggerRuntime, on: bool) {
    triggers.set_client_forwarding(on);
}

impl Simulation {
    /// Puts `event` in the outbox when forwarding is on and its kind is
    /// forwarded: for the house of its subject, or for its own house when
    /// it has no subject. Event sites call it through
    /// [`Simulation::raise_module_event`] and the `OrderRefused` raise.
    pub(crate) fn forward_client_event(&mut self, rules: &RuleSet, event: &ModuleEvent) {
        if !self.trigger_runtime.forwards_to_clients(event.kind) {
            return;
        }
        let owner = match event.subject {
            0 => event.house,
            subject => self
                .entities()
                .get(subject)
                .and_then(|entity| self.houses.index_of(entity.owner()))
                .and_then(|index| u32::try_from(index).ok()),
        };
        let Some(owner) = owner else {
            return;
        };
        // The record as a trigger would queue it, with no trigger.
        let record = self.module_event_record(
            rules,
            ModuleSource::Mod,
            0,
            0,
            event,
            Some(event.house.unwrap_or(owner)),
        );
        let other_house = self
            .entities()
            .get(event.other)
            .and_then(|entity| self.houses.index_of(entity.owner()))
            .map_or(0, house_ref);
        self.ext_modules
            .client_outbox
            .push_sim_event(ClientSimEvent {
                house: house_ref(owner as usize),
                record: record.to_bytes(),
                other_house,
            });
    }
}

#[cfg(all(test, tests_sim_c_g))]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::sim::ext_modules::client_reads::{LocalFacts, Viewer};
    use crate::sim::runtime::{SimResources, SimRuntime};
    use crate::sim::world::intern_rule_type_ids;

    const DRIVE: &str = "Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\nMovementZone=Normal\n";
    /// The explored columns of the player: the enemy tank below is outside.
    const EXPLORED: u16 = 16;

    fn rules() -> RuleSet {
        let ini = crate::sim::arena_fixture::clear_ground_ini(&format!(
            "[Countries]\n0=Americans\n1=Russians\n\
             [VehicleTypes]\n0=MTNK\n\
             [MTNK]\nStrength=300\nSpeed=4\n{DRIVE}"
        ));
        RuleSet::from_ini(&ini).expect("test rules")
    }

    fn record(house: i64, other: i64) -> ClientSimEvent {
        let mut record = [0u8; EventRecord::SIZE];
        record[4..8].copy_from_slice(&EVENT_COMMANDED.to_le_bytes());
        record[32..40].copy_from_slice(&other.to_le_bytes());
        record[40..48].copy_from_slice(&house.to_le_bytes());
        ClientSimEvent {
            house,
            record,
            other_house: 0,
        }
    }

    fn other(record: &[u8; EventRecord::SIZE]) -> i64 {
        i64::from_le_bytes(record[32..40].try_into().unwrap())
    }

    /// A player's events are its house's, and an `other` object it cannot
    /// see is zeroed by the same gate its interface reads through.
    #[test]
    fn player_events_hide_an_other_the_player_cannot_see() {
        let rules = rules();
        let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 0x10C1);
        intern_rule_type_ids(&mut sim.interner, &rules);
        sim.resolve_type_handles(&rules);
        let own = sim
            .spawn_object("MTNK", "Americans", 4, 4, 0, &rules)
            .expect("the seat's tank");
        let hidden = sim
            .spawn_object("MTNK", "Russians", 26, 10, 0, &rules)
            .expect("an enemy tank outside the explored ground");
        sim.resolve_type_handles(&rules);
        let americans = sim
            .houses
            .index_of(sim.interner.get("Americans").expect("the seat's house"))
            .expect("registered");
        let russians = sim
            .houses
            .index_of(sim.interner.get("Russians").expect("the enemy house"))
            .expect("registered");
        let player = sim.interner.get("Americans").expect("the seat's house");
        *sim.fog_mut_for_test() = crate::sim::vision::FogState::new(32, 32);
        sim.fog_mut_for_test().reveal_cells_for_owner(
            player,
            (0..32_u16).flat_map(|y| (0..EXPLORED).map(move |x| (x, y))),
        );
        let runtime = SimRuntime {
            simulation: sim,
            resources: Arc::new(SimResources::new(rules)),
        };
        let view = ClientView {
            runtime: &runtime,
            viewer: Viewer {
                house: house_ref(americans),
                spectator: false,
                sees_whole_map: false,
            },
            local: LocalFacts::default(),
            source: Source::Mod,
        };
        let outbox = ClientOutbox {
            notifies: Vec::new(),
            sim_events: vec![
                record(house_ref(americans), own as i64),
                record(house_ref(americans), hidden as i64),
                record(house_ref(americans), 0),
                record(house_ref(russians), 0),
            ],
        };
        let events = outbox.player_events(&view);
        assert_eq!(events.len(), 3, "another house's event is not delivered");
        assert_eq!(other(&events[0].record), own as i64);
        assert_eq!(other(&events[1].record), 0);
        assert_eq!(other(&events[2].record), 0);
    }
}
