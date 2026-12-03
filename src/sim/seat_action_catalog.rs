//! The `ActionUI` rows of RFC 0002 section 10 as one closed list.
//!
//! Every keyboard command in the client's catalog (`app/input/hotkeys`) is
//! either one of these gameplay/interface actions or presentation only. The
//! client's catalog test matches `HotkeyCommand` exhaustively to this enum, so
//! a new catalog command fails to compile until it is classified here or
//! listed presentation-only. The API handles each variant through its wire
//! action; the names on the right are the protocol shapes.
//!
//! This enum owns no state and is never sent: it is the shared vocabulary the
//! catalog test and the API's action handlers are checked against.

/// One RFC 0002 section 10 `ActionUI` row reachable from a keyboard command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeatInterfaceAction {
    /// `ActionSelection` `KIND_GROUP_ASSIGN` (`TeamCreate_*`).
    ControlGroupAssign,
    /// `ActionSelection` `KIND_GROUP_RECALL` (`TeamSelect_*`).
    ControlGroupRecall,
    /// `ActionSelection` `KIND_GROUP_RECALL_ADDITIVE` (`TeamAddSelect_*`).
    ControlGroupRecallAdditive,
    /// `ActionSelection` `KIND_GROUP_CENTER` (`TeamCenter_*`).
    ControlGroupCenter,
    /// `ActionSelection` `KIND_TYPE` (`TypeSelect`).
    SelectType,
    /// `ActionSelection` `KIND_COMBATANTS` (`CombatantSelect`).
    SelectCombatants,
    /// `ActionSelection` `KIND_NEXT` (`NextObject`).
    SelectNext,
    /// `ActionSelection` `KIND_PREVIOUS` (`PreviousObject`).
    SelectPrevious,
    /// `ActionSelection` `KIND_HEALTH` (`HealthNav`).
    SelectHealth,
    /// `ActionSelection` `KIND_VETERANCY` (`VeterancyNav`).
    SelectVeterancy,
    /// `ActionRawOrder` row 2 (`StopObject`).
    Stop,
    /// `ActionRawOrder` row 5 (`GuardObject`).
    Guard,
    /// `ActionRawOrder` row 23 (`ScatterObject`).
    Scatter,
    /// `ActionRawOrder` rows 6/7/20 depending on the unit (`DeployObject`).
    Deploy,
    /// `ActionCheer` (`AllToCheer`).
    Cheer,
    /// `ActionDiplomacy` (`ToggleAlliance`).
    ToggleAlliance,
    /// `ActionSidebarTab` (`StructureTab`/`DefenseTab`/`InfantryTab`/`UnitTab`).
    SidebarTab,
    /// `ActionSidebarScroll` (`SidebarUp`/`SidebarDown`).
    SidebarScroll,
    /// `ActionCameoClick` (a click on a build cameo; the Unload key below is
    /// the transport input, not a cameo).
    CameoClick,
    /// `ActionToggleMode` `MODE_REPAIR` (`ToggleRepair`).
    ToggleRepair,
    /// `ActionToggleMode` `MODE_SELL` (`ToggleSell`).
    ToggleSell,
    /// `ActionToggleMode` `MODE_ONLINE` (Ares' `TogglePower`).
    ToggleOnline,
    /// `ActionToggleMode` `MODE_PLANNING` (`PlanningMode`).
    TogglePlanning,
    /// `ActionToggleMode` `MODE_BEACON` (`PlaceBeacon`).
    ToggleBeacon,
    /// `ActionCamera` `KIND_CENTER_BASE` (`CenterBase`).
    CameraCenterBase,
    /// `ActionCamera` `KIND_CENTER_VIEW` (`CenterView`).
    CameraCenterView,
    /// `ActionCamera` `KIND_BOOKMARK_SET` (`SetView1`..`SetView4`).
    CameraBookmarkSet,
    /// `ActionCamera` `KIND_BOOKMARK_RECALL` (`View1`..`View4`).
    CameraBookmarkRecall,
    /// `ActionCamera` `KIND_RADAR_EVENT` (`CenterOnRadarEvent`).
    CameraRadarEvent,
    /// `ActionCamera` `KIND_FOLLOW` (`Follow`).
    CameraFollow,
    /// `ActionCamera` `KIND_SCROLL` (VERA's held camera keys).
    CameraScroll,
    /// `ActionRawOrder` row 16 / the deploy key's unload (`Unload`).
    Unload,
    /// `ActionTaunt` (`Taunt1`..`Taunt8`).
    Taunt,
    /// `ActionFireTacticalSw` (Phobos `FireTacticalSW1`..`FireTacticalSW10`).
    FireTacticalSw,
    /// `ActionAutoLoad` (VERA `AutoLoad`).
    AutoLoad,
    /// `ActionUiMode` `MODE_FORMATION_LINE` (VERA `FormationLine`).
    FormationLine,
    /// `ActionUiMode` `MODE_FORMATION_LOCK` (VERA `FormationLock`).
    FormationLock,
    /// `ActionUiMode` `MODE_FERRY` (VERA `Ferry`).
    Ferry,
    /// `ActionUiMode` `MODE_GUARD_ZONE` (VERA `GuardZone`).
    GuardZone,
    /// `ActionRawOrder` row 24 (`RotatePrimary`).
    RotatePrimary,
    /// `ActionDeleteMarked` (`Delete`).
    DeleteMarked,
}

impl SeatInterfaceAction {
    /// Whether the API implements this row now. `FireTacticalSw` presses the
    /// windowed client's superweapon sidebar, whose ordering, filters and
    /// expanded state are the phase 6 spatial work; the key is still this
    /// action (never presentation only) and the API refuses it
    /// `NOT_SUPPORTED`.
    pub const fn supported(self) -> bool {
        !matches!(self, Self::FireTacticalSw)
    }
}
