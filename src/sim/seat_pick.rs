//! Seat-facing picking: the point pick and the band-box rule over draw spans.
//!
//! Moved from `app/input/entity_pick.rs` (RFC 0002 E10, phase 5). Native
//! addresses: `Tactical::PickObjectAtScreenPoint @ 0x006DA380`,
//! `DisplayClass::ProcessClickCoords @ 0x00692300`, `Tactical::Select_These @
//! 0x006DA5C0`. Core cannot read the client's presentation frame, so a
//! headless seat computes each object's [`ScreenSpan`] from simulation state;
//! the windowed client passes the spans of its presentation frame.
//!
//! ## Dependency rules
//! - Part of sim/; reads simulation state only. No window, GPU or audio.

use crate::map::entities::EntityCategory;
use crate::rules::ruleset::RuleSet;
use crate::sim::entity_store::EntityStore;
use crate::sim::intern::InternedId;
use crate::sim::occupancy::CellObjectMember;
use crate::sim::seat_cursor::{HoverObject, HoverTargetKindWithId};
use crate::sim::vision::FogState;

/// The simulation's house table, as the picker needs it: owner → player state.
pub type HouseStates = crate::sim::houses::Houses;
use crate::sim::world::ControlProjection;

/// Where a record draws and is picked, in world screen pixels: the column
/// from its body down to anything it draws below it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScreenSpan {
    pub x: f32,
    pub top: f32,
    pub bottom: f32,
}

impl ScreenSpan {
    /// The span of a live object, from its entity anchor and ion-blast lift;
    /// an aircraft's shadow reaches to the ground below it.
    pub fn of_entity(entity: &crate::sim::game_entity::GameEntity) -> Self {
        let [x, y] = {
            let (x, y) = crate::sim::visual_position::screen_position(entity);
            [x, y]
        };
        Self::of_parts(x, y, f32::from(entity.ion_blast_lift_pixels()), entity)
    }

    /// The span from a captured frame's anchor and visual lift.
    pub fn of_parts(
        x: f32,
        y: f32,
        visual_lift: f32,
        entity: &crate::sim::game_entity::GameEntity,
    ) -> Self {
        Self::of_record(x, y, visual_lift, entity.category(), &entity.position)
    }

    /// [`Self::of_parts`] from the frame record's captured fields.
    pub fn of_record(
        x: f32,
        y: f32,
        visual_lift: f32,
        category: EntityCategory,
        position: &crate::sim::components::Position,
    ) -> Self {
        let lifted = y - visual_lift;
        let (top, bottom) = (y.min(lifted), y.max(lifted));
        if category != EntityCategory::Aircraft {
            return Self { x, top, bottom };
        }
        // An aircraft's shadow lies on the ground straight below it
        // (`aircraft_shadow::pose`), a rocket's lower again by its height:
        // never past twice the body's height above its Z = 0 point.
        let [world_x, world_y] = crate::sim::movement::ground_pose::position_world_xy(position);
        let (_, ground) = crate::util::lepton::absolute_leptons_to_screen(world_x, world_y, 0);
        Self {
            x,
            top: top.min(ground),
            bottom: bottom.max(2.0 * ground - y),
        }
    }
}

/// The encounter order and spans a pick or band rule reads for one frame.
/// `order` is Tactical's draw order; `spans` is aligned with it.
#[derive(Clone, Debug, Default)]
pub struct PickFrame {
    pub order: Vec<u64>,
    pub spans: Vec<ScreenSpan>,
}

impl PickFrame {
    pub fn new(order: Vec<u64>, spans: Vec<ScreenSpan>) -> Self {
        debug_assert_eq!(order.len(), spans.len());
        Self { order, spans }
    }

    /// The seat's own frame: every display member in Tactical's draw order,
    /// each object's span computed from simulation state.
    pub fn of_simulation(sim: &crate::sim::world::Simulation, rules: Option<&RuleSet>) -> Self {
        let mut order = Vec::new();
        let mut spans = Vec::new();
        for (_, id) in sim.display_draw_order(rules) {
            let Some(entity) = sim.entities().get(id) else {
                continue;
            };
            order.push(id);
            spans.push(ScreenSpan::of_entity(entity));
        }
        Self { order, spans }
    }

    pub fn span(&self, id: u64) -> Option<ScreenSpan> {
        self.order
            .iter()
            .position(|candidate| *candidate == id)
            .map(|index| self.spans[index])
    }
}

/// Selection uses the last prepared presentation sample, not a temporary
/// mutation of authoritative entities. Native callers/tests retain raw geometry.
pub trait PickSource: Copy {
    fn entities(&self) -> &EntityStore;
    fn terrain(&self) -> Option<&crate::map::resolved_terrain::ResolvedTerrainGrid> {
        None
    }
    /// Last displayed unit anchor in projected world pixels, independent of camera motion.
    fn painted_anchor(&self, _id: u64) -> Option<[f32; 2]> {
        None
    }
    /// Type facts are supplied by the live presentation view. Bare stores used
    /// for Tactical6DA380 fixtures have no rules and leave Display's gate open.
    fn type_invisible(&self, _entity: &crate::sim::game_entity::GameEntity) -> bool {
        false
    }
    /// A Building whose type has `InvisibleInGame=` (Type+0x1701).
    /// `AppendVisibleBuildingSelectables @ 0x006D9CE0` never registers one
    /// (0x006D9D5E..0x006D9D6C), so neither the point pick's anchor pass nor
    /// the band scan meets it.
    fn invisible_in_game_building(&self, _entity: &crate::sim::game_entity::GameEntity) -> bool {
        false
    }
    fn screen_position(&self, entity: &crate::sim::game_entity::GameEntity) -> (f32, f32) {
        crate::sim::visual_position::screen_position(entity)
    }
    /// The cell's ground-list head the point picker falls back to. A bare
    /// EntityStore has no cell lists.
    fn first_ground_cell_object(&self, _cell: (u16, u16)) -> Option<CellObjectMember> {
        None
    }
    /// The cell's first Building (`Look_up_building_in_cell @ 0x0047C520`)
    /// when the session plays with FogOfWar (Scenario bit `0x1000`). A bare
    /// EntityStore has neither.
    fn fog_of_war_cell_building(&self, _cell: (u16, u16)) -> Option<u64> {
        None
    }
    /// Has the presentation left this object out of the draw plan? No pick
    /// may find what is not drawn. Only VERA's translucent fog does this;
    /// native draws every object and lets the A buffer darken it.
    fn conceals(&self, _entity: &crate::sim::game_entity::GameEntity) -> bool {
        false
    }
    /// `HouseClass::IsHumanPlayer @ 0x0050B6F0` of the object's owning house,
    /// the one owner test on the band path. `DisplayClass::BandBox_LeftUp @
    /// 0x004AB9B0` hands the per-object callback `0x004AC2B0` to the band
    /// walk (`0x004ABCE6` → `0x006D9FF0`, which normalises the rectangle and
    /// calls `Tactical::Select_These @ 0x006DA5C0` at `0x006DA05A`). The walk
    /// calls that callback for every live drawn object inside the rectangle
    /// (`0x006DA67E..0x006DA684`, `0x006DA729`), and the callback
    /// asks `+0x3C` GetOwningHouse (`0x004AC2B5`) then `0x50B6F0` of it
    /// (`0x004AC2BE..0x004AC2C5`) before the selectability virtuals `+0x138`
    /// and `+0x13C`, the limbo byte `+0x81` and `Select` `+0x14C`. The
    /// callback-less arm of Select_These asks the same question
    /// (`0x006DA6B3..0x006DA6C7`). Nothing on this path compares the owner
    /// with the local player's House pointer, so a campaign House flagged
    /// `PlayerControl=yes` (SOV04's Germans, Premier Romanov's owner)
    /// band-selects exactly like the player's own House.
    ///
    /// Band and shift-click use ControlProjection::can_order (0x0050B6F0).
    /// TypeSelect uses ControlProjection::can_select, including the narrower
    /// mode-zero PlayerControl test (0x00732580, 0x00732770, 0x006DA770).
    /// A bare EntityStore leaves the caller's exact-owner fallback in place.
    fn selection_control(&self) -> Option<ControlProjection<'_>> {
        None
    }
    /// `Techno+0x41A` for `viewer`; a bare store keeps the local byte.
    fn owned_by_viewer(
        &self,
        entity: &crate::sim::game_entity::GameEntity,
        _viewer: InternedId,
    ) -> bool {
        entity.seldom.discovery.owned_by_current_house()
    }
}

