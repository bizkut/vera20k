//! Native generated primary-radar surface geometry (RFC 0002 E10, phase 5).
//!
//! Moved from `render/radar/geometry.rs`: the cell ↔ radar-pixel projection,
//! its inverse and the generated surface's bounds are the seat interface's
//! radar projection, so the windowed client, the API's `radar` query and a
//! headless seat read one owner. This is presentation authority: it is
//! rebuilt from the current normalized playfield, reads no canonical
//! `NativeCellQuery`, writes nothing and never enters simulation snapshots or
//! world hashes.
//!
//! ## Dependency rules
//! - Part of sim/; depends on map/, rules/ and util/ only.
//! - NEVER depends on render/, ui/, audio/, net/.

use crate::map::playfield::PlayfieldBounds;
use crate::map::resolved_terrain::ResolvedTerrainGrid;
use crate::util::native_x87::{NativeF32Bits, NativeF64Bits, X87Chop53, X87Ordering, X87Value};

pub const RADAR_APERTURE_WIDTH: u32 = 140;
pub const RADAR_APERTURE_HEIGHT: u32 = 108;
const MAX_RADAR_WIDTH: i32 = RADAR_APERTURE_WIDTH as i32;
const MAX_RADAR_HEIGHT: i32 = RADAR_APERTURE_HEIGHT as i32;
const MAX_RADAR_WIDTH_BITS: u32 = 0x430c_0000;
const MAX_RADAR_HEIGHT_BITS: u32 = 0x42d8_0000;
const ONE_OVER_CELL_BITS: u32 = 0x3b80_0000;

/// The raw isometric transform plus the generated primary-surface dimensions.
///
/// Active YR establishes these values through `ComputeRadarMapBounds @
/// 0x00654490`, `GenerateTerrainSurface @ 0x006547C0`, and
/// `RebuildRadarSurfaces @ 0x00654650`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NativeRadarSurfaceGeometry {
    raw_offset_x: i32,
    raw_offset_y: i32,
    raw_width: i32,
    raw_height: i32,
    zoom: f32,
    generated_width: i32,
    generated_height: i32,
}

/// `InitRadarEvent @ 0x0065FC32..0x0065FC5D`: maximum signed distance from
/// the event center to an edge of the generated primary surface.
pub fn native_event_initial_radius(pixel: (i32, i32), surface_size: (i32, i32)) -> i32 {
    pixel
        .0
        .max(pixel.1)
        .max(surface_size.0.wrapping_sub(pixel.0))
        .max(surface_size.1.wrapping_sub(pixel.1))
}

impl NativeRadarSurfaceGeometry {
    /// Rebuild the generated surface from exact mode-one-valid cells.
    pub fn from_playfield(terrain: &ResolvedTerrainGrid, bounds: PlayfieldBounds) -> Option<Self> {
        // `0x006544D4..0x00654533` narrows the LocalSize inputs to signed
        // words before establishing RadarClass+0x1490. Preserve those wraps.
        let left = bounds.off_fc as i16;
        let top = bounds.off_100 as i16;
        let upper_left_sum = left.wrapping_add(1).wrapping_add(top);
        let lower_left_sum = (bounds.base as i16).wrapping_sub(left).wrapping_add(top);
        let raw_offset_x = i32::from(lower_left_sum).wrapping_sub(i32::from(upper_left_sum));

        // `ComputeRadarMapBounds @ 0x0065455B..0x00654572` passes literal
        // mode 1 to `MapClass::IsCellInPlayfield @ 0x00578460`. This is
        // deliberately distinct from the mode-zero terrain/overlay surface.
        let valid_cells: Vec<(i32, i32)> = terrain
            .iter()
            .filter(|cell| {
                bounds.contains_height_aware_packed(
                    i32::from(cell.rx),
                    i32::from(cell.ry),
                    cell.level as i8,
                    cell.slope_type,
                )
            })
            .map(|cell| (i32::from(cell.rx as i16), i32::from(cell.ry as i16)))
            .collect();
        let raw_offset_y = valid_cells.iter().map(|&(x, y)| x.wrapping_add(y)).min()?;

        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;
        let right_edge = bounds.off_104.wrapping_mul(2).wrapping_sub(1);
        for (x, y) in valid_cells {
            let mut raw_x = raw_offset_x.wrapping_sub(y).wrapping_add(x);
            let mut cell_width = 2;
            if raw_x == -1 {
                raw_x = 0;
                cell_width = 1;
            } else if raw_x == right_edge {
                cell_width = 1;
            }
            let raw_y = y.wrapping_sub(raw_offset_y).wrapping_add(x);
            min_x = min_x.min(raw_x);
            min_y = min_y.min(raw_y);
            max_x = max_x.max(raw_x.wrapping_add(cell_width));
            max_y = max_y.max(raw_y.wrapping_add(1));
        }

        // MapClass's active normalized diamond makes both raw origins zero.
        // Keep this explicit so a sparse/non-authoritative grid cannot silently
        // shift the native CellToRadarPixel frame.
        if min_x != 0 || min_y != 0 {
            return None;
        }
        Self::from_raw_rect(
            raw_offset_x,
            raw_offset_y,
            max_x.wrapping_sub(min_x),
            max_y.wrapping_sub(min_y),
        )
    }

