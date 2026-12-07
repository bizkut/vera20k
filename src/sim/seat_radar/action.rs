//! The radar click's action: `RadarClass::Action @ 0x006539D0`'s decision
//! (RFC 0002 section 11, phase 6).
//!
//! Moved from `app/input/radar.rs` and the radar half of
//! `app/input/ares_cursor.rs`: the armed superweapon's index map, the
//! selection's What_Action and the keep table that drops most actions, Ares'
//! `AllowMinimap` and custom superweapon gates, the Planning gate and VERA's
//! minimap beacon. The windowed client draws the cursor an action shows and
//! hands its release to its `BandBox_LeftUp` port; a headless seat hands it to
//! its own release owners. Nothing here is simulation state or issues a
//! command.
//!
//! ## Dependency rules
//! - Part of sim/; depends on map/, rules/ and util/ only.
//! - NEVER depends on render/, ui/, audio/, net/.

use crate::sim::seat_cursor::ares_cursor::{CursorOverrides, super_weapon_cursor};
use crate::sim::seat_cursor::{ActionQuery, CursorAction, HoverObject};
use crate::sim::seat_targeting::PlaceAction;

/// A What_Action answer the radar's keep table (`0x00653F04`, indexed by
/// action - 1, `0x00653CA3..0x00653CBC`) keeps: Move, NoMove, Enter, Attack,
/// Harvest, Capture, Sabotage and GuardArea. It drops every other one like
/// Action0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadarOrder {
    /// Move (1).
    Move,
    /// Move or Attack while the attack-move chord or mode is active, which
    /// the cursor draws as AttackMoveNav/AttackMoveTar (0x3E/0x3F,
    /// `0x0070F0B0`).
    AttackMove,
    /// NoMove (2).
    NoMove,
    /// Enter (3) or Capture (9).
    Enter,
    /// Attack (5).
    Attack,
    /// Harvest (6).
    Harvest,
    /// Sabotage (0x10).
    Sabotage,
    /// GuardArea (0x1A).
    GuardArea,
}

impl RadarOrder {
    /// The keep table for the selection's action as the What_Action port
    /// answers it ([`ActionQuery::selection_action`]).
    pub fn kept(kind: CursorAction) -> Option<Self> {
        use CursorAction as Kind;
        Some(match kind {
            Kind::Move => Self::Move,
            Kind::AttackMove => Self::AttackMove,
            Kind::Invalid => Self::NoMove,
            Kind::Enter => Self::Enter,
            Kind::EnemyUnit | Kind::EnemyStructure | Kind::EnemyOutOfRange => Self::Attack,
            Kind::Harvest => Self::Harvest,
            Kind::Demolish => Self::Sabotage,
            Kind::GuardArea => Self::GuardArea,
            // Action0 and AttackSupport (0x3B), Self (4), Select (7),
            // ToggleSelect (8), Grind (0xB), Tote (0x11), Heal (0x1B),
            // Damage (0x1C), GRepair (0x1D), NoDeploy (0x1E), NoEnter
            // (0x1F), NoGRepair (0x20), IvanBomb (0x35), NoIvanBomb (0x36),
            // Detonate (0x37), DisarmBomb (0x39), Demolish (0x40) and
            // Airstrike (0x47).
            Kind::Default
            | Kind::Deploy
            | Kind::Select
            | Kind::FriendlyUnit
            | Kind::FriendlyStructure
            | Kind::Grind
            | Kind::EnterTunnel
            | Kind::EngineerDamage
            | Kind::RepairAction(_)
            | Kind::NoDeploy
            | Kind::NoEnter
            | Kind::Tote
            | Kind::Heal
            | Kind::IvanBomb
            | Kind::NoIvanBomb
            | Kind::DisarmBomb
            | Kind::Detonate
            | Kind::WeaponDemolish
            | Kind::AirStrike
            | Kind::AresAction(_) => return None,
        })
    }
}

