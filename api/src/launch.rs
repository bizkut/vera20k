//! From a `RequestCreateGame` to the launch the game's own setup screen
//! would hand the loader: the same rows (`SkirmishLaunchSession`), the same
//! mode row, the same options, and "Random" resolved by the setup screen's
//! own rule.

use std::convert::Infallible;
use std::num::NonZeroU32;
use std::time::Duration;

use vera20k_core::net::lockstep::NetworkSendPolicy;
use vera20k_core::rules::skirmish_colors::SkirmishColorMode;
use vera20k_core::sim::game_options::is_selectable_game_speed;
use vera20k_core::sim::rng::SimRng;
use vera20k_core::skirmish_launch::{
    AiDifficulty, BATTLE_MODE_ID, HOUSE_COLOR_COUNT, LaunchCountry, LaunchHumanRole,
    LaunchStartPosition, LaunchTeam, ShellRandomAssignmentState, SkirmishAiSlot, SkirmishHumanSlot,
    SkirmishLaunchMode, SkirmishLaunchOptions, SkirmishLaunchSession, SkirmishLocalSlot,
};
use vera20k_core::skirmish_modes::SkirmishGameMode;

use crate::proto::response_create_game::Error;
use crate::proto::{Difficulty, GameOptions, PlayerSetup, PlayerType, RequestCreateGame, Topology};
use crate::session::MAX_ACTION_DELAY_FRAMES;

/// A lockstep match's timing (RFC 0002 section 5): MaxAhead, and how often a
/// seat's commands are transferred.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LockstepTiming {
    pub max_ahead_frames: u32,
    pub policy: NetworkSendPolicy,
}

