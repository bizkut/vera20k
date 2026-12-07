//! The radar's retained object tracker (`RadarClass+0x1258`), its
//! once-per-frame object pass and its pick (RFC 0002 section 11, phase 6).
//!
//! Moved from `render/radar/tracker.rs` and the object pass of
//! `MinimapRenderer::update_unit_dots`: the windowed client drives it from
//! its presentation frame and draws over it (colours, the combat flash and
//! textures stay in the client); a headless seat drives it from the live
//! simulation once per frame, the native `TechnoClass+0x4A0 @ 0x0070D990`
//! cadence, in its `SeatBook`.
//!
//! It is interface state, not simulation state. Active YR's registered byte
//! (`TechnoClass+0x423`) and the discovery decisions are local-client facts:
//! they read the viewer (`g_PlayerPtr`) and that viewer's shroud. The tracker
//! is recreated by `FUN_00655990` and on load. Its dots are drawn by
//! `RadarClass::RenderCellPixel @ 0x00655C50` (RefreshRadar `0x00657D77`,
//! Update `0x006574C3`/`0x00657520`). `RenderTrackedObjects @ 0x00656150`,
//! which draws every tracked pixel without RenderCellPixel's eligibility
//! tests, is RefreshRadar's windowless branch (`g_hWnd` null, `0x00657D30`)
//! and does not run in a windowed game. Nothing here is hashed, exchanged or
//! replayed, and the sensed events it raises ([`RadarSensedEvent`]) reach only
//! the viewer's own radar event array: serializing or world-hashing it would
//! make a local view cache part of lockstep.
//!
//! `RadarClass::MarkPixelDirty @ 0x006562D0` queues one pixel for Update's
//! RenderCellPixel pass; the readers here recompute every dot instead, so
//! its callers' requests are subsumed.
//!
//! Sim-scale deviation, the maintainer's choice: the windowed client syncs
//! the tracker once per drawn picture, not once per Logic frame
//! (`TechnoClass+0x4A0`, `0x0070D990`), so that no per-tick pass runs over
//! every unit. When several frames pass between pictures, objects sharing one
//! exact pixel can take another order there: only which of them colours that
//! pixel or answers a click on it differs. A headless seat syncs every frame.
//!
//! ## Dependency rules
//! - Part of sim/; depends on map/, rules/ and util/ only.
//! - NEVER depends on render/, ui/, audio/, net/.

use crate::map::entities::EntityCategory;
use crate::map::playfield::PlayfieldBounds;
use crate::rules::ruleset::RuleSet;
use crate::sim::intern::InternedId;
use crate::sim::vision::FogState;
use crate::sim::world::ControlProjection;
use crate::util::lookup_hash::{LookupMap, LookupSet};

use super::visibility::{
    RadarObjectUpdate, RadarProjectionFacts, RadarSubject, build_radar_object_update,
    radar_object_update_is_dummy_free,
};

const TRACKER_BUCKET_COUNT: usize = 256;

/// One tracked pixel of one object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadarTrackerEntry {
    pub stable_id: u64,
    pub x: i32,
    pub y: i32,
}

/// The objects a tracker pass reads: the windowed client's presentation
/// frame, or a headless seat's view of the live simulation.
pub trait RadarObjects: Sync {
    type Object<'o>: RadarSubject + Sync
    where
        Self: 'o;
    fn radar_object(&self, id: u64) -> Option<Self::Object<'_>>;
    /// Every object, in stable-id order.
    fn radar_objects(&self) -> impl Iterator<Item = Self::Object<'_>>;
}

/// What one tracker pass reads besides the objects: the viewer
/// (`g_PlayerPtr`), its shroud and alliances, and the radar's projection.
pub struct RadarSyncView<'a> {
    pub local_owner: Option<InternedId>,
    pub fog: &'a FogState,
    pub alliances: &'a crate::sim::house_diplomacy::HouseAlliances,
    pub full_visibility: bool,
    pub control: ControlProjection<'a>,
    pub rules: Option<&'a RuleSet>,
    pub interner: Option<&'a crate::sim::intern::StringInterner>,
    pub projection: RadarProjectionFacts,
    pub playfield_bounds: Option<PlayfieldBounds>,
    pub resolved_terrain: Option<&'a crate::map::resolved_terrain::ResolvedTerrainGrid>,
}