    pub fn from_raw_rect(
        raw_offset_x: i32,
        raw_offset_y: i32,
        raw_width: i32,
        raw_height: i32,
    ) -> Option<Self> {
        if raw_width <= 0 || raw_height <= 0 {
            return None;
        }
        let (zoom, generated_width, generated_height) = native_aspect_fit(raw_width, raw_height);
        Some(Self {
            raw_offset_x,
            raw_offset_y,
            raw_width,
            raw_height,
            zoom,
            generated_width,
            generated_height,
        })
    }

    /// `CellToRadarPixel @ 0x006550C0`, relative to the primary surface.
    pub fn cell_to_surface_pixel(self, cell: (u16, u16)) -> (i32, i32) {
        let x = i32::from(cell.0 as i16);
        let y = i32::from(cell.1 as i16);
        let raw_x = self.raw_offset_x.wrapping_sub(y).wrapping_add(x);
        let raw_y = y.wrapping_sub(self.raw_offset_y).wrapping_add(x);
        // Native adds ImageRect's origin before ftol (FIADD `0x006550F4`,
        // `0x00655117`). That origin lies at least MapAreaX 16 / MapAreaY 49
        // into the sidebar surface, so a position left of or above the image
        // rounds down, not toward zero. RESIDUAL: one further out than that
        // origin rounds toward zero again natively. Dots there are off the
        // image either way and the view's centre cell is on it, so only a
        // radar event centred that far out lands 1 px from native.
        let mut pixel_x = native_floor(X87Chop53::mul(
            X87Chop53::load_i32(raw_x),
            load_f32(self.zoom),
        ));
        let pixel_y = native_floor(X87Chop53::mul(
            X87Chop53::load_i32(raw_y),
            load_f32(self.zoom),
        ));
        // `0x00655122..0x0065512B` moves ImageRectX - 1 onto the image.
        if pixel_x == -1 {
            pixel_x = 0;
        }
        (pixel_x, pixel_y)
    }

    /// Raw `FillTerrainColors @ 0x00654EA0` footprint origin before the
    /// function clips its native two-by-one cell rectangle.
    pub const fn cell_to_raw_pixel(self, cell: (u16, u16)) -> (i32, i32) {
        let x = cell.0 as i16 as i32;
        let y = cell.1 as i16 as i32;
        (
            self.raw_offset_x.wrapping_sub(y).wrapping_add(x),
            y.wrapping_sub(self.raw_offset_y).wrapping_add(x),
        )
    }

    /// `RenderCellPixel @ 0x00655CB8..0x00655D03` inverse used for the
    /// shroud/fog query belonging to one generated-primary pixel.
    pub fn surface_pixel_to_visibility_cell(self, pixel: (i32, i32)) -> (u16, u16) {
        let raw_x = X87Chop53::sub(
            X87Chop53::div(X87Chop53::load_i32(pixel.0), load_f32(self.zoom))
                .expect("positive radar zoom"),
            X87Chop53::load_i32(self.raw_offset_x),
        );
        let raw_y = X87Chop53::add(
            X87Chop53::div(X87Chop53::load_i32(pixel.1), load_f32(self.zoom))
                .expect("positive radar zoom"),
            X87Chop53::load_i32(self.raw_offset_y),
        );
        let half =
            X87Chop53::load_f32(NativeF32Bits::from_bits(0x3f00_0000)).expect("0.5f is finite");
        let bias = X87Chop53::load_f64(NativeF64Bits::HALF).expect("0.5 is finite");
        let cell_x = native_ftol(X87Chop53::add(
            X87Chop53::mul(X87Chop53::add(raw_y, raw_x), half),
            bias,
        )) as i16;
        let cell_y = native_ftol(X87Chop53::add(
            X87Chop53::mul(X87Chop53::sub(raw_y, raw_x), half),
            bias,
        )) as i16;
        (cell_x as u16, cell_y as u16)
    }