/// The topology a request asks for: its own, or the one its rows imply
/// (one participant: the Skirmish rules; several or none: the network rules).
pub(crate) fn request_topology(request: &RequestCreateGame) -> Result<Topology, Refusal> {
    let participants = request
        .player_setup
        .iter()
        .filter(|row| row.r#type() == PlayerType::Participant)
        .count();
    match request.topology {
        // UNSPECIFIED: one participant is a Skirmish, several or none are a
        // network match.
        0 if participants != 1 => Ok(Topology::Lockstep),
        0 => Ok(Topology::Offline),
        1 => Ok(Topology::Offline),
        2 => Ok(Topology::Lockstep),
        other => refuse(
            Error::InvalidOptions,
            format!("topology {other} is not one this version runs"),
        ),
    }
}

/// The timing a lockstep match plays with. `action_delay_frames` is MaxAhead
/// when it is given (a seat's order executes that many frames after the
/// transfer that carries it, RFC 0002 section 5); otherwise the request's
/// `lockstep_timing`, or the LAN minimum of 10 frames.
pub(crate) fn lockstep_timing(request: &RequestCreateGame) -> Result<LockstepTiming, Refusal> {
    let asked = request.lockstep_timing.as_ref();
    let max_ahead_frames = if request.action_delay_frames != 0 {
        request.action_delay_frames
    } else {
        asked.map_or(10, |timing| {
            if timing.max_ahead_frames == 0 {
                10
            } else {
                timing.max_ahead_frames
            }
        })
    };
    if max_ahead_frames > MAX_ACTION_DELAY_FRAMES {
        return refuse(
            Error::InvalidOptions,
            format!("lockstep_timing.max_ahead_frames is at most {MAX_ACTION_DELAY_FRAMES}"),
        );
    }
    let policy = match asked.and_then(|timing| timing.send_rate) {
        None => NetworkSendPolicy::EveryFrame,
        Some(0) => {
            return refuse(
                Error::InvalidOptions,
                "lockstep_timing.send_rate is at least 1",
            );
        }
        Some(rate) => NetworkSendPolicy::FrameSendRate2 {
            frame_send_rate: NonZeroU32::new(rate).expect("checked above"),
        },
    };
    Ok(LockstepTiming {
        max_ahead_frames,
        policy,
    })
}

/// The time a seat that owes a step may take before it is detached.
/// `None`: no timeout.
pub(crate) fn seat_timeout(request: &RequestCreateGame) -> Option<Duration> {
    let millis = request.seat_timeout_ms.unwrap_or(30_000);
    (millis != 0).then(|| Duration::from_millis(u64::from(millis)))
}

/// The setup screen's team choices, A to D.
const TEAM_COUNT: u32 = 4;
/// The highest tech level the rules give a type (`TechLevel=`), and the
/// setup option's top.
const MAX_TECH_LEVEL: i32 = 10;
/// Mixed into the match seed for the stream that resolves "Random" rows.
/// The setup screen draws these from the process's frontend stream, never
/// from the gameplay stream the match seed starts
/// (`SkirmishLaunchSession::resolve_shell_random_assignments`); a stream of
/// its own keeps the same separation, and keeps the draws a function of the
/// seed.
const SHELL_STREAM_SALT: u64 = 0x5645_5241_4150_4931;

/// A refused setup: the error the response names and the sentence that says
/// which value was wrong.
pub(crate) type Refusal = (Error, String);

fn refuse<T>(error: Error, details: impl Into<String>) -> Result<T, Refusal> {
    Err((error, details.into()))
}

/// The mode row for `request.game_mode` out of the game's own mode list.
pub(crate) fn launch_mode(
    request: &RequestCreateGame,
    modes: &[SkirmishGameMode],
) -> Result<SkirmishLaunchMode, Refusal> {
    let id = request.game_mode.unwrap_or(BATTLE_MODE_ID);
    let Some(mode) = vera20k_core::skirmish_modes::mode_by_id(modes, id) else {
        return refuse(
            Error::InvalidGameMode,
            format!("the game's mode list has no mode {id}"),
        );
    };
    let policy = mode.class.policy();
    if !policy.lists_in_skirmish {
        return refuse(
            Error::InvalidGameMode,
            format!("mode {id} is not one the Skirmish screen offers"),
        );
    }
    Ok(SkirmishLaunchMode::from_game_mode(mode))
}

/// The options a request asks for, on top of the game's defaults.
pub(crate) fn launch_options(
    options: Option<&GameOptions>,
) -> Result<SkirmishLaunchOptions, Refusal> {
    let mut launch = SkirmishLaunchOptions::default();
    let Some(options) = options else {
        return Ok(launch);
    };
    if let Some(credits) = options.starting_credits {
        if credits < 0 {
            return refuse(Error::InvalidOptions, "starting_credits is negative");
        }
        launch.starting_credits = credits;
    }
    if let Some(count) = options.unit_count {
        if count < 0 {
            return refuse(Error::InvalidOptions, "unit_count is negative");
        }
        launch.unit_count = count;
    }
    if let Some(level) = options.tech_level {
        if !(1..=MAX_TECH_LEVEL).contains(&level) {
            return refuse(
                Error::InvalidOptions,
                format!("tech_level {level} is outside 1 to {MAX_TECH_LEVEL}"),
            );
        }
        launch.tech_level = level;
    }
    if let Some(speed) = options.game_speed {
        if !u8::try_from(speed).is_ok_and(is_selectable_game_speed) {
            return refuse(
                Error::InvalidOptions,
                format!("game_speed {speed} is not a speed the game offers"),
            );
        }
        launch.game_speed = speed;
    }
    let switches: [(Option<bool>, &mut bool); 13] = [
        (options.short_game, &mut launch.short_game),
        (options.bases, &mut launch.bases),
        (options.bridges_destroyable, &mut launch.bridges_destroyable),
        (options.super_weapons, &mut launch.super_weapons),
        (options.build_off_ally, &mut launch.build_off_ally),
        (options.crates, &mut launch.crates),
        (options.mcv_redeploy, &mut launch.mcv_redeploy),
        (options.fog_of_war, &mut launch.fog_of_war),
        (options.shroud, &mut launch.shroud),
        (options.tiberium_grows, &mut launch.tiberium_grows),
        (options.multi_engineer, &mut launch.multi_engineer),
        (options.harvester_truce, &mut launch.harvester_truce),
        (options.ally_change_allowed, &mut launch.ally_change_allowed),
    ];
    for (asked, slot) in switches {
        if let Some(value) = asked {
            *slot = value;
        }
    }
    Ok(launch)
}

/// What one row asks for, checked against the setup screen's ranges.
struct Row {
    country: Option<LaunchCountry>,
    color: Option<u8>,
    start: LaunchStartPosition,
    team: LaunchTeam,
}

fn read_row(
    index: usize,
    row: &PlayerSetup,
    mode: &SkirmishLaunchMode,
    start_count: usize,
) -> Result<Row, Refusal> {
    let invalid = |details: String| refuse(Error::InvalidPlayerSetup, details);
    let country = match row.country {
        None => None,
        Some(country) if (country as usize) < LaunchCountry::ALL.len() => {
            Some(LaunchCountry::from_country_index(country))
        }
        Some(country) => {
            return invalid(format!(
                "player_setup[{index}]: country {country} is outside 0 to {}",
                LaunchCountry::ALL.len() - 1
            ));
        }
    };
    let color = match row.color {
        None => None,
        Some(color) if (color as usize) < HOUSE_COLOR_COUNT => Some(color as u8),
        Some(color) => {
            return invalid(format!(
                "player_setup[{index}]: color {color} is outside 0 to {}",
                HOUSE_COLOR_COUNT - 1
            ));
        }
    };
    let start = match row.start_position {
        None => LaunchStartPosition::Auto,
        Some(start) if (start as usize) < start_count => LaunchStartPosition::Position(start as u8),
        Some(start) => {
            return invalid(format!(
                "player_setup[{index}]: start_position {start} is not one of the map's \
                 {start_count} start positions"
            ));
        }
    };
    let team = match row.team {
        None if mode.must_ally => {
            return invalid(format!(
                "player_setup[{index}]: mode {} needs every player on a team",
                mode.id
            ));
        }
        None => LaunchTeam::None,
        Some(_) if !mode.allies_allowed => {
            return invalid(format!(
                "player_setup[{index}]: mode {} allows no teams",
                mode.id
            ));
        }
        Some(team) if team < TEAM_COUNT => LaunchTeam::Team(team as u8),
        Some(team) => {
            return invalid(format!(
                "player_setup[{index}]: team {team} is outside 0 to {}",
                TEAM_COUNT - 1
            ));
        }
    };
    Ok(Row {
        country,
        color,
        start,
        team,
    })
}

/// The participant rows' names, made distinct from each other and from the
/// names the loader gives the map's and the computers' houses
/// (`normalized_launch_slots` renames a colliding handle), so a seat finds
/// its house by name after the load.
fn participant_names(rows: &[PlayerSetup], computers: usize) -> Vec<String> {
    let mut taken: Vec<String> = ["Neutral", "Special"]
        .into_iter()
        .map(str::to_ascii_lowercase)
        .collect();
    taken.extend((1..=computers).map(|index| format!("computer{index}")));
    let mut names = Vec::new();
    for row in rows
        .iter()
        .filter(|row| row.r#type() == PlayerType::Participant)
    {
        let asked = row.name.trim();
        let mut candidate = if asked.is_empty() {
            "Player".to_owned()
        } else {
            asked.to_owned()
        };
        let mut suffix = 1;
        while taken.contains(&candidate.to_ascii_lowercase()) {
            suffix += 1;
            candidate = if suffix == 1 {
                "Player".to_owned()
            } else {
                format!("Player{suffix}")
            };
        }
        taken.push(candidate.to_ascii_lowercase());
        names.push(candidate);
    }
    names
}

/// Build the launch for `request` on a map with `start_count` start
/// positions, every "Random" row resolved from `seed`.
///
/// Topology OFFLINE runs the Skirmish rules: exactly one row is a
/// participant and the others are computers (RFC 0002 phase 1).
/// TOPOLOGY_LOCKSTEP runs the network rules: every participant row is a seat
/// and the computer rows play beside them; a launch with no participant is
/// the network rules' AI-only match (RFC 0002 section 4). Observer rows own
/// no house and never enter the launch; their gameplay fields are ignored.
/// The first participant is the launch's local player, whichever row it is.
pub(crate) fn launch_session(
    request: &RequestCreateGame,
    mode: SkirmishLaunchMode,
    map_name: &str,
    start_count: usize,
    seed: u32,
    topology: Topology,
) -> Result<SkirmishLaunchSession, Refusal> {
    let rows = &request.player_setup;
    if rows.is_empty() {
        return refuse(Error::MissingPlayerSetup, "player_setup is empty");
    }
    let mut participants = 0usize;
    let mut computers = 0usize;
    for (index, row) in rows.iter().enumerate() {
        match row.r#type() {
            PlayerType::Participant => participants += 1,
            PlayerType::Computer => computers += 1,
            PlayerType::Observer => {}
            PlayerType::Unspecified | PlayerType::MapHouse => {
                return refuse(
                    Error::InvalidPlayerSetup,
                    format!(
                        "player_setup[{index}]: type must be participant, computer or observer"
                    ),
                );
            }
        }
    }
    match topology {
        Topology::Offline if participants != 1 => {
            return refuse(
                Error::UnsupportedPlayerSetup,
                format!(
                    "{participants} participants: the Skirmish rules run one; ask for \
                     TOPOLOGY_LOCKSTEP"
                ),
            );
        }
        Topology::Lockstep if participants == 0 && computers == 0 => {
            return refuse(
                Error::InvalidPlayerSetup,
                "a lockstep match needs a participant or a computer that plays",
            );
        }
        _ => {}
    }
    if topology == Topology::Offline && computers == 0 {
        return refuse(
            Error::InvalidPlayerSetup,
            "a Skirmish needs at least one computer",
        );
    }
    // Observers own no house and claim no start.
    let seating = participants + computers;
    if seating > start_count {
        return refuse(
            Error::InvalidPlayerSetup,
            format!("{seating} players on a map with {start_count} start positions"),
        );
    }
    let participant_count = participants;
    if participant_count > u8::MAX as usize {
        return refuse(
            Error::InvalidPlayerSetup,
            format!("{participant_count} participants do not fit the setup screen"),
        );
    }
    let names = participant_names(rows, computers);

    let mut humans = Vec::with_capacity(participants);
    let mut opponents = Vec::with_capacity(computers);
    let mut colors = Vec::new();
    let mut starts = Vec::new();
    let mut teams = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        // An observer's fields describe no house: what it asks for is not
        // checked and not drawn.
        if row.r#type() == PlayerType::Observer {
            continue;
        }
        let read = read_row(index, row, &mode, start_count)?;
        if let Some(color) = read.color {
            if colors.contains(&color) {
                return refuse(
                    Error::InvalidPlayerSetup,
                    format!("player_setup[{index}]: color {color} is taken by an earlier row"),
                );
            }
            colors.push(color);
        }
        if let LaunchStartPosition::Position(start) = read.start {
            if starts.contains(&start) {
                return refuse(
                    Error::InvalidPlayerSetup,
                    format!(
                        "player_setup[{index}]: start_position {start} is taken by an earlier row"
                    ),
                );
            }
            starts.push(start);
        }
        teams.push(read.team);
        // A placeholder stands where a draw will land, as on the setup screen.
        let country = read.country.unwrap_or(LaunchCountry::America);
        let color_index = read.color.unwrap_or(0);
        if row.r#type() == PlayerType::Participant {
            let human_index = humans.len();
            humans.push(SkirmishHumanSlot {
                raw_slot_index: Some(human_index as u8),
                name: names[human_index].clone(),
                slot: SkirmishLocalSlot {
                    country,
                    country_random: read.country.is_none(),
                    color_index,
                    color_random: read.color.is_none(),
                    start_position: read.start,
                    team: read.team,
                },
                role: LaunchHumanRole::from_observer(false),
            });
        } else {
            opponents.push(SkirmishAiSlot {
                // The setup screen's rows: the participants first, then the
                // computers.
                raw_slot_index: (participant_count + opponents.len()) as u8,
                country,
                country_random: read.country.is_none(),
                color_index,
                color_random: read.color.is_none(),
                start_position: read.start,
                team: read.team,
                difficulty: match row.difficulty() {
                    Difficulty::Easy => AiDifficulty::Easy,
                    Difficulty::Unspecified | Difficulty::Normal => AiDifficulty::Normal,
                    Difficulty::Hard => AiDifficulty::Hard,
                },
            });
        }
    }
    // One team holding every player leaves nobody to play against; the setup
    // screen refuses it too (`LaunchValidationError::SameExplicitTeam`).
    if let Some(LaunchTeam::Team(team)) = teams.first().copied()
        && teams.iter().all(|other| *other == LaunchTeam::Team(team))
    {
        return refuse(
            Error::InvalidPlayerSetup,
            format!("every player is on team {team}"),
        );
    }

    let options = launch_options(request.options.as_ref())?;
    let session = SkirmishLaunchSession::from_rows(
        mode,
        Some(map_name.to_owned()),
        humans,
        0,
        opponents,
        options,
    );
    Ok(resolve_random_rows(&session, seed))
}

