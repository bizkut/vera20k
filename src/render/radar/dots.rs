//! The radar dots' colours over the core tracker
//! ([`crate::sim::seat_radar::tracker`]): the owner colour `RenderCellPixel`
//! (`Radar655F48`) gives a tracked object and its combat-flash inversion.
//! Drawing only; the tracker, its object pass and its pick are core.

use crate::map::houses::HouseColorMap;
use crate::rules::house_colors::HouseColorRamps;
use crate::rules::ruleset::RuleSet;
use crate::sim::intern::InternedId;

use super::helpers::owner_dot_color;

pub(super) fn radar_entity_owner_color(
    entity: &impl crate::render::snapshot::SnapshotObject,
    interner: Option<&crate::sim::intern::StringInterner>,
    house_colors: &HouseColorMap,
    ramps: &HouseColorRamps,
    owner_allied_with_observer: bool,
) -> [u8; 4] {
    // Radar655F48 asks the class's +D0(0) only when +C4 says disguised.
    let color_owner = if entity.disguise().is_some_and(|d| d.is_disguised()) {
        // `GameEntity::disguise_house(false, observer, ..)`, captured for
        // the frame's local player, the observer.
        entity.radar().disguise_house[usize::from(owner_allied_with_observer)]
    } else {
        Some(entity.owner())
    };
    let Some(color_owner) = color_owner else {
        // 655FD6..655FE5 finds literal LightGrey but copies ColorScheme+330
        // directly. Constructor68C769..68C7DC writes palette index16 there;
        // the admitted pixel suffix stores WORD0010, not that scheme's RGB.
        // Executed source/pixel controls: spatial_oracle/mirage_disguise.json.
        let rgb = crate::render::native_surface_format::RGB565.unpack_rgb8(16);
        return crate::render::native_surface_format::ACTIVE_RETAIL_RGB565_PRESENTATION
            .quantize_rgba8([rgb[0], rgb[1], rgb[2], 255]);
    };
    let owner_str = interner.map_or("", |interner| interner.resolve(color_owner));
    // Building and mobile tracker entries share RenderCellPixel's owner/remap
    // path. Khaki is terrain-only.
    owner_dot_color(owner_str, house_colors, ramps)
}

/// RenderCellPixel's combat flash (`0x00655FEB..0x00656042`): while an
/// object of the current player has frames `r > 0` left on its radar combat
/// flash (`TechnoClass+0x174`), its pixel word is inverted whenever
/// `(r - 1) / FlashFrameTime` is odd. TechnoClass+0x4A0's matching redraw
/// request at each period boundary (`0x0070DBCC..0x0070DC37`) is subsumed:
/// every dot is recomputed on each minimap update.
///
/// Deliberate differences:
/// - `FlashFrameTime=0` divides by zero natively (`0x0070DC29`); here it
///   never flashes, as outside data never stops the game.
/// - The maintainer's choice, with the per-update recompute above: a re-hit
///   while the dot is inverted restarts the flash, and natively the request
///   at the restart's first boundary (`r % FlashFrameTime == 0`,
///   `0x0070DC29..0x0070DC37`) is missed when the hit lands after the
///   victim's own update that frame, leaving the dot inverted about six
///   frames longer with retail 49/7; here the new phase shows at once.
pub(super) fn radar_combat_flash_inverts(
    entity: &impl crate::render::snapshot::SnapshotObject,
    current_player: Option<InternedId>,
    rules: Option<&RuleSet>,
) -> bool {
    let Some(period) = rules
        .map(|rules| rules.general.flash_frame_time)
        .filter(|&period| period != 0)
    else {
        return false;
    };
    // Captured at the frame's committed binary frame.
    let remaining = entity.radar().combat_flash_remaining;
    remaining > 0 && (remaining - 1) / period % 2 == 1 && current_player == Some(entity.owner())
}
