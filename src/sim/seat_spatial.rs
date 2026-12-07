//! Spatial interface metadata and projection (RFC 0002 section 11, phase 6).
//!
//! One owner for what a spatial layer or spatial action needs to name a place
//! on the player's screen or minimap:
//!
//! - [`SpatialCameraSetup`] is the seat's requested layer grid: the screen
//!   resolution `(W, H)`, the minimap resolution, and the viewport in tactical
//!   pixels the screen layers are laid over (the stock battlefield by
//!   default). The viewport becomes the seat camera's [`CameraView`].
//! - [`SpatialProjection`] maps a screen bin to its half-open tactical-pixel
//!   rectangle, its centre sample point, and through the game's own
//!   `screen_to_cell_tactical_inverse` the map cell a terrain layer shows. A
//!   minimap pixel goes through the radar's own generated-surface inverse and,
//!   for a camera move, the radar click's viewport clamp.
//! - [`ScreenSampler`] caches that bin → cell mapping for one setup, camera
//!   revision and terrain cell revision, so every screen layer reads one cell
//!   per bin instead of running the inverse again (`api::raw::spatial`).
//! - [`radar_click_camera_target`] is the radar click's clamped cell and
//!   camera centre the windowed client's `update_camera_from_minimap_cursor`
//!   and a headless seat share. [`focus_camera_on_radar_pixel`] is the
//!   headless-seat composition of that target with a [`SeatCamera`]; the
//!   windowed client applies the same coordinate to its presentation camera, a
//!   different camera type.
//!
//! The conventions are section 11's: a layer is `[y, x]` with `y` down; bin
//! `(i, j)` covers `[j·vw/W, (j+1)·vw/W) × [i·vh/H, (i+1)·vh/H)` of the
//! viewport and samples its centre. Nothing here blends or renders a layer:
//! a layer pass reads the sampler's cells. The minimap layers and the spatial
//! actions remain later phase 6 chains.
//!
//! ## Dependency rules
//! - Part of sim/; depends on map/, rules/ and util/ only.
//! - NEVER depends on render/, ui/, audio/, net/.

use crate::map::playfield::PlayfieldBounds;
use crate::map::resolved_terrain::ResolvedTerrainGrid;
use crate::map::terrain::{
    TacticalCellLookup, TacticalInverseContext, TacticalInverseResult,
    screen_to_cell_tactical_inverse,
};
use crate::rules::locomotor_type::SpeedType;
use crate::sim::seat_camera::{CameraView, DEFAULT_TACTICAL_SIZE, DEFAULT_VIEW_ORIGIN, SeatCamera};
use crate::sim::seat_radar::geometry::NativeRadarSurfaceGeometry;

/// The default screen layer grid: pysc2's default feature-layer screen size.
/// The layers are a sampling of the viewport, so this is a layer dimension,
/// not the window's.
pub const DEFAULT_SCREEN_SIZE: (u32, u32) = (64, 64);
/// The default minimap layer grid: pysc2's default feature-layer minimap size.
pub const DEFAULT_MINIMAP_SIZE: (u32, u32) = (64, 64);
/// The largest layer or viewport dimension a seat may ask for. Feature layers
/// are dense `[y, x]` arrays, so an absurd request is refused rather than
/// multiplied into an unusable observation.
pub const MAX_SPATIAL_SIZE: u32 = 4096;

/// Why a requested spatial setup is refused. A client that cannot name a
/// usable grid gets the join refused instead of a truncated one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpatialSetupError {
    /// A dimension is zero.
    ZeroSize,
    /// A dimension is larger than [`MAX_SPATIAL_SIZE`].
    TooLarge,
    /// Only one of a width/height pair was given.
    IncompletePair,
}

impl std::fmt::Display for SpatialSetupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ZeroSize => f.write_str("a spatial dimension is zero"),
            Self::TooLarge => write!(f, "a spatial dimension is larger than {MAX_SPATIAL_SIZE}"),
            Self::IncompletePair => f.write_str("a width and its height must be given together"),
        }
    }
}

/// A seat's spatial layer grid (RFC 0002 section 11, `SpatialCameraSetup`):
/// the screen `(W, H)`, the minimap resolution, and the viewport in tactical
/// pixels. The stock setup is 64 × 64 screen and minimap layers over the
/// 856 × 736 tactical battlefield of the stock window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpatialCameraSetup {
    screen: (u32, u32),
    minimap: (u32, u32),
    viewport: (u32, u32),
    /// The speed type the `pathable` screen layer is read for (RFC 0002
    /// section 11, "for the chosen speed types"). Interface state; the
    /// default is `Foot`, the infantry row.
    speed_type: SpeedType,
}