/// A superweapon targeting action the radar keeps, by the armed type's
/// `[SuperWeaponTypes]` index ([`armed_action`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadarSuperWeapon {
    /// Nuke (0x14), index 0.
    Nuke,
    /// LightningStorm (0x26), index 2.
    LightningStorm,
    /// ParaDrop (0x29), index 5.
    ParaDrop,
    /// AmerParaDrop (0x41), index 6.
    AmerParaDrop,
    /// PsychicDominator (0x42), index 7.
    PsychicDominator,
    /// SpyPlane (0x43), index 8.
    SpyPlane,
    /// PsychicReveal (0x48), index 11.
    PsychicReveal,
}

impl RadarSuperWeapon {
    /// The action's name in the ActionType table (`0x007E4C50`), which
    /// `CCINIClass::ReadAction @ 0x00474EE0` matches `Action=` against.
    pub const fn action_name(self) -> &'static str {
        match self {
            Self::Nuke => "Nuke",
            Self::LightningStorm => "LightningStorm",
            Self::ParaDrop => "ParaDrop",
            Self::AmerParaDrop => "AmerParaDrop",
            Self::PsychicDominator => "PsychicDominator",
            Self::SpyPlane => "SpyPlane",
            Self::PsychicReveal => "PsychicReveal",
        }
    }
}

/// What the armed superweapon's index answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Armed {
    Kept(RadarSuperWeapon),
    /// IronCurtain (0x25, index 1) and GeneticConverter (0x44, index 9),
    /// which the keep table drops.
    Dropped,
    /// An index the map does not list (ChronoSphere 3, ChronoWarp 4,
    /// ForceShield 10 and any later one): the selection answers instead.
    Unlisted,
}

/// RadarClass::Action's fixed map from the armed `[SuperWeaponTypes]` index
/// to an action (`0x00653B3A..0x00653C63`). It reads the index, not the
/// type's `Action=`.
const fn armed_action(index: usize) -> Armed {
    match index {
        0 => Armed::Kept(RadarSuperWeapon::Nuke),
        2 => Armed::Kept(RadarSuperWeapon::LightningStorm),
        5 => Armed::Kept(RadarSuperWeapon::ParaDrop),
        6 => Armed::Kept(RadarSuperWeapon::AmerParaDrop),
        7 => Armed::Kept(RadarSuperWeapon::PsychicDominator),
        8 => Armed::Kept(RadarSuperWeapon::SpyPlane),
        11 => Armed::Kept(RadarSuperWeapon::PsychicReveal),
        1 | 9 => Armed::Dropped,
        _ => Armed::Unlisted,
    }
}

/// The action a radar click answers ([`radar_action`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadarAction {
    /// The selection's What_Action the keep table keeps.
    Order(RadarOrder),
    /// Ares: a What_Action answer (native `action`) whose override cursor
    /// (`overrides`) `AllowMinimap` let through, beside what the stock keep
    /// table answers (`vanilla`), which the client's cursor may draw instead
    /// where it draws the same frames.
    Ares {
        action: u8,
        overrides: CursorOverrides,
        vanilla: Option<RadarOrder>,
    },
    /// The armed superweapon's, by its index.
    SuperWeapon(RadarSuperWeapon),
    /// Ares: the armed superweapon's `Cursor` (`launch`, where it may fire)
    /// or `NoCursor`. `vanilla` is the index map's action where an allowed
    /// launch names the armed type through it too, which the client's
    /// cursor may draw instead where it draws the same frames.
    AresSuperWeapon {
        cursor: i32,
        launch: bool,
        vanilla: Option<RadarSuperWeapon>,
    },
    /// VERA minimap beacons ([`with_minimap_beacon`]): the tactical
    /// release's PlaceBeacon (0x3C), which gamemd's radar never answers.
    PlaceBeacon,
}

impl RadarAction {
    /// Whether the release does anything: an Ares superweapon's NoCursor
    /// action (0x7E) reaches each selected Foot's ClickedAction, which takes
    /// it and does nothing (hook `0x4D7524`, 10058390).
    pub fn releases(self) -> bool {
        !matches!(self, Self::AresSuperWeapon { launch: false, .. })
    }

