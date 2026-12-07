//! Ares cursor overrides written while resolving a seat action.

use super::{ActionQuery, CursorAction as CursorFeedbackKind, HoverObject};
use crate::rules::ares_mouse_cursor::index;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::TargetKind;
/// The native `Action` values the table is keyed by.
pub mod action {
    pub const NONE: u8 = 0x00;
    pub const MOVE: u8 = 0x01;
    pub const NO_MOVE: u8 = 0x02;
    pub const ENTER: u8 = 0x03;
    pub const SELF_DEPLOY: u8 = 0x04;
    pub const ATTACK: u8 = 0x05;
    pub const HARVEST: u8 = 0x06;
    pub const SELECT: u8 = 0x07;
    pub const CAPTURE: u8 = 0x09;
    /// YRpp `Repair`: entering a Grinder or a repair depot.
    pub const REPAIR: u8 = 0x0B;
    pub const SABOTAGE: u8 = 0x10;
    pub const TOTE: u8 = 0x11;
    pub const GUARD_AREA: u8 = 0x1A;
    pub const HEAL: u8 = 0x1B;
    pub const DAMAGE: u8 = 0x1C;
    pub const GREPAIR: u8 = 0x1D;
    pub const NO_DEPLOY: u8 = 0x1E;
    pub const NO_ENTER: u8 = 0x1F;
    pub const NO_GREPAIR: u8 = 0x20;
    pub const TOGGLE_POWER: u8 = 0x21;
    pub const NO_TOGGLE_POWER: u8 = 0x22;
    pub const AREA_ATTACK: u8 = 0x34;
    pub const IVAN_BOMB: u8 = 0x35;
    pub const NO_IVAN_BOMB: u8 = 0x36;
    pub const DETONATE: u8 = 0x37;
    pub const DISARM_BOMB: u8 = 0x39;
    pub const ATTACK_MOVE_NAV: u8 = 0x3E;
    pub const DEMOLISH: u8 = 0x40;
    pub const AIRSTRIKE: u8 = 0x47;
}

/// A superweapon cursor: `SWTypeExt::ExtData::WhatAction @ 10033EB0` for a
/// type with Ares cursors ([`crate::rules::ruleset::RuleSet::
/// ares_super_weapon_cursors`]): `Cursor` over a cell it may fire at (`allowed`: its
/// SW.FireIntoShroud test and its handler's CanFireAt, the shared
/// `super_weapon_target_check`), `NoCursor` elsewhere. Ares sets it as the
/// override of every action (`Actions::Set @ 10057E40`, action -1), so it is
/// the cursor whatever the shroud mode does to the action. `None` for the
/// other types, and without the Ares superweapons. Moved from
/// `app/input/ares_cursor.rs`: the radar keeps the action by its frames.
pub fn super_weapon_cursor(
    rules: &crate::rules::ruleset::RuleSet,
    section: &str,
    allowed: bool,
) -> Option<i32> {
    if !rules.ares_form() {
        return None;
    }
    let cursors = rules.ares_super_weapon_cursors(section)?;
    Some(if allowed {
        cursors.cursor
    } else {
        cursors.no_cursor
    })
}

/// Overrides written during a single What_Action query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorOverrides {
    table: [i32; 0x4A],
    answered_capture: bool,
}

impl Default for CursorOverrides {
    fn default() -> Self {
        Self {
            table: [0; 0x4A],
            answered_capture: false,
        }
    }
}

impl CursorOverrides {
    /// `Actions::SetCursor @ 10057E20`: override `action`'s cursor (entry
    /// `action + 1`), shroud mode 0.
    pub fn set_cursor(&mut self, cursor: i32, action: u8) {
        if let Some(entry) = self.table.get_mut(usize::from(action) + 1) {
            *entry = cursor;
        }
    }

    pub fn note_capture(&mut self) {
        self.answered_capture = true;
    }

    pub fn answered_capture(&self) -> bool {
        self.answered_capture
    }

    pub fn override_for(&self, action: u8) -> Option<i32> {
        self.table
            .get(usize::from(action) + 1)
            .copied()
            .filter(|&cursor| cursor != 0)
    }

