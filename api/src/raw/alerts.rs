//! The announcements a seat hears and the radar events it sees (RFC 0002
//! section 7, "Alerts").
//!
//! Every line is filtered by the core per-viewer filter
//! ([`vera20k_core::sim::announcements`], E6), which the windowed client's
//! `sound_dispatch` also calls, so the API reports exactly the lines that
//! player's own game would play. The line-selection tables (superweapon
//! ready/detected/activated, capture and infiltration families, the outcome
//! line) live there too; this module only turns the frame's facts into
//! messages.
//!
//! A radar event is reported as one alert with its cell where the client
//! would be offered it. `CreateRadarEvent @ 0x0065FA70` also dedupes against
//! the client's live event array, a presentation state the server does not
//! hold: a repeat inside the type's dedupe distance is reported here and
//! would not be drawn by the client (residual in RFC 0002 section 7).

use vera20k_core::headless_scenario::HeadlessScenario;
use vera20k_core::rules::ruleset::RuleSet;
use vera20k_core::sim::announcements::{
    self, EVA_PLAYER_DEFEATED, EVA_REPAIRING, EVA_STRUCTURE_SOLD, EVA_TECH_BUILDING_LOST,
    SuperWeaponEvaStage, Viewer, ViewerTest, capture_eva_events, infiltration_eva_events,
    resolved_superweapon_eva, super_weapon_detected_event, super_weapon_ready_event,
    superweapon_launch_cue,
};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::radar::{RadarEventRequest, RadarEventType};
use vera20k_core::sim::seat_beacons::{PlacementFeedback, radar_cell};
use vera20k_core::sim::seat_radar::events::RadarEvents;
use vera20k_core::sim::seat_radar::geometry::NativeRadarSurfaceGeometry;
use vera20k_core::sim::trigger_runtime::TriggerEffect;
use vera20k_core::sim::world::{SimFrameOutput, SimSoundEvent, Simulation};

use crate::proto;

/// This frame's announcements for `seat` and the radar events it sees,
/// oldest fact first, numbered by [`super::reports`].
pub(crate) fn frame_alerts(
    scenario: &HeadlessScenario,
    seat: u32,
    output: &SimFrameOutput,
    game_loop: u64,
    radar: &mut RadarEvents,
    radar_geometry: &mut RadarGeometryCache,
) -> Vec<proto::Alert> {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let mut frame = FrameAlerts {
        sim,
        rules,
        viewer: Viewer::new(
            sim.client_world(),
            sim.houses().order().get(seat as usize).copied(),
        ),
        game_loop,
        ares: rules.ares_form(),
        radar,
        radar_geometry,
        alerts: Vec::new(),
    };
    for event in &output.sound_events {
        frame.sound_event(event);
    }
    // A trigger's text goes to every client; the simulation owns the label.
    for effect in &output.trigger_effects {
        if let TriggerEffect::LocalizedMessage { csf_label } = effect {
            frame.push(
                proto::AlertKind::TriggerText,
                "",
                None,
                None,
                None,
                csf_label,
            );
        }
    }
    frame.alerts
}

/// One seat's generated radar surface, rebuilt only when the playfield
/// authority revision moves. The surface is map-level, so every seat of a
/// match reads the same geometry; the cache is per seat only because the
/// alerts owner is (RFC 0002 section 10).
#[derive(Default, Clone)]
pub(crate) struct RadarGeometryCache {
    revision: Option<u64>,
    geometry: Option<NativeRadarSurfaceGeometry>,
}

impl RadarGeometryCache {
    pub(crate) fn geometry(&mut self, sim: &Simulation) -> Option<NativeRadarSurfaceGeometry> {
        let revision = sim.playfield_revision();
        if self.revision != Some(revision) {
            self.revision = Some(revision);
            self.geometry = sim.resolved_terrain().zip(sim.playfield_bounds()).and_then(
                |(terrain, bounds)| NativeRadarSurfaceGeometry::from_playfield(terrain, bounds),
            );
        }
        self.geometry
    }
}

struct FrameAlerts<'a> {
    sim: &'a Simulation,
    rules: &'a RuleSet,
    viewer: Viewer<'a>,
    game_loop: u64,
    ares: bool,
    radar: &'a mut RadarEvents,
    radar_geometry: &'a mut RadarGeometryCache,
    alerts: Vec<proto::Alert>,
}