impl RadarSyncView<'_> {
    fn update(
        &self,
        entity: &impl RadarSubject,
        cells: Option<&crate::map::resolved_terrain::NativeCellQuery<'_>>,
    ) -> RadarObjectUpdate {
        build_radar_object_update(
            entity,
            self.local_owner,
            self.fog,
            self.alliances,
            self.full_visibility,
            &self.control,
            self.rules,
            self.interner,
            self.projection,
            self.playfield_bounds,
            cells,
        )
    }
}

#[derive(Default)]
struct RadarProjectionScratch<'a> {
    cells: Option<crate::map::resolved_terrain::NativeCellQuery<'a>>,
}

impl Clone for RadarProjectionScratch<'_> {
    fn clone(&self) -> Self {
        // map_with clones its seed per worker; a query's Dummy must stay private.
        Self::default()
    }
}

/// The logic-order updates that cannot read or stamp the fallback Cell,
/// computed side by side; the others stay `None` for the serial pass.
fn prepare_logic_order_updates<O: RadarObjects>(
    objects: &O,
    logic_order: &[u64],
    view: &RadarSyncView<'_>,
) -> Vec<Option<RadarObjectUpdate>> {
    crate::sim::parallel::map_with(
        logic_order,
        RadarProjectionScratch::default(),
        |scratch, stable_id| {
            let entity = objects.radar_object(*stable_id)?;
            if !radar_object_update_is_dummy_free(
                &entity,
                view.local_owner,
                view.full_visibility,
                view.projection,
                view.playfield_bounds,
                view.resolved_terrain,
            ) {
                return None;
            }
            let cells = view.resolved_terrain.map(|terrain| {
                scratch.cells.get_or_insert_with(|| {
                    crate::map::resolved_terrain::NativeCellQuery::isolated(terrain)
                })
            });
            Some(view.update(&entity, cells.as_deref()))
        },
    )
}

#[derive(Debug, Clone)]
struct RadarObjectCache {
    cached_x: i32,
    cached_y: i32,
    registered: bool,
    discovered: bool,
    owner: InternedId,
    local_front: bool,
    pixels: Vec<(i32, i32)>,
}

/// TechnoClass+0x4A0's EnemyObjectSensed request (`0x0070DA95..0x0070DAD7`):
/// the viewer's own radar event, never simulation state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadarSensedEvent {
    pub stable_id: u64,
    pub out_code: u8,
    pub cell: (u16, u16),
}

/// The viewer's equivalent of RadarClass+0x1258 plus the per-object cached
/// `+0x208/+0x20C`, registered `+0x423`, and discovery facts needed to update
/// it. Bucket order is observable because `RenderCellPixel @ 0x00655C50`
/// selects the first eligible exact-coordinate entry.
#[derive(Debug, Clone)]
pub struct RetainedRadarTracker {
    buckets: Vec<Vec<RadarTrackerEntry>>,
    /// By stable id. Its order reaches nothing: stale objects' entries leave
    /// the same buckets in whatever order they are removed.
    objects: LookupMap<u64, RadarObjectCache>,
    action40_building_tail_pending: bool,
    /// [`Self::remove_absent_or_ineligible`]'s scratch, kept between passes.
    stale: Vec<u64>,
}

/// `RadarClass::CreateTracker @ 0x006558D0` (its sole caller is the random
/// map generator, `0x0059A51A`) allocates the same 256 empty buckets. Its
/// teardown, `FreeBuffers @ 0x00655A90` from the destructor `0x00652C00`, is
/// this value's drop.
impl Default for RetainedRadarTracker {
    fn default() -> Self {
        Self {
            buckets: vec![Vec::new(); TRACKER_BUCKET_COUNT],
            objects: LookupMap::default(),
            action40_building_tail_pending: false,
            stale: Vec::new(),
        }
    }
}

impl RetainedRadarTracker {
    /// `FUN_00655990` recreates tracker storage and clears every Techno's
    /// `+0x423`, but does not clear discovery. The action's immediate forced
    /// tail repopulates Buildings in reverse BuildingClass array order; mobiles
    /// remain clear until their later ordinary `TechnoClass+0x4A0` visit.
    pub fn reset_for_action40(&mut self) {
        for bucket in &mut self.buckets {
            bucket.clear();
        }
        for cache in self.objects.values_mut() {
            cache.registered = false;
            cache.pixels.clear();
        }
        self.action40_building_tail_pending = true;
    }