impl PickSource for &EntityStore {
    fn entities(&self) -> &EntityStore {
        self
    }
}

pub trait PickWorld: PickSource {
    fn simulation(&self) -> &crate::sim::world::Simulation;
    /// The rules the Ground draw order reads (`Simulation::ground_draw_order`).
    fn rules(&self) -> Option<&RuleSet> {
        None
    }
}

impl PickSource for &crate::sim::world::Simulation {
    fn terrain(&self) -> Option<&crate::map::resolved_terrain::ResolvedTerrainGrid> {
        self.resolved_terrain()
    }
    fn entities(&self) -> &EntityStore {
        crate::sim::world::Simulation::entities(self)
    }
    fn first_ground_cell_object(&self, cell: (u16, u16)) -> Option<CellObjectMember> {
        crate::sim::world::Simulation::first_ground_cell_object(self, cell)
    }
    fn fog_of_war_cell_building(&self, cell: (u16, u16)) -> Option<u64> {
        if !self.session().game_options().fog_of_war {
            return None;
        }
        self.occupancy().first_building_on_layer(
            cell.0,
            cell.1,
            crate::sim::movement::locomotor::MovementLayer::Ground,
        )
    }
    fn selection_control(&self) -> Option<ControlProjection<'_>> {
        Some(self.control_projection())
    }
}

/// A named seat's view of the simulation for the selection policy: the same
/// world, with the seat's `ControlProjection` answering ownership gates.
#[derive(Clone, Copy)]
pub struct SeatWorld<'a> {
    pub sim: &'a crate::sim::world::Simulation,
    pub rules: Option<&'a RuleSet>,
    pub control: ControlProjection<'a>,
}

impl<'a> SeatWorld<'a> {
    pub fn new(
        sim: &'a crate::sim::world::Simulation,
        rules: Option<&'a RuleSet>,
        control: ControlProjection<'a>,
    ) -> Self {
        Self {
            sim,
            rules,
            control,
        }
    }
}

impl PickSource for SeatWorld<'_> {
    fn terrain(&self) -> Option<&crate::map::resolved_terrain::ResolvedTerrainGrid> {
        self.sim.resolved_terrain()
    }
    fn entities(&self) -> &EntityStore {
        self.sim.entities()
    }
    fn first_ground_cell_object(&self, cell: (u16, u16)) -> Option<CellObjectMember> {
        self.sim.first_ground_cell_object(cell)
    }
    fn fog_of_war_cell_building(&self, cell: (u16, u16)) -> Option<u64> {
        <&crate::sim::world::Simulation as PickSource>::fog_of_war_cell_building(&self.sim, cell)
    }
    fn selection_control(&self) -> Option<ControlProjection<'_>> {
        Some(self.control.clone())
    }
    fn owned_by_viewer(
        &self,
        entity: &crate::sim::game_entity::GameEntity,
        viewer: InternedId,
    ) -> bool {
        owned_by_viewer(self.sim, entity, viewer)
    }
    fn type_invisible(&self, entity: &crate::sim::game_entity::GameEntity) -> bool {
        object_type_invisible(self.sim, self.rules, entity)
    }
    fn invisible_in_game_building(&self, entity: &crate::sim::game_entity::GameEntity) -> bool {
        object_invisible_in_game_building(self.sim, self.rules, entity)
    }
}

/// The object's type has `Invisible=` (Type+0xC9A): `ProcessClickCoords
/// @ 0x00692300` drops a nonlocal pick of it (`0x0069256B..0x0069257F`). One
/// rule for every pick source that has rules: the windowed client's
/// presented world and a named seat's.
pub fn object_type_invisible(
    sim: &crate::sim::world::Simulation,
    rules: Option<&RuleSet>,
    entity: &crate::sim::game_entity::GameEntity,
) -> bool {
    rules
        .and_then(|rules| sim.object_type(entity.type_ref(), rules))
        .is_some_and(|object| object.invisible)
}

/// A Building whose type has `InvisibleInGame=` (Type+0x1701), which
/// `AppendVisibleBuildingSelectables @ 0x006D9CE0` never registers
/// (`0x006D9D5E..0x006D9D6C`). One rule for every pick source with rules.
pub fn object_invisible_in_game_building(
    sim: &crate::sim::world::Simulation,
    rules: Option<&RuleSet>,
    entity: &crate::sim::game_entity::GameEntity,
) -> bool {
    entity.category() == EntityCategory::Structure
        && rules
            .and_then(|rules| sim.object_type(entity.type_ref(), rules))
            .is_some_and(|object| object.invisible_in_game)
}

impl PickWorld for SeatWorld<'_> {
    fn simulation(&self) -> &crate::sim::world::Simulation {
        self.sim
    }
    fn rules(&self) -> Option<&RuleSet> {
        self.rules
    }
}

impl PickWorld for &crate::sim::world::Simulation {
    fn simulation(&self) -> &crate::sim::world::Simulation {
        self
    }
}

/// Elliptical distance threshold for picking objects at a screen point.
/// `dx*dx + 0.5*dy*dy < 200` with 0.5 Y-weight compensating for isometric projection.
const PICK_DISTANCE_THRESHOLD: f32 = 200.0;
/// Y-axis weight in the elliptical pick distance formula.
const PICK_Y_WEIGHT: f32 = 0.5;

