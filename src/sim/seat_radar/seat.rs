//! A headless seat's radar (RFC 0002 section 11, phase 6): its retained
//! object tracker with the seat's house as the viewer (`g_PlayerPtr`), driven
//! from the live simulation once per frame, the native `TechnoClass+0x4A0 @
//! 0x0070D990` cadence, and read by the seat's minimap layers and its radar
//! clicks.
//!
//! It is the seat's interface state, beside its `RadarEvents`: nothing here
//! is hashed, exchanged, replayed or read by the simulation, and the
//! EnemyObjectSensed events the pass raises reach only the seat's own radar
//! event array.
//!
//! Cost: one pass over every object per seat per frame, as gamemd's own
//! client runs it, plus one capture record per object. The records and the
//! tracker's stale-object list are scratch the seat keeps between passes,
//! and the pass runs serially (no prepared-update vector), so a frame pass
//! allocates only for a newly tracked object, a Building's brush, a bucket
//! that outgrows its capacity, or action 40's rebuild, which lists the
//! objects once.
//!
//! ## Dependency rules
//! - Part of sim/; depends on map/, rules/ and util/ only.
//! - NEVER depends on render/, ui/, audio/, net/.

use crate::map::entities::EntityCategory;
use crate::map::playfield::PlayfieldBounds;
use crate::rules::ruleset::RuleSet;
use crate::sim::game_entity::GameEntity;
use crate::sim::intern::InternedId;
use crate::sim::seat_spatial::SpatialProjection;
use crate::sim::world::Simulation;

use super::events::{RadarEventSource, RadarEvents};
use super::facts::RadarFacts;
use super::geometry::NativeRadarSurfaceGeometry;
use super::pick::{RadarInputTarget, radar_target};
use super::tracker::{RadarObjects, RadarSyncView, RadarTrackerEntry, RetainedRadarTracker};
use super::visibility::{RadarProjectionFacts, RadarSubject, radar_pixel_candidate_eligible};

/// The facts the windowed client's presentation record captures for one
/// object, kept in the seat's scratch between passes.
#[derive(Debug, Clone)]
pub struct SeatRadarRecord {
    stable_id: u64,
    facts: RadarFacts,
    center_xy: [i32; 2],
    screen: (f32, f32),
    world_z_off_map: i32,
}

/// One object as the seat's tracker pass reads it: the entity and its
/// captured record.
#[derive(Clone, Copy)]
pub struct SeatRadarObject<'a> {
    entity: &'a GameEntity,
    record: &'a SeatRadarRecord,
}

impl RadarSubject for SeatRadarObject<'_> {
    fn stable_id(&self) -> u64 {
        self.entity.stable_id()
    }
    fn owner(&self) -> InternedId {
        self.entity.owner()
    }
    fn type_ref(&self) -> InternedId {
        self.entity.type_ref()
    }
    fn category(&self) -> EntityCategory {
        self.entity.category()
    }
    fn position(&self) -> &crate::sim::components::Position {
        &self.entity.position
    }
    fn lifecycle(&self) -> &crate::sim::world::ObjectLifecycle {
        &self.entity.lifecycle
    }
    fn cloak_state(&self) -> i32 {
        self.entity.cloak().map_or(0, |cloak| cloak.state())
    }
    fn sinking(&self) -> bool {
        self.entity.sinking.is_active()
    }
    fn building_cloak_stage(&self) -> u8 {
        self.entity.building_cloak_stage()
    }
    fn veterancy(&self) -> &crate::sim::combat::veterancy::Veterancy {
        &self.entity.veterancy
    }
    fn center_xy(&self) -> [i32; 2] {
        self.record.center_xy
    }
    fn screen_position(&self) -> (f32, f32) {
        self.record.screen
    }
    fn on_bridge(&self) -> bool {
        self.entity.on_bridge()
    }
    fn world_z_leptons_off_map(&self) -> i32 {
        self.record.world_z_off_map
    }
    fn radar_enemy_sensed_prefilter(&self) -> bool {
        self.record.facts.enemy_sensed_prefilter_value()
    }
    fn radar_foundation(&self) -> Option<(u32, u32)> {
        self.record.facts.foundation_size()
    }
    fn radar_location(&self) -> crate::sim::components::DriveCoord {
        self.record.facts.location()
    }
    fn radar_navigation_cell(&self) -> Option<crate::map::cell_index::NativeCellIdentity> {
        self.record.facts.navigation_cell_identity()
    }
}