impl FrameAlerts<'_> {
    fn push(
        &mut self,
        kind: proto::AlertKind,
        eva: &str,
        cell: Option<(u16, u16)>,
        unit_type: Option<InternedId>,
        player_id: Option<InternedId>,
        text: &str,
    ) {
        let unit_type = unit_type
            .and_then(|id| self.sim.interner().try_resolve(id))
            .unwrap_or_default()
            .to_owned();
        let player_id = player_id
            .and_then(|id| self.sim.houses().index_of(id))
            .and_then(|index| u32::try_from(index).ok());
        self.alerts.push(proto::Alert {
            sequence: 0,
            game_loop: self.game_loop,
            kind: kind as i32,
            cell: cell.map(|(x, y)| proto::CellPoint {
                x: u32::from(x),
                y: u32::from(y),
            }),
            unit_type,
            player_id,
            text: text.to_owned(),
            eva: eva.to_owned(),
        });
    }

    /// The listening client exists and is not defeated: the gate every
    /// `VoxClass::PlayEVA` launch line reads from `[0x00A8B538]`.
    fn hears_launch_lines(&self) -> bool {
        self.viewer.house().is_some() && !self.viewer.is_defeated()
    }

    /// `CreateRadarEvent @ 0x0065FA70` for this seat: the per-seat live array
    /// admits (or dedupes) the request exactly as the player's own client
    /// does.
    fn admit(&mut self, request: &RadarEventRequest) -> bool {
        let geometry = self.radar_geometry.geometry(self.sim).map(|surface| {
            (
                surface.cell_to_surface_pixel((request.rx, request.ry)),
                surface.generated_size(),
            )
        });
        self.radar
            .admit(*request, self.game_loop, geometry, &self.rules.radar_event_config)
    }

    fn sound_event(&mut self, event: &SimSoundEvent) {
        match event {
            SimSoundEvent::BuildingComplete { owner, type_id } => {
                // `StripClass::AI 0x006A8E2F`: the local player's production.
                if self.viewer.receives(*owner, ViewerTest::PlayerPointer) {
                    self.push(
                        proto::AlertKind::ConstructionComplete,
                        "EVA_ConstructionComplete",
                        None,
                        Some(*type_id),
                        Some(*owner),
                        "",
                    );
                }
            }
            SimSoundEvent::UnitComplete {
                owner,
                radar,
                type_id,
            } => {
                // `HouseClass::Place_Production 0x004FB5C6..0x004FB644`: the
                // type-6 radar accept gates the line.
                if self.viewer.receives(*owner, ViewerTest::HumanPlayer) && self.admit(radar) {
                    self.push(
                        proto::AlertKind::UnitReady,
                        "EVA_UnitReady",
                        Some(cell_of(radar)),
                        Some(*type_id),
                        Some(*owner),
                        "",
                    );
                }
            }
            SimSoundEvent::UnderAttack {
                owner,
                miner,
                radar,
                ..
            } => {
                // `HouseClass::NotifyUnderAttack 0x004F94FB/0x004F95B3`: the
                // radar accept is native's only rate limit.
                if self.viewer.receives(*owner, ViewerTest::PlayerPointer) && self.admit(radar) {
                    let (kind, eva) = if *miner {
                        (
                            proto::AlertKind::HarvesterUnderAttack,
                            "EVA_OreMinerUnderAttack",
                        )
                    } else {
                        (
                            proto::AlertKind::BaseUnderAttack,
                            "EVA_OurBaseIsUnderAttack",
                        )
                    };
                    self.push(kind, eva, Some(cell_of(radar)), None, Some(*owner), "");
                }
            }
            SimSoundEvent::AllyUnderAttack { owner, radar } => {
                // `NotifyUnderAttack 0x004F95A0..0x004F95CF`: the type-16
                // radar accept, then the ally line.
                if self.viewer.receives(*owner, ViewerTest::PlayerPointer) && self.admit(radar) {
                    self.push(
                        proto::AlertKind::AllyUnderAttack,
                        "EVA_OurAllyIsUnderAttack",
                        Some(cell_of(radar)),
                        None,
                        Some(*owner),
                        "",
                    );
                }
            }
            SimSoundEvent::UnitLost {
                owner,
                radar,
                type_id,
                ares,
            } => {
                // `TechnoClass::Death_Announcement 0x004D98CA..0x004D9911`.
                if !self.viewer.receives(*owner, ViewerTest::HumanPlayer) {
                    return;
                }
                match ares {
                    // The stock line waits on the type-7 radar accept; Ares
                    // plays the type's own line whatever the event answers.
                    None if !self.admit(radar) => return,
                    Some(ares) if ares.radar_event => {
                        let _ = self.admit(radar);
                    }
                    _ => {}
                }
                {
                    let eva = match ares {
                        // Ares FootClass_Destroyed/BuildingClass_Destroyed_UnitLost
                        // speak the type's own line.
                        Some(ares) => self
                            .sim
                            .interner()
                            .try_resolve(ares.eva)
                            .unwrap_or_default()
                            .to_owned(),
                        None => "EVA_UnitLost".to_owned(),
                    };
                    self.push(
                        proto::AlertKind::UnitLost,
                        &eva,
                        Some(cell_of(radar)),
                        Some(*type_id),
                        Some(*owner),
                        "",
                    );
                }
            }
            SimSoundEvent::UnitPromoted {
                owner,
                type_id,
                eva,
                ..
            } => {
                // `TechnoClass::AI_Update 0x006FA054..0x006FA145`.
                if !self.viewer.receives(*owner, ViewerTest::HumanPlayer) {
                    return;
                }
                let line = if self.ares {
                    // Ares queues the type's `EVA.*Promoted`; a -1 index is
                    // silent.
                    eva.and_then(|id| self.sim.interner().try_resolve(id))
                        .map(str::to_owned)
                } else {
                    Some("EVA_UnitPromoted".to_owned())
                };
                if let Some(line) = line {
                    self.push(
                        proto::AlertKind::Promoted,
                        &line,
                        None,
                        Some(*type_id),
                        Some(*owner),
                        "",
                    );
                }
            }
            SimSoundEvent::HouseEva { owner, event } => {
                // `HouseClass::Update 0x004F8BA0/0x004F8D14` and the other
                // one-house lines: `PlayEVA(name, -1)` for the player's house.
                if !self.viewer.receives(*owner, ViewerTest::PlayerPointer) {
                    return;
                }
                let kind = match *event {
                    "EVA_InsufficientFunds" => proto::AlertKind::InsufficientFunds,
                    "EVA_LowPower" => proto::AlertKind::LowPower,
                    _ => proto::AlertKind::Other,
                };
                self.push(kind, event, None, None, Some(*owner), "");
            }
            SimSoundEvent::CannotDeployHere { owner } => {
                // `UnitClass::Deploy 0x0073950A`, for the local player's unit.
                if self.viewer.receives(*owner, ViewerTest::PlayerPointer) {
                    self.push(
                        proto::AlertKind::CannotDeployHere,
                        "EVA_CannotDeployHere",
                        None,
                        None,
                        Some(*owner),
                        "",
                    );
                }
            }
            SimSoundEvent::StructureGarrisoned { owner, type_id } => {
                // `BuildingClass::AddGarrisonOccupant 0x005229C1`.
                if self.viewer.receives(*owner, ViewerTest::HumanPlayer) {
                    self.push(
                        proto::AlertKind::Other,
                        "EVA_StructureGarrisoned",
                        None,
                        Some(*type_id),
                        Some(*owner),
                        "",
                    );
                }
            }
            SimSoundEvent::StructureAbandoned {
                owner,
                radar,
                type_id,
            } => {
                // `CheckAutoSellOrCivilian 0x004582D8`; the producer already
                // applied `House50B6F0` and the EVA waits on radar admission.
                if self.viewer.receives(*owner, ViewerTest::HumanPlayer) && self.admit(radar) {
                    self.push(
                        proto::AlertKind::Other,
                        "EVA_StructureAbandoned",
                        Some(cell_of(radar)),
                        Some(*type_id),
                        Some(*owner),
                        "",
                    );
                }
            }
            SimSoundEvent::BridgeRepaired { world, radar } => {
                // `InfantryClass::PerCellProcess 0x00519BC9`: the hut's owner
                // hears the line once the type-14 radar event is admitted.
                let Some(radar) = radar else {
                    return;
                };
                // The client admits the event on every process, but only the
                // hut owner's line is reported.
                let accepted = self.admit(radar);
                if accepted
                    && radar
                        .house
                        .is_some_and(|house| Some(house) == self.viewer.house())
                {
                    let (rx, ry, _, _, _) = world.to_cell_sub_z();
                    self.push(
                        proto::AlertKind::Other,
                        "EVA_BridgeRepaired",
                        Some((rx, ry)),
                        None,
                        radar.house,
                        "",
                    );
                }
            }
            SimSoundEvent::UnitRepaired {
                owner,
                owner_admitted,
                radar,
            } => {
                // `BuildingClass::MissionRepairAndProduce` depot/hospital
                // `0x0044BDC5`/`0x0044B973`: the hospital already applied
                // `House50B6F0`, the depot leaves the `PlayerPtr` test here.
                let admitted = if *owner_admitted {
                    self.viewer.receives(*owner, ViewerTest::HumanPlayer)
                } else {
                    self.viewer.receives(*owner, ViewerTest::PlayerPointer)
                };
                if admitted && self.admit(radar) {
                    self.push(
                        proto::AlertKind::Other,
                        "EVA_UnitRepaired",
                        Some(cell_of(radar)),
                        None,
                        Some(*owner),
                        "",
                    );
                }
            }
            SimSoundEvent::Repairing { owner, type_id } => {
                // `BuildingClass::ToggleRepair 0x004470B7` and the depot's
                // `MissionRepair` service start `0x0044C507`.
                if self.viewer.receives(*owner, ViewerTest::PlayerPointer) {
                    self.push(
                        proto::AlertKind::Repairing,
                        EVA_REPAIRING,
                        None,
                        Some(*type_id),
                        Some(*owner),
                        "",
                    );
                }
            }
            SimSoundEvent::StructureSold { owner, type_id } => {
                // `BuildingClass::Mission_Selling 0x00449CE5` and `0x0044AB36`.
                if self.viewer.receives(*owner, ViewerTest::PlayerPointer) {
                    self.push(
                        proto::AlertKind::StructureSold,
                        EVA_STRUCTURE_SOLD,
                        None,
                        Some(*type_id),
                        Some(*owner),
                        "",
                    );
                }
            }
            SimSoundEvent::BuildingCaptured {
                old_owner,
                new_owner,
                tech_building,
                radar,
                capture_eva_event,
                ares_tech,
            } => {
                // `BuildingClass::ChangeOwner 0x004483C0..0x0044848F`.
                let local_is_old = self.viewer.receives(*old_owner, ViewerTest::HumanPlayer);
                let local_is_new = self.viewer.receives(*new_owner, ViewerTest::HumanPlayer);
                let radar_accepted = (local_is_old || local_is_new)
                    && radar.as_ref().is_some_and(|radar| self.admit(radar));
                let cell = radar.as_ref().map(cell_of);
                // Ares 3.0 hook 0x0044840B plays the type's `LostEvaEvent`.
                let tech_lost = if self.ares {
                    ares_tech
                        .lost_eva_event
                        .and_then(|id| self.sim.interner().try_resolve(id))
                        .map(str::to_owned)
                } else {
                    Some(EVA_TECH_BUILDING_LOST.to_owned())
                };
                if *tech_building {
                    if local_is_old {
                        for line in capture_eva_events(
                            true,
                            radar_accepted,
                            None,
                            tech_lost.as_deref(),
                            true,
                            false,
                        ) {
                            self.push(
                                proto::AlertKind::TechBuildingLost,
                                &line,
                                cell,
                                None,
                                Some(*old_owner),
                                "",
                            );
                        }
                    }
                    if local_is_new {
                        let capture =
                            capture_eva_event.and_then(|id| self.sim.interner().try_resolve(id));
                        for line in
                            capture_eva_events(true, radar_accepted, capture, None, false, true)
                        {
                            self.push(
                                proto::AlertKind::BuildingCaptured,
                                &line,
                                cell,
                                None,
                                Some(*new_owner),
                                "",
                            );
                        }
                    }
                } else if local_is_old || local_is_new {
                    // Type 10's radar event has no uniqueness dedupe on stock
                    // data, so the accept is the only gate.
                    for line in capture_eva_events(
                        false,
                        radar_accepted,
                        None,
                        None,
                        local_is_old,
                        local_is_new,
                    ) {
                        self.push(
                            proto::AlertKind::BuildingCaptured,
                            &line,
                            cell,
                            None,
                            Some(*new_owner),
                            "",
                        );
                    }
                }
            }
            SimSoundEvent::BuildingInfiltrated {
                owner,
                infiltrator,
                effect,
                radar,
            } => {
                // `BuildingClass::Infiltrate 0x004571E0`.
                let local_is_owner = self.viewer.receives(*owner, ViewerTest::HumanPlayer);
                let local_is_infiltrator =
                    self.viewer.receives(*infiltrator, ViewerTest::HumanPlayer);
                let radar_accepted = (local_is_owner || local_is_infiltrator) && self.admit(radar);
                for line in infiltration_eva_events(
                    *effect,
                    radar_accepted,
                    local_is_owner,
                    local_is_infiltrator,
                ) {
                    self.push(
                        proto::AlertKind::Other,
                        &line,
                        Some(cell_of(radar)),
                        None,
                        None,
                        "",
                    );
                }
            }
            SimSoundEvent::SuperWeaponReady { owner, sw_type } => {
                // `SuperClass::AI_Ready 0x006CBE63`, announced only to the
                // owner because that is the only process the flag is set on.
                if !self.viewer.receives(*owner, ViewerTest::PlayerPointer) {
                    return;
                }
                let name = self.sim.interner().resolve(*sw_type);
                let Some(event) = self.rules.super_weapon(name).and_then(|sw| {
                    resolved_superweapon_eva(
                        sw,
                        SuperWeaponEvaStage::Ready,
                        super_weapon_ready_event(sw.kind),
                        self.ares,
                    )
                }) else {
                    return;
                };
                let eva = event.to_owned();
                self.push(
                    proto::AlertKind::SuperweaponReady,
                    &eva,
                    None,
                    Some(*sw_type),
                    Some(*owner),
                    "",
                );
            }
            SimSoundEvent::SuperWeaponDetected { owner, sw_type } => {
                // `BuildingClass::OnConstructionComplete 0x004468AD..0x00446995`.
                if !self
                    .viewer
                    .super_weapon_detected(self.rules, *owner, *sw_type)
                {
                    return;
                }
                let name = self.sim.interner().resolve(*sw_type);
                let list_index = self
                    .rules
                    .super_weapon_order
                    .iter()
                    .position(|section| section.eq_ignore_ascii_case(name));
                let Some(event) = list_index.and_then(|index| {
                    let sw = self.rules.super_weapon(name)?;
                    resolved_superweapon_eva(
                        sw,
                        SuperWeaponEvaStage::Detected,
                        super_weapon_detected_event(sw.kind, index),
                        self.ares,
                    )
                }) else {
                    return;
                };
                let eva = event.to_owned();
                self.push(
                    proto::AlertKind::SuperweaponDetected,
                    &eva,
                    None,
                    Some(*sw_type),
                    Some(*owner),
                    "",
                );
            }
            SimSoundEvent::SuperWeaponActivation { sw_type, world } => {
                // Stock nuclear plays its launch line here, before DigSound.
                let Some(sw) = self
                    .rules
                    .super_weapon(self.sim.interner().resolve(*sw_type))
                else {
                    return;
                };
                if sw.kind != vera20k_core::rules::superweapon_type::SuperWeaponKind::MultiMissile
                    || !self.hears_launch_lines()
                {
                    return;
                }
                let cue =
                    superweapon_launch_cue(sw.kind, &self.rules.general, sw.start_sound.as_deref());
                let Some(eva) = cue.eva_event else {
                    return;
                };
                let (rx, ry, _, _, _) = world.to_cell_sub_z();
                self.push(
                    proto::AlertKind::SuperweaponActivated,
                    eva,
                    Some((rx, ry)),
                    Some(*sw_type),
                    None,
                    "",
                );
            }
            SimSoundEvent::SuperWeaponLaunched {
                owner,
                sw_type,
                world,
            } => {
                // `SuperClass::Launch @ 0x006CC390` cases 0..11.
                let Some(sw) = self
                    .rules
                    .super_weapon(self.sim.interner().resolve(*sw_type))
                else {
                    return;
                };
                // The nuclear case emits its own line through
                // `SuperWeaponActivation`; an accepted Ares handler emits
                // `AresSuperWeaponActivatedEva`.
                if sw.kind == vera20k_core::rules::superweapon_type::SuperWeaponKind::MultiMissile
                    || (self.ares && sw.ares_eva().is_some())
                    || !self.hears_launch_lines()
                {
                    return;
                }
                let cue = if sw.kind
                    == vera20k_core::rules::superweapon_type::SuperWeaponKind::ForceShield
                {
                    announcements::SuperWeaponLaunchCue::default()
                } else {
                    superweapon_launch_cue(sw.kind, &self.rules.general, sw.start_sound.as_deref())
                };
                let Some(eva) = resolved_superweapon_eva(
                    sw,
                    SuperWeaponEvaStage::Activated,
                    cue.eva_event,
                    self.ares,
                ) else {
                    return;
                };
                let eva = eva.to_owned();
                let (rx, ry, _, _, _) = world.to_cell_sub_z();
                self.push(
                    proto::AlertKind::SuperweaponActivated,
                    &eva,
                    Some((rx, ry)),
                    Some(*sw_type),
                    Some(*owner),
                    "",
                );
            }
            SimSoundEvent::AresSuperWeaponActivatedEva { sw_type } => {
                // Common Ares Launch10032FC3.
                if !self.hears_launch_lines() {
                    return;
                }
                let Some(eva) = self
                    .rules
                    .super_weapon(self.sim.interner().resolve(*sw_type))
                    .and_then(|sw| sw.ares_eva())
                    .and_then(|eva| eva.activated())
                else {
                    return;
                };
                let eva = eva.to_owned();
                self.push(
                    proto::AlertKind::SuperweaponActivated,
                    &eva,
                    None,
                    Some(*sw_type),
                    None,
                    "",
                );
            }
            SimSoundEvent::SuperWeaponInsufficientFunds { owner, sw_type } => {
                // Ares SWTypeExt refusal, for the owning client only.
                if !self.ares || !self.viewer.receives(*owner, ViewerTest::PlayerPointer) {
                    return;
                }
                let Some(event) = self
                    .rules
                    .super_weapon(self.sim.interner().resolve(*sw_type))
                    .and_then(|sw| sw.insufficient_funds_eva.as_deref())
                else {
                    return;
                };
                let eva = event.to_owned();
                self.push(
                    proto::AlertKind::InsufficientFunds,
                    &eva,
                    None,
                    Some(*sw_type),
                    Some(*owner),
                    "",
                );
            }
            SimSoundEvent::AresSuperWeaponDrainRefused { owner, sw_type } => {
                // SuperClass_Update_DrainMoney100358A0, on every client.
                let Some(event) = self
                    .rules
                    .super_weapon(self.sim.interner().resolve(*sw_type))
                    .and_then(|sw| sw.insufficient_funds_eva.as_deref())
                else {
                    return;
                };
                let eva = event.to_owned();
                self.push(
                    proto::AlertKind::InsufficientFunds,
                    &eva,
                    None,
                    Some(*sw_type),
                    Some(*owner),
                    "",
                );
            }
            SimSoundEvent::LightningStormApproaching => {
                // `LightningStorm::Process @ 0x0053AB11`, on every client.
                if self.hears_launch_lines() {
                    self.push(
                        proto::AlertKind::SuperweaponActivated,
                        "EVA_LightningStormCreated",
                        None,
                        None,
                        None,
                        "",
                    );
                }
            }
            SimSoundEvent::PlayerDefeated { house } => {
                // `HouseClass::MPlayer_Defeated 0x004FC1B5`: the local player
                // hears its own loss line, every other defeat is remote.
                let eva = if Some(*house) == self.viewer.house() {
                    "EVA_YouHaveLost"
                } else {
                    EVA_PLAYER_DEFEATED
                };
                self.push(
                    proto::AlertKind::PlayerDefeated,
                    eva,
                    None,
                    None,
                    Some(*house),
                    "",
                );
            }
            SimSoundEvent::MatchOutcome { owner, kind } => {
                // `Flag_To_Win` / `Flag_To_Lose` for a human player's house.
                if !self.viewer.receives(*owner, ViewerTest::HumanPlayer) {
                    return;
                }
                let eva = announcements::outcome_eva_event(
                    *kind,
                    self.sim.session().uses_campaign_world(),
                );
                self.push(proto::AlertKind::Other, eva, None, None, Some(*owner), "");
            }
            SimSoundEvent::AllianceChanged {
                owner,
                other,
                formed,
                voice,
                ..
            } => {
                // MakeAlly/MakeEnemy's voice, chosen against this viewer.
                if !*voice {
                    return;
                }
                let Some(eva) = announcements::alliance_eva(
                    self.sim.interner(),
                    self.sim.house_alliances(),
                    self.viewer.house(),
                    self.viewer.is_defeated(),
                    *owner,
                    *other,
                    *formed,
                ) else {
                    return;
                };
                self.push(
                    proto::AlertKind::Other,
                    eva.event(),
                    None,
                    None,
                    Some(*owner),
                    "",
                );
            }
            SimSoundEvent::RadarEvent { radar } => {
                // No player test: every client admits the event. A
                // reveal-to-all building's opening (type 12) is the only one
                // with an alert kind; a silent impact only draws an outline
                // (section 7, "effects").
                let accepted = self.admit(radar);
                if accepted && radar.event_type == RadarEventType::ConstructionComplete {
                    self.push(
                        proto::AlertKind::ConstructionComplete,
                        "",
                        Some(cell_of(radar)),
                        None,
                        radar.house,
                        "",
                    );
                }
            }
            SimSoundEvent::AresAlliedRadarEvent { owner, radar } => {
                // Ares 100731FD..10073236: `IsAlliedWith(PlayerPtr)` on the
                // owner, then the event is created.
                if self.viewer.is_allied(*owner) {
                    let _ = self.admit(radar);
                }
            }
            _ => {}
        }
    }
}

