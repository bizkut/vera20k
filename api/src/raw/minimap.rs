//! The seat's minimap layers (RFC 0002 section 11, phase 6): its radar
//! picture, `RadarClass` with the seat's house as the viewer, resampled onto
//! the seat's minimap grid.
//!
//! A layer pixel's terrain stands for the generated radar-surface pixel
//! holding its centre (`SpatialProjection::minimap_pixel_surface_pixel`, the
//! camera click's sample), and that pixel's cell is the radar's own inverse
//! (`RenderCellPixel 0x00655CB8`). The terrain layers read that cell through
//! the seat's read gate, as the screen's do; `visibility_map` is the radar's
//! shroud test. The dots are the seat's tracker's (`sim::seat_radar::seat`):
//! exactly the objects the seat's own radar draws, in the colour of the house
//! it shows, each at the layer pixel holding its surface pixel's centre
//! (`SpatialProjection::surface_pixel_minimap_pixel`), the first in scan
//! order winning; the radar's order click at a layer pixel picks that dot
//! (`SeatRadar::pick_minimap_pixel`). While the seat's radar is offline
//! (`HouseClass::Has_Radar 0x00508DF0`) every layer is zero: the radar shows
//! nothing then.

use vera20k_core::headless_scenario::HeadlessScenario;
use vera20k_core::sim::ext_modules::client_reads::{self, ClientView};
use vera20k_core::sim::ext_modules::{client_cell_ref, house_ref};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::radar::RadarEventOutline;
use vera20k_core::sim::seat_beacons::BeaconManager;
use vera20k_core::sim::seat_camera::SeatCamera;
use vera20k_core::sim::seat_radar::events::RadarEvents;
use vera20k_core::sim::seat_radar::geometry::{NativeRadarSurfaceGeometry, native_viewport_rect};
use vera20k_core::sim::seat_radar::seat::SeatRadar;
use vera20k_core::sim::seat_radar::visibility::radar_cell_shrouded;
use vera20k_core::sim::seat_spatial::{SpatialCameraSetup, SpatialProjection};

use super::beacons;
use super::observe::{owner_alliance, read};
use super::spatial::{image8, image32, passable_property, read_in};
use crate::proto;

/// What the seat's minimap reads besides the shared world.
pub(crate) struct MinimapSeat<'a> {
    pub house: InternedId,
    pub camera: &'a SeatCamera,
    pub setup: SpatialCameraSetup,
    pub radar: &'a SeatRadar,
    pub events: &'a RadarEvents,
    pub beacons: &'a BeaconManager,
    pub selected: &'a [u64],
    /// The radar's generated surface; none without a playfield.
    pub surface: Option<NativeRadarSurfaceGeometry>,
}

/// The value `alerts` takes for a radar event's outline.
fn outline_value(outline: RadarEventOutline) -> u8 {
    match outline {
        RadarEventOutline::Attack => 1,
        RadarEventOutline::Sensed => 2,
        RadarEventOutline::Notice => 3,
    }
}

/// `alerts`' value for a beacon the seat sees.
const BEACON: u8 = 4;