    /// Load/view replacement reconstructs all local presentation facts from
    /// the restored world and fog, matching radar-storage recreation.
    pub fn reset_for_load_or_view(&mut self) {
        for bucket in &mut self.buckets {
            bucket.clear();
        }
        self.objects.clear();
        self.action40_building_tail_pending = false;
    }

    pub fn take_action40_building_tail_pending(&mut self) -> bool {
        std::mem::take(&mut self.action40_building_tail_pending)
    }

    /// Remove objects which no longer exist or have reached an unregistering
    /// lifecycle state. Objects merely absent from LogicClass are retained:
    /// native radar registration is independent of LogicVector membership.
    pub fn remove_absent_or_ineligible<O: RadarObjects>(&mut self, objects: &O) {
        // The pass's scratch keeps its capacity across passes.
        let mut stale = std::mem::take(&mut self.stale);
        stale.clear();
        stale.extend(self.objects.keys().copied().filter(|&stable_id| {
            objects.radar_object(stable_id).is_none_or(|entity| {
                entity.lifecycle().in_limbo() || !entity.lifecycle().object_alive()
            })
        }));
        for &stable_id in &stale {
            self.unregister(stable_id);
            self.objects.remove(&stable_id);
        }
        self.stale = stale;
    }

    /// One pass over `objects` as `TechnoClass+0x4A0` visits them: the
    /// stale entries out, action 40's forced Building tail in reverse
    /// BuildingClass array order (`FUN_006E21E0`) when pending, then every
    /// object in `logic_order`. Each EnemyObjectSensed request goes to
    /// `sensed`, for the viewer's own radar event array. With `in_parallel`
    /// the updates that cannot touch the fallback Cell are built side by side
    /// first ([`prepare_logic_order_updates`]); the answers are the serial
    /// pass's either way.
    pub fn sync<O: RadarObjects>(
        &mut self,
        objects: &O,
        logic_order: &[u64],
        view: &RadarSyncView<'_>,
        in_parallel: bool,
        mut sensed: impl FnMut(RadarSensedEvent),
    ) {
        // One isolated query per pass: radar lookups stamp their own copy
        // of the fallback Cell, never the simulation's.
        let cells = view
            .resolved_terrain
            .map(crate::map::resolved_terrain::NativeCellQuery::isolated);
        self.remove_absent_or_ineligible(objects);
        if self.take_action40_building_tail_pending() {
            // The objects come in stable-id order.
            let records: Vec<_> = objects.radar_objects().collect();
            for entity in records.into_iter().rev() {
                if entity.category() != EntityCategory::Structure
                    || !entity.lifecycle().object_alive()
                    || entity.lifecycle().in_limbo()
                {
                    continue;
                }
                if let Some(event) = self.update_object(view.update(&entity, cells.as_ref()), true)
                {
                    sensed(event);
                }
            }
        }
        let prepared = in_parallel.then(|| prepare_logic_order_updates(objects, logic_order, view));
        for (index, &stable_id) in logic_order.iter().enumerate() {
            let Some(entity) = objects.radar_object(stable_id) else {
                continue;
            };
            let update = prepared
                .as_ref()
                .and_then(|prepared| prepared[index])
                .unwrap_or_else(|| view.update(&entity, cells.as_ref()));
            if let Some(event) = self.update_object(update, false) {
                sensed(event);
            }
        }
    }

