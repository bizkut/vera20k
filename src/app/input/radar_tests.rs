//! `RadarClass::Action @ 0x006539D0`'s cursor; its decision's tests are
//! `sim/seat_radar/action_tests.rs`.

use super::*;
use crate::sim::seat_radar::action::RadarOrder;

/// The radar cursor rows (`0x004AB884`, shrouded `0x004AB35A`): Move and
/// NoMove draw rows 18/19, Attack row 20 or the Move row over shroud,
/// Harvest, Enter and Sabotage row 0 over shroud, GuardArea row 22 and
/// AttackMove row 71 in both; the shrouded NoMove takes row 18 when the first
/// selected type has MoveToShroud (`0x004AB3EC..0x004AB42B`); Nuke draws its
/// mini set.
#[test]
fn the_radar_cursor_rows() {
    assert_eq!(
        order_cursor(RadarOrder::Move, false, false),
        CursorId::MinimapMove
    );
    assert_eq!(
        order_cursor(RadarOrder::NoMove, false, false),
        CursorId::MinimapNoMove
    );
    assert_eq!(
        order_cursor(RadarOrder::Attack, false, false),
        CursorId::MinimapAttack
    );
    assert_eq!(
        order_cursor(RadarOrder::Attack, true, false),
        CursorId::MinimapMove
    );
    for shrouded in [false, true] {
        assert_eq!(
            order_cursor(RadarOrder::GuardArea, shrouded, false),
            CursorId::MinimapGuardArea
        );
        assert_eq!(
            order_cursor(RadarOrder::AttackMove, shrouded, false),
            CursorId::MinimapAttack
        );
    }
    for order in [RadarOrder::Harvest, RadarOrder::Enter, RadarOrder::Sabotage] {
        assert_eq!(order_cursor(order, true, false), CursorId::DefaultMini);
    }
    assert_eq!(
        order_cursor(RadarOrder::NoMove, true, true),
        CursorId::MinimapMove
    );
    assert_eq!(
        order_cursor(RadarOrder::NoMove, true, false),
        CursorId::MinimapNoMove
    );
    assert_eq!(
        super_weapon_cursor(RadarSuperWeapon::Nuke),
        CursorId::NukeMini
    );
}

/// `RadarClass::Action` writes no cursor with the left button held
/// (`0x006539D8`), with the radar not online (`0x006539E6`) or on the empty
/// pick (`0x00653AC6`), so the last one stays; off the image it sets the
/// normal arrow (`0x00653EE2`).
#[test]
fn the_radar_keeps_the_cursor_where_its_action_writes_none() {
    let nuke = || Some(CursorId::NukeMini);
    assert_eq!(written_cursor(true, true, true, nuke), RadarCursor::Kept);
    assert_eq!(written_cursor(false, false, true, nuke), RadarCursor::Kept);
    assert_eq!(
        written_cursor(false, true, true, || None),
        RadarCursor::Kept
    );
    assert_eq!(written_cursor(false, true, false, nuke), RadarCursor::Arrow);
    assert_eq!(
        written_cursor(false, true, true, nuke),
        RadarCursor::Mini(CursorId::NukeMini)
    );
}
