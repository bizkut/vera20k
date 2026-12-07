//! Ares 3.0 action cursors (`src/Misc/Actions.cpp`, `src/Ext/Techno/
//! Hooks.Cursor.cpp` of the restored source).
//!
//! Ares keeps a table of cursor overrides keyed by action
//! (`Actions::CursorOverrides`, Ares.dll `100C1E58`): entry 0 overrides every
//! action, entry `action + 1` one action, each with a shroud mode. The
//! What_Action hooks write it while the best selected object answers the
//! cursor's action, `MouseClass_Update_Reset @ 100583C0` (hook `0x5BDDC0`)
//! empties it every frame, and `DisplayClass_SetAction_CustomCursor @
//! 10057F10` (hook `0x4AB35A`) replaces `SetCursorFromAction`'s switches with
//! one that reads it before the action's own cursor. VERA asks the What_Action
//! port once per cursor query, so each query starts from an empty
//! [`CursorOverrides`] ([`crate::sim::seat_cursor::ares_cursor::what_action_entry`]) and returns the table it wrote
//! beside its answer, for the cursor readers to take.
//!
//! The writers are the hooks that name a cursor:
//! - `TechnoClass_GetActionOnObject_Cursors @ 1004C990` (`0x6FFEC0`) and
//!   `TechnoClass_GetActionOnCell_Cursors @ 1004C920` (`0x700600`): the
//!   object's `Cursor.Move`/`Cursor.NoMove`, the hovered Techno's
//!   `Cursor.Enter` (Enter and Repair) and `Cursor.NoEnter`.
//! - `TechnoClass_GetActionOnObject_AttackCursor @ 1004C960` (`0x70055D`),
//!   `TechnoClass_GetActionOnCell_AttackCursor @ 1004C900` (`0x700AA8`) and
//!   10057F10's own range test: the selected weapon's `Cursor.Attack`, or its
//!   `Cursor.AttackOutOfRange` for a lone selection out of range
//!   (`TechnoExt::GetAttackCursor @ 10044A80`).
//! - `TechnoClass_GetActionOnObject_SelfDeployCursor @ 1004CA20` (`0x7000CD`)
//!   and `UnitClass_GetActionOnObject_SelfDeployCursor_Bunker @ 1004CA70`
//!   (`0x7400F0`): `Cursor.Deploy`/`Cursor.NoDeploy`, a bunkered unit's
//!   bunker's `Cursor.Deploy`.
//! - `InfantryClass_GetActionOnObject_Saboteur @ 10025FC0` (`0x51EE6B`): the
//!   building's `Cursor.Spy` for a spy, Sabotage (0x5D) for a saboteur;
//!   `..._CanCapture @ 10049690` (`0x51E7BF`): TakeVehicle (0x5C);
//!   `..._EngineerOverFriendlyBuilding @ 10025420` (`0x51E635`): RepairTrench
//!   (0x5E) over a rubble; `..._MultiEngineerB @ 10025550` (`0x51E5E1`):
//!   EngineerDamage (0x57).
//! - `SWTypeExt::ExtData::WhatAction @ 10033EB0` (via `0x6CEF84` and the
//!   radar's `0x653B3A`): a handled superweapon's `Cursor`/`NoCursor` as the
//!   override of every action.
//!
//! `RadarClass_GetMouseAction_AllowMinimap @ 100583F0` (`0x653CA6`) lets the
//! radar keep an overridden action only when its cursor has radar frames.
//!
//! The superweapon cursors are superweapon code and follow
//! [`RuleSet::ares_form`], as the superweapons do; the other hooks
//! follow [`RuleSet::ares`]. Only Rules read the Ares way hold the scenario's
//! `[MouseCursors]` lines and `Cursor.*` keys, so a game Ares plays in whose
//! Rules were read the stock way shows the cursors Ares draws without them.
//! The match cursor draws through the list whenever either switch is on
//! ([`draws_through_list`]).
//!
//! The action query owns the override table in core; cursor art stays in
//! the client. No simulation state, RNG draw or hash depends on the table.

use crate::app::types::{CursorFeedbackKind, CursorId};
use crate::rules::ares_mouse_cursor::{MouseCursors, index};
use crate::rules::ruleset::RuleSet;
use crate::sim::seat_radar::action::{RadarOrder, RadarSuperWeapon};

use crate::sim::seat_cursor::ares_cursor::action;
/// Whether the match cursor draws every cursor through the `[MouseCursors]`
/// list (`MouseClass_UpdateCursor @ 10007AC0`, hook `0x5BDC8C`;
/// `render::cursor_atlas::build_ares_software_cursor`): whenever a hook here
/// may name one of its entries, so while Ares plays or its superweapons are
/// on.
pub(crate) fn draws_through_list(rules: &RuleSet) -> bool {
    rules.ares() || rules.ares_form()
}

