//! Seat-facing camera geometry: the position and clamp every player's view
//! uses, and the per-seat camera state an API seat owns.
//!
//! Moved from `app/input/camera.rs` (RFC 0002 E10, phase 5). Native addresses:
//! `SetViewToCoordInstant @ 0x006D6070` (an absolute view change stores the
//! frame-corner world point), `UpdateViewport @ 0x006D8B30` (frame corner ↔
//! tactical-view centre, truncating the integer half extents),
//! `Tactical::ClampViewCenter @ 0x006D8640` (the scroll rectangle),
//! `Tactical__AI @ 0x006D2540` (commit `0x6D26F9`), `Scroll_Map @ 0x004A9840 ->
//! 0x006D8530`, `CenterViewCommandClass::Execute @ 0x00536E00 ->
//! 0x004AE290`, `CenterCamera @ 0x007313A0` -> `MapClass::CenterMap
//! 0x004AE290` at `0x0073149E`, `DisplayClass::CenterCameraOnPlayerTechnos @
//! 0x004AC4F0`, and `HouseClass::Get_Base_Or_Starting_Coord @ 0x0050DF30`.
//!
//! The windowed client keeps input capture, zoom, presentation and its own
//! `MatchInputState` storage, and calls these geometry owners with the
//! viewport its window layout yields. An API seat owns a [`SeatCamera`] here:
//! unhashed interface state, never a command, never in the frame, the replay
//! or the lockstep exchange. Both use zoom 1 for the API's stock view; the
//! client's VERA-only wheel zoom is a presentation factor in the same math.
//!
//! ## Dependency rules
//! The four `View1..4` bookmark cells (the client's `ViewBookmarks`, preserved
//! through `ScenarioSave 0x00689310`/`ScenarioLoad 0x00689470`) and the
//! `Follow` latch (`FollowCommandClass::Execute 0x00537A10`) are also unhashed
//! interface state: never hashed, never a command, never exchanged.
//!
//! - Part of sim/; reads simulation state only. No window, GPU or audio.

use crate::map::playfield::PlayfieldBounds;
use crate::sim::intern::InternedId;
use crate::sim::world::Simulation;

/// The stock 1024 × 768 layout's battlefield corner in frame pixels: the
/// original's sidebar is a column on the right and its bar is the bottom
/// strip, so the battlefield starts at the frame's corner.
pub const DEFAULT_VIEW_ORIGIN: (i32, i32) = (0, 0);
/// The stock 1024 × 768 layout's battlefield size in frame pixels:
/// 1024 − 168 sidebar by 768 − 32 command bar. A client layout test pins it
/// against `ui::sidebar::SidebarFrame`.
pub const DEFAULT_TACTICAL_SIZE: (u32, u32) = (856, 736);

/// The viewport a camera is laid out in: the battlefield's corner and size in
/// frame pixels, and the presentation zoom (`1` for an API seat).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraView {
    /// The battlefield's top-left corner in frame pixels.
    pub origin: (i32, i32),
    /// The battlefield's size in frame pixels.
    pub tactical: (u32, u32),
    /// Frame pixels per world pixel. The game has no distance; VERA's wheel
    /// zoom is presentation-only and the API's view is 1.
    pub zoom: f32,
}

impl CameraView {
    /// The stock 1024 × 768 seat view at zoom 1.
    pub const fn stock() -> Self {
        Self {
            origin: DEFAULT_VIEW_ORIGIN,
            tactical: DEFAULT_TACTICAL_SIZE,
            zoom: 1.0,
        }
    }

    /// The area the stored camera centre is taken against: the battlefield
    /// plus as much again as it is set in from the frame's corner on each
    /// axis, exactly `UpdateViewport6D8B30`'s half-extent input.
    pub fn centring_size(self) -> (u32, u32) {
        (
            self.tactical
                .0
                .saturating_add((self.origin.0.max(0) as u32).saturating_mul(2)),
            self.tactical
                .1
                .saturating_add((self.origin.1.max(0) as u32).saturating_mul(2)),
        )
    }
}

