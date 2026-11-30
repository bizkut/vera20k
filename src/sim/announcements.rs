//! Per-viewer announcements and radar events (RFC 0002 E6).
//!
//! Which player hears an announcement or sees a radar event is decided by the
//! listener's own client, against the house that client plays:
//!
//! - `HouseClass::IsHumanPlayer @ 0x0050B6F0` — the native player test most
//!   announcement call sites use. In a nonzero `GameMode` it is the saved
//!   `PlayerPtr` (`0x00A83D4C`); in a campaign it is the `HouseClass` human or
//!   `PlayerControl` flag, so a campaign house the map marks
//!   `PlayerControl=yes` answers true on the one campaign machine.
//! - `PlayerPtr` compared inline or through `Techno+0x41A` — the under-attack
//!   family, [`crate::sim::world::SimSoundEvent::HouseEva`] and the capture,
//!   sale and repair lines.
//!
//! The client holds one local house (`session.current_house()`); a seat of the
//! machine API plays another. [`Viewer`] answers both from the same rule, and
//! it takes the house explicitly, so the windowed game and the API server can
//! never disagree about who receives a line.
//!
//! The line-selection tables here were the client's listener half
//! (`app::match_runtime::{eva_producers, sound_dispatch}`); they moved so the
//! API can name the `EVA` event a seat hears without a second copy. Every
//! table keeps the native citations it was ported with.

use crate::map::houses::{HouseAllianceMap, is_allied_with};
use crate::rules::ruleset::{GeneralRules, RuleSet};
use crate::rules::superweapon_type::{SuperWeaponKind, SuperWeaponType};
use crate::sim::house_diplomacy::HouseAlliances;
use crate::sim::house_state::HouseOutcomeKind;
use crate::sim::intern::{InternedId, StringInterner};
use crate::sim::spy_infiltration::InfiltrationEffect;
use crate::sim::world::{AllianceEva, Simulation};

/// The native player test an announcement's producer applies to the house it
/// names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewerTest {
    /// The producer compares the owner with the saved `PlayerPtr`
    /// (`0x00A83D4C`): a `CMP owner,[PlayerPtr]`, an `IsHumanPlayer` caller
    /// that the original wrote as the exact local test, or the owned-by-player
    /// byte `Techno+0x41A`.
    PlayerPointer,
    /// `HouseClass::IsHumanPlayer @ 0x0050B6F0` with this process's House list.
    HumanPlayer,
}

/// One player's viewpoint: the house whose client hears announcements.
///
/// `house` is `None` for an observer with no local player; no announcement is
/// addressed to one.
#[derive(Clone, Copy)]
pub struct Viewer<'a> {
    sim: &'a Simulation,
    house: Option<InternedId>,
}

impl<'a> Viewer<'a> {
    pub const fn new(sim: &'a Simulation, house: Option<InternedId>) -> Self {
        Self { sim, house }
    }

    pub const fn house(self) -> Option<InternedId> {
        self.house
    }

    /// Whether this player receives an announcement or radar event about
    /// `owner`, under the producer's own native test.
    pub fn receives(self, owner: InternedId, test: ViewerTest) -> bool {
        match test {
            ViewerTest::PlayerPointer => self.house == Some(owner),
            // `ControlProjection::native_player_on`: the PlayerPtr in a
            // nonzero `GameMode`, the House flags in a campaign.
            ViewerTest::HumanPlayer => crate::sim::world::ControlProjection::for_native_view(
                self.sim.session(),
                self.sim.houses(),
            )
            .native_player_on(owner, self.house),
        }
    }

    /// This player's defeat flag: session `+0x300` (`0x00A8B538`) for the
    /// house the client plays, which the superweapon lines read
    /// (`0x004468DA`, `0x006CCCF0`).
    pub fn is_defeated(self) -> bool {
        self.house
            .and_then(|house| self.sim.houses().get(&house))
            .is_some_and(|house| house.is_defeated())
    }