    /// The superweapon action the release hands `BandBox_LeftUp`'s
    /// SPECIAL_PLACE ([`crate::sim::seat_targeting::special_place_type`]).
    pub fn place_action(self) -> Option<PlaceAction<'static>> {
        match self {
            Self::SuperWeapon(super_weapon) => Some(PlaceAction::Stock(super_weapon.action_name())),
            Self::AresSuperWeapon { .. } => Some(PlaceAction::Ares),
            _ => None,
        }
    }
}

/// RadarClass::Action's action at the picked `cell` and `object`, with
/// `armed` the armed superweapon's index; `None` when it has none.
///
/// Without a listed superweapon the selection's best object answers
/// (`SelectBestObjectForAction @ 0x005353D0`): its What_Action on the picked
/// Techno (vt+0x74) or on the Cell (vt+0x70, mouse-over 0), shrouded or not:
/// with Ctrl an armed building's Attack stays over shroud (`0x00447540`).
pub fn radar_action(
    query: &ActionQuery<'_>,
    armed: Option<usize>,
    cell: (u16, u16),
    object: Option<HoverObject>,
) -> Option<RadarAction> {
    // Ares RadarClass_GetMouseAction_CustomSWAction 10034D00 (hook
    // 0x653B3A) asks a handled superweapon before the index map.
    let ares_super_weapon = armed.and_then(|armed| {
        let vanilla = match armed_action(armed) {
            Armed::Kept(super_weapon) => Some(super_weapon),
            Armed::Dropped | Armed::Unlisted => None,
        };
        ares_super_weapon(query, armed, cell, vanilla)
    });
    let action = match armed.map_or(Armed::Unlisted, armed_action) {
        _ if ares_super_weapon.is_some() => ares_super_weapon.flatten(),
        Armed::Kept(super_weapon) => Some(RadarAction::SuperWeapon(super_weapon)),
        Armed::Dropped => None,
        Armed::Unlisted if query.selected.is_empty() => None,
        Armed::Unlisted => {
            let (kind, overrides) = query.selection_action(cell, object);
            // Ares RadarClass_GetMouseAction_AllowMinimap 100583F0 (hook
            // 0x653CA6).
            kind.and_then(|kind| allow_minimap(query, kind, &overrides))
        }
    };
    // Planning Mode (`0x00637AA0`) wants every selected object to take
    // waypoints (`0x00639DA0`).
    if query.planning
        && query
            .sim
            .planning_selection_refusal(query.selected)
            .is_some()
    {
        return None;
    }
    action
}

/// Whether a minimap target click with nothing selected launches the
/// superweapon at `[SuperWeaponTypes]` index `armed` where its targeting
/// allows the cell: [`radar_action`] keeps an action for it (the index map,
/// or Ares `10034D00` with a launch cursor that has radar frames) and that
/// action's SPECIAL_PLACE names this type
/// ([`crate::sim::seat_targeting::special_place_type`]); a stock radar action
/// may name the first type of its action instead.
pub fn radar_launches_super_weapon(rules: &crate::rules::ruleset::RuleSet, armed: usize) -> bool {
    let Some(section) = rules.super_weapon_order.get(armed) else {
        return false;
    };
    let action = match super_weapon_cursor(rules, section, true) {
        Some(cursor) => {
            if rules
                .ares_mouse_cursors()
                .get(cursor)
                .is_none_or(|entry| entry.mini_frame < 0)
            {
                return false;
            }
            RadarAction::AresSuperWeapon {
                cursor,
                launch: true,
                vanilla: None,
            }
        }
        None => match armed_action(armed) {
            Armed::Kept(super_weapon) => RadarAction::SuperWeapon(super_weapon),
            Armed::Dropped | Armed::Unlisted => return false,
        },
    };
    action
        .place_action()
        .and_then(|place| crate::sim::seat_targeting::special_place_type(rules, section, place))
        == Some(section.as_str())
}