impl Default for SpatialCameraSetup {
    fn default() -> Self {
        Self::stock()
    }
}

impl SpatialCameraSetup {
    /// The stock setup: 64 × 64 screen and minimap layers over the stock
    /// 856 × 736 tactical battlefield.
    pub const fn stock() -> Self {
        Self {
            screen: DEFAULT_SCREEN_SIZE,
            minimap: DEFAULT_MINIMAP_SIZE,
            viewport: DEFAULT_TACTICAL_SIZE,
            speed_type: SpeedType::Foot,
        }
    }

    /// A checked setup. Every dimension is at least 1 and at most
    /// [`MAX_SPATIAL_SIZE`].
    pub fn new(
        screen: (u32, u32),
        minimap: (u32, u32),
        viewport: (u32, u32),
    ) -> Result<Self, SpatialSetupError> {
        for dimension in [
            screen.0, screen.1, minimap.0, minimap.1, viewport.0, viewport.1,
        ] {
            if dimension == 0 {
                return Err(SpatialSetupError::ZeroSize);
            }
            if dimension > MAX_SPATIAL_SIZE {
                return Err(SpatialSetupError::TooLarge);
            }
        }
        Ok(Self {
            screen,
            minimap,
            viewport,
            speed_type: SpeedType::Foot,
        })
    }

    /// A setup from a client's partial request: each absent pair keeps the
    /// stock value, and a pair given one side only is refused.
    pub fn with_overrides(
        screen: Option<(u32, u32)>,
        minimap: Option<(u32, u32)>,
        viewport: Option<(u32, u32)>,
    ) -> Result<Self, SpatialSetupError> {
        let stock = Self::stock();
        Self::new(
            screen.unwrap_or(stock.screen),
            minimap.unwrap_or(stock.minimap),
            viewport.unwrap_or(stock.viewport),
        )
    }

    pub const fn screen(self) -> (u32, u32) {
        self.screen
    }

    pub const fn minimap(self) -> (u32, u32) {
        self.minimap
    }

    /// The viewport in tactical pixels: the part of the tactical projection
    /// the screen layers cover.
    pub const fn viewport(self) -> (u32, u32) {
        self.viewport
    }

    /// The speed type the `pathable` layer reads; the default is `Foot`.
    pub const fn speed_type(self) -> SpeedType {
        self.speed_type
    }

    /// The same setup read for another speed type. Callers validate the name
    /// before building one (`SpeedType::from_ini`).
    pub fn with_speed_type(mut self, speed_type: SpeedType) -> Self {
        self.speed_type = speed_type;
        self
    }

    /// The seat camera's view for this setup: the stock frame corner, the
    /// requested tactical viewport, zoom 1.
    pub const fn camera_view(self) -> CameraView {
        CameraView {
            origin: DEFAULT_VIEW_ORIGIN,
            tactical: self.viewport,
            zoom: 1.0,
        }
    }
}

/// One observation's tactical projection: the seat's grid over its camera's
/// current window. Built per observation or per action from the camera, so a
/// moved camera is never read through a stale origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialProjection {
    setup: SpatialCameraSetup,
    origin: (f32, f32),
    zoom: f32,
}

impl SpatialProjection {
    pub fn new(setup: SpatialCameraSetup, camera: &SeatCamera) -> Self {
        Self {
            setup,
            origin: camera.world_origin(),
            zoom: camera.view().zoom,
        }
    }

    pub const fn setup(self) -> SpatialCameraSetup {
        self.setup
    }

    /// The tactical-pixel rectangle bin `(i, j)` covers, relative to the
    /// viewport's top-left: half-open `[x0, x1) × [y0, y1)`. `None` outside
    /// the grid.
    pub fn screen_bin_rect(&self, i: u32, j: u32) -> Option<((f32, f32), (f32, f32))> {
        let (width, height) = self.setup.screen();
        if i >= height || j >= width {
            return None;
        }
        let (vw, vh) = self.setup.viewport();
        let bin = |index: u32, extent: u32, resolution: u32| {
            (
                bin_edge(index, extent, resolution) as f32,
                bin_edge(index + 1, extent, resolution) as f32,
            )
        };
        let (x0, x1) = bin(j, vw, width);
        let (y0, y1) = bin(i, vh, height);
        Some(((x0, y0), (x1, y1)))
    }