    /// `HouseClass::IsAlliedWith @ 0x004F9A50` as this player asks it.
    pub fn is_allied(self, other: InternedId) -> bool {
        self.house.is_some_and(|house| {
            self.sim
                .house_alliances()
                .is_allied(self.sim.interner(), house, other)
        })
    }

    /// `BuildingClass::OnConstructionComplete 0x004468AD..0x00446935`'s
    /// listener gates for one detection fact: whether this player hears the
    /// `*Detected` line of `owner`'s `sw_type`.
    pub fn super_weapon_detected(
        self,
        rules: &RuleSet,
        owner: InternedId,
        sw_type: InternedId,
    ) -> bool {
        let Some(viewer) = self.house else {
            return false;
        };
        let sim = self.sim;
        let owner_name = sim.interner().resolve(owner);
        let type_name = sim.interner().resolve(sw_type);
        // `0x004468FA..0x00446935`: `AuxBuilding=` absent, or the building's
        // own house owns one (`CountOwnedInstances` on `Owner+0x5550`).
        // Optional Ares lists, when the Rules were read the Ares way
        // (`RuleSet::ares_form`), use the same grant availability owner.
        let aux_satisfied = if rules.ares_form() {
            super_weapon_available(sim, rules, owner, type_name)
        } else {
            rules
                .super_weapon(type_name)
                .is_none_or(|sw| super_weapon_available(sim, rules, owner, &sw.id))
        };
        super_weapon_detected_allowed(
            sim.house_alliances().as_map(),
            owner_name,
            sim.interner().resolve(viewer),
            self.is_defeated(),
            sim.session().game_mode_nonzero(),
            aux_satisfied,
        )
    }
}

fn super_weapon_available(
    sim: &Simulation,
    rules: &RuleSet,
    owner: InternedId,
    name: &str,
) -> bool {
    crate::sim::superweapon::super_weapon_available(
        &sim.substrate.entities,
        &sim.interner,
        &sim.session,
        &sim.houses,
        &sim.super_weapons,
        rules,
        owner,
        name,
    )
}

#[derive(Debug, Clone, Copy)]
pub enum SuperWeaponEvaStage {
    Ready,
    Activated,
    Detected,
}

/// Ares Ready hooks10035070/100350D0, detection100349D0 and common
/// Launch10032FC3 select the retained EVA ordinal, when the Rules were read
/// the Ares way (`ares`, `RuleSet::ares_form`). New handlers suppress stock
/// fallbacks even for -1; unported stock redirects keep their old owner.
pub fn resolved_superweapon_eva<'a>(
    sw: &'a SuperWeaponType,
    stage: SuperWeaponEvaStage,
    stock: Option<&'static str>,
    ares: bool,
) -> Option<&'a str> {
    if ares && let Some(eva) = sw.ares_eva() {
        return match stage {
            SuperWeaponEvaStage::Ready => eva.ready(),
            SuperWeaponEvaStage::Activated => eva.activated(),
            SuperWeaponEvaStage::Detected => eva.detected(),
        };
    }
    stock
}

/// String `0x00819030`.
pub const EVA_STRUCTURE_SOLD: &str = "EVA_StructureSold";
/// String `0x00818F18`.
pub const EVA_REPAIRING: &str = "EVA_Repairing";
/// String `0x00818FAC`.
pub const EVA_BUILDING_CAPTURED: &str = "EVA_BuildingCaptured";
/// String `0x00818FC4` (a game Ares plays in plays the type's `LostEvaEvent`).
pub const EVA_TECH_BUILDING_LOST: &str = "EVA_TechBuildingLost";
/// String `0x00824B70`.
pub const EVA_PLAYER_DEFEATED: &str = "EVA_PlayerDefeated";
/// String `0x008191E4`.
const EVA_RADAR_SABOTAGED: &str = "EVA_RadarSabotaged";
/// String `0x008191C4`.
const EVA_BUILDING_INF_RADAR_SABOTAGED: &str = "EVA_BuildingInfRadarSabotaged";
/// String `0x008191B0`.
const EVA_POWER_SABOTAGED: &str = "EVA_PowerSabotaged";
/// String `0x00819198`.
const EVA_BUILDING_INFILTRATED: &str = "EVA_BuildingInfiltrated";
/// String `0x0081917C`.
const EVA_ENEMY_BASE_POWERED_DOWN: &str = "EVA_EnemyBasePoweredDown";
/// String `0x0081916C`.
const EVA_CASH_STOLEN: &str = "EVA_CashStolen";
/// String `0x00819150`.
const EVA_BUILDING_INF_CASH_STOLEN: &str = "EVA_BuildingInfCashStolen";
/// String `0x00819138`.
const EVA_TECHNOLOGY_STOLEN: &str = "EVA_TechnologyStolen";
/// String `0x0081911C`.
const EVA_NEW_TECHNOLOGY_ACQUIRED: &str = "EVA_NewTechnologyAcquired";