/// Capture every object of `sim` with `viewer` as the observer into
/// `records`, in stable-id order, as the windowed client's frame capture
/// does. `records` keeps its capacity between passes; the pick's navigation
/// words are read at the pick ([`SeatRadar::pick`]).
fn capture_records(
    sim: &Simulation,
    rules: &RuleSet,
    viewer: InternedId,
    records: &mut Vec<SeatRadarRecord>,
) {
    let terrain = sim.resolved_terrain();
    let cells = terrain.map(crate::map::resolved_terrain::NativeCellQuery::isolated);
    let binary_frame = sim.session().binary_frame();
    records.clear();
    for (stable_id, entity) in sim.entities().iter_sorted() {
        let location = crate::sim::movement::ground_pose::object_location(entity, terrain);
        let center = crate::sim::movement::ground_pose::object_get_coords(entity, terrain);
        records.push(SeatRadarRecord {
            stable_id,
            facts: RadarFacts::capture(
                entity,
                location,
                sim,
                rules,
                cells.as_ref(),
                binary_frame,
                Some(viewer),
                false,
            ),
            center_xy: [center.x, center.y],
            screen: crate::sim::visual_position::screen_position(entity),
            world_z_off_map: crate::sim::movement::ground_pose::object_world_z_leptons(
                entity, None,
            ),
        });
    }
}

/// The live simulation's objects for one tracker pass: the captured records
/// beside the entities they describe.
pub struct SeatRadarObjects<'a> {
    sim: &'a Simulation,
    records: &'a [SeatRadarRecord],
}

impl SeatRadarObjects<'_> {
    fn of<'o>(&'o self, record: &'o SeatRadarRecord) -> Option<SeatRadarObject<'o>> {
        Some(SeatRadarObject {
            entity: self.sim.entities().get(record.stable_id)?,
            record,
        })
    }
}

impl RadarObjects for SeatRadarObjects<'_> {
    type Object<'o>
        = SeatRadarObject<'o>
    where
        Self: 'o;
    fn radar_object(&self, id: u64) -> Option<SeatRadarObject<'_>> {
        let index = self
            .records
            .binary_search_by_key(&id, |record| record.stable_id)
            .ok()?;
        self.of(&self.records[index])
    }
    fn radar_objects(&self) -> impl Iterator<Item = SeatRadarObject<'_>> {
        self.records.iter().filter_map(|record| self.of(record))
    }
}

/// One dot the seat's radar draws: RenderCellPixel's winner at a generated
/// surface pixel, and the house its colour shows (`Radar655F48`: a
/// disguised object's disguise house, which may be none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeatRadarDot {
    pub stable_id: u64,
    pub pixel: (i32, i32),
    pub shown_owner: Option<InternedId>,
}

/// A seat's radar: its tracker and the playfield authority it was built for.
#[derive(Debug, Clone, Default)]
pub struct SeatRadar {
    tracker: RetainedRadarTracker,
    /// The playfield bounds and revision the tracker reflects; a new one is
    /// action 40's rebuild (`FUN_00655990`).
    installed: Option<(Option<PlayfieldBounds>, u64)>,
    /// The frame pass's object records, kept between passes.
    records: Vec<SeatRadarRecord>,
}

impl SeatRadar {
    pub fn tracker(&self) -> &RetainedRadarTracker {
        &self.tracker
    }

    /// The seat's frame pass for `viewer` on the radar's generated `surface`
    /// (none without a playfield: the seat has no radar picture). The
    /// EnemyObjectSensed requests go to `events`, the seat's own array, at
    /// `frame` (`InitRadarEvent @ 0x0065FB80`); the first pass after a load
    /// or a view change is a baseline that creates none.
    pub fn sync(
        &mut self,
        sim: &Simulation,
        rules: &RuleSet,
        viewer: InternedId,
        surface: Option<NativeRadarSurfaceGeometry>,
        events: &mut RadarEvents,
        frame: u64,
    ) {
        let Some(surface) = surface else {
            return;
        };
        let authority = (sim.playfield_bounds(), sim.playfield_revision());
        match self.installed {
            Some(installed) if installed == authority => {}
            // FUN_00655990 clears +0x423; FUN_006E21E0 then forces Buildings.
            Some(_) => self.tracker.reset_for_action40(),
            // A first install is not itself an action-40 firing.
            None => {
                self.tracker.reset_for_load_or_view();
                events.restart_tracker_baseline();
            }
        }
        self.installed = Some(authority);
        capture_records(sim, rules, viewer, &mut self.records);
        let objects = SeatRadarObjects {
            sim,
            records: &self.records,
        };
        let view = RadarSyncView {
            local_owner: Some(viewer),
            fog: sim.fog(),
            alliances: sim.house_alliances(),
            full_visibility: false,
            control: sim.control_projection(),
            rules: Some(rules),
            interner: Some(sim.interner()),
            projection: RadarProjectionFacts::generated(surface),
            playfield_bounds: sim.playfield_bounds(),
            resolved_terrain: sim.resolved_terrain(),
        };
        let config = &rules.radar_event_config;
        self.tracker
            .sync(&objects, sim.logic_order(), &view, false, |sensed| {
                // `InitRadarEvent @ 0x0065FB80` consumes CellToRadarPixel's
                // point in the generated primary surface.
                events.create_enemy_sensed(
                    RadarEventSource {
                        cell: sensed.cell,
                        radar_pixel: surface.cell_to_surface_pixel(sensed.cell),
                    },
                    frame,
                    surface.generated_size(),
                    config,
                );
            });
        events.finish_baseline();
    }