    /// `TechnoClass+0x4A0 @ 0x0070D990` for one object.
    /// The exact native order is remove OLD, write cached coordinates, then add
    /// NEW. Buildings retain their old cached coordinate on ordinary param=0;
    /// action 40 passes param=1 and therefore forces recomputation.
    pub fn update_object(
        &mut self,
        update: RadarObjectUpdate,
        force_building_coord: bool,
    ) -> Option<RadarSensedEvent> {
        let existing = self.objects.get(&update.stable_id);
        let old_origin = existing.map(|cache| (cache.cached_x, cache.cached_y));
        let origin = if update.foundation.is_some() && !force_building_coord {
            old_origin.unwrap_or(update.origin)
        } else {
            update.origin
        };
        let was_registered = existing.is_some_and(|cache| cache.registered);
        let was_discovered = existing.is_some_and(|cache| cache.discovered);
        let discovered = was_discovered || update.discovery_observed;
        let visibility = update.visibility.evaluate(discovered);
        // A visible object whose pixel lies off the generated surface is
        // drawn on its edge, re-projected from its Location with clamping
        // (`0x0070DB27..0x0070DB64`), while its cell is in the playfield;
        // otherwise it is radar-invisible (`0x0070DB0A..0x0070DB25`).
        let (origin, visible) = match update.surface_edge {
            Some(edge) if visibility.visible && !edge.contains(origin) => {
                match edge.in_playfield_origin {
                    Some(clamped) => (clamped, true),
                    None => (origin, false),
                }
            }
            _ => (origin, visibility.visible),
        };
        let registration_identity_changed = existing.is_some_and(|cache| {
            cache.owner != update.owner || cache.local_front != update.local_front
        });

        let remove = was_registered
            && (old_origin != Some(origin) || !visible || registration_identity_changed);
        if remove {
            self.unregister(update.stable_id);
        }

        let registered_after_remove = was_registered && !remove;
        self.objects
            .entry(update.stable_id)
            .and_modify(|cache| {
                cache.cached_x = origin.0;
                cache.cached_y = origin.1;
                cache.discovered = discovered;
                cache.owner = update.owner;
                cache.local_front = update.local_front;
            })
            .or_insert(RadarObjectCache {
                cached_x: origin.0,
                cached_y: origin.1,
                registered: false,
                discovered,
                owner: update.owner,
                local_front: update.local_front,
                pixels: Vec::new(),
            });

        if visible && !registered_after_remove {
            // A mobile's one pixel registers without allocating; only a
            // Building's brush is built (`0x00656580`).
            match update.foundation {
                None => self.register(update.stable_id, [origin], update.local_front),
                Some((width, height)) => {
                    let brush = radar_foundation_brush(width, height, update.radar_scale);
                    self.register(
                        update.stable_id,
                        brush
                            .into_iter()
                            .map(|(x, y)| (origin.0.wrapping_add(x), origin.1.wrapping_add(y))),
                        update.local_front,
                    );
                }
            }
        }
        if visibility.out_code != 0 && update.enemy_sensed_prefilter && update.sensor_array_warn {
            update.event_source_cell.map(|cell| RadarSensedEvent {
                stable_id: update.stable_id,
                out_code: visibility.out_code,
                cell,
            })
        } else {
            None
        }
    }

    /// AddObjectToTracker @ 0x00655560: reject an exact duplicate, insert the
    /// local player's object at bucket front, append every non-local object.
    fn add(
        buckets: &mut [Vec<RadarTrackerEntry>],
        entry: RadarTrackerEntry,
        local_front: bool,
    ) -> bool {
        let bucket = &mut buckets[tracker_bucket(entry.x, entry.y)];
        if bucket.contains(&entry) {
            return false;
        }
        if local_front {
            bucket.insert(0, entry);
        } else {
            bucket.push(entry);
        }
        true
    }

    fn register(
        &mut self,
        stable_id: u64,
        pixels: impl IntoIterator<Item = (i32, i32)>,
        local_front: bool,
    ) {
        let Self {
            buckets, objects, ..
        } = self;
        let mut cache = objects.get_mut(&stable_id);
        for (x, y) in pixels {
            let entry = RadarTrackerEntry { stable_id, x, y };
            if Self::add(buckets, entry, local_front)
                && let Some(cache) = cache.as_deref_mut()
                && !cache.pixels.contains(&(x, y))
            {
                cache.pixels.push((x, y));
            }
        }
        if let Some(cache) = cache {
            cache.registered = true;
        }
    }