/// `SuperClass::AI_Ready @ 0x006CBCA0`: `0x006CBDD7 MOV EAX,[Type+0xB4]`
/// (`Type=`), `CMP EAX,0xB ; JA skip`, then the `0x006CBEA8` jump table. Read
/// from the table bytes: 0 → `0x8424D4`, 1 → `0x8424BC`, 2 → `0x84248C`,
/// 3 → `0x842458`, 4 → `0x006CBE68` (no line), 5/6 → `0x842440`,
/// 7 → `0x842470`, 8 → `0x84242C`, 9 → `0x842414`, 10 → `0x8424A4`,
/// 11 → `0x8423FC`. `SuperClass::AI_Charging` (call site `0x006CC179`)
/// shares the same case → string map.
pub fn super_weapon_ready_event(kind: SuperWeaponKind) -> Option<&'static str> {
    Some(match kind {
        SuperWeaponKind::MultiMissile => "EVA_NuclearMissileReady",
        SuperWeaponKind::IronCurtain => "EVA_IronCurtainReady",
        SuperWeaponKind::LightningStorm => "EVA_LightningStormReady",
        SuperWeaponKind::ChronoSphere => "EVA_ChronosphereReady",
        SuperWeaponKind::ChronoWarp
        | SuperWeaponKind::NoEffect
        | SuperWeaponKind::GenericWarhead
        | SuperWeaponKind::UnitDelivery
        | SuperWeaponKind::HunterSeeker
        | SuperWeaponKind::Protect
        | SuperWeaponKind::Battery
        | SuperWeaponKind::SonarPulse
        | SuperWeaponKind::EMPulse
        | SuperWeaponKind::Firestorm
        | SuperWeaponKind::DropPod
        // VERA's tag is past the `JA`. RESIDUAL: Firestorm speaks a Super's
        // `RechargeVoice=` (read at 0x60D19B..0x60D1A3), a Tiberian Sun speech file;
        // VERA reads none of those voice keys.
        | SuperWeaponKind::IonCannon => return None,
        SuperWeaponKind::ParaDrop | SuperWeaponKind::AmerParaDrop => "EVA_ReinforcementsReady",
        SuperWeaponKind::PsychicDominator => "EVA_PsychicDominatorReady",
        SuperWeaponKind::SpyPlane => "EVA_SpyPlaneReady",
        SuperWeaponKind::GeneticConverter => "EVA_GeneticMutatorReady",
        SuperWeaponKind::ForceShield => "EVA_ForceShieldReady",
        SuperWeaponKind::PsychicReveal => "EVA_PsychicRevealReady",
    })
}

/// `BuildingClass::OnConstructionComplete 0x00446948`'s jump table
/// (`0x00446FC0`), keyed by the `[SuperWeaponTypes]` list index.
pub fn super_weapon_detected_event(
    kind: SuperWeaponKind,
    list_index: usize,
) -> Option<&'static str> {
    // Extension types have no stock construction announcement, even when a
    // mod places one in an early SuperWeaponTypes slot.
    // Native44693D dispatches by registry ordinal, including ctor Type=-1.
    // GenericWarhead also uses a negative tag, so test extension identity.
    if kind.is_extension() {
        return None;
    }
    match list_index {
        0 => Some("EVA_NuclearSiloDetected"),
        1 => Some("EVA_IronCurtainDetected"),
        2 => Some("EVA_WeatherDeviceReady"),
        3 => Some("EVA_ChronosphereDetected"),
        7 => Some("EVA_PsychicDominatorDetected"),
        9 => Some("EVA_GeneticMutatorDetected"),
        _ => None,
    }
}

