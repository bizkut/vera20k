//! Formation line input: the held Formation Line key and the drag being
//! drawn. The trail, the matching and the orders are the seat interface's
//! ([`crate::sim::seat_formation_line`]); the orders are queued by
//! [`super::context_order::queue_formation_line`].

use winit::keyboard::KeyCode;

use crate::sim::seat_formation_line::FormationPath;

/// The held Formation Line key and the path drawn while it was down.
#[derive(Debug, Default)]
pub(crate) struct FormationLineState {
    held_key: Option<KeyCode>,
    path: Option<FormationPath>,
}

impl FormationLineState {
    pub(crate) fn press_key(&mut self, physical: KeyCode) {
        self.held_key = Some(physical);
    }

    /// The key came up. A line already being drawn stays until the button
    /// does: the press decided what the drag is.
    pub(crate) fn release_key(&mut self, physical: KeyCode) -> bool {
        if self.held_key == Some(physical) {
            self.held_key = None;
            return true;
        }
        false
    }

    pub(crate) fn clear_key(&mut self) {
        self.held_key = None;
    }

    pub(crate) fn key_held(&self) -> bool {
        self.held_key.is_some()
    }

    /// Start a line, or with `block` a block's front row, at the press point for
    /// `units` selected units.
    pub(crate) fn begin(&mut self, world: (f32, f32), units: usize, block: bool) {
        self.path = Some(FormationPath::new(world, units, block));
    }

    /// Is a line being drawn?
    pub(crate) fn drawing(&self) -> bool {
        self.path.is_some()
    }

    pub(crate) fn extend(&mut self, world: (f32, f32)) {
        if let Some(path) = self.path.as_mut() {
            path.push(world);
        }
    }

    /// End the drag and hand over what was drawn.
    pub(crate) fn finish(&mut self) -> Option<FormationPath> {
        self.path.take()
    }

    pub(crate) fn cancel(&mut self) {
        self.path = None;
    }

    pub(crate) fn path(&self) -> Option<&FormationPath> {
        self.path.as_ref()
    }
}