/// Returns `dx² + 0.5 * dy²` — an ellipse wider vertically than horizontally.
fn pick_distance_sq(dx: f32, dy: f32) -> f32 {
    dx * dx + PICK_Y_WEIGHT * dy * dy
}

/// The point pick's score of an anchor `(dx, dy)` world pixels from the
/// point: [`pick_distance_sq`] truncated to an integer, as
/// [`pick_object_at_point`] compares it (a lower score is nearer; equal
/// scores tie). The screen object layers rank a bin's objects by it.
pub fn pick_distance(dx: f32, dy: f32) -> i32 {
    pick_distance_sq(dx, dy) as i32
}

/// The object under the cursor that DetermineAction sees, for the cursor and
/// the click. ProcessClickCoords692515 calls TacticalPick6DA380 once before
/// passing that same identity to DetermineAction and LeftUp693271/69328B:
/// a Techno classified for the local player, or a Terrain object.
pub fn hover_object_at_point(
    source: impl PickWorld,
    frame: Option<&PickFrame>,
    world_x: f32,
    world_y: f32,
    local_owner: &str,
    ignore_visibility: bool,
) -> Option<HoverObject> {
    let sim = source.simulation();
    let fog = (!ignore_visibility).then_some(sim.fog());
    let pick = |order: &mut dyn Iterator<Item = &u64>| {
        pick_object_at_point(
            source,
            order,
            fog,
            sim.interner().get(local_owner),
            world_x,
            world_y,
            sim.resolved_terrain(),
        )
    };
    let full_order = || {
        sim.display_draw_order(source.rules())
            .into_iter()
            .map(|(_, id)| id)
    };
    let picked = match frame {
        Some(frame) => {
            let filtered: Vec<u64> = frame
                .order
                .iter()
                .zip(&frame.spans)
                .filter(|(id, span)| {
                    // The committed span can already be past a unit the player
                    // still sees under the cursor. Keep native encounter order.
                    may_pick(**span, world_x, world_y)
                        || source.painted_anchor(**id).is_some_and(|[x, y]| {
                            pick_distance_sq(x - world_x, y - world_y) < PICK_DISTANCE_THRESHOLD
                        })
                })
                .map(|(id, _)| *id)
                .collect();
            pick(&mut filtered.iter())
        }
        None => {
            let ids: Vec<u64> = full_order().collect();
            pick(&mut ids.iter())
        }
    };
    let stable_id = match picked? {
        CellObjectMember::Entity(id) => id,
        CellObjectMember::Terrain(id) => return Some(HoverObject::Terrain(id)),
    };
    crate::sim::seat_cursor::hover_object_by_id(sim, stable_id, sim.interner().get(local_owner)?)
}

/// Whether an object whose span is `span` can win the pick at `x`, `y`: its
/// pick point lies in the span, and `dx² + 0.5·dy² < 200`
/// ([`PICK_DISTANCE_THRESHOLD`]) needs `|dx|` under 14.2 and `|dy|` under 20.
fn may_pick(span: ScreenSpan, x: f32, y: f32) -> bool {
    (span.x - x).abs() < 15.0 && y > span.top - 21.0 && y < span.bottom + 21.0
}

/// The Techno [`hover_object_at_point`] finds, for consumers that answer a
/// Terrain object under the cursor as its cell.
pub fn hover_target_at_point(
    source: impl PickWorld,
    frame: Option<&PickFrame>,
    world_x: f32,
    world_y: f32,
    local_owner: &str,
    ignore_visibility: bool,
) -> Option<HoverTargetKindWithId> {
    hover_object_at_point(
        source,
        frame,
        world_x,
        world_y,
        local_owner,
        ignore_visibility,
    )?
    .techno()
}

/// BandBox_LeftUp's toggle arm (action 8) runs only while the first selected
/// object's House passes IsHumanPlayer (`0x004ABD35..0x004ABD57`,
/// `0x0050B6F0`); otherwise the click becomes action 7, which unselects all
/// (`0x004ABE4A`) before it selects, with or without T held (`0x004ABE67`).
pub(crate) fn first_selected_is_players(
    source: impl PickSource,
    current_selection: &[u64],
    local_owner: Option<&str>,
    interner: Option<&crate::sim::intern::StringInterner>,
) -> bool {
    current_selection
        .first()
        .and_then(|id| source.entities().get(*id))
        .is_some_and(|entity| match (local_owner, interner) {
            (Some(owner), Some(names)) => source
                .selection_control()
                .map(|control| control.can_order(entity.owner()))
                .unwrap_or_else(|| names.resolve(entity.owner()).eq_ignore_ascii_case(owner)),
            _ => true,
        })
}

/// Did the band box catch anything at all?
///
/// gamemd asks this before it clears the selection, and the question is far
/// looser than "which objects join the selection": it walks the drawn-object
/// list and accepts any live object inside the rectangle — no owner filter, no
/// `Selectable=`, no limbo or docked test. A rectangle holding nothing but enemy
/// units, or a single building, still counts as caught and still replaces the
/// selection. A rectangle holding nothing at all leaves the selection untouched
/// and the release falls through to the ordinary click/action path.
///
/// Limbo is the one exclusion, and it is a registration property rather than a
/// filter: an object without map presence is never in the drawn-object list, so
/// a passenger inside a transport cannot make a rectangle "non-empty".
///
/// The list is not shroud-filtered. Mobile objects append themselves from
/// inside their own draw routine (`UnitClass::DrawIt` registers at
/// `0x0073CF6B`), which the object loop `0x006D8DB0` reaches with no shroud
/// test, the shroud only masking their pixels; buildings are appended in bulk
/// from the whole building array. A rectangle over black shroud therefore
/// catches an enemy beneath it and replaces the selection. The loop's FogOfWar
/// test, `MapClass::IsFogged @ 0x005865E0`, always answers no, so FogOfWar
/// changes nothing here.
///
/// The registration helper (`0x006D9EF0`) is called only from draw routines:
/// `UnitClass::DrawIt`, `InfantryClass::DrawIt` (its two draw paths),
/// `AircraftClass::Draw_It` and the VeinholeMonster's draw (`0x0074D558`,
/// Tiberian Sun content). Nothing outside a draw routine registers an object.
pub fn band_rect_contains_drawn_object(
    source: impl PickSource,
    encounter_order: &[u64],
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
) -> bool {
    let entities = source.entities();
    encounter_order.iter().any(|id| {
        let Some(entity) = entities.get(*id) else {
            return false;
        };
        if !entity.lifecycle.object_alive() || entity.lifecycle.in_limbo() {
            return false;
        }
        let (sx, sy) = source.screen_position(entity);
        if !(sx >= min_x && sx <= max_x && sy >= min_y && sy <= max_y) {
            return false;
        }
        if entity.category() == EntityCategory::Structure {
            // Bulk-registered, shroud or no shroud, frozen in fog or not:
            // AppendVisibleBuildingSelectables 0x006D9CE0 tests only +0x90,
            // +0x74 and InvisibleInGame (Type+0x1701, 0x006D9D5E..0x006D9D6C).
            // Translucent fog leaves that alone; a frozen building's
            // FoggedObject still draws in both fog modes.
            return !source.invisible_in_game_building(entity);
        }
        !source.conceals(entity)
    })
}