/// The listener gates of the `*Detected` block (`0x004468AD..0x00446935`),
/// evaluated by the machine that hears the line:
/// - `0x004468B3 CALL 0x0050B6F0` — the building's owner is the local player
///   → silent;
/// - `0x004468CD CALL HouseClass::IsAlliedWith(owner, PlayerPtr)` — the
///   owner counts the local player as an ally → silent;
/// - `0x004468DA MOV EAX,[0xA8B538]` — the local player was defeated
///   (`MPlayer_Defeated 0x004FC205` sets it) → silent;
/// - `0x004468E7 MOV EAX,[0xA8B238]` — `GameMode == 0` (campaign) → silent;
/// - `0x004468FA..0x00446935` — the superweapon's `AuxBuilding=` is set and
///   the building's owner owns none of it → silent.
pub fn super_weapon_detected_allowed(
    alliances: &HouseAllianceMap,
    owner_name: &str,
    local_name: &str,
    local_defeated: bool,
    game_mode_nonzero: bool,
    aux_building_satisfied: bool,
) -> bool {
    !owner_name.eq_ignore_ascii_case(local_name)
        && !is_allied_with(alliances, owner_name, local_name)
        && !local_defeated
        && game_mode_nonzero
        && aux_building_satisfied
}

/// The lines the capture block speaks on the local machine
/// (`BuildingClass::ChangeOwner 0x004483FB..0x0044848F`), in native order:
/// a `NeedsEngineer=` building says `tech_lost_event` (`EVA_TechBuildingLost`,
/// when Ares plays the type's `LostEvaEvent`, hook `0x0044840B`) when the OLD
/// owner is local (`0x00448415`) and then queues the type's
/// `CaptureEvaEvent=` when the NEW owner is local (`0x0044842F..0x00448459`);
/// any other building says `EVA_BuildingCaptured` once the radar event was
/// accepted (`0x0044847C`) — for whichever side is local (the outer gate
/// `0x004483C6/0x004483D1` already required one of them to be).
pub fn capture_eva_events(
    tech_building: bool,
    radar_accepted: bool,
    capture_eva_event: Option<&str>,
    tech_lost_event: Option<&str>,
    local_is_old_owner: bool,
    local_is_new_owner: bool,
) -> Vec<String> {
    let mut lines = Vec::new();
    if !(local_is_old_owner || local_is_new_owner) {
        return lines;
    }
    if tech_building {
        if local_is_old_owner && let Some(event) = tech_lost_event {
            lines.push(event.to_string());
        }
        if local_is_new_owner && let Some(event) = capture_eva_event {
            lines.push(event.to_string());
        }
    } else if radar_accepted {
        lines.push(EVA_BUILDING_CAPTURED.to_string());
    }
    lines
}

