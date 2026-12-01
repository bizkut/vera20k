//! Client match eligibility for the shared mod map-addition owner.

pub(crate) use vera20k_core::mod_additions::MapAdditions;

/// A match plays additions unless it is a campaign or generated map.
pub(crate) fn reach(startup: &crate::app::match_bootstrap::LoadingStartup) -> bool {
    startup.match_spec().rules().mod_map_additions()
        && !crate::map::rmg::is_seed_selection(startup.physical_map_file())
}