    /// The radar's order-click pick (`GetObjectAtRadarPixel @ 0x00656750`)
    /// at minimap layer `pixel` of `projection`: the object the layer draws
    /// there, the first of [`Self::dots`] whose surface pixel belongs to it
    /// ([`SpatialProjection::surface_pixel_minimap_pixel`], the minimap
    /// painter's rule), with its cell from its navigation words
    /// (`0x006567EF..0x00656828`); without a dot there, the cell of the
    /// surface pixel the layer pixel samples (the camera click's,
    /// [`SpatialProjection::minimap_pixel_surface_pixel`]) and no object.
    /// `None` off the grid or the surface.
    pub fn pick_minimap_pixel(
        &self,
        sim: &Simulation,
        rules: &RuleSet,
        viewer: InternedId,
        surface: NativeRadarSurfaceGeometry,
        projection: &SpatialProjection,
        pixel: (u32, u32),
    ) -> Option<RadarInputTarget> {
        let sample = projection.minimap_pixel_surface_pixel(pixel, surface)?;
        let shown = self
            .dots(sim, rules, viewer, surface)
            .into_iter()
            .find(|dot| projection.surface_pixel_minimap_pixel(dot.pixel, surface) == Some(pixel));
        Some(radar_target(
            shown.map(|dot| dot.stable_id),
            surface,
            sample,
            |stable_id| {
                let point = sim
                    .navigation_target_coordinate(
                        crate::sim::components::NavTargetRef::object(stable_id),
                        None,
                        rules,
                    )
                    .ok()?;
                Some((
                    crate::util::lepton::lepton_to_cell_packed(point.x),
                    crate::util::lepton::lepton_to_cell_packed(point.y),
                ))
            },
        ))
    }

    /// The dots the seat's radar draws (`RenderCellPixel @ 0x00655C50`): each
    /// occupied pixel's first eligible tracked object in the forward bucket
    /// scan, with the house its colour shows.
    pub fn dots(
        &self,
        sim: &Simulation,
        rules: &RuleSet,
        viewer: InternedId,
        surface: NativeRadarSurfaceGeometry,
    ) -> Vec<SeatRadarDot> {
        let control = sim.control_projection();
        let cells = sim
            .resolved_terrain()
            .map(crate::map::resolved_terrain::NativeCellQuery::isolated);
        let mut records = Vec::new();
        capture_records(sim, rules, viewer, &mut records);
        let objects = SeatRadarObjects {
            sim,
            records: &records,
        };
        let alliances = sim.house_alliances();
        let interner = sim.interner();
        let winners = self.tracker.visible_winners(|entry: RadarTrackerEntry| {
            let Some(object) = objects.radar_object(entry.stable_id) else {
                return false;
            };
            radar_pixel_candidate_eligible(
                &object,
                sim.houses(),
                Some(viewer),
                sim.fog(),
                alliances,
                false,
                &control,
                Some(rules),
                Some(interner),
                Some(surface.surface_pixel_to_visibility_cell((entry.x, entry.y))),
                cells.as_ref(),
            )
        });
        winners
            .into_iter()
            .filter_map(|entry| {
                let entity = objects.radar_object(entry.stable_id)?.entity;
                // Radar655F48 asks the disguise's house, and with it whether
                // the owner allies the viewer, only of a disguised object.
                let shown_owner = if entity.seldom.disguise.is_some_and(|d| d.is_disguised()) {
                    let allied = entity.owner() == viewer
                        || alliances.is_allied(interner, entity.owner(), viewer);
                    entity.disguise_house(false, Some(viewer), allied)
                } else {
                    Some(entity.owner())
                };
                Some(SeatRadarDot {
                    stable_id: entry.stable_id,
                    pixel: (entry.x, entry.y),
                    shown_owner,
                })
            })
            .collect()
    }
}
