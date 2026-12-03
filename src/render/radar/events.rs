//! Radar-event outline drawing (`DrawRadarEvent @ 0x00660050`).
//!
//! Drawing stays in the client (RFC 0002 E10 phase 5): admission, dedupe,
//! lifetime and the review ring moved to `sim::seat_radar::events`. This
//! module reads the core owner's live records and paints their outlines.

use crate::sim::radar::RadarEventType;

/// `DrawRadarEvent @ 0x00660050` colour switch as `(bright, dim)`, dim being
/// the bright colour with each channel halved. Every other type takes the
/// default arm, whose all-zero colour skips the draw block: those events
/// occupy the array and the review ring but never paint an outline.
fn outline_colors(event_type: RadarEventType) -> Option<([u8; 4], [u8; 4])> {
    match event_type {
        RadarEventType::Combat
        | RadarEventType::BaseUnderAttack
        | RadarEventType::HarvesterUnderAttack => {
            Some(([255, 255, 255, 255], [128, 128, 128, 255]))
        }
        RadarEventType::EnemyObjectSensed => Some(([0, 255, 255, 255], [0, 128, 128, 255])),
        RadarEventType::Noncombat
        | RadarEventType::Dropzone
        | RadarEventType::BeaconPlaced
        | RadarEventType::ConstructionComplete => Some(([255, 255, 0, 255], [128, 128, 0, 255])),
        _ => None,
    }
}

pub(crate) fn draw_radar_events(
    events: &crate::sim::seat_radar::RadarEvents,
    canvas: (u32, u32),
    surface_size: (i32, i32),
    destination_offset: (i32, i32),
    mut put: impl FnMut((u32, u32), [u8; 4]),
) {
    // `TickAndDrawRadarEvents @ 0x00660000` walks ascending insertion order.
    let clip_width = surface_size.0.max(0) as u32;
    let clip_height = surface_size.1.max(0) as u32;
    for event in events.events().iter().filter(|event| event.needs_draw()) {
        let Some((bright, dim)) = outline_colors(event.event_type()) else {
            continue;
        };
        let corners = event.corners();
        let color = blend_color(dim, bright, event.fade());
        for edge in 0..4 {
            draw_line(
                canvas,
                destination_offset.0,
                destination_offset.1,
                clip_width,
                clip_height,
                (
                    corners[edge].0.wrapping_add(destination_offset.0),
                    corners[edge].1.wrapping_add(destination_offset.1),
                ),
                (
                    corners[(edge + 1) % 4].0.wrapping_add(destination_offset.0),
                    corners[(edge + 1) % 4].1.wrapping_add(destination_offset.1),
                ),
                color,
                &mut put,
            );
        }
    }
}

fn blend_color(dim: [u8; 4], bright: [u8; 4], fade: f32) -> [u8; 4] {
    let fade = fade.clamp(0.0, 1.0);
    [
        (dim[0] as f32 + (bright[0] as f32 - dim[0] as f32) * fade) as u8,
        (dim[1] as f32 + (bright[1] as f32 - dim[1] as f32) * fade) as u8,
        (dim[2] as f32 + (bright[2] as f32 - dim[2] as f32) * fade) as u8,
        255,
    ]
}

fn draw_line(
    (canvas_width, canvas_height): (u32, u32),
    clip_left: i32,
    clip_top: i32,
    clip_width: u32,
    clip_height: u32,
    start: (i32, i32),
    end: (i32, i32),
    color: [u8; 4],
    put: &mut impl FnMut((u32, u32), [u8; 4]),
) {
    let (mut x0, mut y0) = start;
    let (x1, y1) = end;
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut error = dx + dy;
    loop {
        // Radar-event raster leaves the final endpoint to the next edge.
        if x0 == x1 && y0 == y1 {
            break;
        }
        if x0 >= clip_left
            && y0 >= clip_top
            && x0 < clip_left.wrapping_add(clip_width as i32)
            && y0 < clip_top.wrapping_add(clip_height as i32)
            && x0 < canvas_width as i32
            && y0 < canvas_height as i32
        {
            put((x0 as u32, y0 as u32), color);
        }
        let twice = error * 2;
        if twice >= dy {
            error += dy;
            x0 += sx;
        }
        if twice <= dx {
            error += dx;
            y0 += sy;
        }
    }
}

#[cfg(all(test, tests_render_a_r))]
mod tests {
    use super::*;

    #[test]
    fn only_native_drawing_types_have_outline_colors() {
        let white = ([255, 255, 255, 255], [128, 128, 128, 255]);
        let yellow = ([255, 255, 0, 255], [128, 128, 0, 255]);
        let cyan = ([0, 255, 255, 255], [0, 128, 128, 255]);
        for (event_type, colors) in [
            (RadarEventType::Combat, white),
            (RadarEventType::Noncombat, yellow),
            (RadarEventType::Dropzone, yellow),
            (RadarEventType::BaseUnderAttack, white),
            (RadarEventType::HarvesterUnderAttack, white),
            (RadarEventType::EnemyObjectSensed, cyan),
            (RadarEventType::BeaconPlaced, yellow),
            (RadarEventType::ConstructionComplete, yellow),
        ] {
            assert_eq!(outline_colors(event_type), Some(colors));
        }
        for event_type in [
            RadarEventType::UnitReady,
            RadarEventType::UnitLost,
            RadarEventType::UnitRepaired,
            RadarEventType::SpyInfiltration,
            RadarEventType::BuildingCaptured,
            RadarEventType::ImpactSilent,
            RadarEventType::BridgeRepaired,
            RadarEventType::StructureAbandoned,
            RadarEventType::AllyUnderAttack,
        ] {
            assert_eq!(outline_colors(event_type), None);
        }
    }
}
