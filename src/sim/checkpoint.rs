//! In-memory checkpoints of a running match (RFC 0002 section 18,
//! `quick_save` / `quick_load`).
//!
//! A checkpoint continues exactly: restoring it and playing the same inputs
//! reaches the same state hash at every frame as the match it was taken
//! from. So it is not a save game. A stock player load reseeds the Scenario
//! RNG and runs the native load resets (`GameSnapshot::restore_player_world`)
//! as gamemd's load does; a checkpoint keeps every RNG cursor and every
//! timer. The world is copied as it stands between frames
//! (`Simulation::clone`, which leaves out only per-pass scratch and caches a
//! world rebuilds on use), and the Wasm modules, which a copy cannot hold,
//! travel in their save form and are instantiated again as a save's are
//! (`restore_ext_modules`).

use crate::sim::ext_modules::{ExtModules, ModuleCheckpoint, restore_ext_modules};
use crate::sim::world::Simulation;

/// A match as it stood between two frames.
pub struct SimCheckpoint {
    world: Simulation,
    modules: ModuleCheckpoint,
    tick: u64,
    state_hash: u64,
}

impl SimCheckpoint {
    /// The frame the checkpoint was taken after.
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// The state hash at the checkpoint, which a restored world equals.
    pub fn state_hash(&self) -> u64 {
        self.state_hash
    }

    /// A world equal to the one the checkpoint was taken of. The checkpoint
    /// stays, to be restored again.
    pub fn restore(&self) -> Result<Simulation, String> {
        let mut world = self.world.clone();
        world.ext_modules = ExtModules::from_checkpoint(&self.modules)?;
        restore_ext_modules(
            &mut world.substrate.entities,
            &mut world.houses,
            &mut world.trigger_runtime,
            &mut world.ext_modules,
        )?;
        let hash = world.state_hash();
        if hash != self.state_hash {
            return Err(format!(
                "the restored world hashes {hash:#018x}, the checkpoint {:#018x}",
                self.state_hash
            ));
        }
        Ok(world)
    }
}

impl Simulation {
    /// This match as it stands, between frames.
    pub fn checkpoint(&self) -> Result<SimCheckpoint, String> {
        Ok(SimCheckpoint {
            world: self.clone(),
            modules: self.ext_modules.checkpoint()?,
            tick: self.session.tick(),
            state_hash: self.state_hash(),
        })
    }
}