fn cell_of(radar: &RadarEventRequest) -> (u16, u16) {
    (radar.rx, radar.ry)
}

/// What `BeaconManagerClass::PlaceBeacon 0x00430BA0` lets `seat` hear and
/// see of a stored placement ([`PlacementFeedback`], the core gate): its own
/// beacon speaks `EVA_BeaconPlaced` (`0x00430CEA..0x00430E87`); an allied
/// one raises radar event `0xB` at the beacon's cell and, once the seat's
/// array admits it, `EVA_BeaconDetected` (`0x00430E87..0x00430F20`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn beacon_alerts(
    scenario: &HeadlessScenario,
    seat: u32,
    owner: InternedId,
    feedback: PlacementFeedback,
    coord: [i32; 3],
    game_loop: u64,
    radar: &mut RadarEvents,
    radar_geometry: &mut RadarGeometryCache,
) -> Vec<proto::Alert> {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let mut frame = FrameAlerts {
        sim,
        rules,
        viewer: Viewer::new(
            sim.client_world(),
            sim.houses().order().get(seat as usize).copied(),
        ),
        game_loop,
        ares: rules.ares_form(),
        radar,
        radar_geometry,
        alerts: Vec::new(),
    };
    let Some(cell) = radar_cell(coord) else {
        return Vec::new();
    };
    match feedback {
        PlacementFeedback::None => {}
        PlacementFeedback::Local => frame.push(
            proto::AlertKind::Beacon,
            "EVA_BeaconPlaced",
            Some(cell),
            None,
            Some(owner),
            "",
        ),
        PlacementFeedback::Detected => {
            if frame.admit(&RadarEventRequest::new(
                RadarEventType::BeaconPlaced,
                cell.0,
                cell.1,
            )) {
                frame.push(
                    proto::AlertKind::Beacon,
                    "EVA_BeaconDetected",
                    Some(cell),
                    None,
                    Some(owner),
                    "",
                );
            }
        }
    }
    frame.alerts
}