    /// The screen bin `(i, j)` holding world pixel `(x, y)` through the
    /// camera's window at its zoom: the half-open bin whose edges
    /// [`Self::screen_bin_rect`] reports, compared in `f64` so a point on an
    /// edge falls in the bin that starts there. `None` outside the viewport.
    pub fn screen_world_point_bin(&self, x: f32, y: f32) -> Option<(u32, u32)> {
        let (width, height) = self.setup.screen();
        let (vw, vh) = self.setup.viewport();
        let zoom = f64::from(self.zoom);
        let tactical_x = (f64::from(x) - f64::from(self.origin.0)) * zoom;
        let tactical_y = (f64::from(y) - f64::from(self.origin.1)) * zoom;
        Some((
            bin_index(tactical_y, vh, height)?,
            bin_index(tactical_x, vw, width)?,
        ))
    }

    /// The sample point of bin `(i, j)`: the centre of its tactical-pixel
    /// rectangle.
    pub fn screen_bin_sample(&self, i: u32, j: u32) -> Option<(f32, f32)> {
        let ((x0, y0), (x1, y1)) = self.screen_bin_rect(i, j)?;
        Some(((x0 + x1) * 0.5, (y0 + y1) * 0.5))
    }

    /// The sample point in world pixels: the tactical sample through the
    /// camera's window at its zoom.
    pub fn screen_bin_world_sample(&self, i: u32, j: u32) -> Option<(f32, f32)> {
        let (x, y) = self.screen_bin_sample(i, j)?;
        Some((self.origin.0 + x / self.zoom, self.origin.1 + y / self.zoom))
    }

    /// The map cell a terrain layer shows in bin `(i, j)`: the game's
    /// `screen_to_cell_tactical_inverse` at the bin's sample point, rounded
    /// as the app's pick rounds it. `None` off the grid or when the inverse
    /// names no cell on the loaded map.
    pub fn screen_bin_cell(
        &self,
        i: u32,
        j: u32,
        cells: Option<&dyn TacticalCellLookup>,
    ) -> Option<(u16, u16)> {
        let (x, y) = self.screen_bin_world_sample(i, j)?;
        let inverse = screen_to_cell_tactical_inverse(
            x,
            y,
            TacticalInverseContext {
                cells,
                viewport_offset_x: 0.0,
                viewport_offset_y: 0.0,
            },
        );
        let (rx, ry) = match inverse {
            TacticalInverseResult::Cell { rx, ry } | TacticalInverseResult::Fallback { rx, ry } => {
                (rx.round(), ry.round())
            }
        };
        if !(0.0..=f32::from(u16::MAX)).contains(&rx) || !(0.0..=f32::from(u16::MAX)).contains(&ry)
        {
            return None;
        }
        let (rx, ry) = (rx as u16, ry as u16);
        if let Some(cells) = cells
            && cells.cell_level(rx, ry).is_none()
        {
            return None;
        }
        Some((rx, ry))
    }

    /// The generated radar-surface pixel under a minimap layer pixel: the
    /// pixel holding the layer pixel's centre. `None` off the grid or for a
    /// surface with no generated pixels. Where the surface is at least as
    /// wide and tall as the layer, it is one of the surface pixels
    /// [`Self::surface_pixel_minimap_pixel`] gives the layer pixel.
    pub fn minimap_pixel_surface_pixel(
        &self,
        pixel: (u32, u32),
        surface: NativeRadarSurfaceGeometry,
    ) -> Option<(i32, i32)> {
        let (width, height) = self.setup.minimap();
        if pixel.0 >= width || pixel.1 >= height {
            return None;
        }
        let (generated_w, generated_h) = surface.generated_size();
        if generated_w <= 0 || generated_h <= 0 {
            return None;
        }
        let map = |index: u32, extent: i32, resolution: u32| {
            let centre = (f64::from(index) + 0.5) * f64::from(extent) / f64::from(resolution);
            centre.floor() as i32
        };
        Some((
            map(pixel.0, generated_w, width),
            map(pixel.1, generated_h, height),
        ))
    }

    /// The minimap layer pixel a generated radar-surface pixel belongs to:
    /// the one holding the surface pixel's centre. A layer pixel so covers
    /// the half-open run of surface pixels whose centres fall in it (none
    /// where the layer is finer than the surface). The minimap draws a radar
    /// dot, event or beacon at the layer pixel its surface pixel belongs to,
    /// and the radar's order click at a layer pixel picks the dot drawn
    /// there ([`crate::sim::seat_radar::seat::SeatRadar::pick_minimap_pixel`]).
    /// `None` off the surface.
    pub fn surface_pixel_minimap_pixel(
        &self,
        pixel: (i32, i32),
        surface: NativeRadarSurfaceGeometry,
    ) -> Option<(u32, u32)> {
        let (width, height) = self.setup.minimap();
        let (generated_w, generated_h) = surface.generated_size();
        let map = |index: i32, extent: i32, resolution: u32| {
            (0..extent).contains(&index).then(|| {
                // floor((index + 0.5) · resolution / extent), exactly.
                ((2 * i64::from(index) + 1) * i64::from(resolution) / (2 * i64::from(extent)))
                    as u32
            })
        };
        Some((
            map(pixel.0, generated_w, width)?,
            map(pixel.1, generated_h, height)?,
        ))
    }

