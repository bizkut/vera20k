//! Formation lock: a VERA feature, gamemd has none
//! ([docs](../../../docs/formation-line.md)).
//!
//! The selected units remember where each stands relative to the others; a
//! plain move click then sends each to its own place around the clicked
//! cell, where gamemd would send them all to that cell and spread them
//! (`0x0064CDA0`, `sim::movement::group_destination`).
//!
//! The lock only chooses cells on this player's side. The orders are
//! ordinary Moves built by `super::context_order`; nothing is synced or
//! saved, so a lock lasts until the player unlocks it or the match ends.

#[cfg(test)]
use crate::sim::seat_formation::FormationLocks;


#[cfg(all(test, tests_app_input_d_z))]
mod tests {
    use super::*;

    #[test]
    fn a_locked_group_keeps_its_shape_around_the_click_until_unlocked() {
        let mut locks = FormationLocks::default();
        locks.lock(&[(1, (10, 10)), (2, (12, 10)), (3, (11, 13))]);
        assert!(locks.is_one_formation(&[1, 2, 3]));
        // Wherever they stand now, each goes to its place around the click.
        let standing = [(1, (40, 2)), (2, (3, 3)), (3, (7, 60))];
        let cells = locks.move_cells(&standing, (30, 30)).unwrap();
        assert_eq!(cells[&1], (29, 29));
        assert_eq!(cells[&2], (31, 29));
        assert_eq!(cells[&3], (30, 32));

        // One unit outside the formation makes it an ordinary click.
        let mixed = [(1, (40, 2)), (2, (3, 3)), (9, (5, 5))];
        assert_eq!(locks.move_cells(&mixed, (30, 30)), None);
        locks.unlock(&[1, 2, 3]);
        assert!(!locks.is_one_formation(&[1, 2, 3]));
        assert_eq!(locks.move_cells(&standing, (30, 30)), None);
    }

    #[test]
    fn two_locked_groups_ordered_together_arrive_as_they_stand() {
        let mut locks = FormationLocks::default();
        let first = [(1, (10, 10)), (2, (10, 12))];
        let second = [(3, (20, 10)), (4, (20, 12))];
        locks.lock(&first);
        locks.lock(&second);
        assert!(!locks.is_one_formation(&[1, 2, 3, 4]));
        let all = [first, second].concat();
        let cells = locks.move_cells(&all, (50, 50)).unwrap();
        assert_eq!(
            [cells[&1], cells[&2], cells[&3], cells[&4]],
            [(45, 49), (45, 51), (55, 49), (55, 51)]
        );
    }
}