use crate::sim::seat_cursor::ares_cursor::CursorOverrides;

trait CursorPresentation {
    fn cursor_from_action(&self, action: u8, shrouded: bool, lead_moves_to_shroud: bool) -> i32;
    fn native_action(&self, kind: CursorFeedbackKind, selected_count: usize) -> Option<u8>;
}

impl CursorPresentation for CursorOverrides {
    /// 10057F10, past its Attack range test (made where the table is
    /// written): the cursor of `action` over a shrouded cell or not. Over
    /// shroud a mode-0 override, like none, lets the shroud switch remap the
    /// action first; the override of the resulting action wins over its table
    /// cursor.
    fn cursor_from_action(
        &self,
        action: u8,
        shrouded: bool,
        lead_moves_to_shroud: bool,
    ) -> i32 {
        let action = if shrouded {
            shrouded_action(action, lead_moves_to_shroud)
        } else {
            action
        };
        self.override_for(action)
            .unwrap_or_else(|| action_cursor(action))
    }

    /// The native action of a What_Action answer, as 10057F10 receives it
    /// ([`CursorOverrides::native_action`]); the on-line mode's TogglePower
    /// cursors are the client's own answers.
    fn native_action(&self, kind: CursorFeedbackKind, selected_count: usize) -> Option<u8> {
        match kind {
            CursorFeedbackKind::TogglePower(true) => Some(action::TOGGLE_POWER),
            CursorFeedbackKind::TogglePower(false) => Some(action::NO_TOGGLE_POWER),
            kind => CursorOverrides::native_action(self, kind.what_action()?, selected_count),
        }
    }
}

/// 10057F10's shroud switch (`10058230`/`1005825C`): NoMove moves when the
/// first selected object's type has MoveToShroud.
fn shrouded_action(action: u8, lead_moves_to_shroud: bool) -> u8 {
    match action {
        0x02 if lead_moves_to_shroud => 0x01,
        0x03
        | 0x04
        | 0x06..=0x09
        | 0x0B
        | 0x10
        | 0x12
        | 0x13
        | 0x15..=0x19
        | 0x1C
        | 0x1D
        | 0x23
        | 0x30
        | 0x34..=0x38
        | 0x3A
        | 0x3B
        | 0x40
        | 0x47 => 0x00,
        0x05 => 0x01,
        0x0A | 0x20 => 0x0F,
        0x0C | 0x0D => 0x0E,
        0x21 => 0x22,
        0x24 => 0x1F,
        0x28 => 0x27,
        0x3D => 0x07,
        0x41 => 0x29,
        other => other,
    }
}

/// 10057F10's action table (`100582A4`/`10058340`), the vanilla switch
/// (`0x004AB884`) with Ares' own cursors for Tote, TogglePower and
/// NoTogglePower, Detonate's row for Detonate/DetonateAll and none for
/// Damage.
fn action_cursor(action: u8) -> i32 {
    match action {
        0x01 => index::MOVE,
        0x02 | 0x36 => index::NO_MOVE,
        0x03 | 0x09 | 0x0B | 0x23 => index::ENTER,
        0x04 | 0x34 => index::DEPLOY,
        0x05 => index::ATTACK,
        0x06 => index::ATTACK_OUT_OF_RANGE,
        0x07 | 0x08 | 0x3D => 0x11,
        0x0A => 0x22,
        0x0C => 0x1E,
        0x0D => 0x1F,
        0x0E => 0x20,
        0x0F | 0x20 => 0x23,
        0x10 | 0x40 => 0x34,
        0x11 => index::TOTE,
        0x14 => index::NUKE,
        0x1A => 0x16,
        0x1B | 0x2A..=0x2F | 0x31..=0x33 => index::DISALLOWED,
        0x1D => index::REPAIR,
        0x1E => index::NO_DEPLOY,
        0x1F => index::NO_ENTER,
        0x21 => index::TOGGLE_POWER,
        0x22 => index::NO_TOGGLE_POWER,
        0x25 => index::IRON_CURTAIN,
        0x26 => index::LIGHTNING_STORM,
        0x27 | 0x28 => index::CHRONOSPHERE,
        0x29 | 0x41 => index::PARA_DROP,
        0x35 => index::IVAN_BOMB,
        0x37 | 0x38 => index::DETONATE,
        0x39 => 0x3B,
        0x3C => 0x4E,
        0x3E | 0x3F => 0x47,
        0x42 => index::PSYCHIC_DOMINATOR,
        0x43 => index::SPY_PLANE,
        0x44 => index::GENETIC_MUTATOR,
        0x45 => index::FORCE_SHIELD,
        0x46 => index::NO_FORCE_SHIELD,
        0x47 => 0x52,
        0x48 => index::PSYCHIC_REVEAL,
        _ => index::DEFAULT,
    }
}

