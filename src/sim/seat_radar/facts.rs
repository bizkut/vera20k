//! What the radar reads of one object beyond its entity record.
//!
//! The predicates and the object update live in [`crate::sim::seat_radar`];
//! this record keeps only the values they ask of the object. The windowed
//! client captures it into its presentation frame, so drawing never touches
//! the live simulation thread; a headless seat captures it from the live
//! simulation for its tracker pass ([`super::seat::SeatRadarObjects`]).
//! Moved from `render/radar/facts.rs`.
#[allow(unused_imports)]
use crate::map::entities::EntityCategory;
use crate::sim::intern::InternedId;

/// What the radar reads of one object that its record does not carry,
/// captured into the record (`app::presentation::frame_scene::SceneFacts`)
/// by the functions the radar asked of the object.
#[derive(Clone, Debug, Default)]
pub struct RadarFacts {
    /// [`crate::sim::seat_radar::visibility::enemy_sensed_prefilter`].
    pub enemy_sensed_prefilter: bool,
    /// A Structure's `Foundation` dimensions.
    pub foundation: Option<(u32, u32)>,
    /// `ground_pose::object_location` (Location `+0x9C`) on the map.
    pub location: [i32; 3],
    /// `ground_pose::entity_navigation_cell_identity` (GetCell, vt+0x1C4) on
    /// the map; `None` without the map or when it fails.
    pub navigation_cell: Option<crate::map::cell_index::NativeCellIdentity>,
    /// `radar_combat_flash.remaining` at the committed binary frame.
    pub combat_flash_remaining: i32,
    /// `GameEntity::disguise_house(false, local player, allied)` for
    /// `allied` false and true.
    pub disguise_house: [Option<InternedId>; 2],
    /// A radar click's cell words for it (`0x006567EF..0x00656828`):
    /// `Simulation::navigation_target_coordinate` with no requester,
    /// truncated and packed.
    pub navigation_cell_words: Option<(i16, i16)>,
}

impl RadarFacts {
    /// Captured with the live world: `location` is
    /// `ground_pose::object_location` on the map, `cells` the capture's
    /// isolated query of the map, `observer` the local player.
    pub fn capture(
        entity: &crate::sim::game_entity::GameEntity,
        location: crate::sim::components::DriveCoord,
        sim: &crate::sim::world::Simulation,
        rules: &crate::rules::ruleset::RuleSet,
        cells: Option<&crate::map::resolved_terrain::NativeCellQuery<'_>>,
        binary_frame: u32,
        observer: Option<InternedId>,
        navigation_words: bool,
    ) -> Self {
        Self {
            enemy_sensed_prefilter: crate::sim::seat_radar::visibility::enemy_sensed_prefilter(
                entity,
            ),
            foundation: (entity.category() == crate::map::entities::EntityCategory::Structure)
                .then(|| {
                    let (width, height) = entity.seldom.type_facts.foundation().dimensions();
                    (u32::from(width), u32::from(height))
                }),
            location: [location.x, location.y, location.z],
            navigation_cell: cells.and_then(|cells| {
                crate::sim::movement::ground_pose::entity_navigation_cell_identity(
                    entity,
                    cells,
                    Some((rules, sim.interner())),
                )
                .ok()
            }),
            combat_flash_remaining: entity
                .seldom
                .radar_combat_flash
                .remaining(binary_frame as i32),
            disguise_house: [false, true]
                .map(|allied| entity.disguise_house(false, observer, allied)),
            // The radar pick's hit words; a headless seat reads them from
            // the live simulation at its pick instead.
            navigation_cell_words: navigation_words
                .then(|| {
                    sim.navigation_target_coordinate(
                        crate::sim::components::NavTargetRef::object(entity.stable_id()),
                        None,
                        rules,
                    )
                    .ok()
                })
                .flatten()
                .map(|point| {
                    (
                        crate::util::lepton::lepton_to_cell_packed(point.x),
                        crate::util::lepton::lepton_to_cell_packed(point.y),
                    )
                }),
        }
    }

    pub fn location(&self) -> crate::sim::components::DriveCoord {
        let [x, y, z] = self.location;
        crate::sim::components::DriveCoord { x, y, z }
    }
}

impl RadarFacts {
    pub fn foundation_size(&self) -> Option<(u32, u32)> {
        self.foundation
    }

    pub fn navigation_cell_identity(&self) -> Option<crate::map::cell_index::NativeCellIdentity> {
        self.navigation_cell
    }

    pub fn enemy_sensed_prefilter_value(&self) -> bool {
        self.enemy_sensed_prefilter
    }
}
