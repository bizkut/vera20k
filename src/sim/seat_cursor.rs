//! Shared cursor-action inputs and resolution for a seat.

use crate::sim::combat;

#[path = "seat_cursor_ares.rs"]
pub mod ares_cursor;
use crate::sim::seat_interface as context_order;

#[path = "seat_cursor_action.rs"]
mod action;
#[cfg(feature = "test-support")]
pub use action::infantry_weapon_feedback;
pub use action::{
    ActionQuery, capability_cursor_for_hover, empty_cell_cursor, force_fire_feedback,
    ivan_attack_feedback, promote_attack_move_feedback, terrain_object_feedback,
    unforced_cell_attack_feedback, what_action_on_cell,
};

/// The seat's queued tactical order mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderMode {
    Move,
    AttackMove,
}
/// What the object resolver measures its candidates' distance to.
///
/// gamemd's resolver takes a cell *or* an object: with a cell it measures to the
/// cell centre at ground level, with an object to that object's GetCoords.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionDistanceTarget {
    /// Cell centre, in cell coordinates.
    CellCentre(u16, u16),
    /// A specific object's GetCoords: a Techno's or a Terrain object's.
    Object(u64),
}

/// `SelectBestObjectForAction @ 0x005353D0`: the one selected object whose
/// action drives the cursor and the click for the whole selection
/// (DisplayClass::DetermineAction `0x00692634`, `0x00692655`). Each object
/// scores (`0x00535435..0x0053549C`):
///   0 — berserk (`+0x298`), so every calm object outranks it;
///   1 — disabled (`vt+0x37C`: EMP, or a Unit's death frames);
///   2 — unarmed (`Is_Armed`, `vt+0x2AC`);
///   3 — an armed building;
///   4 — any other armed object;
///   5 — one whose `GetWeaponDamageValue(-1)` is positive.
///
/// A higher score always wins; an equal one only when strictly nearer. The
/// distance is `Sqrt_Approx` of `(dx² + dz²) + dy²` through ftol
/// (`0x00535532..0x00535557`), from the object's GetCoords (`vt+0x48`) to the
/// cell centre at height 0 when a cell was supplied, else to the target
/// object's GetCoords.
pub fn select_best_for_action(
    sim: &crate::sim::world::Simulation,
    selected: &[u64],
    target: ActionDistanceTarget,
    rules: Option<&crate::rules::ruleset::RuleSet>,
) -> Option<u64> {
    use crate::map::entities::EntityCategory;
    use crate::sim::combat::combat_weapon::{is_armed, weapon_damage_value};
    use crate::sim::movement::ground_pose::object_get_coords;

    let terrain = sim.resolved_terrain();
    let target_point = match target {
        ActionDistanceTarget::CellCentre(cx, cy) => {
            let centre = |cell: u16| i32::from(cell) * 256 + 128;
            [centre(cx), centre(cy), 0]
        }
        ActionDistanceTarget::Object(id) => {
            let cells = terrain.map(crate::map::resolved_terrain::NativeCellQuery::canonical);
            let coords = crate::sim::movement::ground_pose::target_get_coords(
                combat::TargetKind::Entity(id),
                sim.entities(),
                sim.voxel_anims(),
                sim.terrain_objects(),
                cells.as_ref(),
            )?;
            [coords.x, coords.y, coords.z]
        }
    };

    let mut best_id: Option<u64> = None;
    let mut best_priority: i32 = -1;
    let mut best_dist = i32::MAX;

    for &sid in selected {
        let Some(entity) = sim.entities().get(sid) else {
            continue;
        };
        let obj = rules.and_then(|r| sim.interner().object_type(entity.type_ref(), r));
        let priority = if entity.berserk.is_active() {
            0
        } else if entity.is_immobilized(sim.session().binary_frame() as i32) {
            // Firestorm 2.0's ranker `0x004E86F0` asks Is_Immobilized, which
            // also ranks a webbed infantryman 1 (`0x004D5B10`).
            1
        } else if !obj.zip(rules).is_some_and(|(obj, rules)| {
            is_armed(entity, obj, sim.entities(), rules, sim.interner())
        }) {
            2
        } else if entity.category() == EntityCategory::Structure {
            3
        } else if obj.zip(rules).is_some_and(|(obj, rules)| {
            weapon_damage_value(entity, obj, sim.entities(), rules, sim.interner()) > 0
        }) {
            5
        } else {
            4
        };

        let coords = object_get_coords(entity, terrain);
        let dist = crate::util::native_x87::sqrt_approx_length([
            coords.x.wrapping_sub(target_point[0]),
            coords.z.wrapping_sub(target_point[2]),
            coords.y.wrapping_sub(target_point[1]),
        ]);

        if priority > best_priority || (priority == best_priority && dist < best_dist) {
            best_priority = priority;
            best_dist = dist;
            best_id = Some(sid);
        }
    }
    best_id
}
/// A picked Techno or Terrain object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoverObject {
    Techno(HoverTargetKindWithId),
    /// A Terrain object, reached only through the clicked cell's list.
    Terrain(u64),
}

