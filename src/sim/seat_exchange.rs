//! Per-seat lockstep command ingress (RFC 0002 E2).
//!
//! A lockstep match sends each participant's sealed commands to every client,
//! which admits them and dispatches them in the tail of the frame the sender
//! stamped. In one process, several API seats share one simulation, so this
//! owner is the in-process exchange: each seat stages the commands its client
//! would put in its OutList, and every frame transfers them as the seat's own
//! records, stamped by one [`NetworkSendPolicy`](crate::sim::command_queue::NetworkSendPolicy)
//! and dispatched in sender order.
//!
//! The commands take the LAN route: they enter a frame as its admitted
//! commands and are journaled by the frame
//! ([`SimFrameOutput::take_admitted_commands`](crate::sim::world::SimFrameOutput::take_admitted_commands)),
//! so `ReplayLog::record_frame` records them and the replay cursor replays
//! them to the same hashes.

use std::collections::VecDeque;

use crate::sim::command::{Command, CommandEnvelope};
use crate::sim::command_queue::{NETWORK_SOURCE_COMMAND_CAPACITY, NetworkSendPolicy};
use crate::sim::houses::Houses;
use crate::sim::intern::InternedId;
use crate::sim::scenario_session::ScenarioSession;
use crate::sim::world::Simulation;

/// One seat's commands waiting for its next send.
#[derive(Debug)]
struct SeatQueue {
    house: InternedId,
    source: Option<i8>,
    /// Staged in the order the seat sent them.
    pending: VecDeque<CommandEnvelope>,
}

/// The per-seat ingress for an in-process lockstep match.
#[derive(Debug)]
pub struct SeatExchange {
    policy: NetworkSendPolicy,
    max_ahead: u32,
    seats: Vec<SeatQueue>,
}

impl SeatExchange {
    /// One exchange for a lockstep match: the send policy and MaxAhead the
    /// match's start negotiated (`Simulation::install_network_timing`).
    pub fn new(policy: NetworkSendPolicy, max_ahead_frames: u32) -> Self {
        Self {
            policy,
            max_ahead: max_ahead_frames,
            seats: Vec::new(),
        }
    }

    pub const fn policy(&self) -> NetworkSendPolicy {
        self.policy
    }

    pub const fn max_ahead_frames(&self) -> u32 {
        self.max_ahead
    }

    /// Follow the timing admitted by the simulation at this frame boundary.
    pub fn update_policy(&mut self, policy: NetworkSendPolicy, max_ahead_frames: u32) {
        self.policy = policy;
        self.max_ahead = max_ahead_frames;
    }

    /// Stage one seat's sealed commands at the committed frame. The seat's
    /// order is the order of its calls; a seat cannot name another House
    /// because the exchange stamps the sender when it transfers the batch.
    pub fn stage(&mut self, house: InternedId, commands: Vec<CommandEnvelope>) {
        if commands.is_empty() {
            return;
        }
        let index = self.seat_index(house, None);
        for command in commands {
            if self.seats[index].pending.len() >= NETWORK_SOURCE_COMMAND_CAPACITY {
                continue;
            }
            self.seats[index].pending.push_back(command);
        }
    }

    /// Stage one already-encoded native record as the seat sends it. Its
    /// header frame and House are the setting client's issue values; the
    /// transfer restamps them as a LAN packet does.
    pub fn stage_record(
        &mut self,
        house: InternedId,
        record: crate::sim::command::CommandRecord,
        issue_tick: u64,
    ) {
        self.stage(
            house,
            vec![CommandEnvelope::synchronized(record, issue_tick)],
        );
    }

    /// Stage a recorded sender independently of other sources sharing its House.
    pub(crate) fn stage_source_record(
        &mut self,
        house: InternedId,
        source: i8,
        record: crate::sim::command::CommandRecord,
        issue_tick: u64,
    ) {
        let index = self.seat_index(house, Some(source));
        if self.seats[index].pending.len() < NETWORK_SOURCE_COMMAND_CAPACITY {
            self.seats[index]
                .pending
                .push_back(CommandEnvelope::synchronized(record, issue_tick));
        }
    }