/// One seat's camera: the world point shown at the frame's top-left corner
/// (the client's `camera_x`/`camera_y`, which `SetViewToCoordInstant`
/// stores), its viewport and its clamp.
#[derive(Debug, Clone, PartialEq)]
pub struct SeatCamera {
    position: (f32, f32),
    view: CameraView,
    /// The four `View1..4` bookmarks as stored **cells** (not pixels or
    /// leptons), `None` before a set. `ViewBookmarks` preserves the raw
    /// CellStruct pair through `ScenarioSave 0x00689310`/`ScenarioLoad
    /// 0x00689470`.
    bookmarks: [Option<(u16, u16)>; 4],
    /// `FollowCommandClass::Execute 0x00537A10`'s latched object. Interface
    /// state only; `update_follow` clears it when the object dies or leaves
    /// the selection.
    follow_target: Option<u64>,
    /// RFC 0002 section 11's camera revision: counts every committed change of
    /// [`Self::position`] or [`Self::view`]. An observation reports it and a
    /// spatial action names the revision it was aimed with; a stale stamp is
    /// refused. Unhashed interface state, never a command or a frame.
    revision: u64,
}

impl Default for SeatCamera {
    fn default() -> Self {
        Self {
            position: (0.0, 0.0),
            view: CameraView::stock(),
            bookmarks: [None; 4],
            follow_target: None,
            revision: 0,
        }
    }
}

/// `CenterCamera 0x007313A0`'s Home transition: the Follow release runs
/// unconditionally (the windowed `apply_home_camera` clears the latch even
/// with no base coordinate), then `HouseClass::Get_Base_Or_Starting_Coord
/// 0x0050DF30` supplies the view to center when the house has one. The
/// windowed camera and an API seat share this owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HomeTransition {
    /// The opening view's lepton coordinate, or `None` for a house with
    /// neither technos nor a base.
    pub coord: Option<[i32; 3]>,
}

impl HomeTransition {
    /// The named-seat arm: the Home7315A0 walk for `house`
    /// (`Simulation::home_camera_coordinate_for_house`), the same coordinate
    /// the windowed Home key uses for its own house.
    pub fn of(sim: &Simulation, rules: &crate::rules::ruleset::RuleSet, house: InternedId) -> Self {
        let cells = sim
            .resolved_terrain()
            .map(crate::map::resolved_terrain::NativeCellQuery::isolated);
        Self {
            coord: sim.home_camera_coordinate_for_house(rules, cells.as_ref(), house),
        }
    }

    /// The client's current-house arm, already resolved by
    /// `Simulation::home_camera_coordinate`.
    pub const fn from_coord(coord: Option<[i32; 3]>) -> Self {
        Self { coord }
    }
}

/// One frame's follow decision: release the latch or snap onto the object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowStep {
    /// `FollowReleased` in this frame's lifecycle outputs (a Deselect, even
    /// when a later Select in the same visit selects it again, or a
    /// `Detach_All`), or the object is gone, dead or no longer selected.
    Released,
    /// The lepton coordinate to center on.
    Centre([i32; 3]),
}

/// The client's `update_follow_camera` decision and an API seat's frame
/// share this owner. `still_selected` is the caller's own selection state:
/// the windowed client's local selected byte, an API seat's per-seat list.
pub fn follow_step(
    sim: &Simulation,
    id: u64,
    still_selected: bool,
    outputs: &[crate::sim::world::LifecycleOutput],
) -> FollowStep {
    if outputs.iter().any(|output| {
        matches!(
            output,
            crate::sim::world::LifecycleOutput::FollowReleased { stable_id } if *stable_id == id
        )
    }) {
        return FollowStep::Released;
    }
    if !still_selected {
        return FollowStep::Released;
    }
    let Some(entity) = sim.entities().get(id) else {
        return FollowStep::Released;
    };
    if !entity.lifecycle.object_alive() {
        return FollowStep::Released;
    }
    let (x, y, z) = entity_lepton_coord(sim, entity);
    FollowStep::Centre([x, y, z])
}

impl SeatCamera {
    pub fn new(view: CameraView) -> Self {
        Self {
            position: (0.0, 0.0),
            view,
            ..Self::default()
        }
    }

    /// The seat's opening camera: the house's opening view
    /// (`opening_view_on_house`, the named-house arm of
    /// `CenterCameraOnPlayerTechnos 0x004AC4F0`), else the scroll rectangle's
    /// centre (the client loader's fallback), clamped exactly as a move is.
    pub fn opening(
        sim: &Simulation,
        house: InternedId,
        view: CameraView,
        bounds: Option<PlayfieldBounds>,
    ) -> Self {
        let mut camera = Self::new(view);
        if let Some((coord, _)) = opening_view(sim, house) {
            camera.focus_on_lepton_clamped(coord, bounds);
        } else if let Some(bounds) = bounds {
            let (x, y, width, height) = tactical_scroll_rect(bounds);
            camera.focus_on_world_clamped((x + width / 2.0, y + height / 2.0), Some(bounds));
        }
        camera
    }