impl HoverObject {
    pub fn techno(self) -> Option<HoverTargetKindWithId> {
        match self {
            Self::Techno(target) => Some(target),
            Self::Terrain(_) => None,
        }
    }

    /// The object's id in the shared runtime-object namespace.
    pub fn id(self) -> u64 {
        match self {
            Self::Techno(target) => target.stable_id,
            Self::Terrain(id) => id,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoverTargetKindWithId {
    pub kind: HoverTargetKind,
    pub stable_id: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoverTargetKind {
    FriendlyUnit,
    FriendlyStructure,
    EnemyUnit,
    EnemyStructure,
    HiddenEnemy,
}

/// The action answered by the selection, independent of cursor art.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorAction {
    Default,
    Select,
    Move,
    AttackMove,
    GuardArea,
    FriendlyUnit,
    FriendlyStructure,
    EnemyUnit,
    EnemyStructure,
    EnemyOutOfRange,
    Harvest,
    Invalid,
    Deploy,
    NoDeploy,
    Enter,
    EnterTunnel,
    Grind,
    NoEnter,
    Tote,
    Heal,
    EngineerDamage,
    RepairAction(bool),
    Demolish,
    WeaponDemolish,
    AirStrike,
    IvanBomb,
    NoIvanBomb,
    DisarmBomb,
    Detonate,
    AresAction(u16),
}

/// DetermineAction's no-selection arm (`0x00692673`, entered when the
/// selection count at `[0xA8ECC8]` is 0) answers Select for a selectable
/// picked Techno, regardless of ownership, and action 0 otherwise.
pub fn no_selection_cursor(hover: Option<&HoverTargetKindWithId>) -> Option<CursorAction> {
    match hover.map(|h| h.kind) {
        Some(
            HoverTargetKind::FriendlyUnit
            | HoverTargetKind::EnemyUnit
            | HoverTargetKind::FriendlyStructure
            | HoverTargetKind::EnemyStructure,
        ) => Some(CursorAction::Select),
        _ => None,
    }
}

/// DetermineAction (`0x0069274C..0x00692778`) refuses a picked building
/// frozen in FogOfWar and a Techno retaining the mission-only flag.
pub fn no_selection_refuses_select(
    entity: &crate::sim::game_entity::GameEntity,
    fog: Option<&crate::sim::vision::FogState>,
    player: Option<crate::sim::intern::InternedId>,
) -> bool {
    (entity.category() == crate::map::entities::EntityCategory::Structure
        && fog
            .zip(player)
            .is_some_and(|(fog, player)| fog.is_object_fogged(player, entity.stable_id())))
        || entity.is_mission_only()
}

/// Classify a previously admitted pick for the named house. This does not
/// perform picking or visibility admission; callers must do that first.
pub fn hover_object_by_id(
    sim: &crate::sim::world::Simulation,
    stable_id: u64,
    house: crate::sim::intern::InternedId,
) -> Option<HoverObject> {
    let entity = sim.entities().get(stable_id)?;
    let is_structure = entity.category() == crate::map::entities::EntityCategory::Structure;
    // What_Action asks the actor's house (Is_Ally_ByObject4F9A90 at 7003C4).
    let is_friendly = crate::map::houses::is_allied_with(
        sim.house_alliances().as_map(),
        sim.interner().resolve(house),
        sim.interner().resolve(entity.owner()),
    );
    let kind = match (is_friendly, is_structure) {
        (true, true) => HoverTargetKind::FriendlyStructure,
        (true, false) => HoverTargetKind::FriendlyUnit,
        (false, true) => HoverTargetKind::EnemyStructure,
        (false, false) => HoverTargetKind::EnemyUnit,
    };
    Some(HoverObject::Techno(HoverTargetKindWithId {
        kind,
        stable_id,
    }))
}