    /// The native action of a What_Action answer, as `10057F10` receives
    /// it. With more than one object selected an out-of-range Attack reaches
    /// its switch as action 6, the vanilla fall-through into Harvest's
    /// cursor. Moved from `app/input/ares_cursor.rs`: the radar's
    /// `AllowMinimap` gate reads it as the tactical cursor does.
    pub fn native_action(&self, kind: CursorFeedbackKind, selected_count: usize) -> Option<u8> {
        use CursorFeedbackKind as Kind;
        use action::*;
        Some(match kind {
            Kind::Default => NONE,
            Kind::Select | Kind::FriendlyUnit | Kind::FriendlyStructure => SELECT,
            Kind::Move => MOVE,
            Kind::AttackMove => ATTACK_MOVE_NAV,
            Kind::GuardArea => GUARD_AREA,
            Kind::EnemyUnit | Kind::EnemyStructure => ATTACK,
            Kind::EnemyOutOfRange if selected_count == 1 => ATTACK,
            Kind::EnemyOutOfRange | Kind::Harvest => HARVEST,
            Kind::Invalid => NO_MOVE,
            Kind::NoIvanBomb => NO_IVAN_BOMB,
            Kind::Enter if self.answered_capture() => CAPTURE,
            Kind::Enter => ENTER,
            Kind::EnterTunnel => 0x23,
            Kind::Grind => REPAIR,
            Kind::NoEnter => NO_ENTER,
            Kind::Tote => TOTE,
            Kind::Heal => HEAL,
            Kind::EngineerDamage => DAMAGE,
            Kind::RepairAction(true) => GREPAIR,
            Kind::RepairAction(false) => NO_GREPAIR,
            Kind::Demolish => SABOTAGE,
            Kind::WeaponDemolish => DEMOLISH,
            Kind::AirStrike => AIRSTRIKE,
            Kind::IvanBomb => IVAN_BOMB,
            Kind::DisarmBomb => DISARM_BOMB,
            Kind::Detonate => DETONATE,
            Kind::Deploy => SELF_DEPLOY,
            Kind::NoDeploy => NO_DEPLOY,
            Kind::AresAction(_) => return None,
        })
    }
}
/// The hooks the best object's What_Action reaches before its own rungs:
/// the Techno entry's Move/NoMove and Enter/Repair/NoEnter (`0x6FFEC0`,
/// `0x700600`) and, over itself as the lone selection, the self-deploy
/// cursors (`0x7000CD`, `0x7400F0`). The query's table starts empty
/// (`MouseClass_Update_Reset @ 100583C0`, hook `0x5BDDC0`) and holds what
/// these hooks wrote.
pub fn what_action_entry(
    query: &ActionQuery<'_>,
    best_id: Option<u64>,
    hover_object: Option<HoverObject>,
) -> CursorOverrides {
    let mut overrides = CursorOverrides::default();
    let (Some(actor_id), Some(rules)) = (best_id, query.rules) else {
        return overrides;
    };
    let sim = query.sim;
    let cursors_of = |id: u64| {
        sim.entities()
            .get(id)
            .and_then(|entity| sim.interner().object_type(entity.type_ref(), rules))
            .map(|object| *object.ares_cursors())
    };
    let Some(actor) = cursors_of(actor_id) else {
        return overrides;
    };
    // Ares' EMP deployer hook returns at Infantry What_Action's entry
    // (`0x0051E3B0`), before the Techno What_Action that holds these hooks.
    if hover_object
        .and_then(HoverObject::techno)
        .is_some_and(|hover| {
            super::context_order::ares_emp_deployer_refuses_itself(
                sim,
                rules,
                actor_id,
                hover.stable_id,
            )
        })
    {
        return overrides;
    }
    overrides.set_cursor(actor.move_, action::MOVE);
    overrides.set_cursor(actor.no_move, action::NO_MOVE);
    let Some(target_id) = hover_object
        .and_then(HoverObject::techno)
        .map(|hover| hover.stable_id)
    else {
        return overrides;
    };
    if let Some(target) = cursors_of(target_id) {
        overrides.set_cursor(target.enter, action::REPAIR);
        overrides.set_cursor(target.enter, action::ENTER);
        overrides.set_cursor(target.no_enter, action::NO_ENTER);
    }
    if target_id == actor_id && query.selected.len() == 1 {
        overrides.set_cursor(actor.deploy, action::AREA_ATTACK);
        overrides.set_cursor(actor.deploy, action::SELF_DEPLOY);
        overrides.set_cursor(actor.no_deploy, action::NO_DEPLOY);
        let bunker = sim
            .entities()
            .get(actor_id)
            .filter(|entity| entity.category() == crate::map::entities::EntityCategory::Unit)
            .and_then(|entity| entity.bunker.link().installed_in());
        if let Some(bunker) = bunker.and_then(cursors_of) {
            overrides.set_cursor(bunker.deploy, action::SELF_DEPLOY);
        }
    }
    overrides
}