    /// Signed-word result consumed by the radar input handler at
    /// `0x00653ABC..0x00653E66`. Do not reinterpret these words as unsigned
    /// before that handler applies its map/tactical-view clamp.
    pub fn surface_pixel_to_signed_cell(self, pixel: (i32, i32)) -> (i16, i16) {
        let packed = self.surface_pixel_to_visibility_cell(pixel);
        (packed.0 as i16, packed.1 as i16)
    }

    /// The camera cell a radar click at `pixel` centres on: the signed inverse
    /// then the live `RadarClass` input owner's viewport clamp
    /// (`0x00653D7A..0x00653E66`). The windowed client's radar click and a
    /// headless seat share this owner.
    pub fn click_camera_cell(
        self,
        pixel: (i32, i32),
        map_size: (i32, i32),
        tactical_size: (i32, i32),
    ) -> (u16, u16) {
        let clamped = clamp_radar_click_cell(
            self.surface_pixel_to_signed_cell(pixel),
            map_size,
            tactical_size,
        );
        (clamped.0 as u16, clamped.1 as u16)
    }

    /// `FUN_006557F0 @ 0x006557F0`, relative to the generated primary
    /// surface. `TechnoClass+0x4A0 @ 0x0070D990` uses this exact current-world
    /// projection for its cached tracker coordinate.
    pub fn world_to_surface_pixel(
        self,
        world_x_leptons: i32,
        world_y_leptons: i32,
        clamp: bool,
    ) -> (i32, i32) {
        let raw_x = self
            .raw_offset_x
            .wrapping_mul(256)
            .wrapping_sub(world_y_leptons)
            .wrapping_add(world_x_leptons);
        let raw_y = world_y_leptons
            .wrapping_sub(self.raw_offset_y.wrapping_mul(256))
            .wrapping_add(world_x_leptons);
        let mut pixel = (
            surface_pixel(raw_x, self.zoom),
            surface_pixel(raw_y, self.zoom),
        );
        if clamp {
            // `0x006557F0` raises to 0, then lowers to the image's last pixel:
            // an empty image gives -1 (`i32::clamp` would panic on it).
            pixel.0 = pixel.0.max(0).min(self.generated_width.wrapping_sub(1));
            pixel.1 = pixel.1.max(0).min(self.generated_height.wrapping_sub(1));
        }
        pixel
    }

    /// `RebuildRadarSurfaces @ 0x00654650` centers the generated primary
    /// surface in the fixed 140x108 aperture using signed integer division.
    pub const fn aperture_offset(self) -> (i32, i32) {
        (
            (MAX_RADAR_WIDTH - self.generated_width) / 2,
            (MAX_RADAR_HEIGHT - self.generated_height) / 2,
        )
    }

    pub const fn surface_to_aperture_pixel(self, pixel: (i32, i32)) -> (i32, i32) {
        let offset = self.aperture_offset();
        (pixel.0 + offset.0, pixel.1 + offset.1)
    }

    pub const fn zoom(self) -> f32 {
        self.zoom
    }

    /// VERA's HD radar: the same raw frame generated at `scale` times the
    /// size, so HD pixel (x, y) is drawn inside native pixel
    /// (x / scale, y / scale). Its pixel and cell mappings work in HD pixels;
    /// its aperture placement is the native one times `scale`, never
    /// [`Self::aperture_offset`], which assumes the native size.
    pub fn subdivided(self, scale: u32) -> Self {
        let scale = scale.max(1) as i32;
        Self {
            zoom: self.zoom * scale as f32,
            generated_width: self.generated_width.wrapping_mul(scale),
            generated_height: self.generated_height.wrapping_mul(scale),
            ..self
        }
    }