/// The tactical cursor of a What_Action answer: the Ares cursor 10057F10
/// picks when it draws other frames than the row the stock id draws, else
/// `kind`. A `none` cursor (-1) faults in Ares; VERA keeps the stock cursor.
/// `kind` without Ares. `overrides` is the table the query answering `kind`
/// wrote.
pub(crate) fn tactical(
    kind: CursorFeedbackKind,
    overrides: &CursorOverrides,
    selected_count: usize,
    rules: Option<&RuleSet>,
) -> CursorFeedbackKind {
    let (Some(action), Some(rules)) = (
        CursorPresentation::native_action(overrides, kind, selected_count),
        rules.filter(|rules| rules.ares()),
    ) else {
        return kind;
    };
    let cursors = rules.ares_mouse_cursors();
    let cursor = overrides.cursor_from_action(action, false, false);
    let (Ok(index), Some(drawn_set)) = (u16::try_from(cursor), drawn(cursors, cursor, false))
    else {
        return kind;
    };
    let stock = crate::app::input::cursor::cursor_id_for_feedback(kind)
        .and_then(crate::render::cursor_atlas::vanilla_row)
        .and_then(|(row, mini)| drawn(cursors, i32::from(row), mini));
    if stock == Some(drawn_set) {
        kind
    } else {
        CursorFeedbackKind::AresAction(index)
    }
}

/// The frames, interval and hotspot an entry draws for its main or radar
/// set (`0x5BDC8C`); `None` outside the list.
fn drawn(cursors: &MouseCursors, cursor: i32, mini: bool) -> Option<[i32; 5]> {
    let entry = cursors.get(cursor)?;
    let (frame, count) = if mini && entry.mini_frame >= 0 {
        (entry.mini_frame, entry.mini_count)
    } else {
        (entry.frame, entry.count)
    };
    Some([frame, count, entry.interval, entry.hot_x, entry.hot_y])
}

/// The radar cursor 10057F10 draws for an action `AllowMinimap` kept
/// (`RadarClass_GetMouseAction_AllowMinimap @ 100583F0`, hook `0x653CA6`;
/// [`crate::sim::seat_radar::action::RadarAction::Ares`]): its override over
/// a mapped or a shrouded Cell, or the stock keep table's cursor (`vanilla`)
/// where that draws the same frames in both.
pub(crate) fn radar_order_cursor(
    action: u8,
    overrides: &CursorOverrides,
    vanilla: Option<RadarOrder>,
    shrouded: bool,
    lead: bool,
    rules: Option<&RuleSet>,
) -> CursorId {
    let (main, under_shroud) = (
        overrides.cursor_from_action(action, false, lead),
        overrides.cursor_from_action(action, true, lead),
    );
    if let (Some(vanilla), Some(rules)) = (vanilla, rules) {
        let cursors = rules.ares_mouse_cursors();
        let stock = |shrouded: bool| {
            let (row, mini) = crate::render::cursor_atlas::vanilla_row(
                crate::app::input::radar::order_cursor(vanilla, shrouded, lead),
            )?;
            drawn(cursors, i32::from(row), mini)
        };
        if stock(false) == drawn(cursors, main, true)
            && stock(true) == drawn(cursors, under_shroud, true)
        {
            return crate::app::input::radar::order_cursor(vanilla, shrouded, lead);
        }
    }
    cursor_id(if shrouded { under_shroud } else { main }, true)
}

/// The radar cursor for an armed Ares superweapon
/// ([`crate::sim::seat_radar::action::RadarAction::AresSuperWeapon`]): its
/// `Cursor`/`NoCursor`, or the index map's targeting cursor (`vanilla`, an
/// allowed launch of the armed type) where that draws the same frames.
pub(crate) fn radar_super_weapon_cursor(
    cursor: i32,
    vanilla: Option<RadarSuperWeapon>,
    rules: Option<&RuleSet>,
) -> CursorId {
    if let (Some(vanilla), Some(rules)) = (vanilla, rules) {
        let cursors = rules.ares_mouse_cursors();
        let stock = crate::render::cursor_atlas::vanilla_row(
            crate::app::input::radar::super_weapon_cursor(vanilla),
        )
        .and_then(|(row, mini)| drawn(cursors, i32::from(row), mini));
        if stock.is_some() && stock == drawn(cursors, cursor, true) {
            return crate::app::input::radar::super_weapon_cursor(vanilla);
        }
    }
    cursor_id(cursor, true)
}


/// The cursor a [`CursorFeedbackKind::AresAction`] or superweapon override
/// draws: its list entry's main set. A negative or out-of-list cursor draws
/// the arrow, where Ares faults.
pub(crate) fn cursor_id(cursor: i32, mini: bool) -> CursorId {
    u16::try_from(cursor).map_or(CursorId::Default, |index| CursorId::Ares { index, mini })
}

#[cfg(all(test, tests_app_input_a_c))]
#[path = "ares_cursor_tests.rs"]
mod tests;