/// The seat's minimap layers now.
pub(crate) fn minimap_layers(
    scenario: &HeadlessScenario,
    view: &ClientView<'_>,
    seat: &MinimapSeat<'_>,
) -> proto::SpatialMinimapLayers {
    let size = seat.setup.minimap();
    let len = size.0 as usize * size.1 as usize;
    let mut height = vec![0u8; len];
    let mut visibility = vec![0u8; len];
    let mut camera = vec![0u8; len];
    let mut player_id = vec![0u8; len];
    let mut player_relative = vec![0u8; len];
    let mut selected = vec![0u8; len];
    let mut resources = vec![0u32; len];
    let mut alerts = vec![0u8; len];
    let mut buildable = vec![0u8; len];
    let mut pathable = vec![0u8; len];
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let online = vera20k_core::sim::radar::has_radar_for_owner(
        sim,
        rules,
        sim.interner().resolve(seat.house),
    );
    if let Some(surface) = seat.surface.filter(|_| online) {
        let projection = SpatialProjection::new(seat.setup, seat.camera);
        let terrain = sim.resolved_terrain();
        let cells = terrain.map(vera20k_core::map::resolved_terrain::NativeCellQuery::isolated);
        let passable = passable_property(seat.setup.speed_type());
        // The layer pixel a generated-surface pixel belongs to: one rule for
        // the painter and the radar click's pick.
        let layer_index = |pixel: (i32, i32)| -> Option<usize> {
            let (lx, ly) = projection.surface_pixel_minimap_pixel(pixel, surface)?;
            Some(ly as usize * size.0 as usize + lx as usize)
        };
        let rect = seat.camera.centre_cell(sim).map(|centre| {
            let (viewport_w, viewport_h) = seat.setup.viewport();
            native_viewport_rect(surface, centre, viewport_w as i32, viewport_h as i32, 1.0)
        });
        for ly in 0..size.1 {
            for lx in 0..size.0 {
                let index = ly as usize * size.0 as usize + lx as usize;
                let Some(pixel) = projection.minimap_pixel_surface_pixel((lx, ly), surface) else {
                    continue;
                };
                if let Some(rect) = rect
                    && (rect.x..rect.x + rect.w).contains(&pixel.0)
                    && (rect.y..rect.y + rect.h).contains(&pixel.1)
                {
                    camera[index] = 1;
                }
                let (rx, ry) = surface.surface_pixel_to_visibility_cell(pixel);
                if let Some(cell) = terrain.and_then(|terrain| terrain.cell(rx, ry)) {
                    height[index] = cell.level;
                    buildable[index] = u8::from(!cell.base_build_blocked);
                }
                if radar_cell_shrouded(sim.fog(), cells.as_ref(), seat.house, (rx, ry)) {
                    continue;
                }
                if !client_reads::cell_in_sight(view, rx, ry) {
                    visibility[index] = 1;
                    continue;
                }
                visibility[index] = 2;
                let reference = client_cell_ref(rx, ry);
                resources[index] = read(view, reference, "Ore")
                    .and_then(|value| u32::try_from(value).ok())
                    .unwrap_or(0);
                if let Some(passable) = passable {
                    pathable[index] = u8::from(
                        read_in(view, reference, passable).is_some_and(|value| value != 0),
                    );
                }
            }
        }
        // The dots, each layer pixel showing the first that falls in it.
        let mut dotted = vec![false; len];
        for dot in seat.radar.dots(sim, rules, seat.house, surface) {
            let Some(index) = layer_index(dot.pixel) else {
                continue;
            };
            if std::mem::replace(&mut dotted[index], true) {
                continue;
            }
            let house = dot
                .shown_owner
                .and_then(|owner| sim.houses().index_of(owner));
            if let Some(house) = house {
                player_id[index] = u8::try_from(house + 1).unwrap_or(u8::MAX);
                player_relative[index] =
                    u8::try_from(owner_alliance(view, house_ref(house))).unwrap_or(0);
            }
            selected[index] = u8::from(seat.selected.contains(&dot.stable_id));
        }
        // The event outlines, then the beacons over them
        // (`RadarClass::Update 0x00656EC0`).
        for event in seat
            .events
            .events()
            .iter()
            .filter(|event| event.needs_draw())
        {
            if let (Some(outline), Some(index)) = (
                event.event_type().outline(),
                layer_index(event.radar_pixel()),
            ) {
                alerts[index] = outline_value(outline);
            }
        }
        for beacon in beacons::observed(seat.beacons, sim, seat.house) {
            let Some(cell) = beacon.cell else {
                continue;
            };
            let pixel = surface.cell_to_surface_pixel((cell.x as u16, cell.y as u16));
            if let Some(index) = layer_index(pixel) {
                alerts[index] = BEACON;
            }
        }
    }
    proto::SpatialMinimapLayers {
        height_map: Some(image8(size, height)),
        visibility_map: Some(image8(size, visibility)),
        camera: Some(image8(size, camera)),
        player_id: Some(image8(size, player_id)),
        player_relative: Some(image8(size, player_relative)),
        selected: Some(image8(size, selected)),
        resources: Some(image32(size, &resources)),
        alerts: Some(image8(size, alerts)),
        buildable: Some(image8(size, buildable)),
        pathable: Some(image8(size, pathable)),
    }
}