    /// Run one seat's sidebar strip at this frame boundary, as that client's
    /// `StripClass::AI` does, and stage its mobile PLACE record for the seat's
    /// next send. A LAN client runs its own strip; here every seat's client is
    /// this process, so the caller runs each seat's strip. Call before
    /// [`Self::take_frame`], with the visits
    /// `production().factories().strip_visits(house)` returned, so a record
    /// completed before this frame is sent by this frame's boundary like the
    /// native tail's OutList.
    ///
    /// The completion's EVA/sound/building-ready output stays this simulation
    /// owner's; only the mobile PLACE takes the seat's network route.
    pub fn publish_strip(
        &mut self,
        sim: &mut Simulation,
        rules: &crate::rules::ruleset::RuleSet,
        house: InternedId,
        visits: &[crate::sim::production::ProductionFactoryVisit],
        clear_request: &mut dyn FnMut(InternedId),
    ) {
        let mut place = |sim: &mut Simulation, owner: InternedId, record| {
            self.stage_record(owner, record, sim.session().tick());
        };
        crate::sim::production::publish_seat_strip(
            sim,
            rules,
            house,
            visits,
            clear_request,
            &mut place,
        );
    }

    /// The commands the frame starting at this committed state transfers, in
    /// sender order, each stamped with the policy's execute frame. Call once
    /// per frame, before `advance_frame`, and pass the result as that frame's
    /// commands. Locally staged commands stay queued for the next send.
    pub fn take_frame(&mut self, sim: &Simulation) -> Vec<CommandEnvelope> {
        let mut transferred = Vec::new();
        let frame = sim.session().binary_frame();
        if !self.policy.should_send(frame) {
            return transferred;
        }
        let execute_frame = self.policy.execute_frame(frame, self.max_ahead);
        // Semantic entries are due in the tail of the frame whose pre-commit
        // native frame is `execute_frame`; the Rust tick ordinal of that
        // advance is one past the native frame (ticks count committed frames).
        let execute_tick = u64::from(execute_frame).saturating_add(1);
        let houses = sim.houses();
        let mut order: Vec<usize> = (0..self.seats.len())
            .filter(|&index| !self.seats[index].pending.is_empty())
            .collect();
        order.sort_by_key(|&index| {
            let seat = &self.seats[index];
            let sender_order = seat.source.map_or_else(
                || houses.index_of(seat.house).unwrap_or(usize::MAX),
                |source| usize::try_from(source).unwrap_or(usize::MAX),
            );
            (sender_order, index)
        });
        for index in order {
            let seat = &mut self.seats[index];
            let Some(source) = seat
                .source
                .or_else(|| seat_source(sim.session(), houses, seat.house))
            else {
                seat.pending.clear();
                continue;
            };
            for mut command in std::mem::take(&mut seat.pending) {
                command.owner = seat.house;
                match &mut command.payload {
                    Command::SynchronizedRecord { record } => {
                        record.set_house_id(source);
                        record.set_frame_stamp(execute_frame as i32);
                    }
                    _ => command.execute_tick = execute_tick,
                }
                transferred.push(command);
            }
        }
        transferred
    }

    /// Forget a match's seats, as a quick load does: the commands waiting
    /// for a send belong to the match that was loaded away.
    pub fn clear(&mut self) {
        self.seats.clear();
    }

    /// Staged commands no send has transferred yet.
    pub fn pending(&self) -> usize {
        self.seats.iter().map(|seat| seat.pending.len()).sum()
    }

    fn seat_index(&mut self, house: InternedId, source: Option<i8>) -> usize {
        match self
            .seats
            .iter()
            .position(|seat| seat.house == house && seat.source == source)
        {
            Some(index) => index,
            None => {
                self.seats.push(SeatQueue {
                    house,
                    source,
                    pending: VecDeque::new(),
                });
                self.seats.len() - 1
            }
        }
    }
}