    /// RemoveObjectFromTracker @ 0x00655740 shifts the remaining vector over
    /// the removed entry. `Vec::remove` preserves that exact relative order.
    fn unregister(&mut self, stable_id: u64) {
        let Some(cache) = self.objects.get_mut(&stable_id) else {
            return;
        };
        for &(x, y) in &cache.pixels {
            let bucket = &mut self.buckets[tracker_bucket(x, y)];
            if let Some(index) = bucket
                .iter()
                .position(|entry| entry.stable_id == stable_id && entry.x == x && entry.y == y)
            {
                bucket.remove(index);
            }
        }
        cache.registered = false;
        cache.pixels.clear();
    }

    /// RenderCellPixel's forward bucket scan, once for each occupied exact
    /// coordinate. An ineligible earlier entry does not block a later one.
    pub fn visible_winners(
        &self,
        mut eligible: impl FnMut(RadarTrackerEntry) -> bool,
    ) -> Vec<RadarTrackerEntry> {
        let mut chosen = LookupSet::default();
        let mut winners = Vec::new();
        for bucket in &self.buckets {
            for &entry in bucket {
                let coordinate = u64::from(entry.x as u32) | u64::from(entry.y as u32) << 32;
                if chosen.contains(&coordinate) || !eligible(entry) {
                    continue;
                }
                chosen.insert(coordinate);
                winners.push(entry);
            }
        }
        winners
    }

    /// `RadarClass::GetObjectAtRadarPixel @ 0x00656750` scans the selected
    /// bucket from back to front and returns the first exact-coordinate object.
    /// This is deliberately the reverse of `RenderCellPixel`'s forward scan.
    pub fn object_at_pixel(&self, x: i32, y: i32) -> Option<u64> {
        self.buckets[tracker_bucket(x, y)]
            .iter()
            .rev()
            .find(|entry| entry.x == x && entry.y == y)
            .map(|entry| entry.stable_id)
    }

    /// An installed pixel whose reverse hit still selects this object. A
    /// covered or retired entry cannot supply an ordinary input target. The caller
    /// admits only pixels represented by its current screen geometry.
    pub fn clickable_pixel(
        &self,
        stable_id: u64,
        mut usable: impl FnMut((i32, i32)) -> bool,
    ) -> Option<(i32, i32)> {
        let cache = self.objects.get(&stable_id)?;
        if !cache.registered {
            return None;
        }
        cache
            .pixels
            .iter()
            .copied()
            .find(|&(x, y)| self.object_at_pixel(x, y) == Some(stable_id) && usable((x, y)))
    }

    #[cfg(test)]
    pub(crate) fn is_registered(&self, stable_id: u64) -> bool {
        self.objects
            .get(&stable_id)
            .is_some_and(|cache| cache.registered)
    }

    #[cfg(test)]
    pub(crate) fn entries_at(&self, x: i32, y: i32) -> Vec<u64> {
        self.buckets[tracker_bucket(x, y)]
            .iter()
            .filter(|entry| entry.x == x && entry.y == y)
            .map(|entry| entry.stable_id)
            .collect()
    }
}

fn tracker_bucket(x: i32, y: i32) -> usize {
    x.wrapping_sub(y.wrapping_mul(5)) as u32 as usize & 0xff
}