/// The lines `BuildingClass::Infiltrate` (`0x004571E0`) speaks on the local
/// machine, in native order. Every line but the owner's superweapon one
/// (`0x0045738D..0x004573B7`) needs `radar_accepted`: its radar event
/// (`0x0045722F CreateRadarEvent(9)`), created only when the owner or the
/// spy's house is local (`0x004571FE`, `0x0045720E`). The owner's Spy
/// Satellite silences both radar lines (`0x0045726C`, `0x004572A2`).
pub fn infiltration_eva_events(
    effect: InfiltrationEffect,
    radar_accepted: bool,
    local_is_owner: bool,
    local_is_infiltrator: bool,
) -> Vec<String> {
    let owner = local_is_owner && radar_accepted;
    let infiltrator = local_is_infiltrator && radar_accepted;
    let mut lines: Vec<&str> = Vec::new();
    match effect {
        InfiltrationEffect::Radar { owner_spy_sat } => {
            if owner && !owner_spy_sat {
                lines.push(EVA_RADAR_SABOTAGED);
            }
            if infiltrator && !owner_spy_sat {
                lines.push(EVA_BUILDING_INF_RADAR_SABOTAGED);
            }
        }
        // `0x004572ED..0x00457347`: the owner's line, else the spy's two.
        InfiltrationEffect::Power => {
            if owner {
                lines.push(EVA_POWER_SABOTAGED);
            } else if infiltrator {
                lines.extend([EVA_BUILDING_INFILTRATED, EVA_ENEMY_BASE_POWERED_DOWN]);
            }
        }
        InfiltrationEffect::Tech | InfiltrationEffect::Factory => {
            if owner {
                lines.push(EVA_TECHNOLOGY_STOLEN);
            }
            if infiltrator {
                lines.extend([EVA_BUILDING_INFILTRATED, EVA_NEW_TECHNOLOGY_ACQUIRED]);
            }
        }
        InfiltrationEffect::SuperWeapon => {
            if local_is_owner || infiltrator {
                lines.push(EVA_BUILDING_INFILTRATED);
            }
        }
        InfiltrationEffect::Cash => {
            if owner {
                lines.push(EVA_CASH_STOLEN);
            }
            if infiltrator {
                lines.push(EVA_BUILDING_INF_CASH_STOLEN);
            }
        }
        InfiltrationEffect::None => {}
        // Ares 3.0 10012000 (hook 0x004571E0): each arm's lines in its
        // order, every one behind the radar event.
        InfiltrationEffect::Ares(arms) => {
            let either = owner || infiltrator;
            if let Some(owner_spy_sat) = arms.radar_reset
                && !owner_spy_sat
            {
                if owner {
                    lines.push(EVA_RADAR_SABOTAGED);
                }
                if infiltrator {
                    lines.push(EVA_BUILDING_INF_RADAR_SABOTAGED);
                }
            }
            if arms.power_outage {
                if owner {
                    lines.push(EVA_POWER_SABOTAGED);
                }
                if infiltrator {
                    lines.extend([EVA_BUILDING_INFILTRATED, EVA_ENEMY_BASE_POWERED_DOWN]);
                }
            }
            if arms.tech_stolen {
                if owner {
                    lines.push(EVA_TECHNOLOGY_STOLEN);
                }
                if infiltrator {
                    lines.extend([EVA_BUILDING_INFILTRATED, EVA_NEW_TECHNOLOGY_ACQUIRED]);
                }
            }
            if arms.undo_reverse_engineer {
                if owner {
                    lines.push(EVA_BUILDING_INFILTRATED);
                }
                if infiltrator {
                    lines.push(EVA_BUILDING_INFILTRATED);
                }
            }
            for applied in [arms.supers_reset, arms.super_granted] {
                if applied && either {
                    lines.push(EVA_BUILDING_INFILTRATED);
                }
            }
            if arms.cash_stolen {
                if owner {
                    lines.push(EVA_CASH_STOLEN);
                }
                if infiltrator {
                    lines.push(EVA_BUILDING_INF_CASH_STOLEN);
                }
            }
            if arms.veterancy_stolen {
                if owner {
                    lines.push(EVA_TECHNOLOGY_STOLEN);
                }
                if infiltrator {
                    lines.extend([EVA_BUILDING_INFILTRATED, EVA_NEW_TECHNOLOGY_ACQUIRED]);
                }
            }
            for revealed in [arms.production_revealed, arms.radar_revealed] {
                if revealed && either {
                    lines.push(EVA_BUILDING_INFILTRATED);
                }
            }
        }
    }
    lines.into_iter().map(str::to_string).collect()
}