    pub fn position(&self) -> (f32, f32) {
        self.position
    }

    /// The committed camera revision (RFC 0002 section 11): 0 before the
    /// first move, and one more for every committed change of the position
    /// or the viewport.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether a spatial action stamped with `revision` may run: an unstamped
    /// action (0) names no revision and is always admitted; a stamped one
    /// only while the camera has not moved since the observation that
    /// supplied it.
    pub fn admits_revision(&self, revision: u64) -> bool {
        revision == 0 || revision == self.revision
    }

    /// Keep the revision monotonic across a discontinuity in the interface
    /// state itself (a restart or a quick load rebuilds or restores the
    /// camera): the restored camera is one move past the revision the seat
    /// had before, so a stamp from before the discontinuity is stale.
    pub fn ensure_revision_at_least(&mut self, revision: u64) {
        self.revision = self.revision.max(revision);
    }

    /// Commit a position and view as one change: identical values leave the
    /// revision alone, anything else counts once.
    fn commit(&mut self, position: (f32, f32), view: CameraView) -> bool {
        if position == self.position && view == self.view {
            return false;
        }
        self.position = position;
        self.view = view;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// An absolute view change (`SetViewToCoordInstant 0x006D6070`): the
    /// committed position is replaced whole.
    pub fn set_position(&mut self, position: (f32, f32)) {
        self.commit(position, self.view);
    }

    pub fn view(&self) -> CameraView {
        self.view
    }

    pub fn set_view(&mut self, view: CameraView) {
        self.commit(self.position, view);
    }

    /// Replace the view ahead of the clamp, committing the final position and
    /// view once: joining or restarting with a new viewport is one change.
    pub fn set_view_clamped(&mut self, view: CameraView, bounds: Option<PlayfieldBounds>) {
        let position = self.clamped_position(self.position, view, bounds);
        self.commit(position, view);
    }

    /// The world point at the battlefield's top-left corner: the stored
    /// position plus the battlefield's inset at this zoom.
    pub fn world_origin(&self) -> (f32, f32) {
        let zoom = self.view.zoom;
        (
            self.position.0 + self.view.origin.0 as f32 / zoom,
            self.position.1 + self.view.origin.1 as f32 / zoom,
        )
    }

    /// The battlefield's size in world pixels at this zoom.
    pub fn world_size(&self) -> (f32, f32) {
        let zoom = self.view.zoom;
        (
            self.view.tactical.0 as f32 / zoom,
            self.view.tactical.1 as f32 / zoom,
        )
    }

    /// The world rectangle `(x, y, width, height)` the battlefield shows.
    pub fn world_rect(&self) -> (f32, f32, f32, f32) {
        let (x, y) = self.world_origin();
        let (width, height) = self.world_size();
        (x, y, width, height)
    }

    /// The world point at the tactical view's centre
    /// (`UpdateViewport6D8B30`'s inverse).
    pub fn centre_world(&self) -> (f32, f32) {
        let (width, height) = self.view.centring_size();
        tactical_camera_center(self.position, width as f32, height as f32, self.view.zoom)
    }

    /// Put `world` at the centre of the tactical view
    /// (`UpdateViewport6D8B30`'s forward conversion).
    pub fn focus_on_world(&mut self, world: (f32, f32)) {
        let position = self.top_left_for_world(world);
        self.commit(position, self.view);
    }

    fn top_left_for_world(&self, world: (f32, f32)) -> (f32, f32) {
        let (width, height) = self.view.centring_size();
        tactical_camera_top_left(world, width as f32, height as f32, self.view.zoom)
    }

    /// [`Self::focus_on_world`] then [`Self::clamp`], as one committed
    /// change: a target past the bound lands on it without counting twice.
    pub fn focus_on_world_clamped(&mut self, world: (f32, f32), bounds: Option<PlayfieldBounds>) {
        let position = self.clamped_position(self.top_left_for_world(world), self.view, bounds);
        self.commit(position, self.view);
    }

    /// Put an absolute lepton coordinate at the centre of the tactical view.
    /// The whole coordinate is kept: `Tactical__AdjustForZ` reads its Z, so
    /// dropping it would miss by 15 px per elevation level.
    pub fn focus_on_lepton(&mut self, coord: [i32; 3]) {
        let world = crate::util::lepton::absolute_leptons_to_screen(coord[0], coord[1], coord[2]);
        self.focus_on_world(world);
    }

    /// [`Self::focus_on_lepton`] then [`Self::clamp`], as one committed move.
    pub fn focus_on_lepton_clamped(&mut self, coord: [i32; 3], bounds: Option<PlayfieldBounds>) {
        let world = crate::util::lepton::absolute_leptons_to_screen(coord[0], coord[1], coord[2]);
        self.focus_on_world_clamped(world, bounds);
    }

    /// Put a cell's projected cell centre at the centre of the tactical view.
    pub fn focus_on_cell(&mut self, rx: u16, ry: u16, z: u8) {
        self.focus_on_world(cell_centre_world_point(rx, ry, z));
    }

    /// [`Self::focus_on_cell`] then [`Self::clamp`], as one committed move.
    pub fn focus_on_cell_clamped(
        &mut self,
        rx: u16,
        ry: u16,
        z: u8,
        bounds: Option<PlayfieldBounds>,
    ) {
        self.focus_on_world_clamped(cell_centre_world_point(rx, ry, z), bounds);
    }

    /// Clamp the committed position to the map's scroll bounds exactly as the
    /// client does (`Tactical::ClampViewCenter 0x006D8640`): the battlefield's
    /// origin is clamped into the shown world rectangle, and an oversized view
    /// is centred rather than alternating. A target off the map lands on the
    /// bound; it is never refused.
    pub fn clamp(&mut self, bounds: Option<PlayfieldBounds>) {
        let position = self.clamped_position(self.position, self.view, bounds);
        self.commit(position, self.view);
    }

    /// The committed position a view would clamp to, without committing it.
    /// One owner for the clamp arithmetic, so a move that ends inside the
    /// bounds counts as one change rather than an unclamped step plus a
    /// correction.
    fn clamped_position(
        &self,
        position: (f32, f32),
        view: CameraView,
        bounds: Option<PlayfieldBounds>,
    ) -> (f32, f32) {
        let Some(bounds) = bounds else {
            return position;
        };
        let zoom = view.zoom;
        let inset = (view.origin.0 as f32 / zoom, view.origin.1 as f32 / zoom);
        let point = (position.0 + inset.0, position.1 + inset.1);
        let point = clamp_camera_point_to_local_bounds(
            point,
            bounds,
            (view.tactical.0 as f32, view.tactical.1 as f32),
            zoom,
        );
        (point.0 - inset.0, point.1 - inset.1)
    }

    /// Put the selection's native view centre (`0x004AE290`: plain centroid,
    /// and for three or more objects one farthest-object drop) at the centre
    /// of the tactical view.
    pub fn focus_on_selection(&mut self, sim: &Simulation, ids: &[u64]) -> bool {
        let coords: Vec<(i32, i32, i32)> = ids
            .iter()
            .filter_map(|id| sim.entities().get(*id))
            .map(|entity| entity_lepton_coord(sim, entity))
            .collect();
        let Some(centre) = selection_view_centre_leptons(&coords) else {
            return false;
        };
        self.focus_on_lepton([centre.0, centre.1, centre.2]);
        true
    }

    /// [`Self::focus_on_selection`] then [`Self::clamp`], as one committed
    /// move. `false` with nothing to centre on.
    pub fn focus_on_selection_clamped(
        &mut self,
        sim: &Simulation,
        ids: &[u64],
        bounds: Option<PlayfieldBounds>,
    ) -> bool {
        let coords: Vec<(i32, i32, i32)> = ids
            .iter()
            .filter_map(|id| sim.entities().get(*id))
            .map(|entity| entity_lepton_coord(sim, entity))
            .collect();
        let Some(centre) = selection_view_centre_leptons(&coords) else {
            return false;
        };
        self.focus_on_lepton_clamped([centre.0, centre.1, centre.2], bounds);
        true
    }

    /// `SetView<slot+1>`: store the cell under the tactical view's centre.
    /// `SetViewToCoordInstant 0x006D6070` captures the *view's* centre cell,
    /// not the cursor's; the four raw CellStruct pairs survive the scenario
    /// save/load pair (`ScenarioSave 0x00689310`/`ScenarioLoad 0x00689470`).
    /// Slots outside the four commands are refused.
    pub fn set_bookmark(&mut self, slot: usize, cell: (u16, u16)) -> bool {
        match self.bookmarks.get_mut(slot) {
            Some(entry) => {
                *entry = Some(cell);
                true
            }
            None => false,
        }
    }

    /// Seed all four `View1..4` slots with `cell`, as the scenario reader
    /// fills them with the opening view
    /// (`camera::seed_view_bookmarks_from_opening_view`).
    pub fn seed_bookmarks(&mut self, cell: (u16, u16)) {
        self.bookmarks = [Some(cell); 4];
    }

    /// One stored `View1..4` cell, or `None` for an unset slot.
    pub fn bookmark(&self, slot: usize) -> Option<(u16, u16)> {
        self.bookmarks.get(slot).copied().flatten()
    }

    /// Centre cell of the tactical view: the point `SetView1..4` captures (the
    /// view's centre, not the cursor), through the existing cell projection.
    /// `None` without a loaded map, where the projection has no cell table.
    pub fn centre_cell(&self, sim: &Simulation) -> Option<(u16, u16)> {
        let terrain = sim.resolved_terrain()?;
        let (x, y) = self.centre_world();
        let cells = Some(terrain as &dyn crate::map::terrain::TacticalCellLookup);
        let inverse = crate::map::terrain::screen_to_cell_tactical_inverse(
            x,
            y,
            crate::map::terrain::TacticalInverseContext {
                cells,
                viewport_offset_x: 0.0,
                viewport_offset_y: 0.0,
            },
        );
        let (rx, ry) = match inverse {
            crate::map::terrain::TacticalInverseResult::Cell { rx, ry }
            | crate::map::terrain::TacticalInverseResult::Fallback { rx, ry } => (rx, ry),
        };
        Some((rx.round().max(0.0) as u16, ry.round().max(0.0) as u16))
    }

    /// `View<slot+1>`: focus on the stored cell at terrain height and clamp.
    /// Recall is an instant jump, not a glide, and lands the cell centre at
    /// the middle of the tactical viewport. `false` for an unset/out-of-range
    /// slot.
    pub fn recall_bookmark(
        &mut self,
        sim: &Simulation,
        bounds: Option<PlayfieldBounds>,
        slot: usize,
    ) -> bool {
        let Some((rx, ry)) = self.bookmark(slot) else {
            return false;
        };
        let z = sim
            .resolved_terrain()
            .and_then(|terrain| terrain.cell(rx, ry))
            .map_or(0, |cell| cell.level);
        self.focus_on_cell_clamped(rx, ry, z, bounds);
        true
    }

    /// `CenterCamera 0x007313A0`'s Home transition, as the windowed client's
    /// `apply_home_camera` runs it: release Follow unconditionally — even
    /// when the house has no base coordinate — then center on the house's
    /// opening view (`HouseClass::Get_Base_Or_Starting_Coord 0x0050DF30`)
    /// when it has one, clamped. `false` when there was no coordinate to
    /// center on.
    pub fn home(
        &mut self,
        sim: &Simulation,
        rules: &crate::rules::ruleset::RuleSet,
        house: InternedId,
        bounds: Option<PlayfieldBounds>,
    ) -> bool {
        let home = HomeTransition::of(sim, rules, house);
        self.follow_target = None;
        let Some(coord) = home.coord else {
            return false;
        };
        self.focus_on_lepton_clamped(coord, bounds);
        true
    }

    /// `Follow` toggle: `FollowCommandClass::Execute 0x00537A10` is a toggle
    /// biased toward releasing. With nothing selected, or while already
    /// following anything at all, it releases; only an idle camera plus a live
    /// selection latches, and it latches the FIRST object in the selection
    /// array rather than anything nearer the cursor.
    pub fn toggle_follow(&mut self, sim: &Simulation, selected: &[u64]) {
        let already_following = self.follow_target.is_some();
        let first_selected = selected.iter().copied().find(|id| {
            sim.entities()
                .get(*id)
                .is_some_and(|entity| entity.lifecycle.object_alive())
        });
        self.follow_target = match first_selected {
            Some(id) if !already_following => Some(id),
            _ => None,
        };
    }

    /// The latched follow object, if any.
    pub fn follow_target(&self) -> Option<u64> {
        self.follow_target
    }

    /// One frame of follow: [`follow_step`] decides release or the snap
    /// coordinate. Native hangs this off the end of
    /// `LogicClass__PerTickUpdate 0x0055B6B8`: there is no easing and no dead
    /// zone, so the object stays pinned to the centre. Returns whether the
    /// camera moved.
    pub fn update_follow(
        &mut self,
        sim: &Simulation,
        selected: &[u64],
        outputs: &[crate::sim::world::LifecycleOutput],
        bounds: Option<PlayfieldBounds>,
    ) -> bool {
        let Some(id) = self.follow_target else {
            return false;
        };
        match follow_step(sim, id, selected.contains(&id), outputs) {
            FollowStep::Released => {
                self.follow_target = None;
                false
            }
            FollowStep::Centre(coord) => {
                // One commit with the final clamped view: a target near the
                // bound does not count its unclamped step and correction
                // separately, and a frame that stays put counts nothing.
                let before = self.position;
                self.focus_on_lepton_clamped(coord, bounds);
                self.position != before
            }
        }
    }

    /// Held scroll: move the committed position by a world-pixel delta, then
    /// clamp (`Scroll_Map 0x004A9840 -> 0x006D8530`). The caller drives the
    /// held direction once per frame; a zero delta still services the clamp.
    pub fn scroll(&mut self, dx: f32, dy: f32, bounds: Option<PlayfieldBounds>) {
        let moved = (self.position.0 + dx, self.position.1 + dy);
        let position = self.clamped_position(moved, self.view, bounds);
        self.commit(position, self.view);
    }

    /// The display order's objects whose anchors fall inside the battlefield,
    /// with `TacticalClass::AddSelectable 0x006D9EF0`'s 32-pixel margin (in
    /// frame pixels, divided by the zoom). A headless seat has no presentation
    /// frame, so the anchor is the simulation's `visual_position`; the
    /// windowed client keeps its painted-anchor span path.
    pub fn screen_order(&self, sim: &Simulation, order: &[u64]) -> Vec<u64> {
        let (left, top, width, height) = self.world_rect();
        let margin = 32.0 / self.view.zoom;
        let (min_x, min_y) = (left - margin, top - margin);
        let (max_x, max_y) = (left + width + margin, top + height + margin);
        order
            .iter()
            .copied()
            .filter(|id| {
                sim.entities().get(*id).is_some_and(|entity| {
                    let (x, y) = crate::sim::visual_position::screen_position(entity);
                    x >= min_x && x <= max_x && y >= min_y && y <= max_y
                })
            })
            .collect()
    }

    /// The band box's caught-anything list for a headless seat
    /// (`DisplayClass::BandBox_LeftUp @ 0x004AB9B0`'s preflight): the
    /// [`Self::screen_order`] of the display members the seat's draw shows,
    /// plus the live building array, which `AppendVisibleBuildingSelectables
    /// @ 0x006D9CE0` registers in bulk without a shroud test. A mobile
    /// registers from its own draw (`UnitClass::DrawIt` `0x0073CF6B`), so one
    /// whose screen visual character for the seat is Hidden (5) — a fully
    /// cloaked enemy the seat does not sense, an `Invisible=` enemy — is not
    /// on it, while a mutually allied cloaked unit draws translucent (3) and
    /// is, as the windowed client's draw decision has it
    /// (`tactical_band_preflight_entity_encounter_order`).
    pub fn band_preflight_order(
        &self,
        sim: &Simulation,
        rules: &crate::rules::ruleset::RuleSet,
        viewer: InternedId,
        order: &[u64],
    ) -> Vec<u64> {
        use crate::map::entities::EntityCategory;
        let layers = sim.display_layers();
        let mut candidates: Vec<u64> = order
            .iter()
            .copied()
            .filter(|&id| {
                sim.entities().get(id).is_some_and(|entity| {
                    entity.category() == EntityCategory::Structure
                        || sim.seat_screen_visual_character(rules, entity, viewer) != 5
                })
            })
            .collect();
        candidates.extend(
            sim.entities()
                .values()
                .filter(|entity| {
                    entity.category() == EntityCategory::Structure
                        && entity.lifecycle.object_alive()
                        && !entity.lifecycle.in_limbo()
                        && layers.layer_of(entity.stable_id()).is_none()
                })
                .map(|entity| entity.stable_id()),
        );
        self.screen_order(sim, &candidates)
    }
}

/// The seat's opening view: `CenterCameraOnPlayerTechnos 0x004AC4F0`'s
/// reduction for a named house, or `None` without either technos or a base.
pub fn opening_view(sim: &Simulation, house: InternedId) -> Option<([i32; 3], (u16, u16))> {
    let cells = sim
        .resolved_terrain()
        .map(crate::map::resolved_terrain::NativeCellQuery::isolated);
    crate::sim::world::opening_view_on_house(sim.entities(), sim.houses(), cells.as_ref(), house)
}

/// An entity's absolute lepton coordinate, the VERA equivalent of the native
/// object's `+0x9C`/`+0xA0`/`+0xA4` triple. The Z is the composed world
/// height: a Kirov at the stock `FlightLevel` sits about six cells up and the
/// straggler search is a 3D distance.
pub fn entity_lepton_coord(
    sim: &Simulation,
    entity: &crate::sim::game_entity::GameEntity,
) -> (i32, i32, i32) {
    let coord = crate::sim::movement::ground_pose::object_location(entity, sim.resolved_terrain());
    (coord.x, coord.y, coord.z)
}

/// Camera top-left, in world pixels, that puts `world` at the centre of the
/// **tactical** viewport rather than the centre of the window.
///
/// Original UpdateViewport6D8B30 truncates the integer viewport half before
/// subtracting it (6D8B57..6D8B90). Preserve that odd-dimension behavior. VERA's
/// presentation-only zoom divides those window-pixel half-extents into world
/// pixels. Executed controls: fast_scroll.json/camera_save_load.
pub fn tactical_camera_top_left(
    world: (f32, f32),
    tactical_w: f32,
    tactical_h: f32,
    zoom: f32,
) -> (f32, f32) {
    let half = tactical_camera_half_extents(tactical_w, tactical_h, zoom);
    (world.0 - half.0, world.1 - half.1)
}

fn tactical_camera_half_extents(tactical_w: f32, tactical_h: f32, zoom: f32) -> (f32, f32) {
    (
        (tactical_w / 2.0).trunc() / zoom,
        (tactical_h / 2.0).trunc() / zoom,
    )
}

/// The world point at the tactical view's centre, from the stored frame-corner
/// position.
pub fn tactical_camera_center(
    top_left: (f32, f32),
    tactical_w: f32,
    tactical_h: f32,
    zoom: f32,
) -> (f32, f32) {
    let half = tactical_camera_half_extents(tactical_w, tactical_h, zoom);
    (top_left.0 + half.0, top_left.1 + half.1)
}

/// World-pixel position of a cell's **projected cell coordinate** — the point a
/// "go here" camera move should land on, and where an entity standing on that
/// cell is drawn.
///
/// gamemd's camera-set builds the cell-centre lepton coordinate `(cell << 8) +
/// 0x80` on both axes and projects it. VERA's reproduction of that same point is
/// `util::lepton::lepton_to_screen` at the cell centre, which is the centre of
/// the cell's diamond: `iso_to_screen + (TILE_WIDTH/2, TILE_HEIGHT/2)`. Both
/// half-tiles are needed because `iso_to_screen` anchors the north-west corner
/// of the tile's diamond bounding box, and the projected cell coordinate sits
/// half a tile east and half a tile south of it.
pub fn cell_centre_world_point(rx: u16, ry: u16, z: u8) -> (f32, f32) {
    let (nw_x, nw_y) = crate::map::terrain::iso_to_screen(rx, ry, z);
    (
        nw_x + crate::map::terrain::TILE_WIDTH / 2.0,
        nw_y + crate::map::terrain::TILE_HEIGHT / 2.0,
    )
}

/// The view centre `CenterViewCommandClass` picks for a selection, in absolute
/// leptons. `None` when nothing is selected.
///
/// `CenterViewCommandClass::Execute` 0x00536E00 bails on an empty selection and
/// otherwise hands off to 0x004AE290, which is this reduction:
///
/// 1. Sum every selected object's coordinate (`+0x9C`, `+0xA0`, `+0xA4`) and
///    divide by the count — the plain centroid.
/// 2. **For three or more objects only**, find the object farthest from that
///    centroid and average again with it removed: `(sum - outlier) / (n - 1)`.
///
/// `CoordStruct__Distance3D` 0x0041C380 truncates `sqrt(dx²+dy²+dz²)` to an
/// integer before the comparison, and the comparison is a strict `<` against the
/// running best, so objects whose distances truncate to the same lepton tie and
/// the earliest in selection order wins. The running best starts at zero with
/// the outlier initialised to the origin, so a 3+ selection whose objects all
/// sit exactly on the centroid never replaces it and divides the full sum by
/// `n - 1` — a native quirk reproduced rather than silently repaired.
pub fn selection_view_centre_leptons(coords: &[(i32, i32, i32)]) -> Option<(i32, i32, i32)> {
    let count = i32::try_from(coords.len()).ok().filter(|n| *n > 0)?;
    // Native accumulates in a 32-bit register and wraps; a debug build would
    // otherwise panic where gamemd keeps going.
    let sum = coords.iter().fold((0i32, 0i32, 0i32), |acc, c| {
        (
            acc.0.wrapping_add(c.0),
            acc.1.wrapping_add(c.1),
            acc.2.wrapping_add(c.2),
        )
    });
    // C integer division truncates toward zero, and so does Rust's.
    let mean = (sum.0 / count, sum.1 / count, sum.2 / count);
    if count <= 2 {
        return Some(mean);
    }

    let mut best_distance = 0i32;
    let mut outlier = (0i32, 0i32, 0i32);
    for &coord in coords {
        let distance = crate::util::native_x87::distance_3d_leptons(
            [mean.0, mean.1, mean.2],
            [coord.0, coord.1, coord.2],
        );
        if best_distance < distance {
            best_distance = distance;
            outlier = coord;
        }
    }

    let divisor = count - 1;
    Some((
        (sum.0 - outlier.0) / divisor,
        (sum.1 - outlier.1) / divisor,
        (sum.2 - outlier.2) / divisor,
    ))
}

/// The scroll rectangle of `Tactical::ClampViewCenter 0x006D8640`, as VERA
/// world `(x, y, width, height)`: the one owner of that extent. Its absolute
/// centre bounds convert to a world top-left through the shared projection's
/// row bias; the viewport/2 terms cancel. Retain x86 wrapping integer
/// arithmetic before presentation conversion. Executed controls include all
/// edges and shifted LocalSize: fast_scroll.json.
pub fn tactical_scroll_rect(bounds: PlayfieldBounds) -> (f32, f32, f32, f32) {
    let bias = crate::util::lepton::absolute_leptons_to_screen(0, 0, 0);
    let left = bounds
        .off_fc
        .wrapping_mul(2)
        .wrapping_sub(bounds.base)
        .wrapping_mul(30);
    let top = bounds
        .base
        .wrapping_sub(5)
        .wrapping_add(bounds.off_100.wrapping_mul(2))
        .wrapping_mul(15);
    let width = bounds.off_104.wrapping_mul(60);
    let height = bounds.off_108.wrapping_mul(60).wrapping_add(270) / 2;
    (
        left as f32 + bias.0 + 30.0,
        top as f32 + bias.1,
        width as f32,
        height as f32,
    )
}

/// The world rectangle `(x, y, width, height)` that clamped views of scroll
/// `area` show: every top-left the clamp allows, across the visible extent.
/// It starts 30 px left of the area, the half cell `tactical_scroll_rect`
/// adds back.
pub fn shown_world_rect(area: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    (area.0 - 30.0, area.1, area.2, area.3)
}

/// Clamp a frame-corner camera point against the map's LocalSize scroll
/// rectangle.
pub fn clamp_camera_point_to_local_bounds(
    point: (f32, f32),
    bounds: PlayfieldBounds,
    viewport: (f32, f32),
    zoom: f32,
) -> (f32, f32) {
    // Oversized views deliberately use VERA's stable centering policy in
    // clamp_camera_point_to_rect instead of native alternating bounds.
    clamp_camera_point_to_rect(point, tactical_scroll_rect(bounds), viewport, zoom)
}

/// Clamp the battlefield's top-left world point into `area`'s shown rectangle
/// for a viewport at `zoom`. Where the view is larger than the area on an axis,
/// the axis is centred (VERA's presentation policy; native alternates).
pub fn clamp_camera_point_to_rect(
    point: (f32, f32),
    area: (f32, f32, f32, f32),
    viewport: (f32, f32),
    zoom: f32,
) -> (f32, f32) {
    let (x_min, y_min, area_w, area_h) = shown_world_rect(area);
    let visible_w = viewport.0 / zoom;
    let visible_h = viewport.1 / zoom;
    let x_max = x_min + area_w - visible_w;
    let y_max = y_min + area_h - visible_h;

    // Native comparison order is Y low/high, then X low/high. Each side is a
    // strict comparison, so an exact boundary remains untouched. When a map
    // is smaller than the tactical viewport, the native low/high pair is
    // inverted and alternates on every presentation frame (native control:
    // fast_scroll.json/focus_view_larger_than_local_rect). For large viewports
    // and VERA's presentation-only zoom, center that axis instead; repeated
    // clamps must leave the committed view unchanged.
    let clamp_axis = |value: f32, low: f32, high: f32, extent: f32, visible: f32| {
        if extent <= visible {
            low + (extent - visible) / 2.0
        } else if value < low {
            low
        } else if value > high {
            high
        } else {
            value
        }
    };
    let x = clamp_axis(point.0, x_min, x_max, area_w, visible_w);
    let y = clamp_axis(point.1, y_min, y_max, area_h, visible_h);
    (x, y)
}

#[cfg(all(test, tests_sim_p_s))]
#[path = "seat_camera_tests.rs"]
mod tests;

/// The camera part of the phase 5 `seat_interface_parity` suite.
#[cfg(all(test, tests_sim_p_s))]
pub(crate) fn parity_corpus() {
    tests::parity_corpus();
}