    /// [`Self::surface_pixel_to_visibility_cell`] for every generated pixel,
    /// row-major, each cell packed as `rx | ry << 16`.
    pub fn visibility_cells(self) -> Vec<u32> {
        let (width, height) = self.generated_size();
        (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|pixel| {
                let (rx, ry) = self.surface_pixel_to_visibility_cell(pixel);
                u32::from(rx) | u32::from(ry) << 16
            })
            .collect()
    }

    pub const fn generated_size(self) -> (i32, i32) {
        (self.generated_width, self.generated_height)
    }

    pub const fn raw_size(self) -> (i32, i32) {
        (self.raw_width, self.raw_height)
    }
}

/// The signed-word clamp in the live `RadarClass` input owner
/// `0x00653D7A..0x00653E66`.
///
/// The four corrections deliberately are not collapsed to `clamp`: native
/// adjusts both packed cell words by the complete delta, in this exact order,
/// and each write wraps as i16 before the next signed comparison. Shared by
/// the windowed radar click and a headless seat's minimap camera move.
pub fn clamp_radar_click_cell(
    cell: (i16, i16),
    map_size: (i32, i32),
    tactical_size: (i32, i32),
) -> (i16, i16) {
    let horizontal_cells = tactical_size.0 / 60;
    let horizontal_half = horizontal_cells.wrapping_add(2) / 2;
    let difference_limit = map_size.0.wrapping_sub(horizontal_half).wrapping_sub(1);
    let vertical_cells = tactical_size.1 / 60;
    let minimum_sum = vertical_cells.wrapping_add(map_size.0).wrapping_add(1);
    let maximum_sum = map_size
        .1
        .wrapping_mul(2)
        .wrapping_sub(vertical_cells)
        .wrapping_add(map_size.0)
        .wrapping_sub(1);
    let (mut x, mut y) = cell;

    let y_minus_x = i32::from(y).wrapping_sub(i32::from(x));
    if y_minus_x > difference_limit {
        let delta = y_minus_x.wrapping_sub(difference_limit) as i16;
        y = y.wrapping_sub(delta);
        x = x.wrapping_add(delta);
    }

    let x_minus_y = i32::from(x).wrapping_sub(i32::from(y));
    if x_minus_y > difference_limit.wrapping_sub(1) {
        let delta = x_minus_y.wrapping_sub(difference_limit).wrapping_add(1) as i16;
        y = y.wrapping_add(delta);
        x = x.wrapping_sub(delta);
    }

    let sum = i32::from(x).wrapping_add(i32::from(y));
    if sum < minimum_sum {
        let delta = minimum_sum
            .wrapping_sub(i32::from(y))
            .wrapping_sub(i32::from(x)) as i16;
        x = x.wrapping_add(delta);
        y = y.wrapping_add(delta);
    }

    let sum = i32::from(x).wrapping_add(i32::from(y));
    if sum > maximum_sum {
        let delta = sum.wrapping_sub(maximum_sum) as i16;
        x = x.wrapping_sub(delta);
        y = y.wrapping_sub(delta);
    }
    (x, y)
}

fn native_aspect_fit(raw_width: i32, raw_height: i32) -> (f32, i32, i32) {
    // `0x006548B3..0x00654939`: the candidate is stored to f32 before use.
    let width_zoom = store_f32(
        X87Chop53::div(
            load_constant(MAX_RADAR_WIDTH_BITS),
            X87Chop53::load_i32(raw_width),
        )
        .expect("positive raw radar width"),
    );
    let scaled_height = X87Chop53::mul(X87Chop53::load_i32(raw_height), load_f32(width_zoom));
    if X87Chop53::compare(scaled_height, load_constant(MAX_RADAR_HEIGHT_BITS)) == X87Ordering::Less
    {
        // FST stores the product to f32 before the width-branch ftol call.
        let stored_height = store_f32(scaled_height);
        (
            width_zoom,
            MAX_RADAR_WIDTH,
            native_ftol(load_f32(stored_height)),
        )
    } else {
        let height_zoom = store_f32(
            X87Chop53::div(
                load_constant(MAX_RADAR_HEIGHT_BITS),
                X87Chop53::load_i32(raw_height),
            )
            .expect("positive raw radar height"),
        );
        let generated_width = native_ftol(X87Chop53::mul(
            X87Chop53::load_i32(raw_width),
            load_f32(height_zoom),
        ));
        (height_zoom, generated_width, MAX_RADAR_HEIGHT)
    }
}