/// The alliance voice `HouseClass::MakeAlly 0x004F9D4E..0x004F9F35` and
/// `MakeEnemy 0x004FA0E4..0x004FA1D5` play on one machine, chosen against the
/// graph as it stands at the call. The caller applies the `line` and `voice`
/// gates; this picks the line for the viewer whose client would speak it.
pub fn alliance_eva(
    interner: &StringInterner,
    alliances: &HouseAlliances,
    viewer: Option<InternedId>,
    viewer_defeated: bool,
    owner: InternedId,
    other: InternedId,
    formed: bool,
) -> Option<AllianceEva> {
    let viewer = viewer?;
    let allied = |asker, house| alliances.is_allied(interner, asker, house);
    if formed {
        // 0x004F9E01..0x004F9E85: the alliance is now mutual.
        if allied(other, owner) {
            if viewer_defeated {
                None
            } else if allied(viewer, other) && allied(viewer, owner) {
                Some(AllianceEva::Formed)
            } else {
                Some(AllianceEva::EnemyFormed)
            }
        // 0x004F9E8A..0x004F9F35: one way, only the two Houses hear it.
        } else if viewer == owner {
            Some(AllianceEva::Requesting)
        } else if viewer == other {
            Some(AllianceEva::Requested)
        } else {
            None
        }
    // 0x004FA186..0x004FA1D5.
    } else if viewer == owner || viewer == other {
        Some(AllianceEva::Broken)
    } else {
        None
    }
}

/// What one superweapon `Type=` case plays when it fires.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SuperWeaponLaunchCue<'a> {
    /// `[AudioVisual]` (or the type's own `StartSound=`) cue name, if any.
    pub sound_id: Option<&'a str>,
    /// `true` when the cue plays at the target coordinate. Every launch cue
    /// this table still carries is positional; the one non-positional cue in
    /// the system, `StormSound`, is not a launch cue at all — see
    /// [`crate::sim::world::SimSoundEvent::LightningStormBegan`].
    pub positional: bool,
    /// `evamd.ini` event name, if the case plays one. Every site passes type
    /// `-1`, so the entry's own `Type=`/`Priority=` route it.
    pub eva_event: Option<&'static str>,
}