#[cfg(test)]
mod tests {
    use super::*;

    use vera20k_core::headless_scenario::{HeadlessScenario, SIM_TICK_MS};
    use vera20k_core::sim::command::{Command, CommandEnvelope, CommandRefusal};
    use vera20k_core::sim::world::{FrameEffects, SimFrameOutput, SimSoundEvent, TickLane};

    use crate::raw::fixture;

    /// One frame as the session runs it: the seat's strip lent, so its
    /// completions are published.
    fn advance(scenario: &mut HeadlessScenario) -> SimFrameOutput {
        let house = scenario.sim().houses().order()[0];
        let strip = scenario.sim().production().factories().strip_visits(house);
        let mut clear_request = |_: vera20k_core::sim::intern::InternedId| {};
        scenario
            .runtime
            .advance_frame(
                &[],
                SIM_TICK_MS,
                TickLane::Ordinary,
                &mut FrameEffects::default()
                    .with_production_strip(&strip)
                    .with_production_request_cleared(&mut clear_request),
            )
            .expect("the frame finishes")
    }

    /// Issue `command` for the seat's house, seal it, and run the frames that
    /// take it; the receiver's verdicts come back in order.
    fn run_command(
        scenario: &mut HeadlessScenario,
        command: Command,
    ) -> Vec<(Command, Result<(), CommandRefusal>)> {
        let house = scenario.sim().houses().order()[0];
        let tick = scenario.sim().session().tick() + 1;
        let envelope = CommandEnvelope::new(house, tick, command);
        let mut seen = Vec::new();
        for commands in [vec![envelope], Vec::new()] {
            let mut observer =
                |envelope: &CommandEnvelope,
                 _from_player: bool,
                 outcome: Result<(), CommandRefusal>| {
                    seen.push((envelope.payload.clone(), outcome));
                };
            let mut effects = FrameEffects::default().with_command_outcome(&mut observer);
            scenario
                .runtime
                .advance_frame(&commands, SIM_TICK_MS, TickLane::Ordinary, &mut effects)
                .expect("the frame finishes");
            if !seen.is_empty() {
                break;
            }
        }
        seen
    }