/// `0x006557F0`'s pixel for one raw coordinate: `ftol(raw * zoom * 2^-8)`
/// on the x87, at 53-bit precision with truncation toward zero. Below 2^61
/// the product's truncation to 53 bits drops only bits under 2^8, which the
/// division by 256 and `ftol` drop anyway, so the pixel is the exact
/// product's truncation, taken here in integers. Debug builds check it
/// against the x87 model ([`x87_surface_pixel`]).
fn surface_pixel(raw: i32, zoom: f32) -> i32 {
    let bits = zoom.to_bits();
    let exponent = ((bits >> 23) & 0xff) as i32;
    // A normal zoom is its 24-bit significand times 2^(exponent - 150), so
    // the pixel is raw times the significand over 2^(158 - exponent). From
    // 2 up the product, below 2^31 * 2^(exponent - 126), stays below 2^61.
    let shift = 158 - exponent;
    if exponent == 0 || exponent == 0xff || !(2..63).contains(&shift) {
        return x87_surface_pixel(raw, zoom);
    }
    let significand = i64::from((bits & 0x7f_ffff) | 0x80_0000);
    let signed = if bits >> 31 == 0 {
        significand
    } else {
        -significand
    };
    // Below 2^55 in magnitude; `/` truncates toward zero as `ftol` does.
    let pixel = (i64::from(raw) * signed / (1_i64 << shift)) as i32;
    debug_assert_eq!(
        pixel,
        x87_surface_pixel(raw, zoom),
        "raw {raw}, zoom {zoom}"
    );
    pixel
}

/// [`surface_pixel`] in the x87 model, operation by operation.
fn x87_surface_pixel(raw: i32, zoom: f32) -> i32 {
    native_ftol(X87Chop53::mul(
        X87Chop53::mul(X87Chop53::load_i32(raw), load_f32(zoom)),
        load_constant(ONE_OVER_CELL_BITS),
    ))
}

fn load_constant(bits: u32) -> X87Value {
    X87Chop53::load_f32(NativeF32Bits::from_bits(bits)).expect("native radar constant is finite")
}

fn load_f32(value: f32) -> X87Value {
    X87Chop53::load_f32(NativeF32Bits::from_bits(value.to_bits()))
        .expect("native radar geometry value is finite")
}

fn store_f32(value: X87Value) -> f32 {
    f32::from_bits(
        X87Chop53::store_f32(value)
            .expect("native radar geometry remains finite")
            .bits(),
    )
}

fn native_ftol(value: X87Value) -> i32 {
    X87Chop53::ftol_i64(value).expect("native radar geometry fits i32") as i32
}

/// `ftol` of `value` after a positive integral origin was added to it: the
/// floor, for values no further below zero than that origin.
fn native_floor(value: X87Value) -> i32 {
    let truncated = native_ftol(value);
    if X87Chop53::compare(value, X87Chop53::load_i32(truncated)) == X87Ordering::Less {
        truncated - 1
    } else {
        truncated
    }
}

/// Headless fallback mapping when no authoritative generated surface exists.
///
/// Returns `(offset_x, offset_y, mapped_w, mapped_h)` — the sub-region of the
/// 140×108 aperture that the world maps to, centered with black margins on the
/// shorter axis. Moved from `render/radar/helpers.rs`.
pub fn compute_aspect_fit(world_w: f32, world_h: f32) -> (f32, f32, f32, f32) {
    let width = RADAR_APERTURE_WIDTH as f32;
    let height = RADAR_APERTURE_HEIGHT as f32;
    let scale = (width / world_w).min(height / world_h);
    let mapped_w = (world_w * scale).min(width);
    let mapped_h = (world_h * scale).min(height);
    let offset_x = (width - mapped_w) * 0.5;
    let offset_y = (height - mapped_h) * 0.5;
    (offset_x, offset_y, mapped_w, mapped_h)
}

