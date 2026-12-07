//! Guard zone key tests.

#[test]
fn guard_zone_hotkey_is_registered_with_ctrl_g_default() {
    use crate::app::input::hotkeys::{HotkeyBindings, HotkeyCommand, catalog};

    assert!(catalog::registered_commands().iter().any(|row| {
        row.command == HotkeyCommand::GuardZone
            && row.ini_name == "GuardZone"
            && row.name_key == "VERA:GuardZone"
            && row.description_key == "VERA:GuardZoneDesc"
    }));
    let bindings = HotkeyBindings::from_ini_bytes(None);
    assert_eq!(
        bindings.first_key(HotkeyCommand::GuardZone),
        Some(0x200 | 0x47),
        "GuardZone should default to Ctrl+G"
    );
}