/// The launch cue table of `SuperClass::Launch @ 0x006CC390`.
///
/// Native switches on `*(param_1[10] + 0xB4)` — the launched
/// `SuperWeaponTypeClass`'s `Type=` index, whose name table is the 12 pointers
/// at `0x008425C0` (`MultiMissile`, `IronCurtain`, `LightningStorm`,
/// `ChronoSphere`, `ChronoWarp`, `ParaDrop`, `AmerParaDrop`,
/// `PsychicDominator`, `SpyPlane`, `GeneticConverter`, `ForceShield`,
/// `PsychicReveal`), i.e. exactly [`SuperWeaponKind`]'s order. Per case:
///
/// | `Type=` | cue | EVA |
/// |---|---|---|
/// | `MultiMissile` | `[Rules+0x174]` `DigSound` at target (`0x006CDCAE`, and `0x006CDDE9` on the silo branch) | `EVA_NuclearMissileLaunched` (`0x006CDC98`, `0x006CDE01`) |
/// | `IronCurtain` | — | `EVA_IronCurtainActivated` (`0x006CCF21`) |
/// | `LightningStorm` | — (the `StormSound` cue is deferred, see [`crate::sim::world::SimSoundEvent::LightningStormBegan`]) | `EVA_LightningStormCreated` (`0x006CCD81`) |
/// | `ChronoSphere` | — | — |
/// | `ChronoWarp` | — | `EVA_ChronosphereActivated` (`0x006CCD03`) |
/// | `ParaDrop`, `AmerParaDrop`, `SpyPlane` | — | — |
/// | `PsychicDominator` | `[Rules+0x24C]` at target (`0x006CCE28`) | `EVA_PsychicDominatorActivated` (`0x006CCDFA`) |
/// | `GeneticConverter` | `[Rules+0x250]` at target (`0x006CD8D3`) | `EVA_GeneticMutatorActivated` (`0x006CD8BD`) |
/// | `ForceShield` | the **type's own** `StartSound=` (`SuperWeaponTypeClass+0xC4`, key at `0x00818418`) at target, skipped when `-1` (`0x006CD16B CMP ECX,-1 ; JZ`), through `VocClass::PlayAt @ 0x007509E0` (`0x006CD176`) | — |
/// | `PsychicReveal` | `[Rules+0x254]` at target (`0x006CD7BF`) | — |
///
/// Every EVA call sits behind `MOV EAX,[0x00A8B538] ; TEST ; JNZ` and nothing
/// else — not the launching house — so an enemy launch announces itself too.
/// `0x00A8B538` is the client-side defeated/spectating flag
/// (`HouseClass::MPlayer_Defeated @ 0x004FC205` sets it to 1); the caller
/// reads it as [`Viewer::is_defeated`].
pub fn superweapon_launch_cue<'a>(
    kind: SuperWeaponKind,
    general: &'a GeneralRules,
    start_sound: Option<&'a str>,
) -> SuperWeaponLaunchCue<'a> {
    let positional = SuperWeaponLaunchCue {
        positional: true,
        ..Default::default()
    };
    match kind {
        SuperWeaponKind::MultiMissile => SuperWeaponLaunchCue {
            // DigSound is ordered against this EVA by the silo/one-time arm.
            eva_event: Some("EVA_NuclearMissileLaunched"),
            ..Default::default()
        },
        SuperWeaponKind::IronCurtain => SuperWeaponLaunchCue {
            eva_event: Some("EVA_IronCurtainActivated"),
            ..Default::default()
        },
        // Case 2 plays the EVA line and nothing else at launch. It hands
        // `[Rules+0x1794]` (`LightningDeferment`, stock 250) to
        // `LightningStorm::Start @ 0x00539EB0`, whose `if (param_2 != 0)`
        // early return fires before the `StormSound` call at `0x0053A044` —
        // so the cue belongs to the deferment expiry, not to the launch.
        // [`crate::sim::world::SimSoundEvent::LightningStormBegan`] carries it.
        SuperWeaponKind::LightningStorm => SuperWeaponLaunchCue {
            eva_event: Some("EVA_LightningStormCreated"),
            ..Default::default()
        },
        SuperWeaponKind::ChronoWarp => SuperWeaponLaunchCue {
            eva_event: Some("EVA_ChronosphereActivated"),
            ..Default::default()
        },
        SuperWeaponKind::PsychicDominator => SuperWeaponLaunchCue {
            sound_id: general.psychic_dominator_activate_sound.as_deref(),
            // `evamd.ini [EVA_PsychicDominatorActivated] Type=QUEUE` — and all
            // three of its faction values are `Dummy`, so on retail data the
            // line resolves to a zero-sample entry and is inaudible; only the
            // `[AudioVisual]` cue is heard.
            eva_event: Some("EVA_PsychicDominatorActivated"),
            ..positional
        },
        SuperWeaponKind::GeneticConverter => SuperWeaponLaunchCue {
            sound_id: general.genetic_mutator_activate_sound.as_deref(),
            // `evamd.ini [EVA_GeneticMutatorActivated] Type=QUEUE`.
            eva_event: Some("EVA_GeneticMutatorActivated"),
            ..positional
        },
        SuperWeaponKind::ForceShield => SuperWeaponLaunchCue {
            sound_id: start_sound.map(str::trim).filter(|s| !s.is_empty()),
            ..positional
        },
        SuperWeaponKind::PsychicReveal => SuperWeaponLaunchCue {
            sound_id: general.psychic_reveal_activate_sound.as_deref(),
            ..positional
        },
        // Cases 3, 5, 6 and 8 reach neither a `VocClass` nor a `VoxClass` call.
        // New handlers resolve their retained Ares EVA above this stock table;
        // their common sound uses the separate ordered presentation fact.
        SuperWeaponKind::ChronoSphere
        | SuperWeaponKind::ParaDrop
        | SuperWeaponKind::AmerParaDrop
        | SuperWeaponKind::SpyPlane
        | SuperWeaponKind::NoEffect
        | SuperWeaponKind::GenericWarhead
        | SuperWeaponKind::UnitDelivery
        | SuperWeaponKind::HunterSeeker
        | SuperWeaponKind::Protect
        | SuperWeaponKind::Battery
        | SuperWeaponKind::SonarPulse
        | SuperWeaponKind::EMPulse
        | SuperWeaponKind::Firestorm
        | SuperWeaponKind::DropPod
        // Firestorm 2.0 SuperClass::Place case 3 (0x60BE21..0x60BEC6) plays
        // nothing either.
        | SuperWeaponKind::IonCannon => SuperWeaponLaunchCue::default(),
    }
}