    /// The map cell a minimap layer pixel names through the radar's own
    /// inverse (`RenderCellPixel 0x00655CB8`), unclamped as the radar's order
    /// pick is.
    pub fn minimap_pixel_cell(
        &self,
        pixel: (u32, u32),
        surface: NativeRadarSurfaceGeometry,
    ) -> Option<(u16, u16)> {
        let (x, y) = self.minimap_pixel_surface_pixel(pixel, surface)?;
        let (rx, ry) = surface.surface_pixel_to_signed_cell((x, y));
        Some((rx as u16, ry as u16))
    }

    /// The map cell a minimap click centres the camera on: the radar
    /// inverse, then `RadarClass`'s viewport clamp (`0x00653D7A..0x00653E66`)
    /// with this setup's viewport and the map's diamond size.
    pub fn minimap_pixel_camera_cell(
        &self,
        pixel: (u32, u32),
        surface: NativeRadarSurfaceGeometry,
        map_size: (i32, i32),
    ) -> Option<(u16, u16)> {
        let (x, y) = self.minimap_pixel_surface_pixel(pixel, surface)?;
        let (viewport_w, viewport_h) = self.setup.viewport();
        Some(surface.click_camera_cell((x, y), map_size, (viewport_w as i32, viewport_h as i32)))
    }
}

/// The left (top) edge of bin `index` of `resolution` bins over `extent`
/// tactical pixels: `index · extent / resolution`.
fn bin_edge(index: u32, extent: u32, resolution: u32) -> f64 {
    f64::from(index) * f64::from(extent) / f64::from(resolution)
}

/// The bin of `resolution` bins over `extent` whose half-open
/// `[bin_edge(k), bin_edge(k + 1))` holds `point`; `None` outside
/// `[0, extent)`.
fn bin_index(point: f64, extent: u32, resolution: u32) -> Option<u32> {
    if !(0.0..f64::from(extent)).contains(&point) || resolution == 0 {
        return None;
    }
    // The division's estimate can sit one bin off an edge; the edges decide.
    let mut index =
        ((point * f64::from(resolution) / f64::from(extent)) as u32).min(resolution - 1);
    while index > 0 && point < bin_edge(index, extent, resolution) {
        index -= 1;
    }
    while index + 1 < resolution && point >= bin_edge(index + 1, extent, resolution) {
        index += 1;
    }
    Some(index)
}

/// The screen bins' cells for one camera and terrain revision (RFC 0002
/// section 11): the invariant part of every screen layer. Building it runs
/// the game's `screen_to_cell_tactical_inverse` once per bin; a layer pass
/// then reads one cell per bin instead of inverting per layer. Its inputs are
/// the seat's setup and camera (position, viewport, zoom, revision) and the
/// loaded map's terrain (live levels and bridge facts: `cell_revision`, which
/// every cell writer bumps, and the playfield bounds: `playfield_revision`).
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenSampler {
    setup: SpatialCameraSetup,
    camera_revision: u64,
    playfield_revision: u64,
    terrain_cell_revision: u64,
    /// Row-major, `[i * width + j]`, exactly as a layer is laid out.
    cells: Vec<Option<(u16, u16)>>,
}

impl ScreenSampler {
    /// Sample every bin of `setup` over `camera`'s window once.
    pub fn build(
        setup: SpatialCameraSetup,
        camera: &SeatCamera,
        cells: Option<&dyn TacticalCellLookup>,
        playfield_revision: u64,
        terrain_cell_revision: u64,
    ) -> Self {
        let projection = SpatialProjection::new(setup, camera);
        let (width, height) = setup.screen();
        let mut sampled = Vec::with_capacity(width as usize * height as usize);
        for i in 0..height {
            for j in 0..width {
                sampled.push(projection.screen_bin_cell(i, j, cells));
            }
        }
        Self {
            setup,
            camera_revision: camera.revision(),
            playfield_revision,
            terrain_cell_revision,
            cells: sampled,
        }
    }