    fn owns_yard(scenario: &HeadlessScenario) -> bool {
        let sim = scenario.sim();
        let house = sim.houses().order()[0];
        sim.entities().values_sorted().any(|entity| {
            entity.owner() == house && sim.interner().resolve(entity.type_ref()) == "GACNST"
        })
    }

    /// A seat hears the construction-complete line of its own house's
    /// production and not another house's, through the same per-viewer filter
    /// the windowed client calls.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_seat_hears_its_own_construction_complete_and_not_another_houses() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let house = scenario.sim().houses().order()[0];
            let mcv = scenario
                .sim()
                .entities()
                .values_sorted()
                .find(|entity| {
                    entity.owner() == house
                        && scenario.sim().interner().resolve(entity.type_ref()) == "AMCV"
                })
                .map(|entity| entity.stable_id())
                .expect("the seat starts with an MCV");
            let seen = run_command(&mut scenario, Command::DeployMcv { entity_id: mcv });
            assert!(
                seen.iter().any(|(_, outcome)| outcome.is_ok()),
                "the MCV deploys"
            );
            let mut waited = 0;
            while !owns_yard(&scenario) && waited < 600 {
                fixture::run(&mut scenario, 1);
                waited += 1;
            }
            assert!(owns_yard(&scenario), "the seat owns a construction yard");