/// The outcome line: `HouseClass::Flag_To_Win 0x004FCBA9` plays
/// `EVA_YouAreVictorious` (`0x00824C2C`) and `Flag_To_Lose 0x004FCDA1`
/// `EVA_YouHaveLost` (`0x00824C08`), both with `EDX = -1` (the entry's own
/// type; stock rows are STANDARD NORMAL). The side column is the consumer's.
pub fn outcome_eva_event(kind: HouseOutcomeKind, campaign: bool) -> &'static str {
    //Campaign branches4FCB62/4FCD4B use distinct registered EVA names
    //at824C54/824CAC; multiplayer branches use824C2C/824C08.
    match (kind, campaign) {
        (HouseOutcomeKind::Victory, true) => "EVA_MissionAccomplished",
        (HouseOutcomeKind::Defeat, true) => "EVA_MissionFailed",
        (HouseOutcomeKind::Victory, false) => "EVA_YouAreVictorious",
        (HouseOutcomeKind::Defeat, false) => "EVA_YouHaveLost",
    }
}

#[cfg(all(test, tests_sim_a_b))]
mod tests {
    use super::*;
    use crate::rules::rule_policy::RulePolicy;
    use crate::sim::house_state::HouseState;
    use crate::sim::scenario_session::{ScenarioDescriptor, ScenarioGameMode};

    /// The moved filter answers for the local player's own house and not for
    /// another house's, under both native tests, and a seat of the machine API
    /// asks with its own house instead of the process's `PlayerPtr`.
    #[test]
    fn the_viewer_gate_answers_for_the_local_and_a_foreign_owner() {
        let mut sim = Simulation::from_descriptor(&ScenarioDescriptor {
            rule_policy: RulePolicy::stock_multiplayer(),
            ..Default::default()
        });
        let local = sim.interner.intern("Americans");
        let other = sim.interner.intern("Russians");
        for (house, human) in [(local, true), (other, false)] {
            sim.houses
                .register(HouseState::new(house, 0, None, human, 0, 10));
        }
        sim.session.install_current_house(Some(local));

        let player = Viewer::new(&sim, Some(local));
        assert!(player.receives(local, ViewerTest::PlayerPointer));
        assert!(!player.receives(other, ViewerTest::PlayerPointer));
        assert!(player.receives(local, ViewerTest::HumanPlayer));
        assert!(!player.receives(other, ViewerTest::HumanPlayer));
        assert!(!Viewer::new(&sim, None).receives(local, ViewerTest::PlayerPointer));

        // A second seat is not the process's current house; its announcements
        // are its own house's.
        let seat = Viewer::new(&sim, Some(other));
        assert!(!seat.receives(local, ViewerTest::PlayerPointer));
        assert!(seat.receives(other, ViewerTest::PlayerPointer));
    }

    /// In a campaign (`GameMode 0`) `IsHumanPlayer` answers for every House
    /// with the human or `PlayerControl` flag, as the original did on its one
    /// machine; the exact `PlayerPtr` test still names one house.
    #[test]
    fn campaign_house_flags_keep_the_native_is_human_player_answer() {
        let mut sim = Simulation::from_descriptor(&ScenarioDescriptor::default());
        let local = sim.interner.intern("Americans");
        let scripted = sim.interner.intern("Alliance");
        sim.houses
            .register(HouseState::new(local, 0, None, true, 0, 10));
        let mut house = HouseState::new(scripted, 1, None, false, 0, 10);
        house.set_player_control_for_test(true);
        sim.houses.register(house);
        sim.session.install_current_house(Some(local));

        let player = Viewer::new(&sim, Some(local));
        assert_eq!(sim.session().game_mode(), ScenarioGameMode::Campaign);
        assert!(player.receives(local, ViewerTest::HumanPlayer));
        assert!(player.receives(scripted, ViewerTest::HumanPlayer));
        assert!(!player.receives(scripted, ViewerTest::PlayerPointer));
    }
}