/// The Attack cursors of the best object's answer: its weapon's
/// `Cursor.Attack` where Techno's What_Action returns Attack (`0x70055D`,
/// `0x700AA8`), then 10057F10's own test, `Cursor.AttackOutOfRange` for a
/// lone selection out of range.
pub fn what_action_attack(
    query: &ActionQuery<'_>,
    best_id: Option<u64>,
    target: TargetKind,
    kind: CursorFeedbackKind,
    overrides: &mut CursorOverrides,
) {
    let out_of_range = match kind {
        CursorFeedbackKind::EnemyUnit | CursorFeedbackKind::EnemyStructure => false,
        CursorFeedbackKind::EnemyOutOfRange => true,
        _ => return,
    };
    let (Some(actor_id), Some(rules)) = (best_id, query.rules) else {
        return;
    };
    overrides.set_cursor(
        attack_cursor(query, rules, actor_id, target, false),
        action::ATTACK,
    );
    if out_of_range && query.selected.len() == 1 {
        overrides.set_cursor(
            attack_cursor(query, rules, actor_id, target, true),
            action::ATTACK,
        );
    }
}

/// `TechnoExt::GetAttackCursor @ 10044A80`: the selected weapon's
/// `Cursor.Attack` or `Cursor.AttackOutOfRange`, or the vanilla Attack and
/// AttackOutOfRange cursors without a weapon.
fn attack_cursor(
    query: &ActionQuery<'_>,
    rules: &RuleSet,
    actor_id: u64,
    target: TargetKind,
    out_of_range: bool,
) -> i32 {
    use crate::sim::combat::combat_weapon::{
        attacker_facts, get_weapon, select_weapon_against_in_query,
    };
    let sim = query.sim;
    let weapon = sim.entities().get(actor_id).and_then(|actor| {
        let object = sim.interner().object_type(actor.type_ref(), rules)?;
        let (weapon, _) = select_weapon_against_in_query(
            rules,
            actor,
            object,
            &attacker_facts(actor, object),
            Some(&target),
            sim.entities(),
            sim.terrain_objects(),
            sim.overlay_grid(),
            sim.session().binary_frame(),
            sim.interner(),
            None,
            Some(sim.house_alliances()),
        )?;
        get_weapon(actor, object, weapon, sim.entities(), rules, sim.interner())
    });
    match (weapon, out_of_range) {
        (Some(weapon), false) => weapon.ares_cursors.attack,
        (Some(weapon), true) => weapon.ares_cursors.attack_out_of_range,
        (None, false) => index::ATTACK,
        (None, true) => index::ATTACK_OUT_OF_RANGE,
    }
}

/// `InfantryClass_GetActionOnObject_Saboteur @ 10025FC0` (`0x51EE6B`): the
/// infiltration's Capture with the building's `Cursor.Spy` for a spy and
/// Sabotage (0x5D) for a saboteur, while Ares plays.
pub fn infiltration(
    sim: &crate::sim::world::Simulation,
    rules: &RuleSet,
    infantry_id: u64,
    building_id: u64,
    overrides: &mut CursorOverrides,
) {
    use crate::sim::world::InfiltrateAction;
    if !rules.ares() {
        return;
    }
    match sim.infiltrate_action(infantry_id, building_id, rules) {
        InfiltrateAction::Spy => {
            if let Some(building) = sim
                .entities()
                .get(building_id)
                .and_then(|entity| sim.interner().object_type(entity.type_ref(), rules))
            {
                overrides.set_cursor(building.ares_cursors().spy, action::CAPTURE);
            }
        }
        InfiltrateAction::Sabotage => overrides.set_cursor(index::SABOTAGE, action::CAPTURE),
        _ => {}
    }
    overrides.note_capture();
}