/// `Techno+0x41A` for a viewer: the network callback classifies ownership by
/// the viewer's house; the offline current house keeps its retained byte, and
/// another offline house falls back to exact ownership.
pub(crate) fn owned_by_viewer(
    sim: &crate::sim::world::Simulation,
    entity: &crate::sim::game_entity::GameEntity,
    viewer: InternedId,
) -> bool {
    if sim.session().execution_topology().is_lockstep() {
        entity.owner() == viewer
    } else if sim.session().current_house() == Some(viewer) {
        entity.seldom.discovery.owned_by_current_house()
    } else {
        entity.owner() == viewer
    }
}

/// Whether `Tactical::PickObjectAtScreenPoint @ 0x006DA380` considers a
/// Techno under the cursor: alive and out of limbo, and, unless the player
/// owns it (`+0x41A`), not cloaked (CloakState 2) or with the cell of its
/// GetCoords (`0x006DA425`) under the player's sensors. `+0x41A` is the owned-by-the-local-player byte
/// (`TechnoClass::PointerExpired @ 0x007077C0` clears it with `pOwner`), so
/// an ally's cloaked object is not exempt. `DisplayClass::ProcessClickCoords`
/// asks the cloak test again of the object it returns (`0x00692529..0x0069257F`),
/// and that one object is what both DetermineAction and BandBox_LeftUp get
/// (`ScrollClass::HandleMouseMessage`, `0x00693271` → `0x0069328B`). So an
/// unsensed submerged submarine is no object to hover, click or select.
///
/// Without fog (sandbox full visibility) or a known player, only the first
/// part applies. ProcessClickCoords also drops its chosen nonlocal object's
/// TypeInvisible (`+0xC9A`, `0x0069256B..0x0069257F`) after the scan; that
/// gate is applied after the winner below. Building's InvisibleInGame can
/// derive this byte too. Tooltips retain their separately repeated gate.
pub fn pick_admits_object(
    owned_by_viewer: bool,
    entity: &crate::sim::game_entity::GameEntity,
    fog: Option<&FogState>,
    player: Option<InternedId>,
) -> bool {
    if !entity.lifecycle.object_alive() || entity.lifecycle.in_limbo() {
        return false;
    }
    let (Some(fog), Some(player)) = (fog, player) else {
        return true;
    };
    //6DA3FF reads retained Techno+41A. Its owner classifies this at
    // InitManagers6F3F43 and ChangeOwner70173B; save/load preserves the byte.
    // A named seat reads the byte its own house owns.
    owned_by_viewer
        || !entity.cloak().is_some_and(|cloak| cloak.is_fully_cloaked())
        || fog.senses_object_for_house(player, entity)
}

/// Would the local player see this object drawn right now? Presentation's
/// screen-selection rule ([`crate::sim::seat_pick::object_shown_to_owner`]).
///
/// Deliberately distinct from the eligibility gate's visibility tail: with no
/// fog state at all (the sandbox full-visibility switch) everything is drawn,
/// where the eligibility gate falls back to an owner test.
pub(crate) fn is_drawn_for_local_owner(
    fog: Option<(&FogState, &crate::map::houses::HouseAllianceMap)>,
    local_owner: Option<&str>,
    entity_owner: &str,
    entity: &crate::sim::game_entity::GameEntity,
    local_owner_id: Option<InternedId>,
    terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
) -> bool {
    let Some((fog, alliances)) = fog else {
        // Sandbox full visibility: everything is drawn.
        return true;
    };
    object_shown_to_owner(
        local_owner,
        local_owner_id,
        fog,
        alliances,
        &entity.position,
        entity_owner,
        false,
        terrain,
    )
}

/// Resolve a band-box release into the selection snapshot to commit.
///
/// Three outcomes, matching the native release:
/// * `None` — the rectangle caught no drawn object (or a shift-drag added
///   nothing). The selection is left exactly as it was.
/// * `Some(list)` — the rectangle caught something. A plain drag replaces the
///   selection with the eligible members; a shift drag **adds** them.
///
/// A rectangle that caught something but nothing eligible — a box over an enemy
/// patrol, say — returns an empty list, because the native clear runs before the
/// per-object filter does.
/// Shared prefix of Techno6FC030, used by band, TypeSelect and N/M.
/// Its final virtual+138 call belongs to `Simulation::object_is_selectable`.
/// N/M invokes that owner during its candidate walk; every selection mutation
/// invokes it at final admission. The older band/type candidate builders lack
/// world context for the disguise branch and retain that candidate-tail gap
/// until their held migration resumes.
///
/// A single click reaches an object through a shorter chain than a band box
/// does: only the band path asks `CanBeSelectedNow`, which refuses an object
/// that is enslaved, powered down, linked into a bunker, or radio-docked on a
/// building. The docked clause is the one players feel — it keeps the miner
/// unloading on the refinery pad out of a box dragged across the base, while a
/// direct click on that same miner still selects it.
///
/// The radio-dock clause is a **pair** of tests, and both halves matter: the
/// dock flag alone is not enough, the object also has to be standing on a
/// building. That second half is what keeps the rule narrow — the same flag is
/// raised on a vehicle leaving a war factory, and such a vehicle stops being
/// refused the moment it drives clear of the factory footprint, exactly as the
/// native cell lookup behaves.
///
/// The enslaved test reads the slave-owner pointer (`TechnoClass+0x2DC`,
/// `SlaveLink::owner`), which a freed slave no longer carries; a
/// mind-controlled unit is a different field in the original and is
/// deliberately not tested here.
///
/// Native +2E4 is the occupant on a Building and the installed-in link on a
/// Foot. The Foot approach marker remains separate from its installed link.
///
/// The powered-down clause reads byte `+0x1C8` (`0x006FC041`), and it is NOT a
/// deploy-transition flag. An exhaustive instruction search finds exactly three
/// writers — the `TechnoClass` constructor (`0x006F2C9A`), Deactivate
/// (`0x0070FD62`, Ghidra's `OnDeployBegin`) and Reactivate
/// (`0x0070FC6D`/`0x0070FC7A`, Ghidra's `OnUndeployComplete`), reached only from
/// `HouseClass::LostPoweredCenter`, `Removed_From_Game`,
/// `UnitClass::Per_Cell_Process` and `RobotTanksBackOnline`. So it is a *latch*
/// held for as long as a Robot Tank is offline for want of a Robot Control
/// Center (`GameEntity::deactivated`, owned by `sim::powered_unit`), never
/// raised by an infantry deploy toggle or an ordinary MCV deploy: a GI in its
/// deploy animation stays band-selectable.
pub fn selection_dynamic_prefix(
    entity: &crate::sim::game_entity::GameEntity,
    entities: &EntityStore,
    rules: Option<&RuleSet>,
    interner: Option<&crate::sim::intern::StringInterner>,
) -> bool {
    // BuildingClass::CanBeSelectedNow459C00 calls the existing type query
    // Is1x1WithUndeploy465D40 before the shared Techno6FC030 prefix below.
    let building = entity.category() == EntityCategory::Structure;
    // Ares 3.0 10013CF0 (hook 0x00459C03): `MassSelectable=` overrides
    // that answer ([`ObjectType::band_selectable`]).
    if building
        && !rules
            .zip(interner)
            .and_then(|(rules, interner)| rules.object(interner.resolve(entity.type_ref())))
            .is_some_and(|object| object.band_selectable())
    {
        return false;
    }
    if entity.seldom.slave.owner().is_some() || entity.deactivated.is_offline() {
        return false;
    }
    let bunker_linked = if building {
        entity.bunker.occupant().is_some()
    } else {
        entity.bunker.link().installed_in().is_some()
    };
    if bunker_linked {
        return false;
    }
    if entity.seldom.tether.partner().is_some()
        && building_covers_cell(entities, entity.position.rx(), entity.position.ry())
    {
        return false;
    }
    true
}

