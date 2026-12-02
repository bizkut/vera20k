//! Read-only simulation queries for RFC 0002's machine API (section 15):
//! the pieces its `engage` and `pathing` answers need where no public owner
//! exists yet. Every function here changes no simulation state.
//!
//! - [`Simulation::engage_check_for`]: RFC 0001's `Engage` property
//!   (`sim::ext_modules::props`) for one shooter and target, in the getter's
//!   own mapping, so API and client modules cannot disagree.
//! - [`Simulation::path_length_for`]: the route `FootClass::Find_Path`'s core
//!   search would find now, run with the mover emulated as its Mark(0) has
//!   lifted it (`sim::movement::preview_foot_path`).
//! - [`Simulation::threat_scores_for`]: what a shooter's own Hunt scan
//!   (`TechnoClass::Greatest_Threat @ 0x006F8DF0`) makes of each of a list
//!   of candidates (`sim::combat::greatest_threat::hunt_threats`).

use crate::rules::ruleset::RuleSet;
use crate::sim::combat::fire_error::FireError;
use crate::sim::world::Simulation;
use vera20k_wasm_ext::{ENGAGE_ILLEGAL, ENGAGE_NO_DAMAGE, ENGAGE_OK, ENGAGE_OUT_OF_RANGE};

/// RFC 0001 appendix 8.3's `EngageResult` number for the engine's fire
/// permission, warhead and range facts: GetFireError's `Illegal` and `Cant`
/// are `Illegal`; a Warhead with `Verses` 0 against the target's armor is
/// `NoDamage`; out of `CanFireAt`'s InRange is `OutOfRange`; else `Ok` (the
/// other GetFireError answers, rearming, facing, moving and busy, pass with
/// time). The `Engage` property's getter returns this same mapping.
fn engage_result(error: FireError, no_damage: bool, in_range: bool) -> i64 {
    match error {
        FireError::Illegal | FireError::Cant => ENGAGE_ILLEGAL,
        _ if no_damage => ENGAGE_NO_DAMAGE,
        _ if !in_range => ENGAGE_OUT_OF_RANGE,
        _ => ENGAGE_OK,
    }
}

impl Simulation {
    /// RFC 0001's `Engage` for `shooter` against `target`: the same answer
    /// the `Engage` client property reads, as an `EngageResult` number
    /// (appendix 8.3). `Illegal`/`Cant` are `Illegal`; `NoDamage` wins over
    /// an out-of-range rearm state; out of `InRange` is `OutOfRange`.
    ///
    /// Reads only: an object that is gone answers as the getter does, which
    /// takes `Gone` before calling here.
    pub fn engage_check_for(&self, rules: &RuleSet, shooter: u64, target: u64) -> i64 {
        let (error, no_damage, in_range) = super::engage_check(
            &self.substrate.occupancy,
            &self.substrate.entities,
            &self.substrate.voxel_anims,
            &self.interner,
            &self.terrain_objects,
            &self.session,
            &self.fog,
            &self.house_alliances,
            &self.active_wave_links,
            &self.houses,
            self.map.resolved_terrain.as_ref(),
            self.map.overlay_grid.as_ref(),
            &self.power_states,
            rules,
            shooter,
            target,
        );
        engage_result(error, no_damage, in_range)
    }

    /// What `shooter`'s own Hunt scan makes of each of `candidates`, in order:
    /// the threat score when the scan admits it (`Evaluate_Candidate
    /// @ 0x006F7CA0` around `Calculate_Threat_Score @ 0x0070CD10`) and the
    /// weapon slot `What_Weapon_Should_I_Use @ 0x006F3330` selects. `None`
    /// for a candidate that is gone or is the shooter.
    ///
    /// Reads only: the scan's Scenario draws stay in its own state, and the
    /// shared cell Dummy's stamps are detached for the call.
    pub fn threat_scores_for(
        &self,
        rules: &RuleSet,
        shooter: u64,
        candidates: &[u64],
    ) -> Vec<Option<crate::sim::combat::greatest_threat::CandidateThreat>> {
        let query = || {
            super::techno_ai::threat_query(
                self.playfield_bounds(),
                self.playfield_size_height(),
                &self.substrate.display,
                &self.substrate.occupancy,
                &self.substrate.raw_cell_occupation,
                &self.substrate.entities,
                &self.substrate.voxel_anims,
                &self.interner,
                &self.type_tech_levels,
                &self.terrain_objects,
                &self.session,
                &self.scenario_rng,
                &self.fog,
                &self.house_alliances,
                &self.active_wave_links,
                &self.team_script_vm,
                &self.houses,
                self.map.zone_grid.as_ref(),
                self.map.path_grid.as_deref(),
                self.map.resolved_terrain.as_ref(),
                self.map.overlay_grid.as_ref(),
                &self.power_states,
                rules,
                Some(rules.overlay_registry()),
                shooter,
                candidates,
            )
        };
        match self.map.resolved_terrain.as_ref() {
            Some(terrain) => terrain.shared_cell_dummy().detached_stamps(query).0,
            None => query(),
        }
    }

    /// The length in cells of the route `unit`'s own pathfinder would find
    /// toward `to`, read-only: `FootClass::Find_Path`'s core search
    /// (`0x004D3920` -> `Run_AStar @ 0x004CBBA0` -> `AStar_pathfind_search
    /// @ 0x0042C900`) from the mover's cell, with the mover emulated as
    /// Mark(0) `0x004D3E11` has lifted it, so the live world, its cell lists
    /// and its path headers are untouched. `None` when the mover has no
    /// current route (no path grid), the pathfinder's entry is unavailable,
    /// or the search finds no route within its own limits.
    pub fn path_length_for(&self, rules: &RuleSet, unit: u64, to: (u16, u16)) -> Option<u32> {
        if self.substrate.entities.get(unit).is_none() {
            return None;
        }
        let grid = self.path_grid_snapshot()?;
        let terrain = self.map.resolved_terrain.as_ref()?;
        // The blocker plane the search reads is rebuilt from the live owners,
        // exactly as the movement pass's `blocker_plane` does, without the
        // pass cache the query must not write.
        let counts = crate::sim::movement::bump_crush::blocker_plane_base(
            grid.width(),
            grid.height(),
            Some(terrain),
            &self.terrain_objects,
            self.map.overlay_grid.as_ref(),
        );
        let goal = crate::sim::components::DriveCoord::cell(to.0, to.1, 0);
        // Native lookup misses stamp the shared Dummy's coordinate; a query
        // must not touch the simulation's retained one.
        let path = terrain.shared_cell_dummy().detached(|| {
            crate::sim::movement::preview_foot_path(
                self.playfield_bounds(),
                self.object_placement_scope_depth(),
                &self.substrate.occupancy,
                &self.substrate.raw_cell_occupation,
                &self.substrate.entities,
                &self.interner,
                &self.terrain_objects,
                &self.session,
                &self.debug_tools,
                &self.fog,
                &self.house_alliances,
                &self.team_script_vm,
                &self.houses,
                self.map.zone_grid.as_ref(),
                Some(terrain),
                self.map.overlay_grid.as_ref(),
                &self.ares_firestorm,
                unit,
                goal,
                rules,
                &grid,
                &counts,
            )
        })?;
        u32::try_from(path.len()).ok()
    }
}
