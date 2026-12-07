//! The raw interface (RFC 0002 sections 6 to 9, 14 and 15): what a seat
//! sees, the orders it gives, the rules' static data and read-only queries.
//!
//! Every value a seat reads about the match comes through the game's read
//! gate (`sim::ext_modules::client_reads`, RFC 0001): [`seat_view`] is the
//! view the seat's own client modules read through, so the API and a client
//! module can never disagree about what a player may know.
//!
//! - [`start`]: the map at frame 0 (`StartRaw`) and the cell frame grids use.
//! - [`observe`]: the seat's house, objects and map state each observation.
//! - [`act`]: actions checked at issue and turned into the game's commands.
//! - [`data`]: the rules' static tables.
//! - [`query`]: read-only questions answered by the game's own owners.
//! - [`spatial`]: the seat's screen feature layers (RFC 0002 section 11), one
//!   value per camera bin sampled through the game's own inverse.

pub(crate) mod act;
pub(crate) mod alerts;
pub(crate) mod beacons;
pub(crate) mod click;
pub(crate) mod data;
pub(crate) mod effects;
pub(crate) mod events;
pub(crate) mod labels;
pub(crate) mod ledger;
pub(crate) mod map;
pub(crate) mod minimap;
pub(crate) mod observe;
pub(crate) mod player;
pub(crate) mod query;
pub(crate) mod reports;
pub(crate) mod score;
pub(crate) mod spatial;
pub(crate) mod start;

use vera20k_core::headless_scenario::HeadlessScenario;
use vera20k_core::sim::ext_modules::client_reads::{ClientView, LocalFacts, Viewer};
use vera20k_core::sim::ext_modules::house_ref;
use vera20k_wasm_ext::client::Source;

/// Who reads: a seat's house, by its index in the house list, or the
/// spectator who sees the whole map (`disable_fog`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reader {
    Seat(u32),
    WholeMap,
}

/// The read gate's view for `reader` over the match.
///
/// A seat reads as its player's own client does: its house, no selection
/// or control groups (the raw interface has none; RFC 0002 section 10).
/// The whole-map reader is the gate's spectator with `sees_whole_map`.
pub(crate) fn seat_view(scenario: &HeadlessScenario, reader: Reader) -> ClientView<'_> {
    let viewer = match reader {
        Reader::Seat(player_id) => Viewer {
            house: house_ref(player_id as usize),
            spectator: false,
            sees_whole_map: false,
        },
        Reader::WholeMap => Viewer {
            house: 0,
            spectator: true,
            sees_whole_map: true,
        },
    };
    ClientView {
        runtime: &scenario.runtime,
        viewer,
        local: LocalFacts::default(),
        source: Source::Mod,
    }
}

/// The cell frame every grid uses: the bounding box of the playable area.
/// Row `ry - origin_y`, column `rx - origin_x`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CellFrame {
    pub origin_x: u16,
    pub origin_y: u16,
    pub width: u16,
    pub height: u16,
}

impl CellFrame {
    /// The cells of the frame, row by row.
    pub(crate) fn cells(self) -> impl Iterator<Item = (u16, u16)> {
        (0..self.height).flat_map(move |row| {
            (0..self.width).map(move |column| (self.origin_x + column, self.origin_y + row))
        })
    }

    pub(crate) fn len(self) -> usize {
        usize::from(self.width) * usize::from(self.height)
    }

    pub(crate) fn size(self) -> crate::proto::Size2D {
        crate::proto::Size2D {
            x: u32::from(self.width),
            y: u32::from(self.height),
        }
    }

    /// An 8-bit grid of this frame.
    pub(crate) fn grid8(self, values: Vec<u8>) -> crate::proto::ImageData {
        debug_assert_eq!(values.len(), self.len());
        crate::proto::ImageData {
            bits_per_pixel: 8,
            size: Some(self.size()),
            data: values,
        }
    }

    /// A 32-bit grid of this frame, little endian.
    pub(crate) fn grid32(self, values: &[u32]) -> crate::proto::ImageData {
        debug_assert_eq!(values.len(), self.len());
        crate::proto::ImageData {
            bits_per_pixel: 32,
            size: Some(self.size()),
            data: values.iter().flat_map(|value| value.to_le_bytes()).collect(),
        }
    }
}

/// Retail matches for the raw interface's tests.
#[cfg(test)]
pub(crate) mod fixture {
    use std::path::PathBuf;

    use vera20k_core::assets::asset_manager::{AssetManager, MediaArchiveMode};
    use vera20k_core::headless_scenario::{
        HeadlessScenario, SIM_TICK_MS, battle_session, load_with_launch_in,
    };
    use vera20k_core::sim::scenario_bootstrap::MatchLaunchDescriptor;
    use vera20k_core::sim::scenario_session::ScenarioGameMode;
    use vera20k_core::skirmish_launch::{AiDifficulty, LaunchCountry, LaunchStartPosition};

    /// The game folder (`RA2_DIR`); the tests that use it are `#[ignore]`d
    /// with a reason naming the retail install.
    pub(crate) fn retail_dir() -> PathBuf {
        PathBuf::from(std::env::var_os("RA2_DIR").expect("set RA2_DIR to the game folder"))
    }

    /// Run a test body on the stack the server gives its session thread.
    pub(crate) fn on_game_stack(body: impl FnOnce() + Send + 'static) {
        let thread = std::thread::Builder::new()
            .stack_size(vera20k_core::util::GAME_STACK_BYTES)
            .spawn(body)
            .expect("start the test's thread");
        if let Err(panic) = thread.join() {
            std::panic::resume_unwind(panic);
        }
    }

    /// A Skirmish on `map`: the seat (house 0, `country`, start 0) against
    /// one Easy computer (Russia, start 1), as `create_game` builds it.
    pub(crate) fn skirmish(map: &str, country: LaunchCountry, seed: u32) -> HeadlessScenario {
        let mut session = battle_session(map, &[(LaunchCountry::Russia, AiDifficulty::Easy)]);
        session.local_slot_mut().country = country;
        session.local_slot_mut().start_position = LaunchStartPosition::Position(0);
        session.opponents[0].start_position = LaunchStartPosition::Position(1);
        let launch = MatchLaunchDescriptor::from_resolved(session).expect("resolved rows");
        let mut assets = AssetManager::new(&retail_dir(), MediaArchiveMode::STOCK_DIGITAL)
            .expect("open the game's archives");
        load_with_launch_in(
            &retail_dir(),
            map,
            seed,
            &launch,
            &mut assets,
            ScenarioGameMode::Skirmish,
        )
        .expect("load the map")
    }

    /// "The Alamo", the seat playing America.
    pub(crate) fn alamo() -> HeadlessScenario {
        skirmish("XMP29U2.MAP", LaunchCountry::America, 7)
    }

    /// Run `frames` frames with no commands.
    pub(crate) fn run(scenario: &mut HeadlessScenario, frames: u32) {
        for _ in 0..frames {
            scenario
                .runtime
                .advance_frame_for_tooling(&[], SIM_TICK_MS)
                .expect("the frame finishes");
        }
    }
}