/// Techno virtual+64, original6F32D0. Discovery is retained +41B, not the
/// current fog tile or viewport. House50B6F0 owns campaign/current-house policy.
/// This gate does not read Alive, Foot+6AD or Techno+270; later virtuals do.
pub fn is_seat_selectable_object(
    sim: &crate::sim::world::Simulation,
    viewer: InternedId,
    control: &ControlProjection<'_>,
    rules: Option<&RuleSet>,
    entity: &crate::sim::game_entity::GameEntity,
) -> bool {
    entity.health.current() > 0
        && !entity.lifecycle.in_limbo()
        && entity.in_playfield()
        && entity.category() != EntityCategory::Structure
        && crate::sim::world::lifecycle::techno_discovered_by_viewer(
            sim.entities(),
            sim.session(),
            sim.houses(),
            entity.stable_id(),
            viewer,
        )
        && type_is_selectable(sim.interner().resolve(entity.type_ref()), rules)
        && control.can_order(entity.owner())
}

/// Does a building's footprint cover this cell? The native lookup asks the cell
/// itself; VERA has no cell→occupier index on this path, so the building list is
/// walked instead. It only runs for an object that already carries the dock
/// flag, which is a handful of objects in a normal match.
///
/// A destroyed building is skipped as well as a limboed one: the native cell
/// occupier is cleared the moment the building leaves the map, so a dead
/// refinery must not keep the miner standing on its pad out of a band box.
///
/// Read the existing marked-footprint owner. Bounding rectangles must not hide
/// tethered units standing in a hole of an Ares custom foundation.
pub(crate) fn building_covers_cell(entities: &EntityStore, rx: u16, ry: u16) -> bool {
    entities.values().any(|candidate| {
        if candidate.category() != EntityCategory::Structure
            || candidate.lifecycle.in_limbo()
            || !candidate.lifecycle.object_alive()
        {
            return false;
        }
        candidate.footprint_contains_cell((rx, ry))
    })
}

/// The entity [`pick_object_at_point`] finds; a Terrain object counts as no
/// entity.
pub fn pick_entity_at_point<'a>(
    source: impl PickSource,
    encounter_order: impl IntoIterator<Item = &'a u64>,
    fog: Option<&FogState>,
    local_owner: Option<&str>,
    world_x: f32,
    world_y: f32,
    interner: Option<&crate::sim::intern::StringInterner>,
    terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
) -> Option<u64> {
    let player = local_owner.and_then(|o| interner.and_then(|i| i.get(o)));
    match pick_object_at_point(
        source,
        encounter_order,
        fog,
        player,
        world_x,
        world_y,
        terrain,
    )? {
        CellObjectMember::Entity(id) => Some(id),
        CellObjectMember::Terrain(_) => None,
    }
}

/// `Tactical::PickObjectAtScreenPoint @ 0x006DA380`, with the cloak test
/// ProcessClickCoords repeats on its result (`0x00692529..0x0069257F`).
///
/// A shrouded clicked cell picks nothing (`DisplayClass::ProcessClickCoords @
/// 0x00692300`, `0x00692480`). Neither does one whose first Building is
/// frozen in FogOfWar (Building `+0x6E7`, `0x006924A4..0x006924FA`), so the
/// live building and any unit on that cell stay out of reach. That arm's
/// IsFogged for a cell without a Building is `0x005865E0`, which always
/// answers false. Otherwise the nearest admitted
/// registered object wins on `ftol(dx² + 0.5·dy²) < 200`, the first in
/// `encounter_order` on a tie. With none, the pick is the head of the clicked
/// cell's ground list (`CellClass+0xE4`, `0x006DA4B8..0x006DA4FB`): a
/// building over its whole foundation, a unit standing beyond the ellipse, or
/// a Terrain object. The bridge-deck list (`+0xE8`) is never read. An
/// unadmitted head picks nothing; the pick never looks behind it. An object
/// VERA's translucent fog leaves undrawn ([`PickSource::conceals`]) is not
/// admitted either. An InvisibleInGame building is never registered
/// ([`PickSource::invisible_in_game_building`]): only the cell fallback can
/// reach one, and the TypeInvisible gate below then refuses it.
///
/// Residual: the anchor pass scores only entities. Native also scores a
/// registered Terrain object whose type has `IsVeinhole=` (`+0x2B4`);
/// VERA reaches one only through its cell.