            let gapowr = scenario
                .sim()
                .interner()
                .get("GAPOWR")
                .expect("retail America's power plant");
            let mut queued = false;
            for _ in 0..900 {
                let seen = run_command(&mut scenario, Command::QueueProduction { type_id: gapowr });
                if seen.iter().any(|(_, outcome)| outcome.is_ok()) {
                    queued = true;
                    break;
                }
            }
            assert!(queued, "the construction yard never accepted GAPOWR");

            // Run to the seat's completion: its own line is announced to it,
            // and the same frame read as the computer's house (player 1)
            // carries none of it.
            let mut own_completion = false;
            for _ in 0..8000 {
                let output = advance(&mut scenario);
                let game_loop = scenario.sim().session().tick();
                let completed = output.sound_events.iter().any(|event| {
                    matches!(event, SimSoundEvent::BuildingComplete { owner, .. } if *owner == house)
                });
                if !completed {
                    continue;
                }
                own_completion = true;
                let alerts = frame_alerts(
                    &scenario,
                    0,
                    &output,
                    game_loop,
                    &mut RadarEvents::default(),
                    &mut RadarGeometryCache::default(),
                );
                assert!(
                    alerts.iter().any(|alert| {
                        alert.kind == proto::AlertKind::ConstructionComplete as i32
                            && alert.player_id == Some(0)
                            && alert.unit_type == "GAPOWR"
                            && alert.eva == "EVA_ConstructionComplete"
                    }),
                    "the seat's own completion is announced: {alerts:?}"
                );
                let others = frame_alerts(
                    &scenario,
                    1,
                    &output,
                    game_loop,
                    &mut RadarEvents::default(),
                    &mut RadarGeometryCache::default(),
                );
                assert!(
                    others
                        .iter()
                        .all(|alert| alert.eva != "EVA_ConstructionComplete"),
                    "another house's player does not hear it: {others:?}"
                );
                break;
            }
            assert!(own_completion, "the seat's GAPOWR never completed");
        });
    }
    /// Admission is per seat: an event for one house never appears in
    /// another seat's alerts or its radar array, and a repeat inside the
    /// type's dedupe distance is not reported.
    #[test]
    #[ignore = "requires the retail install: a stock map"]
    fn radar_admission_is_per_seat_and_deduped() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let houses = scenario.sim().houses().order().to_vec();
            assert!(houses.len() >= 2, "the map has a second house");
            let mut output = advance(&mut scenario);
            let tick = scenario.sim().session().tick();
            output.sound_events = vec![SimSoundEvent::UnitComplete {
                owner: houses[0],
                radar: RadarEventRequest::new(RadarEventType::UnitReady, 20, 20),
                type_id: houses[0],
            }];
            let mut mine = RadarEvents::default();
            let mut other = RadarEvents::default();
            let mut geometry = RadarGeometryCache::default();
            let own = frame_alerts(&scenario, 0, &output, tick, &mut mine, &mut geometry);
            let theirs = frame_alerts(&scenario, 1, &output, tick, &mut other, &mut geometry);
            assert!(
                own.iter()
                    .any(|alert| alert.kind == proto::AlertKind::UnitReady as i32),
                "{own:?}"
            );
            assert!(
                theirs
                    .iter()
                    .all(|alert| alert.kind != proto::AlertKind::UnitReady as i32),
                "another seat never hears it: {theirs:?}"
            );
            assert_eq!(mine.events().len(), 1, "the seat's own event is live");
            assert!(other.events().is_empty(), "the other seat admitted nothing");
            // The same request at the same cell inside the type's dedupe
            // distance creates no second event and reports nothing.
            let repeat = frame_alerts(&scenario, 0, &output, tick, &mut mine, &mut geometry);
            assert!(
                repeat
                    .iter()
                    .all(|alert| alert.kind != proto::AlertKind::UnitReady as i32),
                "{repeat:?}"
            );
            assert_eq!(mine.events().len(), 1);
        });
    }

}