/// The sender byte a House's own commands carry: its registration index, or
/// the first admitted source that names it when players share Houses.
fn seat_source(session: &ScenarioSession, houses: &Houses, house: InternedId) -> Option<i8> {
    let index = houses.index_of(house)?;
    if session.shares_houses() {
        return session
            .network_sources(houses.order().len())
            .find(|(_, source_house)| *source_house == index)
            .map(|(source, _)| source);
    }
    i8::try_from(index).ok()
}

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    use std::num::NonZeroU64;

    use super::*;
    use crate::headless_scenario::{HeadlessScenario, SIM_TICK_MS, battle_session};
    use crate::sim::command::{Command, CommandRecord, StopRecord};
    use crate::sim::command_queue::NetworkSendPolicy;
    use crate::sim::mission::MissionType;
    use crate::sim::replay::{
        ReplayHeader, ReplayLaunchInput, ReplayLog, ReplayRunner, ReplayStartOptions, ReplayStartup,
    };
    use crate::sim::scenario_bootstrap::MatchLaunchDescriptor;
    use crate::sim::scenario_session::ScenarioGameMode;
    use crate::sim::world::{FrameEffects, SimFrameOutput, TickLane};
    use crate::skirmish_launch::{
        AiDifficulty, LaunchCountry, LaunchStartPosition, SkirmishLaunchSession,
    };

    const MAX_AHEAD: u32 = 10;

    /// Two human seats and one Easy computer, as a LAN room of two players
    /// would enter the match: both seats are human Houses, this process is
    /// the first one's client only for the view.
    fn two_human_lan(map: &str) -> SkirmishLaunchSession {
        let mut session = battle_session(map, &[(LaunchCountry::Russia, AiDifficulty::Easy)]);
        let template = session.humans[0].clone();
        session.humans = ["Host", "Guest"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                let mut human = template.clone();
                human.name = name.to_owned();
                human.raw_slot_index = Some(index as u8);
                human.slot.color_index = index as u8;
                human.slot.start_position = LaunchStartPosition::Position(index as u8);
                human
            })
            .collect();
        for (index, opponent) in session.opponents.iter_mut().enumerate() {
            opponent.raw_slot_index = (session.humans.len() + index) as u8;
        }
        session.local_player_index = 0;
        session
    }

    fn load_lan(
        session: SkirmishLaunchSession,
        map: &str,
    ) -> Option<(HeadlessScenario, MatchLaunchDescriptor, std::path::PathBuf)> {
        let (retail, mut assets) = crate::rules::retail_ini_fixture::retail_assets()?;
        let descriptor = MatchLaunchDescriptor::from_resolved(session.clone()).unwrap();
        let mut scene = crate::headless_scenario::load_with_launch_in(
            &retail,
            map,
            7,
            &descriptor,
            &mut assets,
            ScenarioGameMode::Lan,
        )
        .unwrap_or_else(|error| panic!("load {map}: {error}"));
        scene.runtime.simulation.prepare_for_play();
        scene.runtime.simulation.hash_state_every(NonZeroU64::MIN);
        scene
            .runtime
            .simulation
            .install_network_timing(MAX_AHEAD as i32);
        Some((scene, descriptor, retail))
    }

    /// An offline Skirmish scene, for the start its launch describes.
    fn load_skirmish(
        session: SkirmishLaunchSession,
        map: &str,
    ) -> Option<(HeadlessScenario, std::path::PathBuf)> {
        let (retail, mut assets) = crate::rules::retail_ini_fixture::retail_assets()?;
        let descriptor = MatchLaunchDescriptor::from_resolved(session.clone()).unwrap();
        let mut scene = crate::headless_scenario::load_with_launch_in(
            &retail,
            map,
            7,
            &descriptor,
            &mut assets,
            ScenarioGameMode::Skirmish,
        )
        .unwrap_or_else(|error| panic!("load {map}: {error}"));
        scene.runtime.simulation.prepare_for_play();
        Some((scene, retail))
    }

    fn mcv_of(sim: &Simulation, house: InternedId) -> Option<u64> {
        sim.entities().values().find_map(|entity| {
            (entity.owner() == house && sim.interner().resolve(entity.type_ref()).contains("MCV"))
                .then(|| entity.stable_id())
        })
    }

    fn advance(scene: &mut HeadlessScenario, exchange: &mut SeatExchange) -> SimFrameOutput {
        let commands = exchange.take_frame(scene.sim());
        scene
            .runtime
            .advance_frame(
                &commands,
                SIM_TICK_MS,
                TickLane::Ordinary,
                &mut FrameEffects::default(),
            )
            .expect("the lockstep seat frame completes")
    }

    fn advance_staged(
        scene: &mut HeadlessScenario,
        staged: Vec<CommandEnvelope>,
        observed: &mut Vec<(Command, Result<(), crate::sim::command::CommandRefusal>)>,
    ) -> SimFrameOutput {
        let mut observer =
            |command: &CommandEnvelope,
             _from_player: bool,
             outcome: Result<(), crate::sim::command::CommandRefusal>| {
                observed.push((command.payload.clone(), outcome));
            };
        scene
            .runtime
            .advance_frame(
                &staged,
                SIM_TICK_MS,
                TickLane::Ordinary,
                &mut FrameEffects::default().with_command_outcome(&mut observer),
            )
            .expect("the seat dispatch frame completes")
    }

    /// RFC 0002 E2 acceptance: two human seats' MCVs are ordered through the
    /// ingress at frame 1 and dispatch in the tail of native frame
    /// `T + MaxAhead`, for both send-policy rows. A seat's command for the
    /// other seat's unit is refused by the same receiver check a LAN peer's
    /// record meets, and is reported through the command outcome.
    #[test]
    fn seat_ingress_dispatches_at_the_send_policy_execute_frame() {
        let Some((mut scene, _descriptor, _retail)) =
            load_lan(two_human_lan("XMP29U2.MAP"), "XMP29U2.MAP")
        else {
            return;
        };
        let sim = scene.sim();
        let host = sim.interner().get("Host").expect("host house");
        let guest = sim.interner().get("Guest").expect("guest house");
        let (host_mcv, guest_mcv) = (
            mcv_of(sim, host).expect("host MCV"),
            mcv_of(sim, guest).expect("guest MCV"),
        );
        let (guest_rx, guest_ry) = {
            let entity = sim.entities().get(guest_mcv).unwrap();
            (entity.position.rx(), entity.position.ry())
        };
        let mut exchange = SeatExchange::new(NetworkSendPolicy::EveryFrame, MAX_AHEAD);
        // Commit frame 1 with nothing staged: T is the frame the seats act on.
        advance(&mut scene, &mut exchange);
        assert_eq!(scene.sim().session().binary_frame(), 1);

        // Stage the guest first and the host second: the transfer orders by
        // sender (house) order, never by when a seat's batch arrived.
        exchange.stage(
            guest,
            vec![CommandEnvelope::new(
                guest,
                0,
                Command::Move {
                    entity_id: guest_mcv,
                    target_rx: guest_rx + 1,
                    target_ry: guest_ry,
                },
            )],
        );
        exchange.stage(
            host,
            vec![
                CommandEnvelope::new(
                    host,
                    0,
                    Command::DeployMcv {
                        entity_id: host_mcv,
                    },
                ),
                // A seat may not order the other seat's unit.
                CommandEnvelope::new(
                    host,
                    0,
                    Command::Stop {
                        entity_id: guest_mcv,
                    },
                ),
            ],
        );
        let transferred = exchange.take_frame(scene.sim());
        assert_eq!(transferred.len(), 3);
        assert_eq!(
            transferred
                .iter()
                .map(|command| command.owner)
                .collect::<Vec<_>>(),
            [host, host, guest],
            "host house (index 0) sends before guest (index 1)"
        );
        assert!(matches!(
            transferred[0].payload,
            Command::DeployMcv { entity_id } if entity_id == host_mcv
        ));
        assert!(matches!(
            transferred[1].payload,
            Command::Stop { entity_id } if entity_id == guest_mcv
        ));
        // EveryFrame at committed frame 1 stamps native frame 11; the tail of
        // that frame runs at tick 12.
        assert!(transferred.iter().all(|command| command.execute_tick == 12));

        let mut transfer = advance_staged(&mut scene, transferred, &mut Vec::new());
        assert_eq!(transfer.tick.tick, 2);
        assert_eq!(
            transfer.take_admitted_commands().len(),
            3,
            "the transfer frame journals the seats' commands"
        );
        // Native frame 1's tail is the earliest possible execution; neither
        // order has run yet.
        assert!(scene.sim().entities().get(host_mcv).is_some());
        assert_eq!(
            scene
                .sim()
                .entities()
                .get(guest_mcv)
                .unwrap()
                .passive_acquire_mission(),
            MissionType::Guard
        );

        while scene.sim().session().binary_frame() < 11 {
            advance(&mut scene, &mut exchange);
        }
        assert!(
            scene.sim().entities().get(host_mcv).is_some(),
            "the deploy has not run through native frame 10"
        );
        assert_eq!(
            scene
                .sim()
                .entities()
                .get(guest_mcv)
                .unwrap()
                .passive_acquire_mission(),
            MissionType::Guard
        );

        let mut observed = Vec::new();
        let dispatch = advance_staged(&mut scene, Vec::new(), &mut observed);
        assert_eq!(scene.sim().session().binary_frame(), 12);
        assert!(dispatch.tick.executed_commands >= 2);
        assert!(
            observed.iter().any(|(command, outcome)| {
                matches!(command, Command::DeployMcv { entity_id } if *entity_id == host_mcv)
                    && outcome.is_ok()
            }),
            "the deploy was accepted in native frame 11's tail"
        );
        // Event09 queues the Unit's Unload mission (`0x004C7812`); the MCV's
        // own next Logic visit runs the deploy, so the order's effect is
        // visible in frame 12 and the yard follows.
        let mission = scene
            .sim()
            .entities()
            .get(host_mcv)
            .unwrap()
            .mission
            .clone();
        assert!(
            mission.current().known() == Some(MissionType::Unload)
                || mission.queued().known() == Some(MissionType::Unload),
            "the deploy order queued the MCV's Unload mission"
        );
        let guest_mission = scene
            .sim()
            .entities()
            .get(guest_mcv)
            .unwrap()
            .mission
            .clone();
        assert!(
            guest_mission.current().known() == Some(MissionType::Move)
                || guest_mission.queued().known() == Some(MissionType::Move),
            "the guest's Move executed in native frame 11's tail"
        );
        let refused: Vec<_> = observed
            .iter()
            .filter(|(command, outcome)| {
                matches!(command, Command::Stop { entity_id } if *entity_id == guest_mcv)
                    && outcome.is_err()
            })
            .collect();
        assert_eq!(refused.len(), 1, "the cross-house Stop is refused");
        assert_eq!(
            refused[0].1,
            Err(crate::sim::command::CommandRefusal::Other)
        );
        // The accepted deploy finishes through the same owner: the seat gets
        // its construction yard and the MCV leaves.
        let mut frames = 0;
        while scene.sim().entities().get(host_mcv).is_some() && frames < 240 {
            advance(&mut scene, &mut exchange);
            frames += 1;
        }
        assert!(
            scene.sim().entities().get(host_mcv).is_none(),
            "the seat's MCV completes its deploy"
        );
        assert!(
            scene.sim().entities().values().any(|entity| {
                entity.owner() == host
                    && entity.category() == crate::map::entities::EntityCategory::Structure
            }),
            "the deployed construction yard stands for the seat's house"
        );

        // FrameSendRate2 row: a seat's record waits for the next send
        // boundary, and E is that boundary's frame + MaxAhead rounded up.
        let Some((mut scene, _descriptor, _retail)) =
            load_lan(two_human_lan("XMP29U2.MAP"), "XMP29U2.MAP")
        else {
            return;
        };
        let sim = scene.sim();
        let host = sim.interner().get("Host").expect("host house");
        let guest = sim.interner().get("Guest").expect("guest house");
        let guest_mcv = mcv_of(sim, guest).expect("guest MCV");
        let mut exchange = SeatExchange::new(
            NetworkSendPolicy::FrameSendRate2 {
                frame_send_rate: std::num::NonZeroU32::new(5).unwrap(),
            },
            MAX_AHEAD,
        );
        advance(&mut scene, &mut exchange);
        advance(&mut scene, &mut exchange);
        assert_eq!(scene.sim().session().binary_frame(), 2);
        exchange.stage(
            guest,
            vec![CommandEnvelope::new(
                guest,
                0,
                Command::Move {
                    entity_id: guest_mcv,
                    target_rx: 31,
                    target_ry: 31,
                },
            )],
        );
        let mut stop = CommandRecord::encode(
            crate::sim::command::IDLE_OPCODE,
            0,
            2,
            &[0; crate::sim::command::COMMAND_RECORD_PAYLOAD_LEN],
        )
        .expect("native Stop record header");
        StopRecord {
            house_id: 0,
            frame: 2,
            entity_id: i32::try_from(mcv_of(scene.sim(), host).unwrap()).unwrap(),
        }
        .write_into(&mut stop);
        exchange.stage_record(host, stop, 2);
        assert!(exchange.take_frame(scene.sim()).is_empty());
        for expected in [3, 4] {
            advance(&mut scene, &mut exchange);
            assert_eq!(scene.sim().session().binary_frame(), expected);
            assert!(exchange.take_frame(scene.sim()).is_empty());
            assert_eq!(exchange.pending(), 2, "the OutList holds both sends");
        }
        advance(&mut scene, &mut exchange);
        assert_eq!(scene.sim().session().binary_frame(), 5);
        let transferred = exchange.take_frame(scene.sim());
        assert_eq!(transferred.len(), 2);
        assert_eq!(transferred[0].owner, host);
        let Command::SynchronizedRecord { record } = &transferred[0].payload else {
            panic!("the staged native record keeps its carrier");
        };
        assert_eq!(record.frame_stamp(), 15, "5 + 10 rounded up to a 5");
        assert_eq!(record.house_id(), 0);
        assert_eq!(transferred[1].execute_tick, 16);
        let mut transfer = advance_staged(&mut scene, transferred, &mut Vec::new());
        assert_eq!(transfer.tick.tick, 6);
        assert_eq!(transfer.take_admitted_commands().len(), 2);
        while scene.sim().session().binary_frame() < 15 {
            advance(&mut scene, &mut exchange);
        }
        assert_eq!(
            scene
                .sim()
                .entities()
                .get(guest_mcv)
                .unwrap()
                .passive_acquire_mission(),
            MissionType::Guard
        );
        advance_staged(&mut scene, Vec::new(), &mut Vec::new());
        assert_eq!(scene.sim().session().binary_frame(), 16);
        let guest_mission = scene
            .sim()
            .entities()
            .get(guest_mcv)
            .unwrap()
            .mission
            .clone();
        assert!(
            guest_mission.current().known() == Some(MissionType::Move)
                || guest_mission.queued().known() == Some(MissionType::Move),
            "the guest's Move executed in native frame 11's tail"
        );
    }

    /// Seats' commands are dispatched in sender order and each seat's own
    /// order, so swapping which seat stages first cannot change the match;
    /// the same frames record and verify as a replay.
    #[test]
    fn swapped_seat_staging_agrees_and_replays_to_every_hash() {
        fn run(
            swap: bool,
            record: bool,
        ) -> (Vec<Option<u64>>, Option<(ReplayLog, std::path::PathBuf)>) {
            let map = "XMP29U2.MAP";
            let session = two_human_lan(map);
            let Some((mut scene, _descriptor, retail)) = load_lan(session.clone(), map) else {
                return (Vec::new(), None);
            };
            let mut log = record.then(|| {
                let mut log = ReplayLog::new(ReplayHeader::for_match(
                    scene.sim(),
                    &scene.runtime.resources.rules,
                    crate::util::fixed_math::RA2_LOGIC_FRAMES_PER_SECOND,
                ));
                log.startup = Some(Box::new(
                    ReplayStartup::capture(
                        &scene.runtime,
                        ReplayLaunchInput::Slots(&session),
                        &scene.source,
                        scene.map.ini.content_hash(),
                        SIM_TICK_MS,
                        ReplayStartOptions::default(),
                    )
                    .expect("replay startup"),
                ));
                log
            });
            let sim = scene.sim();
            let host = sim.interner().get("Host").expect("host house");
            let guest = sim.interner().get("Guest").expect("guest house");
            let host_mcv = mcv_of(sim, host).expect("host MCV");
            let guest_mcv = mcv_of(sim, guest).expect("guest MCV");
            let (host_rx, host_ry) = {
                let entity = sim.entities().get(host_mcv).unwrap();
                (entity.position.rx(), entity.position.ry())
            };
            let (guest_rx, guest_ry) = {
                let entity = sim.entities().get(guest_mcv).unwrap();
                (entity.position.rx(), entity.position.ry())
            };
            let host_move = CommandEnvelope::new(
                host,
                0,
                Command::Move {
                    entity_id: host_mcv,
                    target_rx: host_rx.saturating_sub(1),
                    target_ry: host_ry,
                },
            );
            let guest_move = CommandEnvelope::new(
                guest,
                0,
                Command::Move {
                    entity_id: guest_mcv,
                    target_rx: guest_rx,
                    target_ry: guest_ry.saturating_sub(1),
                },
            );
            let mut exchange = SeatExchange::new(NetworkSendPolicy::EveryFrame, MAX_AHEAD);
            let mut hashes = Vec::new();
            for frame in 0..24u32 {
                if frame == 1 {
                    if swap {
                        exchange.stage(guest, vec![guest_move.clone()]);
                        exchange.stage(host, vec![host_move.clone()]);
                    } else {
                        exchange.stage(host, vec![host_move.clone()]);
                        exchange.stage(guest, vec![guest_move.clone()]);
                    }
                }
                let commands = exchange.take_frame(scene.sim());
                let mut output = scene
                    .runtime
                    .advance_frame(
                        &commands,
                        SIM_TICK_MS,
                        TickLane::Ordinary,
                        &mut FrameEffects::default(),
                    )
                    .expect("seat frame");
                if let Some(log) = log.as_mut() {
                    log.record_frame(&mut output);
                }
                hashes.push(output.tick.state_hash);
            }
            if let Some(log) = log.as_mut() {
                log.finish(scene.sim());
            }
            (hashes, log.map(|log| (log, retail)))
        }

        let (direct, _) = run(false, false);
        if direct.is_empty() {
            return;
        }
        let (recorded, recording) = run(true, true);
        assert_eq!(direct, recorded, "swapped staging reaches identical hashes");

        let map = "XMP29U2.MAP";
        let (log, retail) = recording.expect("the recording run");
        let verification = ReplayRunner::verify(&retail, &log, Some(map)).expect("replay verifies");
        assert_eq!(verification.checked_hashes, recorded.len());
        let exchanged = ReplayRunner::verify_through_exchange(&retail, &log, Some(map))
            .expect("replay verifies through the exchange");
        assert_eq!(exchanged.checked_hashes, verification.checked_hashes);
        assert_eq!(exchanged.final_state_hash, verification.final_state_hash);
        assert_eq!(
            Some(verification.final_state_hash),
            recorded.last().copied().flatten()
        );
    }

    /// A launch with no human row records a replay, and that replay
    /// verifies: the E8 row's blueprint admits a match with no local player
    /// (RFC 0002 section 4), and its commands run through the exchange's
    /// frames.
    #[test]
    fn a_no_participant_lockstep_replay_captures_and_verifies() {
        let map = "XMP29U2.MAP";
        let session = {
            let mut session = battle_session(
                map,
                &[
                    (LaunchCountry::Russia, AiDifficulty::Easy),
                    (LaunchCountry::America, AiDifficulty::Easy),
                ],
            );
            session.humans.clear();
            session.local_player_index = 0;
            for (index, opponent) in session.opponents.iter_mut().enumerate() {
                opponent.raw_slot_index = index as u8;
            }
            session
        };
        let Some((mut scene, _descriptor, retail)) = load_lan(session.clone(), map) else {
            return;
        };
        assert_eq!(scene.sim().session().current_house(), None);
        let mut log = ReplayLog::new(ReplayHeader::for_match(
            scene.sim(),
            &scene.runtime.resources.rules,
            crate::util::fixed_math::RA2_LOGIC_FRAMES_PER_SECOND,
        ));
        log.startup = Some(Box::new(
            ReplayStartup::capture(
                &scene.runtime,
                ReplayLaunchInput::Slots(&session),
                &scene.source,
                scene.map.ini.content_hash(),
                SIM_TICK_MS,
                ReplayStartOptions::default(),
            )
            .expect("a launch with no local player captures a replay startup"),
        ));
        let mut exchange = SeatExchange::new(NetworkSendPolicy::EveryFrame, MAX_AHEAD);
        let mut hashes = Vec::new();
        for _ in 0..24 {
            let mut output = advance(&mut scene, &mut exchange);
            log.record_frame(&mut output);
            hashes.push(output.tick.state_hash);
        }
        log.finish(scene.sim());
        let verification = ReplayRunner::verify(&retail, &log, Some(map)).expect("replay verifies");
        assert_eq!(verification.checked_hashes, hashes.len());
        assert_eq!(
            Some(verification.final_state_hash),
            hashes.last().copied().flatten()
        );

        // An offline launch with no human row is still refused: the
        // Skirmish rules' local player indexes its human rows, so only a
        // lockstep launch has no local player.
        let offline = battle_session(map, &[(LaunchCountry::Russia, AiDifficulty::Easy)]);
        let Some((offline_scene, _retail)) = load_skirmish(offline.clone(), map) else {
            return;
        };
        let mut cleared = offline;
        cleared.humans.clear();
        cleared.local_player_index = 0;
        assert!(
            ReplayStartup::capture(
                &offline_scene.runtime,
                ReplayLaunchInput::Slots(&cleared),
                &offline_scene.source,
                offline_scene.map.ini.content_hash(),
                SIM_TICK_MS,
                ReplayStartOptions::default(),
            )
            .is_err(),
            "an offline replay launch with no human row is refused"
        );
    }

    /// A launch with no human row is admitted as a lockstep match with no
    /// local player, and a LAN seat's results are per House: a defeated seat
    /// reports its loss and the others keep playing.
    #[test]
    fn lan_launch_without_a_human_row_and_per_house_results() {
        let Some((mut scene, _descriptor, _retail)) = load_lan(
            {
                let mut session = battle_session(
                    "XMP29U2.MAP",
                    &[
                        (LaunchCountry::Russia, AiDifficulty::Easy),
                        (LaunchCountry::America, AiDifficulty::Easy),
                    ],
                );
                session.humans.clear();
                session.local_player_index = 0;
                for (index, opponent) in session.opponents.iter_mut().enumerate() {
                    opponent.raw_slot_index = index as u8;
                }
                session
            },
            "XMP29U2.MAP",
        ) else {
            return;
        };
        assert_eq!(
            scene.sim().session().execution_topology(),
            crate::sim::scenario_session::ExecutionTopology::LockstepNetwork
        );
        assert_eq!(scene.sim().session().current_house(), None);
        assert!(crate::sim::world::network_ai_alone(
            scene.sim().session(),
            scene.sim().houses()
        ));
        let mut exchange = SeatExchange::new(NetworkSendPolicy::EveryFrame, MAX_AHEAD);
        for frame in 1..=20 {
            let output = advance(&mut scene, &mut exchange);
            assert_eq!(output.tick.tick, frame);
            assert!(output.tick.frame_committed);
            assert!(
                output.multiplayer_checksum.is_some(),
                "the no-participant lockstep frame stores its checksum"
            );
        }

        // Results per House on a two-human LAN match.
        let map = "XMP29U2.MAP";
        let Some((mut scene, _descriptor, _retail)) = load_lan(two_human_lan(map), map) else {
            return;
        };
        let mut exchange = SeatExchange::new(NetworkSendPolicy::EveryFrame, MAX_AHEAD);
        advance(&mut scene, &mut exchange);
        let sim = &mut scene.runtime.simulation;
        let host = sim.interner().get("Host").expect("host house");
        let guest = sim.interner().get("Guest").expect("guest house");
        sim.houses_mut_for_test()
            .get_mut(&guest)
            .unwrap()
            .tracking_mut_for_test()
            .set_for_test(0, &[], (0, 0, 0), &[]);
        sim.check_defeat(Some(&scene.runtime.resources.rules), None);
        assert!(scene.sim().houses()[&guest].is_defeated());
        // A defeat inside a running match marks the House defeated; the
        // Win/Lose result flags are written when the match is decided
        // (`MPlayer_Defeated4FC3DE..6B7`), so the others keep playing.
        assert!(!scene.sim().houses()[&guest].has_lost());
        assert!(!scene.sim().houses()[&guest].has_won());
        assert!(!scene.sim().houses()[&host].is_defeated());
        assert!(!scene.sim().houses()[&host].has_lost());
        assert_eq!(
            scene.sim().network_match_winners(),
            None,
            "the match goes on"
        );

        for _ in 0..3 {
            advance(&mut scene, &mut exchange);
        }
        assert_eq!(scene.sim().network_match_winners(), None);

        scene
            .runtime
            .simulation
            .houses_mut_for_test()
            .get_mut(&host)
            .unwrap()
            .tracking_mut_for_test()
            .set_for_test(0, &[], (0, 0, 0), &[]);
        scene
            .runtime
            .simulation
            .check_defeat(Some(&scene.runtime.resources.rules), None);
        assert!(scene.sim().houses()[&host].has_lost());
        assert_eq!(
            scene.sim().network_match_winners(),
            Some(Vec::new()),
            "both seats lost and the computer stands"
        );
    }
}