/// Building radar brush constructor @ 0x006563B0. Native scales the foundation
/// width/height by radar zoom, rounds with +0.5, applies the 1-vs-2 minimum,
/// then emits this ordered isometric diamond rather than an occupancy square.
/// Native builds it once per Foundation index from the foundation size
/// tables; `RadarClass::GetFoundationPixels @ 0x00656580` returns the entry
/// for a building's type. Computing it from the same width and height here
/// gives the same pixels. Ares 3.0 builds a custom foundation's shape by the
/// same rows from its width and height (UpdateFoundationRadarShape 1000F510,
/// called for every type by 10015580, hook `0x006563B0`) and returns it for
/// a Foundation past the 22 stock ones (10015540, hook `0x00656584`).
pub fn radar_foundation_brush(
    foundation_width: u32,
    foundation_height: u32,
    radar_scale: f32,
) -> Vec<(i32, i32)> {
    // `0x006563E2..0x00656446`: FILD the cell count, FMUL the f32 zoom, FADD
    // 0.5, raise to 1.0 for one cell (the multiply skipped) or 2.0 otherwise,
    // then `ftol`, all at x87 precision; f32 arithmetic rounds 5 x 0.7 up to
    // 3.5 and gives a cell too many.
    let scaled_dimension = |cells: u32| {
        use crate::util::native_x87::{NativeF32Bits, NativeF64Bits, X87Chop53, X87Ordering};
        let constant = |value: f64| X87Chop53::load_f64(NativeF64Bits::from_bits(value.to_bits()));
        let minimum = if cells == 1 { 1 } else { 2 };
        let (Ok(scale), Ok(half), Ok(floor)) = (
            X87Chop53::load_f32(NativeF32Bits::from_bits(radar_scale.to_bits())),
            constant(0.5),
            constant(f64::from(minimum)),
        ) else {
            return minimum;
        };
        let scaled = if cells == 1 {
            scale
        } else {
            X87Chop53::mul(X87Chop53::load_i32(cells as i32), scale)
        };
        let value = X87Chop53::add(scaled, half);
        let value = if X87Chop53::compare(floor, value) == X87Ordering::Greater {
            floor
        } else {
            value
        };
        X87Chop53::ftol_i32_low_masked(value)
    };
    let width = scaled_dimension(foundation_width);
    let height = scaled_dimension(foundation_height);
    let mut pixels = Vec::new();
    for row in 0..width.wrapping_add(height).wrapping_sub(1) {
        let start = if row < height {
            -row
        } else {
            row.wrapping_sub(height.wrapping_mul(2)).wrapping_add(2)
        };
        let end = if row < width {
            row
        } else {
            width.wrapping_mul(2).wrapping_sub(row).wrapping_sub(2)
        };
        for x in start..=end {
            pixels.push((x, row));
        }
    }
    pixels
}

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    use super::*;
    use crate::sim::intern::test_intern;
    use crate::sim::seat_radar::visibility::{
        RadarMobileVisibilityFacts, RadarRegistrationVisibilityFacts, RadarSurfaceEdge,
    };

    fn visible_mobile_facts() -> RadarMobileVisibilityFacts {
        RadarMobileVisibilityFacts {
            type_invisible: false,
            sinking: false,
            object_alive: true,
            in_limbo: false,
            owner_is_human_player: false,
            fresh_in_playfield: true,
            shrouded: false,
            cloak_state: 0,
            has_sensor: false,
            allied_with_current_player: false,
            height_leptons: 0,
            veteran_radar_invisible: false,
        }
    }

    fn update(stable_id: u64, local_front: bool) -> RadarObjectUpdate {
        RadarObjectUpdate {
            stable_id,
            owner: test_intern(if local_front { "Local" } else { "Enemy" }),
            origin: (40, 60),
            event_source_cell: Some((10, 20)),
            enemy_sensed_prefilter: true,
            sensor_array_warn: true,
            foundation: None,
            radar_scale: 1.0,
            discovery_observed: true,
            visibility: RadarRegistrationVisibilityFacts::Mobile(visible_mobile_facts()),
            local_front,
            surface_edge: None,
        }
    }

    #[test]
    fn radar_tracker_duplicate_insert_is_rejected_and_removal_preserves_order() {
        let mut tracker = RetainedRadarTracker::default();
        tracker.update_object(update(1, false), false);
        tracker.register(1, [(40, 60)], false);
        tracker.update_object(update(2, false), false);
        tracker.update_object(update(3, false), false);
        assert_eq!(tracker.entries_at(40, 60), vec![1, 2, 3]);
        tracker.unregister(2);
        assert_eq!(tracker.entries_at(40, 60), vec![1, 3]);
    }

    #[test]
    fn radar_tracker_move_hidden_and_newly_visible_follow_remove_write_add_order() {
        let mut tracker = RetainedRadarTracker::default();
        tracker.update_object(update(1, false), false);
        let mut moved = update(1, false);
        moved.origin = (41, 61);
        tracker.update_object(moved, false);
        assert!(tracker.entries_at(40, 60).is_empty());
        assert_eq!(tracker.entries_at(41, 61), vec![1]);

        moved.visibility = RadarRegistrationVisibilityFacts::Mobile(RadarMobileVisibilityFacts {
            shrouded: true,
            ..visible_mobile_facts()
        });
        tracker.update_object(moved, false);
        assert!(!tracker.is_registered(1));
        moved.visibility = RadarRegistrationVisibilityFacts::Mobile(visible_mobile_facts());
        tracker.update_object(moved, false);
        assert!(tracker.is_registered(1));
        assert_eq!(tracker.entries_at(41, 61), vec![1]);
    }

    /// Off the generated surface, an object whose cell is outside the
    /// playfield is radar-invisible (`0x0070DB0A..0x0070DB25`); inside, its
    /// pixel is clamped onto the edge (`0x0070DB27..0x0070DB64`).
    #[test]
    fn radar_tracker_clamps_an_off_surface_pixel_only_inside_the_playfield() {
        let mut tracker = RetainedRadarTracker::default();
        let mut off = update(1, false);
        off.surface_edge = Some(RadarSurfaceEdge {
            size: (40, 100),
            in_playfield_origin: None,
        });
        tracker.update_object(off, false);
        assert!(!tracker.is_registered(1));
        off.surface_edge = Some(RadarSurfaceEdge {
            size: (40, 100),
            in_playfield_origin: Some((39, 60)),
        });
        tracker.update_object(off, false);
        assert_eq!(tracker.entries_at(39, 60), vec![1]);
    }

    #[test]
    fn radar_tracker_consumes_nonzero_visibility_outcode_as_local_event() {
        let mut tracker = RetainedRadarTracker::default();
        let mut sensed = update(1, false);
        sensed.visibility = RadarRegistrationVisibilityFacts::Mobile(RadarMobileVisibilityFacts {
            cloak_state: 2,
            has_sensor: true,
            ..visible_mobile_facts()
        });
        assert_eq!(
            tracker.update_object(sensed, false),
            Some(RadarSensedEvent {
                stable_id: 1,
                out_code: 1,
                cell: (10, 20),
            })
        );
        sensed.visibility = RadarRegistrationVisibilityFacts::Mobile(RadarMobileVisibilityFacts {
            cloak_state: 2,
            has_sensor: true,
            allied_with_current_player: true,
            ..visible_mobile_facts()
        });
        assert_eq!(tracker.update_object(sensed, false), None);
        sensed.visibility = RadarRegistrationVisibilityFacts::Mobile(RadarMobileVisibilityFacts {
            cloak_state: 2,
            has_sensor: true,
            allied_with_current_player: false,
            ..visible_mobile_facts()
        });
        sensed.enemy_sensed_prefilter = false;
        assert_eq!(
            tracker.update_object(sensed, false),
            None,
            "native Foot/+0x684 prefilter rejects before CreateRadarEvent"
        );
    }

    /// `0x0065641F..0x00656446` scales at x87 precision: 5 cells at the zoom
    /// a 200-wide raw map gets (f32 0.7, just under) make 3.9999... and
    /// `ftol` gives 3, where f32 arithmetic rounds to 4.
    #[test]
    fn radar_brush_scales_foundations_at_x87_precision() {
        let zoom = 140.0_f32 / 200.0;
        let rows = |cells| radar_foundation_brush(cells, 1, zoom).last().unwrap().1 + 1;
        assert_eq!(rows(5), 3);
        assert_eq!(rows(2), 2);
    }

    #[test]
    fn radar_tracker_building_brush_is_native_irregular_diamond() {
        assert_eq!(
            radar_foundation_brush(3, 3, 1.0),
            vec![
                (0, 0),
                (-1, 1),
                (0, 1),
                (1, 1),
                (-2, 2),
                (-1, 2),
                (0, 2),
                (1, 2),
                (2, 2),
                (-1, 3),
                (0, 3),
                (1, 3),
                (0, 4),
            ]
        );
    }

    #[test]
    fn radar_tracker_action40_building_tail_uses_reverse_creation_order() {
        let mut tracker = RetainedRadarTracker::default();
        let mut older = update(1, false);
        older.foundation = Some((1, 1));
        let mut newer = update(2, false);
        newer.foundation = Some((1, 1));
        tracker.reset_for_action40();
        assert!(tracker.take_action40_building_tail_pending());
        // BuildingClass array insertion follows monotonic Abstract stable
        // creation IDs in Rust; FUN_006E21E0 walks that array backward.
        tracker.update_object(newer, true);
        tracker.update_object(older, true);
        assert_eq!(tracker.entries_at(40, 60), vec![2, 1]);
    }
}