pub fn pick_object_at_point<'a>(
    source: impl PickSource,
    encounter_order: impl IntoIterator<Item = &'a u64>,
    fog: Option<&FogState>,
    player: Option<InternedId>,
    world_x: f32,
    world_y: f32,
    terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
) -> Option<CellObjectMember> {
    let entities = source.entities();
    let cells = terrain.map(|terrain| terrain as &dyn crate::map::terrain::TacticalCellLookup);
    let click_cell = world_point_to_cell(world_x, world_y, cells);
    if let (Some(fog), Some(player)) = (fog, player) {
        let (rx, ry) = click_cell;
        if cell_visibility_for_local_owner(Some(player), Some(fog), rx, ry, false, terrain)
            == CellVisibilityState::Shrouded
            || source
                .fog_of_war_cell_building(click_cell)
                .is_some_and(|building| fog.is_object_fogged(player, building))
        {
            return None;
        }
    }
    let mut best: Option<(u64, i32)> = None;

    for &stable_id in encounter_order {
        let Some(entity) = entities.get(stable_id) else {
            continue;
        };
        // Native6DA380 tests lifecycle/cloak after the clicked Cell gate;
        // it does not repeat a raw anchor-cell shroud or discovery test.
        // VERA-only order: the distance test comes first, and only an
        // object that would become the nearest asks the admission tests.
        // They only read, so the winner is the same.
        let (sx, sy) = source.screen_position(entity);
        let distance = pick_distance(sx - world_x, sy - world_y);
        if distance < PICK_DISTANCE_THRESHOLD as i32
            && best.is_none_or(|(_, best_distance)| distance < best_distance)
            && pick_admits_object(
                source.owned_by_viewer(entity, player.unwrap_or_default()),
                entity,
                fog,
                player,
            )
            && !source.conceals(entity)
            && !source.invisible_in_game_building(entity)
        {
            best = Some((entity.stable_id(), distance));
        }
    }

    let picked = if let Some((stable_id, _)) = best {
        Some(CellObjectMember::Entity(stable_id))
    } else {
        match source.first_ground_cell_object(click_cell)? {
            CellObjectMember::Entity(id) => entities
                .get(id)
                .filter(|entity| {
                    pick_admits_object(
                        source.owned_by_viewer(entity, player.unwrap_or_default()),
                        entity,
                        fog,
                        player,
                    ) && !source.conceals(entity)
                })
                .map(|_| CellObjectMember::Entity(id)),
            terrain => Some(terrain),
        }
    }?;
    // DisplayClass::ProcessClickCoords @0x00692300, 0x0069252D..0x00692585:
    // after Tactical::PickObjectAtScreenPoint6DA380 and its cell fallback,
    // TypeInvisible+0xC9A clears the winner unless Techno+0x41A is set.
    // Source: retail gamemd.exe instructions. Never retry objects behind it.
    match picked {
        CellObjectMember::Entity(id) => {
            let entity = entities.get(id)?;
            (source.owned_by_viewer(entity, player.unwrap_or_default())
                || !source.type_invisible(entity) && !faded_out_unsensed(entity, fog, player))
            .then_some(picked)
        }
        CellObjectMember::Terrain(_) => Some(picked),
    }
}

/// ProcessClickCoords' Building arm (`0x00692585..0x006925E6`): a nonlocal
/// Building faded out (`+0x6ED` 15) is no object unless the player's sensors
/// cover the cell of its GetCoords (vt+0x48, `CellClass::SensorCountForHouse
/// @ 0x004870D0`). DetermineAction (`0x006926DB..0x0069272C`) and
/// BandBox_LeftUp (`0x004ABE18..0x004ABE48`, through vt+0x328) repeat this
/// test on the object it returns.
fn faded_out_unsensed(
    entity: &crate::sim::game_entity::GameEntity,
    fog: Option<&FogState>,
    player: Option<InternedId>,
) -> bool {
    entity.category() == EntityCategory::Structure
        && entity.building_cloak_stage() == 15
        && fog
            .zip(player)
            .is_some_and(|(fog, player)| !fog.senses_object_for_house(player, entity))
}

/// Final object admission shared by selection callers. Ownership and the
/// band/TypeSelect dynamic virtual are caller gates: an ordinary discovered
/// nonlocal click may reach this gate, the band collects the candidates whose
/// House `IsHumanPlayer` admits ([ControlProjection::can_order]), and
/// TypeSelect collects only exact-local candidates. Newly selected objects
/// still have to be alive, present, statically selectable, and outside
/// active warp-out.

pub(crate) fn static_selection_gate(
    entity: &crate::sim::game_entity::GameEntity,
    entity_type: &str,
    rules: Option<&RuleSet>,
    require_playfield_membership: bool,
) -> bool {
    entity.lifecycle.object_alive()
        // `0x006F32D3`: no Health — a crashing aircraft falls alive at 0.
        && entity.health.current() > 0
        && !entity.lifecycle.in_limbo()
        && !entity.is_warped_out()
        // The mouse/type caller's aggregate admission includes +0x3D5.
        // This helper is not the complete virtual+64; see its owner above.
        // The app supplies the live MapClass authority gate;
        // headless selection fixtures leave it disabled.
        && (!require_playfield_membership || entity.in_playfield())
        && type_is_selectable(entity_type, rules)
}

pub(crate) fn type_is_selectable(entity_type: &str, rules: Option<&RuleSet>) -> bool {
    rules.is_none_or(|r| r.object(entity_type).is_none_or(|obj| obj.selectable))
}

/// The band callback `0x004AC2B0` in VERA's order: the owning House's
/// `IsHumanPlayer` (`0x004AC2BE`, see [ControlProjection::can_order])
/// and then the static admission. A world without a local player keeps the
/// band open to every owner, as the headless fixtures always have; a source
/// without a house table falls back to exact local-owner identity.
pub(crate) fn is_local_band_candidate(
    control: Option<&ControlProjection<'_>>,
    local_owner: Option<&str>,
    entity_owner: &str,
    entity: &crate::sim::game_entity::GameEntity,
    entity_type: &str,
    rules: Option<&RuleSet>,
    require_playfield_membership: bool,
) -> bool {
    local_owner.is_none_or(|local| {
        control
            .map(|control| control.can_order(entity.owner()))
            .unwrap_or_else(|| entity_owner.eq_ignore_ascii_case(local))
    }) && static_selection_gate(entity, entity_type, rules, require_playfield_membership)
}