/// `RadarClass_GetMouseAction_AllowMinimap @ 100583F0` (hook `0x653CA6`)
/// for a What_Action answer: with an override the radar keeps the action
/// only when its cursor has radar frames (`MiniFrame >= 0`); without one the
/// stock keep table (`0x653CAB`) decides. The stock table alone without Ares.
fn allow_minimap(
    query: &ActionQuery<'_>,
    kind: CursorAction,
    overrides: &CursorOverrides,
) -> Option<RadarAction> {
    let vanilla = RadarOrder::kept(kind);
    let stock = vanilla.map(RadarAction::Order);
    let Some(rules) = query.rules.filter(|rules| rules.ares()) else {
        return stock;
    };
    let Some(action) = overrides.native_action(kind, query.selected.len()) else {
        return stock;
    };
    let Some(cursor) = overrides.override_for(action) else {
        return stock;
    };
    if rules.ares_mouse_cursors().get(cursor)?.mini_frame < 0 {
        return None;
    }
    Some(RadarAction::Ares {
        action,
        overrides: *overrides,
        vanilla,
    })
}

/// The radar's armed Ares superweapon (`RadarClass_GetMouseAction_
/// CustomSWAction @ 10034D00`, hook `0x653B3A`, then `0x653CA6`): kept only
/// when its cursor has radar frames; a disallowed cell keeps no launch.
/// `None` for a type without Ares cursors, and without the Ares
/// superweapons.
fn ares_super_weapon(
    query: &ActionQuery<'_>,
    armed: usize,
    cell: (u16, u16),
    vanilla: Option<RadarSuperWeapon>,
) -> Option<Option<RadarAction>> {
    let rules = query.rules.filter(|rules| rules.ares_form())?;
    let section = rules.super_weapon_order.get(armed)?;
    rules.ares_super_weapon_cursors(section)?;
    let allowed = query
        .viewer
        .zip(query.sim.interner().get(section))
        .is_some_and(|(viewer, sw_type)| {
            query
                .sim
                .super_weapon_target_check(rules, viewer, sw_type, cell, false)
                .is_ok()
        });
    let cursor = super_weapon_cursor(rules, section, allowed)?;
    if rules
        .ares_mouse_cursors()
        .get(cursor)
        .is_none_or(|entry| entry.mini_frame < 0)
    {
        return Some(None);
    }
    // `vanilla`: under `ares_form` SPECIAL_PLACE (hook `0x4AC20C`,
    // `seat_targeting::special_place_type`) names the armed type both for
    // `PlaceAction::Ares` and for `PlaceAction::Stock(name)` when the armed
    // type's own `Action=` is `name`; for any other name it names none. Core
    // sets `vanilla` only under that condition (an allowed launch whose
    // index-map action is the armed type's `Action=`), so the client's path
    // that draws the stock cursor where the Ares one has equal frames
    // launches the same type as the Ares path.
    let vanilla = vanilla.filter(|stock| {
        allowed
            && rules
                .super_weapon(section)
                .is_some_and(|sw| sw.has_action(stock.action_name()))
    });
    Some(Some(RadarAction::AresSuperWeapon {
        cursor,
        launch: allowed,
        vanilla,
    }))
}

/// VERA minimap beacons (`[VERA] MinimapBeacons=`, `docs/minimap-beacons.md`).
/// With nothing selected and no superweapon armed, gamemd's radar answers no
/// action (`0x00653C6A` asks only the selection), so a press in Place Beacon
/// mode just recentres the view. With the option on, that click answers the
/// beacon action the tactical release places (`0x006929AF`, `0x004AC033`).
/// Any action gamemd's radar does answer keeps priority.
pub fn with_minimap_beacon(
    native: Option<RadarAction>,
    enabled: bool,
    beacon_mode: bool,
    nothing_selected: bool,
    super_weapon_armed: bool,
) -> Option<RadarAction> {
    native.or(
        (enabled && beacon_mode && nothing_selected && !super_weapon_armed)
            .then_some(RadarAction::PlaceBeacon),
    )
}

#[cfg(all(test, tests_sim_p_s))]
#[path = "action_tests.rs"]
mod tests;