    /// Whether this sample still describes `setup`, `camera` and the terrain.
    pub fn is_current(
        &self,
        setup: SpatialCameraSetup,
        camera: &SeatCamera,
        playfield_revision: u64,
        terrain_cell_revision: u64,
    ) -> bool {
        self.setup == setup
            && self.camera_revision == camera.revision()
            && self.playfield_revision == playfield_revision
            && self.terrain_cell_revision == terrain_cell_revision
    }

    pub const fn setup(&self) -> SpatialCameraSetup {
        self.setup
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// The cell bin `(i, j)` samples; `None` outside the grid or off the map.
    pub fn cell(&self, i: u32, j: u32) -> Option<(u16, u16)> {
        let (width, height) = self.setup.screen();
        if i >= height || j >= width {
            return None;
        }
        *self.cells.get(i as usize * width as usize + j as usize)?
    }

    /// The bins' cells in layer order.
    pub fn cells(&self) -> &[Option<(u16, u16)>] {
        &self.cells
    }
}

/// The cell and world lepton centre a radar click's camera branch centres on
/// (`0x00653D7A..0x00653EA0`): the signed inverse words through the viewport
/// clamp, then `CellClass::Get_Center_Coords 0x00480A30` (subcell 128,128,
/// ground Z, no bridge deck). The windowed client's radar click and a
/// headless seat share this owner.
pub fn radar_click_camera_target(
    signed_cell: (i16, i16),
    map_size: (i32, i32),
    tactical_size: (i32, i32),
    terrain: &ResolvedTerrainGrid,
) -> Option<((u16, u16), [i32; 3])> {
    let (x, y) = crate::sim::seat_radar::geometry::clamp_radar_click_cell(
        signed_cell,
        map_size,
        tactical_size,
    );
    let cell = terrain.cell(x as u16, y as u16)?;
    let point = crate::sim::cell_rect::CellRef::Real(cell).center_coordinate()?;
    Some(((cell.rx, cell.ry), [point.x, point.y, point.z]))
}

/// Radar click camera centring for a headless seat (`0x00653EA0 ->
/// FUN_006D6070`): resolve the generated-surface pixel to the clamped cell,
/// put the cell's own centre coordinate (`Get_Center_Coords 0x00480A30`,
/// ground Z, no bridge deck) at the tactical view's centre, then clamp. The
/// windowed client shares [`radar_click_camera_target`] (the same cell and
/// lepton coordinate) but applies it to its presentation camera through
/// `center_camera_on_lepton_point`, so this composition is the headless
/// arm.
pub fn focus_camera_on_radar_pixel(
    camera: &mut SeatCamera,
    surface: NativeRadarSurfaceGeometry,
    pixel: (i32, i32),
    map_size: (i32, i32),
    terrain: Option<&ResolvedTerrainGrid>,
    bounds: Option<PlayfieldBounds>,
) -> (u16, u16) {
    let (viewport_w, viewport_h) = camera.view().tactical;
    let tactical_size = (viewport_w as i32, viewport_h as i32);
    let signed = surface.surface_pixel_to_signed_cell(pixel);
    if let Some(terrain) = terrain
        && let Some((cell, coord)) =
            radar_click_camera_target(signed, map_size, tactical_size, terrain)
    {
        camera.focus_on_lepton_clamped(coord, bounds);
        return cell;
    }
    let (rx, ry) =
        crate::sim::seat_radar::geometry::clamp_radar_click_cell(signed, map_size, tactical_size);
    let (rx, ry) = (rx as u16, ry as u16);
    // No cell at the resolved coordinate: centre on the projected level-0
    // centre, as a click on an empty map edge does, so the camera still
    // answers the click.
    camera.focus_on_cell_clamped(rx, ry, 0, bounds);
    (rx, ry)
}

/// [`focus_camera_on_radar_pixel`] from a minimap layer pixel through
/// [`SpatialProjection::minimap_pixel_surface_pixel`].
pub fn focus_camera_on_minimap_pixel(
    camera: &mut SeatCamera,
    setup: SpatialCameraSetup,
    surface: NativeRadarSurfaceGeometry,
    pixel: (u32, u32),
    map_size: (i32, i32),
    terrain: Option<&ResolvedTerrainGrid>,
    bounds: Option<PlayfieldBounds>,
) -> Option<(u16, u16)> {
    let projection = SpatialProjection::new(setup, camera);
    let surface_pixel = projection.minimap_pixel_surface_pixel(pixel, surface)?;
    Some(focus_camera_on_radar_pixel(
        camera,
        surface,
        surface_pixel,
        map_size,
        terrain,
        bounds,
    ))
}

#[cfg(all(test, tests_sim_p_s))]
#[path = "seat_spatial_tests.rs"]
mod tests;