/// `MapClass` point -> cell as the tactical inverse resolves it
/// (`ScreenPixelToCell @ 0x006D6590`), rounded and clamped at zero the way
/// every tactical click owner takes it: the windowed client's cursor and an
/// API seat's screen action name the clicked cell through this one owner.
/// Off-map sentinel behaviour is not modelled: a click above or left of the
/// map lands on row or column 0.
pub fn world_point_to_cell(
    world_x: f32,
    world_y: f32,
    cells: Option<&dyn crate::map::terrain::TacticalCellLookup>,
) -> (u16, u16) {
    let inverse = crate::map::terrain::screen_to_cell_tactical_inverse(
        world_x,
        world_y,
        crate::map::terrain::TacticalInverseContext {
            cells,
            viewport_offset_x: 0.0,
            viewport_offset_y: 0.0,
        },
    );
    let (iso_rx, iso_ry) = match inverse {
        crate::map::terrain::TacticalInverseResult::Cell { rx, ry }
        | crate::map::terrain::TacticalInverseResult::Fallback { rx, ry } => (rx, ry),
    };
    (
        iso_rx.round().max(0.0) as u16,
        iso_ry.round().max(0.0) as u16,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellVisibilityState {
    Visible,
    Shrouded,
}

/// Is `owner`'s object at `pos` shown to the local player? The one rule
/// VERA's translucent fog and input picking (TypeSelect's screen stage,
/// translucent pick concealment) share; callers keep their own
/// full-visibility switch. Screen selection and the band preflight take no
/// shroud test (`TacticalClass::AddSelectable @ 0x006D9EF0`).
///
/// Without a known local player everything is shown. The local player's
/// allies, as its house counts them, always are (VERA's policy, with no native
/// ally test). Anyone else's object needs an explored anchor cell no hostile
/// gap covers; `current_sight_only` (translucent fog under FogOfWar) also
/// needs the viewer's current sight there.
pub fn object_shown_to_owner(
    local_owner: Option<&str>,
    local_owner_id: Option<InternedId>,
    fog: &FogState,
    alliances: &crate::map::houses::HouseAllianceMap,
    pos: &crate::sim::components::Position,
    owner: &str,
    current_sight_only: bool,
    terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
) -> bool {
    let Some(local_owner) = local_owner else {
        return true;
    };
    crate::map::houses::is_allied_with(alliances, local_owner, owner)
        || fog.shows_objects_to(
            local_owner_id.unwrap_or_default(),
            pos.rx(),
            pos.ry(),
            current_sight_only,
            terrain,
        )
}

/// VERA's translucent fog removes the A buffer's native concealment, so what
/// it used to black out must leave the draw plan instead. Terrain stays
/// visible, but an enemy cell shows no object until the viewer actually sees
/// it; friendly and allied objects always draw.
pub fn translucent_fog_conceals_cell(
    viewer: Option<InternedId>,
    fog: Option<&FogState>,
    rx: u16,
    ry: u16,
    fog_of_war: bool,
    terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
) -> bool {
    let (Some(viewer), Some(fog)) = (viewer, fog) else {
        return false;
    };
    !fog.shows_objects_to(viewer, rx, ry, fog_of_war, terrain)
}

/// [`object_shown_to_owner`] as VERA's translucent fog applies it to one live
/// object: everyone but the viewer's allies follows the viewer's sight at the
/// anchor cell, current sight under FogOfWar.
///
/// Native draws such an object and lets the A buffer darken it: the IsFogged
/// gates of `Tactical_ObjectRenderingLoop @ 0x006D8DB0` (`0x006D8FDA`,
/// `0x006D920E`, `0x006D929F`, `0x006D965D`) call `MapClass::IsFogged @
/// 0x005865E0`, which is `xor al, al; ret 4`. Its click stays pickable too:
/// `DisplayClass::ProcessClickCoords @ 0x00692300` refuses the pick under
/// FogOfWar (`0x006924A4..0x006924FA`) only for a fogged Building (`+0x6E7`)
/// on the clicked cell, and otherwise asks that same stub.
pub fn translucent_fog_conceals(
    sim: &crate::sim::world::Simulation,
    viewer: InternedId,
    position: &crate::sim::components::Position,
    owner: InternedId,
) -> bool {
    let interner = sim.interner();
    !object_shown_to_owner(
        Some(interner.resolve(viewer)),
        Some(viewer),
        sim.fog(),
        sim.house_alliances().as_map(),
        position,
        interner.resolve(owner),
        sim.session().game_options().fog_of_war,
        sim.resolved_terrain(),
    )
}

pub fn cell_visibility_for_local_owner(
    local_owner_id: Option<InternedId>,
    fog: Option<&FogState>,
    rx: u16,
    ry: u16,
    ignore_visibility: bool,
    terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
) -> CellVisibilityState {
    if ignore_visibility {
        return CellVisibilityState::Visible;
    }
    let Some(local_owner_id) = local_owner_id else {
        return CellVisibilityState::Visible;
    };
    let Some(fog) = fog else {
        return CellVisibilityState::Visible;
    };
    let cells = terrain.map(crate::map::resolved_terrain::NativeCellQuery::isolated);
    if cell_revealed(fog, local_owner_id, (rx, ry), cells.as_ref()) {
        CellVisibilityState::Visible
    } else {
        CellVisibilityState::Shrouded
    }
}

/// Read the viewer's shroud with the caller's cell query. A draw shares
/// its isolated query (including its private Dummy) across visible objects.
pub fn cell_revealed(
    fog: &FogState,
    viewer: InternedId,
    cell: (u16, u16),
    cells: Option<&crate::map::resolved_terrain::NativeCellQuery<'_>>,
) -> bool {
    // Display::ProcessClickCoords69244C..692480 asks Map578080 for the
    // clicked Cell centre's floor, then IsShrouded586360. The shroud lattice
    // is flat: raw map coordinates reject visible high-ground targets.
    // CellGetCoords486840 has the same floor input and no bridge-deck term.
    // Executed suffix/Pick controls: spatial_oracle/click_shroud.json.
    // Standard YR has FogOfWar=false; current sight is not an extra gate.
    cells.map_or_else(
        || fog.is_cell_revealed(viewer, cell.0, cell.1),
        |cells| !crate::sim::vision::cell_is_shrouded(fog, cells, viewer, cell),
    )
}

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    use super::*;
    use crate::rules::ruleset::RuleSet;
    use crate::sim::world::Simulation;

    fn scene() -> (Simulation, RuleSet, u64) {
        let rules = RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
            "[InfantryTypes]\n0=E1\n[E1]\nStrength=100\n",
        ))
        .expect("test rules");
        let mut sim = Simulation::new();
        sim.resolve_type_handles(&rules);
        let id = sim
            .spawn_object("E1", "Player", 10, 10, 0, &rules)
            .expect("a test unit");
        let player = sim.interner().get("Player");
        sim.session_mut_for_test()
            .set_current_house_for_test(player);
        (sim, rules.clone(), id)
    }

    #[test]
    fn a_headless_frame_carries_every_displayed_object_span() {
        crate::test_fixture::on_game_stack(|| {
            let (sim, rules, id) = scene();
            let frame = PickFrame::of_simulation(&sim, Some(&rules));
            assert_eq!(frame.order, vec![id]);
            let (x, _) =
                crate::sim::visual_position::screen_position(sim.entities().get(id).unwrap());
            let span = frame.span(id).expect("the unit's span");
            assert_eq!(span.x, x);
            assert!(span.top <= span.bottom);
        });
    }

    #[test]
    fn the_point_pick_answers_a_seat_without_presentation() {
        crate::test_fixture::on_game_stack(|| {
            let (sim, _rules, id) = scene();
            let (x, y) =
                crate::sim::visual_position::screen_position(sim.entities().get(id).unwrap());
            let picked = pick_object_at_point(&sim, [id].iter(), None, None, x, y, None);
            assert_eq!(picked, Some(CellObjectMember::Entity(id)));
            let empty = pick_object_at_point(&sim, [id].iter(), None, None, x + 5000.0, y, None);
            assert_eq!(empty, None);
        });
    }

    /// Two human houses on flat ground: `Local` (the seat) and `Enemy`, with
    /// a cloakable infantry, an `Invisible=` infantry and an `InvisibleInGame=`
    /// lamp for `Enemy`.
    fn seat_scene() -> (Simulation, RuleSet, InternedId, [u64; 3]) {
        let rules = RuleSet::from_ini_with_fixed_art_for_test(
            &crate::rules::ini_parser::IniFile::from_str(
                "[AircraftTypes]\n[VehicleTypes]\n\
                 [InfantryTypes]\n0=SPOOK\n1=GHOST\n\
                 [SPOOK]\nStrength=100\nCloakable=yes\n\
                 [GHOST]\nStrength=100\nInvisible=yes\n\
                 [BuildingTypes]\n0=LAMP\n[LAMP]\nStrength=100\nInvisibleInGame=yes\nInvisible=yes\n\
                 [Clear]\nBuildable=yes\n",
            ),
            &crate::rules::ini_parser::IniFile::from_str("[LAMP]\nFoundation=1x1\n"),
        )
        .expect("test rules");
        let mut sim = Simulation::new();
        crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
        let mut house = InternedId::default();
        for (index, name) in ["Local", "Enemy"].into_iter().enumerate() {
            let id = sim.interner.intern(name);
            let country = sim.interner.intern("Americans");
            sim.houses
                .register(crate::sim::house_state::HouseState::new(
                    id,
                    index as u8,
                    Some(country),
                    true,
                    10_000,
                    10,
                ));
            if index == 0 {
                house = id;
            }
        }
        let spook = sim
            .spawn_object("SPOOK", "Enemy", 10, 10, 0, &rules)
            .expect("spook");
        let ghost = sim
            .spawn_object("GHOST", "Enemy", 20, 10, 0, &rules)
            .expect("ghost");
        let lamp = sim
            .spawn_object("LAMP", "Enemy", 10, 20, 0, &rules)
            .expect("lamp");
        (sim, rules, house, [spook, ghost, lamp])
    }

    fn anchor(sim: &Simulation, id: u64) -> (f32, f32) {
        crate::sim::visual_position::screen_position(sim.entities().get(id).unwrap())
    }

    /// A fully cloaked enemy the seat does not sense is not drawn, so a band
    /// over only it catches nothing and leaves the selection; uncloaked, the
    /// same band clears it (the native clear before the owner filter).
    #[test]
    fn a_band_over_only_a_cloaked_enemy_catches_nothing_for_a_seat() {
        crate::test_fixture::on_game_stack(|| {
            let (mut sim, rules, house, [spook, ..]) = seat_scene();
            let (x, y) = anchor(&sim, spook);
            let band = |sim: &Simulation| {
                let mut camera = crate::sim::seat_camera::SeatCamera::default();
                camera.focus_on_world((x, y));
                let order = PickFrame::of_simulation(sim, Some(&rules)).order;
                let control =
                    ControlProjection::for_seat(sim.session(), sim.houses(), house, None).unwrap();
                let preflight = camera.band_preflight_order(sim, &rules, house, &order);
                crate::sim::seat_selection::compute_box_selection_snapshot_with_playfield(
                    SeatWorld::new(sim, Some(&rules), control),
                    &preflight,
                    &camera.screen_order(sim, &order),
                    &[7],
                    Some((sim.fog(), sim.house_alliances().as_map())),
                    Some("Local"),
                    x - 10.0,
                    y - 10.0,
                    x + 10.0,
                    y + 10.0,
                    false,
                    Some(&rules),
                    Some(sim.houses()),
                    Some(sim.interner()),
                    false,
                )
            };
            assert!(band(&sim).is_some(), "an uncloaked enemy is caught");
            sim.entities_mut_for_test()
                .get_mut(spook)
                .and_then(|entity| entity.cloak_mut_for_test())
                .expect("a cloakable type")
                .set_state_for_test(2);
            assert_eq!(band(&sim), None, "a cloaked, unsensed enemy is not drawn");
        });
    }

    /// Outside a campaign a mutually allied, fully cloaked unit draws
    /// translucent for the seat (visual character 3), so a band over only it
    /// catches it, as the client's draw-registered band list does.
    #[test]
    fn a_band_over_only_an_allied_cloaked_unit_catches_it_for_a_seat() {
        crate::test_fixture::on_game_stack(|| {
            let (mut sim, rules, house, _) = seat_scene();
            sim.session.set_game_mode(
                crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true),
            );
            let friend = sim.interner.intern("Friend");
            let country = sim.interner.intern("Americans");
            sim.houses
                .register(crate::sim::house_state::HouseState::new(
                    friend,
                    2,
                    Some(country),
                    true,
                    10_000,
                    10,
                ));
            for (a, b) in [("Local", "Friend"), ("Friend", "Local")] {
                sim.house_alliances_mut_for_test()
                    .entry(crate::map::houses::normalize_house_name(a))
                    .or_default()
                    .insert(crate::map::houses::normalize_house_name(b));
            }
            let spook = sim
                .spawn_object("SPOOK", "Friend", 30, 30, 0, &rules)
                .expect("allied spook");
            sim.entities_mut_for_test()
                .get_mut(spook)
                .and_then(|entity| entity.cloak_mut_for_test())
                .expect("a cloakable type")
                .set_state_for_test(2);
            let (x, y) = anchor(&sim, spook);
            let mut camera = crate::sim::seat_camera::SeatCamera::default();
            camera.focus_on_world((x, y));
            let order = PickFrame::of_simulation(&sim, Some(&rules)).order;
            assert!(
                camera
                    .band_preflight_order(&sim, &rules, house, &order)
                    .contains(&spook),
                "an allied cloaked unit draws translucent and is caught"
            );
        });
    }

    /// A seat's pick reads the type gates the windowed client's pick reads:
    /// a nonlocal `Invisible=` object is dropped (`0x0069256B`), and an
    /// `InvisibleInGame=` building is never registered (`0x006D9D5E`), so
    /// neither a click nor a band reaches the lamp.
    #[test]
    fn a_seat_pick_reads_the_invisible_type_gates() {
        crate::test_fixture::on_game_stack(|| {
            let (sim, rules, house, [_, ghost, lamp]) = seat_scene();
            let control =
                ControlProjection::for_seat(sim.session(), sim.houses(), house, None).unwrap();
            let world = SeatWorld::new(&sim, Some(&rules), control);
            let order = PickFrame::of_simulation(&sim, Some(&rules)).order;
            for id in [ghost, lamp] {
                let (x, y) = anchor(&sim, id);
                assert_eq!(
                    pick_object_at_point(world, &order, None, None, x, y, sim.resolved_terrain()),
                    None,
                    "object {id} is not picked"
                );
            }
            let (x, y) = anchor(&sim, lamp);
            assert!(!band_rect_contains_drawn_object(
                world,
                &[lamp],
                x - 10.0,
                y - 10.0,
                x + 10.0,
                y + 10.0
            ));
        });
    }
}