/// Map a world-space position to a minimap pixel coordinate.
///
/// Uses the aspect-fit sub-region `(map_off_x, map_off_y, map_w, map_h)` so
/// the fallback map is centered within the native aperture. Moved from
/// `render/radar/helpers.rs`.
#[allow(clippy::too_many_arguments)]
pub fn world_to_minimap_pixel(
    world_x: f32,
    world_y: f32,
    origin_x: f32,
    origin_y: f32,
    world_w: f32,
    world_h: f32,
    map_off_x: f32,
    map_off_y: f32,
    map_w: f32,
    map_h: f32,
) -> (u32, u32) {
    let nx: f32 = (world_x - origin_x) / world_w;
    let ny: f32 = (world_y - origin_y) / world_h;
    let max_x: u32 = RADAR_APERTURE_WIDTH.saturating_sub(1);
    let max_y: u32 = RADAR_APERTURE_HEIGHT.saturating_sub(1);
    let px: u32 = (nx * map_w + map_off_x).clamp(0.0, max_x as f32) as u32;
    let py: u32 = (ny * map_h + map_off_y).clamp(0.0, max_y as f32) as u32;
    (px, py)
}

/// The radar's camera-window rectangle in generated-primary pixels
/// (`RadarClass+0x14DC..0x14F8`). Moved from `render/radar/viewport.rs`: the
/// windowed client draws it and a seat's minimap `camera` layer fills it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeRadarRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// `RadarClass::Update @ 0x00656F5E..0x00657117` camera-window rectangle in
/// generated-primary coordinates. The x origin-minus-one fix lives in
/// `cell_to_surface_pixel`; sizes preserve the native x87 operation order.
pub fn native_viewport_rect(
    surface: NativeRadarSurfaceGeometry,
    center_cell: (u16, u16),
    tactical_width: i32,
    tactical_height: i32,
    world_zoom: f32,
) -> NativeRadarRect {
    // VERA's wheel zoom changes the visible world extent, independently of
    // the radar/UI scale. Feed world pixels to the unchanged native worker.
    let tactical_width = (tactical_width as f32 / world_zoom).round() as i32;
    let tactical_height = (tactical_height as f32 / world_zoom).round() as i32;
    let center = surface.cell_to_surface_pixel(center_cell);
    native_viewport_rect_from_center(surface, center, tactical_width, tactical_height)
}

pub fn native_viewport_rect_from_center(
    surface: NativeRadarSurfaceGeometry,
    center: (i32, i32),
    tactical_width: i32,
    tactical_height: i32,
) -> NativeRadarRect {
    let zoom = load_f32(surface.zoom());
    let denom_x = div(load_f32(60.0), zoom);
    // `0x00657031..0x00657054` executes FSTP dword before either vertical
    // division. Keeping the quotient in extended precision changes boundary
    // results (for example raw 19x10, tactical height 570: 280 instead of
    // native 279).
    let denom_y = load_f32(store_f32(div(load_f32(30.0), zoom)));
    let width_twice = add(load_i32(tactical_width), load_i32(tactical_width));
    let height_twice = add(load_i32(tactical_height), load_i32(tactical_height));
    let w = native_ftol(add(div(width_twice, denom_x), load_f32(1.0)));
    let h_float = div(height_twice, denom_y);
    let h = native_ftol(h_float);
    let mut x = center
        .0
        .wrapping_sub(native_ftol(div(load_i32(tactical_width), denom_x)));
    let mut y = center
        .1
        .wrapping_sub(native_ftol(mul(h_float, load_f32(0.5))));
    let size = surface.generated_size();

    if x < 0 {
        x = 0;
    } else if size.0 <= x.wrapping_add(w) {
        x = size.0.wrapping_sub(1).wrapping_sub(w);
    }
    if y < 0 {
        y = 0;
    } else if size.1 <= y.wrapping_add(h) {
        y = size.1.wrapping_sub(1).wrapping_sub(h);
    }
    NativeRadarRect { x, y, w, h }
}

fn load_i32(value: i32) -> X87Value {
    X87Chop53::load_i32(value)
}

fn add(lhs: X87Value, rhs: X87Value) -> X87Value {
    X87Chop53::add(lhs, rhs)
}

fn mul(lhs: X87Value, rhs: X87Value) -> X87Value {
    X87Chop53::mul(lhs, rhs)
}

fn div(lhs: X87Value, rhs: X87Value) -> X87Value {
    X87Chop53::div(lhs, rhs).expect("positive radar divisor")
}

#[cfg(all(test, tests_sim_p_s))]
#[path = "geometry_tests.rs"]
mod tests;

/// The radar geometry part of the phase 5 `seat_interface_parity` suite.
#[cfg(all(test, tests_sim_p_s))]
pub(crate) fn parity_corpus() {
    tests::parity_corpus();
}