/// The setup screen's "Random" rule (`ProcessRandomAssignments @ 0x0069B8C0`,
/// ported as `ShellRandomAssignmentState`): humans then computers, country
/// before color, one inclusive `(0, 9)` draw for a country, colors redrawn
/// until free.
fn resolve_random_rows(session: &SkirmishLaunchSession, seed: u32) -> SkirmishLaunchSession {
    let mut rng = SimRng::new(u64::from(seed) ^ SHELL_STREAM_SALT);
    let mut draw_country = |_, rng: &mut SimRng| {
        Ok::<_, Infallible>(LaunchCountry::from_country_index(
            rng.next_range_u32_inclusive(0, LaunchCountry::ALL.len() as u32 - 1),
        ))
    };
    let mut assignments = ShellRandomAssignmentState::new(session, SkirmishColorMode::VANILLA);
    let Ok(()) = assignments.resolve_humans(&mut rng, &mut draw_country);
    let Ok(()) = assignments.resolve_ai(&mut rng, &mut draw_country);
    assignments.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{PlayerSetup, PlayerType, RequestCreateGame};

    fn row(kind: PlayerType) -> PlayerSetup {
        PlayerSetup {
            r#type: kind as i32,
            ..Default::default()
        }
    }

    fn battle() -> SkirmishLaunchMode {
        SkirmishLaunchMode::stock(BATTLE_MODE_ID).unwrap()
    }

    fn plan(rows: Vec<PlayerSetup>, seed: u32) -> Result<SkirmishLaunchSession, Refusal> {
        let request = RequestCreateGame {
            player_setup: rows,
            topology: Topology::Offline as i32,
            ..Default::default()
        };
        launch_session(&request, battle(), "map.map", 4, seed, Topology::Offline)
    }

    /// A lockstep setup seats every participant and puts the computers after
    /// them; the names a seat finds its house by are distinct.
    #[test]
    fn a_lockstep_setup_seats_every_participant_and_names_them_distinctly() {
        let named = |name: &str, kind: PlayerType| PlayerSetup {
            r#type: kind as i32,
            name: name.to_owned(),
            ..Default::default()
        };
        let request = RequestCreateGame {
            player_setup: vec![
                named("Host", PlayerType::Participant),
                named("host", PlayerType::Participant),
                named("Neutral", PlayerType::Participant),
                PlayerSetup {
                    r#type: PlayerType::Computer as i32,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let topology = request_topology(&request).unwrap();
        assert_eq!(topology, Topology::Lockstep);
        let session = launch_session(&request, battle(), "map.map", 4, 7, topology).unwrap();
        let names: Vec<_> = session
            .humans
            .iter()
            .map(|human| human.name.as_str())
            .collect();
        assert_eq!(names.len(), 3);
        let mut folded: Vec<_> = names.iter().map(|name| name.to_ascii_lowercase()).collect();
        folded.sort();
        folded.dedup();
        assert_eq!(folded.len(), 3, "{names:?}");
        assert!(
            !names
                .iter()
                .any(|name| name.eq_ignore_ascii_case("neutral"))
        );
        // Participants first, then the computers, in the shell's row order.
        assert_eq!(
            session
                .humans
                .iter()
                .map(|human| human.raw_slot_index)
                .collect::<Vec<_>>(),
            [Some(0), Some(1), Some(2)]
        );
        assert_eq!(session.opponents[0].raw_slot_index, 3);
    }

    #[test]
    fn observer_rows_own_no_house_and_an_ai_only_lockstep_setup_is_admitted() {
        // An observer row changes none of the game's rows: a Skirmish with
        // one participant and one computer still has those two houses.
        let with_observer = RequestCreateGame {
            player_setup: vec![
                row(PlayerType::Participant),
                row(PlayerType::Observer),
                row(PlayerType::Computer),
            ],
            ..Default::default()
        };
        let topology = request_topology(&with_observer).unwrap();
        assert_eq!(topology, Topology::Offline);
        let session = launch_session(&with_observer, battle(), "map.map", 4, 3, topology).unwrap();
        assert_eq!(session.humans.len(), 1);
        assert_eq!(session.opponents.len(), 1);
        // Two computers and nobody else is a lockstep match with no local
        // player (RFC 0002 section 4).
        let ai_only = RequestCreateGame {
            player_setup: vec![row(PlayerType::Computer), row(PlayerType::Observer)],
            ..Default::default()
        };
        let topology = request_topology(&ai_only).unwrap();
        assert_eq!(topology, Topology::Lockstep);
        let session = launch_session(&ai_only, battle(), "map.map", 4, 3, topology).unwrap();
        assert!(session.humans.is_empty());
        assert_eq!(session.opponents.len(), 1);
        assert_eq!(session.local_player_index, 0);
        // A lockstep match with nothing that plays is refused.
        let empty = RequestCreateGame {
            player_setup: vec![row(PlayerType::Observer)],
            topology: Topology::Lockstep as i32,
            ..Default::default()
        };
        assert_eq!(
            launch_session(&empty, battle(), "map.map", 4, 3, Topology::Lockstep)
                .unwrap_err()
                .0,
            Error::InvalidPlayerSetup
        );
    }

    #[test]
    fn lockstep_timing_takes_the_request_s_delay_and_send_policy() {
        let request = RequestCreateGame::default();
        assert_eq!(
            lockstep_timing(&request).unwrap(),
            LockstepTiming {
                max_ahead_frames: 10,
                policy: NetworkSendPolicy::EveryFrame,
            }
        );
        let mut request = RequestCreateGame {
            action_delay_frames: 12,
            lockstep_timing: Some(crate::proto::LockstepTiming {
                max_ahead_frames: 99,
                send_rate: Some(5),
                ..Default::default()
            }),
            ..Default::default()
        };
        let timing = lockstep_timing(&request).unwrap();
        assert_eq!(timing.max_ahead_frames, 12);
        assert_eq!(
            timing.policy,
            NetworkSendPolicy::FrameSendRate2 {
                frame_send_rate: std::num::NonZeroU32::new(5).unwrap()
            }
        );
        request.action_delay_frames = 0;
        request.lockstep_timing.as_mut().unwrap().max_ahead_frames = 0;
        assert_eq!(lockstep_timing(&request).unwrap().max_ahead_frames, 10);
        request.lockstep_timing.as_mut().unwrap().send_rate = Some(0);
        assert_eq!(
            lockstep_timing(&request).unwrap_err().0,
            Error::InvalidOptions
        );
    }

    #[test]
    fn random_rows_resolve_from_the_seed_alone() {
        let rows = || {
            vec![
                row(PlayerType::Participant),
                row(PlayerType::Computer),
                row(PlayerType::Computer),
            ]
        };
        let first = plan(rows(), 7).unwrap();
        assert_eq!(first, plan(rows(), 7).unwrap());
        // Nothing is left for the loader to refuse, and no two rows share a color.
        assert!(!first.local_slot().country_random && !first.local_slot().color_random);
        let mut colors = vec![first.local_slot().color_index];
        for opponent in &first.opponents {
            assert!(!opponent.country_random && !opponent.color_random);
            assert!(!colors.contains(&opponent.color_index));
            colors.push(opponent.color_index);
        }
        // Another seed is another draw: among 40 seeds the rows cannot all agree.
        assert!((0..40).any(|seed| plan(rows(), seed).unwrap() != first));
    }

    #[test]
    fn setups_the_skirmish_rules_cannot_run_are_refused_with_their_reason() {
        let two_seats = plan(
            vec![row(PlayerType::Participant), row(PlayerType::Participant)],
            1,
        );
        assert_eq!(two_seats.unwrap_err().0, Error::UnsupportedPlayerSetup);
        let alone = plan(vec![row(PlayerType::Participant)], 1);
        assert_eq!(alone.unwrap_err().0, Error::InvalidPlayerSetup);
        let mut off_map = row(PlayerType::Computer);
        off_map.start_position = Some(4);
        let refused = plan(vec![row(PlayerType::Participant), off_map], 1).unwrap_err();
        assert_eq!(refused.0, Error::InvalidPlayerSetup);
        assert!(refused.1.contains("player_setup[1]"), "{}", refused.1);
        assert_eq!(
            plan(Vec::new(), 1).unwrap_err().0,
            Error::MissingPlayerSetup
        );
    }

    #[test]
    fn options_outside_the_game_s_ranges_are_refused() {
        let speed = GameOptions {
            game_speed: Some(7),
            ..Default::default()
        };
        assert_eq!(
            launch_options(Some(&speed)).unwrap_err().0,
            Error::InvalidOptions
        );
        let asked = GameOptions {
            starting_credits: Some(12_345),
            crates: Some(false),
            ..Default::default()
        };
        let launch = launch_options(Some(&asked)).unwrap();
        assert_eq!(launch.starting_credits, 12_345);
        assert!(!launch.crates);
        // What the request leaves out stays the game's default.
        assert_eq!(
            launch.unit_count,
            SkirmishLaunchOptions::default().unit_count
        );
    }
}
