//! Actions checked at issue and the commands they become for the seat's
//! house (RFC 0002 section 8, "Checks", and section 9).
//!
//! An action is the engine's own command table row (RFC 0001 appendix 8.3)
//! plus the house actions: `Cheer`, `Resign` and `Diplomacy` (the Allies
//! box's `Command::Ally`, admitted by
//! [`vera20k_core::sim::house_diplomacy::alliance_change_allowed`]). Checking is the module
//! `order`/`client_send_order` check applied to a seat: the house is the
//! seat's, target and value kinds fit the row, every unit entry is the
//! seat's object, a named target is readable now
//! ([`client_reads::sees_object`], RFC 0002 section 6), and the row itself
//! is one this engine runs. What the receiver decides is not repeated here:
//! it runs at execution, as for the same click
//! (`EventClass::Execute @ 0x004C6CB0`'s port,
//! [`CommandRefusal`]).

use vera20k_core::headless_scenario::HeadlessScenario;
use vera20k_core::rules::ruleset::RuleSet;
use vera20k_core::sim::command::{Command, CommandEnvelope, CommandRefusal};
use vera20k_core::sim::ext_modules::client_reads::{self, ClientView};
use vera20k_core::sim::ext_modules::{check_client_order, client_cell_ref, house_ref, type_ref};
use vera20k_core::sim::house_diplomacy::{AlliesBoxSwitches, alliance_change_allowed, allies_box};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::seat_camera::SeatCamera;
use vera20k_core::sim::seat_control_groups::{
    GroupPressAction, SeatControlGroups, raw_group_for_slot,
};
use vera20k_core::sim::seat_ferry::FerryRoutes;
use vera20k_core::sim::seat_formation::FormationLocks;
use vera20k_core::sim::seat_guard_zone::{self, GuardMode, GuardZones};
use vera20k_core::sim::seat_input_modes::SeatInputModes;
use vera20k_core::sim::seat_order_modes::{self, SeatOrderModes};
use vera20k_core::sim::seat_pick::PickFrame;
use vera20k_core::sim::seat_planning::{self, PlanRefusal, PlanReservation, SeatPlanningMode};
use vera20k_core::sim::seat_radar::events::RadarEvents;
use vera20k_core::sim::seat_selection::{
    self, CategoryNavigation, CategoryNavigationKind, ObjectDirection, SeatSelection,
    SelectionMutation,
};
use vera20k_core::sim::seat_sidebar::{CameoId, CameoPress, SeatSidebar};
use vera20k_core::sim::seat_spatial::SpatialCameraSetup;
use vera20k_core::sim::seat_targeting::{self, SeatTargeting, SuperWeaponClick};
use vera20k_core::sim::world::Simulation;
use vera20k_wasm_ext::{NAME_SUPER_WEAPON, NAME_TECHNO_TYPE, Order, Status};

use super::beacons::{self, SeatBeacons};
use super::{Reader, click, ledger, seat_view};
use crate::proto;
use vera20k_core::sim::seat_beacons::{BeaconManager, BeaconTarget};

mod spatial;

/// An action admitted at issue: the commands it becomes for the seat's house.
#[derive(Debug, Clone)]
pub(crate) struct CheckedAction {
    /// The action as sent, echoed in every result and the executed list.
    pub action: proto::Action,
    /// The seat's objects the action named, as checked (the engine's
    /// `CheckedOrder::units`); empty for a house-wide action.
    pub units: Vec<u64>,
    /// The player commands the action becomes, in order.
    pub commands: Vec<Command>,
    /// An interface action that commits no command (a selection or control-
    /// group membership change, or object navigation with no candidate) seals
    /// without a refusal.
    pub no_commands_ok: bool,
    /// A command the seat's own interface commits beside the action: an
    /// OFFLINE `raw_affects_selection`'s `Select`. It reaches the frame, but
    /// the action's success accounting does not wait on it, so a refused
    /// order is never reported executed because its selection applied.
    pub selection_command: Option<Command>,
}

/// One seat's VERA automation (`docs/ferry.md`, `docs/guard-zone.md`): its
/// ferry routes and guard zones. Interface state whose orders the seat's
/// frames send for its house; never hashed or exchanged, carried by a quick
/// save with the seat's book.
#[derive(Debug, Default, Clone)]
pub(crate) struct SeatAutomation {
    pub ferry: FerryRoutes,
    pub guard_zones: GuardZones,
    /// Set while one action is checked when the armed Guard click took it:
    /// its commands are the zones' first look, not a manual order that ends
    /// them.
    pub zone_clicked: bool,
}

impl CheckedAction {
    /// The native command records the action consumes (`native_command_count`
    /// plus its interface Select).
    pub(crate) fn native_records(&self) -> usize {
        native_command_count(&self.commands) + usize::from(self.selection_command.is_some())
    }
}

/// What a failed check answers back, before the action id is attached.
type Failure = (proto::ActionResultCode, String);

/// Checks `actions` for `seat` (RFC 0002 section 8, "Checks") and returns
/// each one's commands, in order. A batch is admitted whole or not at all:
/// when one action fails, every result is returned in action order, the
/// failed action with its own code and the others `BatchRejected`; a batch
/// whose commands would exceed the frame's command list is refused whole
/// with `RateLimited` (section 8, "Limits").
#[cfg(test)]
pub(crate) fn check_actions(
    scenario: &HeadlessScenario,
    seat: u32,
    actions: &[proto::Action],
) -> Result<Vec<CheckedAction>, Vec<proto::ActionResult>> {
    check_actions_with_staged(scenario, seat, actions, 0)
}

/// Also account for earlier batches staged for this seat's next frame.
#[cfg(test)]
pub(crate) fn check_actions_with_staged(
    scenario: &HeadlessScenario,
    seat: u32,
    actions: &[proto::Action],
    staged_commands: usize,
) -> Result<Vec<CheckedAction>, Vec<proto::ActionResult>> {
    let mut selection = SeatSelection::default();
    let mut control_groups = SeatControlGroups::default();
    let mut order_modes = SeatOrderModes::default();
    let mut planning = SeatPlanningMode::default();
    check_actions_with_options(
        scenario,
        seat,
        actions,
        staged_commands,
        false,
        &mut selection,
        &mut control_groups,
        &mut order_modes,
        &mut planning,
        &PlanReservation::default(),
        &mut SeatSidebar::default(),
        &mut SeatCamera::default(),
    )
}

/// [`check_actions_with_staged`] with the seat's `raw_affects_selection`
/// option: the admitted units of the last raw order become the seat's
/// selection through `Command::Select`.
#[cfg(test)]
pub(crate) fn check_actions_with_options(
    scenario: &HeadlessScenario,
    seat: u32,
    actions: &[proto::Action],
    staged_commands: usize,
    raw_affects_selection: bool,
    selection: &mut SeatSelection,
    control_groups: &mut SeatControlGroups,
    order_modes: &mut SeatOrderModes,
    planning: &mut SeatPlanningMode,
    plan_reservation: &PlanReservation,
    sidebar: &mut SeatSidebar,
    camera: &mut SeatCamera,
) -> Result<Vec<CheckedAction>, Vec<proto::ActionResult>> {
    let mut input_modes = SeatInputModes::default();
    let mut formation_locks = FormationLocks::default();
    let mut radar = RadarEvents::default();
    check_actions_with_interface(
        scenario,
        seat,
        actions,
        staged_commands,
        &[],
        raw_affects_selection,
        selection,
        control_groups,
        order_modes,
        planning,
        plan_reservation,
        sidebar,
        &mut SeatTargeting::default(),
        &mut SeatBeacons::default(),
        camera,
        &mut input_modes,
        &mut formation_locks,
        &mut SeatAutomation::default(),
        &mut radar,
        SpatialCameraSetup::stock(),
        None,
        false,
    )
}

/// The batch check with the seat's remaining interface state: armed input
/// modes (RFC 0002 section 10 `ActionUI`), formation locks, the radar
/// review ring its `CenterOnRadarEvent` camera kind walks, and the spatial
/// grid its screen actions name points in (section 11).
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_actions_with_interface(
    scenario: &HeadlessScenario,
    seat: u32,
    actions: &[proto::Action],
    staged_commands: usize,
    staged_paid: &[Command],
    raw_affects_selection: bool,
    selection: &mut SeatSelection,
    control_groups: &mut SeatControlGroups,
    order_modes: &mut SeatOrderModes,
    planning: &mut SeatPlanningMode,
    plan_reservation: &PlanReservation,
    sidebar: &mut SeatSidebar,
    targeting: &mut SeatTargeting,
    beacons: &mut SeatBeacons,
    camera: &mut SeatCamera,
    input_modes: &mut SeatInputModes,
    formation_locks: &mut FormationLocks,
    automation: &mut SeatAutomation,
    radar: &mut RadarEvents,
    spatial: SpatialCameraSetup,
    seat_radar: Option<&vera20k_core::sim::seat_radar::seat::SeatRadar>,
    minimap_beacons: bool,
) -> Result<Vec<CheckedAction>, Vec<proto::ActionResult>> {
    // An empty batch is the no-op (RFC 0002 section 8).
    if actions.is_empty() {
        return Ok(Vec::new());
    }
    let view = seat_view(scenario, Reader::Seat(seat));
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let Some(house) = sim.houses().order().get(seat as usize).copied() else {
        return Err(actions
            .iter()
            .map(|action| {
                result(
                    action.action_id,
                    proto::ActionResultCode::ActionResultNotParticipant,
                    "the seat names no house in this match",
                )
            })
            .collect());
    };
    let context = Context {
        view,
        sim,
        rules,
        seat,
        house,
        bounds: scenario.runtime.view().playfield_authority().0,
        spatial,
        paid: &[],
        seat_radar,
        minimap_beacons,
    };
    let mut paid = staged_paid.to_vec();
    // Checking never mutates the seat's selection: a refused or rate-limited
    // batch leaves it exactly as it was. Only a fully admitted batch commits
    // the draft.
    let mut draft = selection.clone();
    let mut draft_groups = control_groups.clone();
    let mut draft_modes = *order_modes;
    let mut draft_planning = planning.clone();
    let mut draft_reservation = plan_reservation.clone();
    let mut draft_sidebar = sidebar.clone();
    let mut draft_targeting = targeting.clone();
    let mut draft_beacons = beacons.clone();
    let mut draft_camera = camera.clone();
    let mut draft_input_modes = *input_modes;
    let mut draft_locks = formation_locks.clone();
    let mut draft_automation = automation.clone();
    let mut draft_radar = radar.clone();
    let mut outcomes: Vec<Result<CheckedAction, proto::ActionResult>> =
        Vec::with_capacity(actions.len());
    // RFC 0002 section 8, "Selection": with `raw_affects_selection`, the
    // admitted units of the last raw order become the seat's selection, as if
    // boxed. Apply it where that order sits in the batch, so a later selection
    // action overrides it in both the seat store and the command list (the
    // windowed client's own order of effects).
    let raw_affects_at = raw_affects_selection
        .then(|| {
            actions.iter().rposition(|action| {
                action.action.as_ref().is_some_and(|kind| {
                    matches!(
                        kind,
                        proto::action::Action::Order(order)
                            if !order.unit_tags.is_empty()
                    )
                })
            })
        })
        .flatten();
    for (index, action) in actions.iter().enumerate() {
        // RFC 0002 section 11: a spatial action names the camera revision it
        // was aimed with. The draft camera already carries this batch's
        // earlier moves, so a point aimed before one of them is stale too.
        let stale = action.action.as_ref().is_some_and(spatial::is_spatial)
            && !draft_camera.admits_revision(action.camera_revision);
        let mut checked = if stale {
            Err(result(
                action.action_id,
                proto::ActionResultCode::ActionResultStaleCamera,
                format!(
                    "the action was aimed at camera revision {}; the seat's camera is at {}",
                    action.camera_revision,
                    draft_camera.revision()
                ),
            ))
        } else {
            check_action(
                &Context {
                    paid: &paid,
                    ..context
                },
                action,
                &mut draft,
                &mut draft_groups,
                &mut draft_modes,
                &mut draft_planning,
                &mut draft_reservation,
                &mut draft_sidebar,
                &mut draft_targeting,
                &mut draft_beacons,
                &mut draft_camera,
                &mut draft_input_modes,
                &mut draft_locks,
                &mut draft_automation,
                &mut draft_radar,
            )
            .map_err(|(code, details)| result(action.action_id, code, details))
        };
        if raw_affects_at == Some(index)
            && let Ok(checked) = &mut checked
            && !checked.units.is_empty()
        {
            let units = checked.units.clone();
            draft.replace_for(
                scenario.sim(),
                house,
                &click::control(scenario.sim(), seat, house)
                    .expect("the seat has a control projection"),
                units.iter().copied(),
            );
            // As boxed: the replacing Select runs Unselect_All first.
            draft.note_unselected_all(true);
            // OFFLINE it is the client's own selection, so it sends the
            // client's `Command::Select`; a LOCKSTEP seat's selection is
            // per-seat state. A later selection action's own Select follows.
            // It rides beside the order: the ledger counts the order's own
            // commands, never this selection, as its success.
            if !sim.session().execution_topology().is_lockstep() {
                checked.selection_command = Some(Command::Select {
                    entity_ids: units,
                    additive: false,
                });
            }
        }
        // Unselect_All's tail clears every beacon's selection (`0x0048DCB8`),
        // after every selection change the action made, raw_affects' too.
        if draft.take_unselected_all() {
            draft_beacons.store.clear_selection();
        }
        if let Ok(checked) = &checked {
            // VERA's Stop key ends the stopped transports' ferry routes
            // (`app::input::ferry::stop_selected`) where it is pressed: a
            // later drop click in the batch gives a new one.
            let stopped: Vec<u64> = checked
                .commands
                .iter()
                .filter_map(|command| match command {
                    Command::Stop { entity_id } => Some(*entity_id),
                    _ => None,
                })
                .collect();
            draft_automation.ferry.end_for(&stopped);
            // VERA's guard zone: a manual order ends the zones of the units
            // and buildings it names, at its place in the batch, and drops
            // the armed click (`guard_zone::cancel_for_commands`); the zone
            // click's own first look is no manual order.
            if !std::mem::take(&mut draft_automation.zone_clicked)
                && draft_automation
                    .guard_zones
                    .cancel_for_commands(&checked.commands)
            {
                draft_input_modes.set_guard_zone(false);
            }
            paid.extend(
                checked
                    .commands
                    .iter()
                    .filter(|command| ledger::is_paid_super_weapon_command(command))
                    .cloned(),
            );
        }
        outcomes.push(checked);
    }
    if outcomes.iter().any(Result::is_err) {
        return Err(outcomes
            .into_iter()
            .map(|outcome| match outcome {
                Ok(checked) => result(
                    checked.action.action_id,
                    proto::ActionResultCode::ActionResultBatchRejected,
                    "another action in this batch was refused",
                ),
                Err(failure) => failure,
            })
            .collect());
    }
    // RFC 0002 section 8, "Limits": the batch must fit the frame's command
    // list whole; it is never split.
    let native: usize = outcomes
        .iter()
        .filter_map(|outcome| outcome.as_ref().ok())
        .map(|checked| checked.native_records())
        .sum();
    if native > frame_command_capacity(sim).saturating_sub(staged_commands) {
        return Err(outcomes
            .into_iter()
            .map(|outcome| match outcome {
                Ok(checked) => result(
                    checked.action.action_id,
                    proto::ActionResultCode::ActionResultRateLimited,
                    "the batch does not fit the frame's command capacity",
                ),
                Err(failure) => failure,
            })
            .collect());
    }
    *selection = draft;
    *control_groups = draft_groups;
    *order_modes = draft_modes;
    *planning = draft_planning;
    *sidebar = draft_sidebar;
    *targeting = draft_targeting;
    *beacons = draft_beacons;
    *camera = draft_camera;
    *input_modes = draft_input_modes;
    *formation_locks = draft_locks;
    *radar = draft_radar;
    *automation = draft_automation;
    Ok(outcomes.drain(..).filter_map(Result::ok).collect())
}

/// The receiver's refusal as the protocol's result (RFC 0002 section 9, as
/// RFC 0001 appendix 8.3 enum 26 names it).
pub(crate) fn refusal_code(refusal: CommandRefusal) -> proto::ActionResultCode {
    use proto::ActionResultCode as Code;
    match refusal {
        CommandRefusal::Other => Code::ActionResultOther,
        CommandRefusal::Gone => Code::ActionResultGone,
        CommandRefusal::IllegalTarget => Code::ActionResultIllegalTarget,
        CommandRefusal::Prerequisite => Code::ActionResultPrerequisite,
        CommandRefusal::QueueFull => Code::ActionResultQueueFull,
        CommandRefusal::CannotPlace => Code::ActionResultCannotPlace,
        CommandRefusal::NotReady => Code::ActionResultNotReady,
        CommandRefusal::Vetoed => Code::ActionResultVetoed,
    }
}

/// The single object a command is for, when it names one: the actor of a
/// unit order, an engineer, a transport, or the one producer a rally order
/// names. `None` for a house-wide command.
pub(crate) fn command_unit(command: &Command) -> Option<u64> {
    match command {
        Command::Move { entity_id, .. }
        | Command::MoveToObject { entity_id, .. }
        | Command::Stop { entity_id }
        | Command::AttackMove { entity_id, .. }
        | Command::Guard { entity_id, .. }
        | Command::DeployMcv { entity_id }
        | Command::UndeployBuilding { entity_id }
        | Command::SellBuilding { entity_id }
        | Command::ToggleRepair { entity_id }
        | Command::ToggleInfantryDeploy { entity_id }
        | Command::Scatter { entity_id }
        | Command::TogglePrimaryFactory { entity_id }
        | Command::SetBuildingOnLine { entity_id, .. }
        | Command::ArchiveObject { entity_id, .. }
        | Command::MegaMission { entity_id, .. } => Some(*entity_id),
        // A planned record names its actor in the record header; the
        // formation spread rewrites its destination payload per member, so
        // the ledger must match it by this actor, not by payload equality.
        Command::PlanningRecord { record } | Command::SynchronizedRecord { record } => {
            vera20k_core::sim::world::planning_record_actor(record)
        }
        Command::Attack { attacker_id, .. }
        | Command::ForceAttackCell { attacker_id, .. }
        | Command::PlantC4 { attacker_id, .. } => Some(*attacker_id),
        Command::EjectBunker { bunker_id } => Some(*bunker_id),
        Command::UnloadPassengers { transport_id } => Some(*transport_id),
        Command::CaptureBuilding { engineer_id, .. } => Some(*engineer_id),
        Command::SetRally { producer_ids, .. } => match producer_ids.as_slice() {
            [producer] => Some(*producer),
            _ => None,
        },
        _ => None,
    }
}

/// The one check for an action: the house actions, then the command table.
#[derive(Clone, Copy)]
struct Context<'a> {
    view: ClientView<'a>,
    sim: &'a Simulation,
    rules: &'a RuleSet,
    seat: u32,
    house: InternedId,
    /// The map's LocalSize scroll bounds, for camera moves.
    bounds: Option<vera20k_core::map::playfield::PlayfieldBounds>,
    /// The seat's spatial grid (RFC 0002 section 11): where a screen or
    /// minimap point of a spatial action lies.
    spatial: SpatialCameraSetup,
    /// The seat's paid two-click Super commands the game has not queued yet:
    /// its ledger's, then this batch's earlier actions', in issue order. A
    /// source click allocates its ticket sequence past them.
    paid: &'a [Command],
    /// The seat's radar (RFC 0002 section 11, phase 6), whose dot tracker
    /// picks a minimap click's object; none in a check without one.
    seat_radar: Option<&'a vera20k_core::sim::seat_radar::seat::SeatRadar>,
    /// `InterfaceOptions.minimap_beacons`.
    minimap_beacons: bool,
}

fn check_action(
    context: &Context<'_>,
    action: &proto::Action,
    selection: &mut SeatSelection,
    control_groups: &mut SeatControlGroups,
    order_modes: &mut SeatOrderModes,
    planning: &mut SeatPlanningMode,
    plan_reservation: &mut PlanReservation,
    sidebar: &mut SeatSidebar,
    targeting: &mut SeatTargeting,
    beacons: &mut SeatBeacons,
    camera: &mut SeatCamera,
    input_modes: &mut SeatInputModes,
    formation_locks: &mut FormationLocks,
    automation: &mut SeatAutomation,
    radar: &mut RadarEvents,
) -> Result<CheckedAction, Failure> {
    let Some(kind) = action.action.as_ref() else {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the action carries no action",
        ));
    };
    match kind {
        // Event2D `House50C8C0`: the command House cheers, as the player's
        // cheer key sends it.
        proto::action::Action::Cheer(_) => Ok(CheckedAction {
            action: action.clone(),
            units: Vec::new(),
            commands: vec![Command::Cheer],
            no_commands_ok: false,
            selection_command: None,
        }),
        // EVENT_DESTRUCT for the command House: the seat's house leaves as
        // a player who aborts (`0x0048CA34`).
        proto::action::Action::Resign(_) => Ok(CheckedAction {
            action: action.clone(),
            units: Vec::new(),
            commands: vec![Command::Destruct],
            no_commands_ok: false,
            selection_command: None,
        }),
        proto::action::Action::Diplomacy(diplomacy) => check_diplomacy(context, action, diplomacy),
        proto::action::Action::Smart(smart) => {
            check_smart(
                context,
                action,
                smart,
                planning.active(),
                plan_reservation,
                formation_locks,
            )
        }
        proto::action::Action::Order(order) => check_raw_order(context, action, order),
        proto::action::Action::Selection(choice) => check_selection(
            context,
            action,
            choice,
            selection,
            control_groups,
            order_modes,
            targeting,
            planning.active(),
            camera,
        ),
        proto::action::Action::Plan(plan) => check_plan(context, action, plan, plan_reservation),
        proto::action::Action::Mode(mode) => check_toggle_mode(
            context,
            action,
            mode,
            selection,
            order_modes,
            planning,
            targeting,
            &beacons.store,
        ),
        proto::action::Action::SidebarTab(tab) => check_sidebar_tab(context, action, tab, sidebar),
        proto::action::Action::SidebarScroll(scroll) => {
            check_sidebar_scroll(context, action, scroll, sidebar)
        }
        proto::action::Action::CameoClick(click) => check_cameo_click(
            context,
            action,
            click,
            sidebar,
            targeting,
            order_modes,
            selection,
        ),
        proto::action::Action::CameraMove(move_) => {
            check_camera_move(context, action, move_, camera)
        }
        proto::action::Action::SelectPoint(select) => spatial::check_select_point(
            context, action, select, selection, camera, planning, beacons,
        ),
        proto::action::Action::SelectRect(rect) => {
            spatial::check_select_rect(context, action, rect, selection, camera, planning)
        }
        proto::action::Action::SpatialOrder(order) => spatial::check_spatial_order(
            context,
            action,
            order,
            spatial::OrderInterface {
                selection,
                camera,
                order_modes,
                sidebar,
                targeting,
                beacons,
                input_modes,
                planning,
                plan_reservation,
                formation_locks,
                automation,
            },
        ),
        proto::action::Action::FormationLine(line) => spatial::check_formation_line(
            context,
            action,
            line,
            spatial::OrderInterface {
                selection,
                camera,
                order_modes,
                sidebar,
                targeting,
                beacons,
                input_modes,
                planning,
                plan_reservation,
                formation_locks,
                automation,
            },
        ),
        proto::action::Action::UnitCommand(command) => {
            spatial::check_unit_command(context, action, command, selection, camera)
        }
        proto::action::Action::PlaceBuilding(place) if place.on_minimap => {
            spatial::check_place_building_on_minimap(
                context,
                action,
                place.point.as_ref(),
                spatial::OrderInterface {
                    selection,
                    camera,
                    order_modes,
                    sidebar,
                    targeting,
                    beacons,
                    input_modes,
                    planning,
                    plan_reservation,
                    formation_locks,
                    automation,
                },
            )
        }
        proto::action::Action::SuperWeaponTarget(target) if target.on_minimap => {
            spatial::check_super_weapon_target_on_minimap(
                context,
                action,
                target.point.as_ref(),
                spatial::OrderInterface {
                    selection,
                    camera,
                    order_modes,
                    sidebar,
                    targeting,
                    beacons,
                    input_modes,
                    planning,
                    plan_reservation,
                    formation_locks,
                    automation,
                },
            )
        }
        proto::action::Action::PlaceBuilding(place) => spatial::check_place_building(
            context,
            action,
            place.point.as_ref(),
            camera,
            targeting,
            sidebar,
        ),
        proto::action::Action::SuperWeaponTarget(target) => spatial::check_super_weapon_target(
            context,
            action,
            target.point.as_ref(),
            camera,
            selection,
            targeting,
        ),
        proto::action::Action::RightClick(_) => check_right_click(
            context,
            action,
            selection,
            order_modes,
            input_modes,
            targeting,
        ),
        proto::action::Action::Camera(camera_action) => {
            check_camera_action(context, action, camera_action, selection, camera, radar)
        }
        proto::action::Action::UiMode(mode) => check_ui_mode(
            context,
            action,
            mode,
            selection,
            input_modes,
            formation_locks,
        ),
        proto::action::Action::DeleteMarked(_) => {
            check_delete_marked(context, action, planning, beacons)
        }
        proto::action::Action::FireTacticalSw(press) => {
            check_fire_tactical_sw(context, action, press, sidebar)
        }
        proto::action::Action::AutoLoad(_) => check_auto_load(context, action, selection),
        // The session delivers chat and taunts itself, before this check:
        // they are network messages, never commands (RFC 0002 section 19).
        proto::action::Action::Chat(_) => Err(failure(
            proto::ActionResultCode::ActionResultNotSupported,
            "chat is delivered by the session, not checked as a command",
        )),
        proto::action::Action::Taunt(_) => Err(failure(
            proto::ActionResultCode::ActionResultNotSupported,
            "a taunt is delivered by the session, not checked as a command",
        )),
    }
}

/// `ActionCameraMove` (RFC 0002 sections 9, 10 and 11): move the seat's
/// camera to the named absolute lepton coordinate and clamp it to the map's
/// scroll bounds, or to a spatial point (the radar's camera click, or a
/// screen point). The seat's camera is interface state: no command, no
/// frame, no replay, no hash. An off-map point is clamped exactly as the
/// client's centring is, not refused.
fn check_camera_move(
    context: &Context<'_>,
    action: &proto::Action,
    move_: &proto::ActionCameraMove,
    camera: &mut SeatCamera,
) -> Result<CheckedAction, Failure> {
    use proto::action_camera_move::Target;
    match move_.target.as_ref() {
        None => {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the camera move names no target",
            ));
        }
        // The map's LocalSize is absent only before a scenario publishes it;
        // a live match has it. Without it the move is still committed
        // unclamped, as the client's renderer fixtures are.
        Some(Target::Center(center)) => {
            camera.focus_on_lepton_clamped([center.x, center.y, center.z], context.bounds);
        }
        Some(Target::MinimapPoint(point)) => {
            spatial::move_camera_to_minimap_point(context, point, camera)?;
        }
        Some(Target::ScreenPoint(point)) => {
            spatial::move_camera_to_screen_point(context, point, camera)?;
        }
    }
    Ok(CheckedAction {
        action: action.clone(),
        units: Vec::new(),
        commands: Vec::new(),
        no_commands_ok: true,
        selection_command: None,
    })
}

/// `ActionCamera` (RFC 0002 section 10, `ActionUI`: Camera): the keyboard
/// camera keys through the seat's own camera owner. Interface state only: no
/// command, no frame, no replay, no hash; a key that finds nothing (no base,
/// no selection, no bookmark, no radar event) changes nothing and still
/// succeeds, exactly as the key does.
fn check_camera_action(
    context: &Context<'_>,
    action: &proto::Action,
    camera_action: &proto::ActionCamera,
    selection: &SeatSelection,
    camera: &mut SeatCamera,
    radar: &mut RadarEvents,
) -> Result<CheckedAction, Failure> {
    use proto::action_camera::Kind;
    let sim = context.sim;
    let kind = Kind::try_from(camera_action.kind).map_err(|_| {
        failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the camera action names no kind",
        )
    })?;
    let Some(control) = click::control(sim, context.seat, context.house) else {
        return Err(failure(
            proto::ActionResultCode::ActionResultNotParticipant,
            "the seat has no control projection",
        ));
    };
    let members = selection.members(sim, context.house, &control);
    match kind {
        Kind::Unspecified => {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the camera action names no kind",
            ));
        }
        Kind::CenterBase => {
            camera.home(sim, context.rules, context.house, context.bounds);
        }
        Kind::CenterView => {
            camera.focus_on_selection_clamped(sim, &members, context.bounds);
        }
        Kind::BookmarkSet => {
            let slot = camera_action.slot as usize;
            if slot >= 4 {
                return Err(failure(
                    proto::ActionResultCode::ActionResultInvalidArgument,
                    "View1..4 slot must be 0..3",
                ));
            }
            if let Some(cell) = camera.centre_cell(sim) {
                camera.set_bookmark(slot, cell);
            }
        }
        Kind::BookmarkRecall => {
            let slot = camera_action.slot as usize;
            if slot >= 4 {
                return Err(failure(
                    proto::ActionResultCode::ActionResultInvalidArgument,
                    "View1..4 slot must be 0..3",
                ));
            }
            camera.recall_bookmark(sim, context.bounds, slot);
        }
        Kind::RadarEvent => {
            if let Some((rx, ry)) = radar.cycle_cell(std::time::Instant::now()) {
                let z = sim
                    .resolved_terrain()
                    .and_then(|terrain| terrain.cell(rx, ry))
                    .map_or(0, |cell| cell.level);
                camera.focus_on_cell_clamped(rx, ry, z, context.bounds);
            }
        }
        Kind::Follow => camera.toggle_follow(sim, &members),
        Kind::Scroll => camera.scroll(
            camera_action.dx as f32,
            camera_action.dy as f32,
            context.bounds,
        ),
    }
    Ok(CheckedAction {
        action: action.clone(),
        units: Vec::new(),
        commands: Vec::new(),
        no_commands_ok: true,
        selection_command: None,
    })
}

/// `ActionUiMode` (RFC 0002 section 10, `ActionUI`): the Formation Line,
/// Formation Lock, Ferry and Guard Zone keys. Interface state only; the
/// tactical point each arming completes is the phase 6 spatial action.
fn check_ui_mode(
    context: &Context<'_>,
    action: &proto::Action,
    mode: &proto::ActionUiMode,
    selection: &SeatSelection,
    input_modes: &mut SeatInputModes,
    formation_locks: &mut FormationLocks,
) -> Result<CheckedAction, Failure> {
    use proto::action_ui_mode::Mode;
    let sim = context.sim;
    let kind = Mode::try_from(mode.mode).map_err(|_| {
        failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the mode action names no mode",
        )
    })?;
    match kind {
        Mode::Unspecified => {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the mode action names no mode",
            ));
        }
        Mode::FormationLine => input_modes.set_formation_line(mode.on),
        // `ferry::via_key_edge`: the Planning Mode key held while the Ferry
        // click is armed; it marks clicks only while the click is armed.
        Mode::FerryWaypoint => {
            input_modes.set_ferry_waypoint(mode.on);
        }
        Mode::Ferry => {
            // `ferry::hotkey_pressed`: arming disarms the Guard Zone, and the
            // key arms only when the selection holds a transport.
            let Some(control) = click::control(sim, context.seat, context.house) else {
                return Err(failure(
                    proto::ActionResultCode::ActionResultNotParticipant,
                    "the seat has no control projection",
                ));
            };
            let members = selection.members(sim, context.house, &control);
            if mode.on {
                input_modes.set_guard_zone(false);
                let eligible = members.iter().any(|&id| {
                    vera20k_core::sim::seat_input_modes::ferry_candidate(
                        sim,
                        &control,
                        context.rules,
                        id,
                        context.house,
                    )
                });
                input_modes.set_ferry(eligible);
            } else {
                input_modes.set_ferry(false);
            }
        }
        Mode::GuardZone => {
            // `guard_zone::hotkey_pressed`: arming disarms the Ferry, and the
            // key arms only when the selection holds an armed, orderable unit.
            let Some(control) = click::control(sim, context.seat, context.house) else {
                return Err(failure(
                    proto::ActionResultCode::ActionResultNotParticipant,
                    "the seat has no control projection",
                ));
            };
            let members = selection.members(sim, context.house, &control);
            if mode.on {
                input_modes.set_ferry(false);
                let eligible = members.iter().any(|&id| {
                    seat_guard_zone::candidate(sim, &control, context.rules, id, context.house)
                        .is_some_and(|candidate| candidate.matches(GuardMode::Guard))
                });
                input_modes.set_guard_zone(eligible);
            } else {
                input_modes.set_guard_zone(false);
            }
        }
        Mode::GuardSupport => {
            // `guard_zone::try_support_hotkey_pressed`: the Guard key arms the
            // Support click when no selected object takes retail AreaGuard
            // and a selected building is a support building; arming disarms
            // the Ferry. Otherwise the key is retail Guard, the `order` row.
            let Some(control) = click::control(sim, context.seat, context.house) else {
                return Err(failure(
                    proto::ActionResultCode::ActionResultNotParticipant,
                    "the seat has no control projection",
                ));
            };
            let members = selection.members(sim, context.house, &control);
            if mode.on {
                if seat_guard_zone::support_key_arms(
                    sim,
                    &control,
                    context.rules,
                    context.house,
                    &members,
                ) {
                    input_modes.set_ferry(false);
                    input_modes.set_guard_support();
                }
            } else if input_modes.guard_mode() == Some(GuardMode::Support) {
                input_modes.set_guard_zone(false);
            }
        }
        Mode::FormationLock => {
            let Some(control) = click::control(sim, context.seat, context.house) else {
                return Err(failure(
                    proto::ActionResultCode::ActionResultNotParticipant,
                    "the seat has no control projection",
                ));
            };
            let members = selection.members(sim, context.house, &control);
            if mode.on {
                // The client's key: lock, or unlock when the selection is one
                // locked formation already; fewer than two units do nothing.
                let _ = vera20k_core::sim::seat_formation::toggle_formation_lock(
                    sim,
                    &control,
                    &members,
                    formation_locks,
                    context.rules.ares(),
                );
            } else {
                vera20k_core::sim::seat_formation::unlock_formation(
                    sim,
                    &control,
                    &members,
                    formation_locks,
                    context.rules.ares(),
                );
            }
        }
    }
    Ok(CheckedAction {
        action: action.clone(),
        units: Vec::new(),
        commands: Vec::new(),
        no_commands_ok: true,
        selection_command: None,
    })
}

/// `ActionDeleteMarked` (`DeleteCommand731A10`): the retained Planning Mode
/// highlight's node, else the seat's selected beacon (`DeleteBeacon(-1, -1)`
/// at `0x00731A24`): its own beacon is removed and the record sent to the
/// other seats, another house's is hidden from this seat only. A key with
/// nothing to delete does nothing.
fn check_delete_marked(
    context: &Context<'_>,
    action: &proto::Action,
    planning: &mut SeatPlanningMode,
    beacons: &mut SeatBeacons,
) -> Result<CheckedAction, Failure> {
    let sim = context.sim;
    let mut commands = Vec::new();
    if let Some(node) = planning.highlighted_node()
        && sim.planning_node_exists(node)
        && let Some(record) = sim.encode_plan_node_delete_record_for_node(context.house, node)
    {
        commands.push(Command::SynchronizedRecord { record });
    } else if let Some(record) = beacons.store.delete_beacon(
        BeaconTarget::Selected,
        sim.houses().index_of(context.house),
        beacons::network(sim),
    ) {
        beacons.outbox.push(record);
    }
    Ok(CheckedAction {
        action: action.clone(),
        units: Vec::new(),
        no_commands_ok: true,
        commands,
        selection_command: None,
    })
}

/// `ActionFireTacticalSw` (Phobos `FireTacticalSW1..10`): the key presses a
/// row of Phobos' superweapon sidebar. That sidebar, its keys and its
/// toggle are unported Phobos code (`cfg(feature = "phobos")`, which no build
/// compiles: docs/phobos.md), so no VERA build has the key and the action is
/// refused rather than guessed from the Defense strip.
fn check_fire_tactical_sw(
    context: &Context<'_>,
    action: &proto::Action,
    press: &proto::ActionFireTacticalSw,
    sidebar: &mut SeatSidebar,
) -> Result<CheckedAction, Failure> {
    let _ = (context, action, press, sidebar);
    Err(failure(
        proto::ActionResultCode::ActionResultNotSupported,
        "FireTacticalSW presses Phobos' superweapon sidebar, which no VERA build has yet",
    ))
}

/// `ActionAutoLoad` (VERA Ctrl+D): the smart command's orders from the
/// windowed key's own core owner. Single-player input policy only, as the
/// client's key is.
fn check_auto_load(
    context: &Context<'_>,
    action: &proto::Action,
    selection: &SeatSelection,
) -> Result<CheckedAction, Failure> {
    let sim = context.sim;
    if sim.session().execution_topology().is_lockstep() {
        return Err(failure(
            proto::ActionResultCode::ActionResultNotSupported,
            "AutoLoad is a single-player input policy",
        ));
    }
    let control = click::control(sim, context.seat, context.house).ok_or_else(|| {
        failure(
            proto::ActionResultCode::ActionResultNotParticipant,
            "the seat has no control projection",
        )
    })?;
    let selected = selection.members(sim, context.house, &control);
    // The candidate search reads through the seat's own boundary: a target
    // the seat cannot see is never auto-targeted (anti-maphack). The
    // windowed client keeps its native single-player search.
    let commands = vera20k_core::sim::seat_smart_command::selection_orders_visible(
        sim,
        context.rules,
        &control,
        &selected,
        &|id| {
            // Current sight, not a remembered snapshot: a target under fog is
            // not clickable and must not be auto-targeted.
            sim.object_coords_cell(id).is_some_and(|(x, y)| {
                vera20k_core::sim::ext_modules::client_reads::cell_in_sight(
                    &context.view,
                    x,
                    y,
                )
            })
        },
    );
    Ok(CheckedAction {
        action: action.clone(),
        units: selected,
        no_commands_ok: true,
        commands,
        selection_command: None,
    })
}

/// Resolve the same seat-facing click as the client, after enforcing the
/// API's selection ownership and target visibility boundary.
fn check_smart(
    context: &Context<'_>,
    action: &proto::Action,
    smart: &proto::ActionSmart,
    planning_active: bool,
    plan_reservation: &mut PlanReservation,
    formation_locks: &FormationLocks,
) -> Result<CheckedAction, Failure> {
    use super::click;
    use vera20k_core::sim::seat_click::{self, ClickMode, ClickModifiers, ClickTarget};
    use vera20k_core::sim::seat_cursor;
    use vera20k_core::sim::seat_cursor::OrderMode;

    let selected = click::selection(context.sim, context.house, &smart.unit_tags)
        .map_err(|reason| failure(proto::ActionResultCode::ActionResultInvalidArgument, reason))?;
    let (tag, cell) = match smart.target.as_ref() {
        Some(proto::action_smart::Target::Cell(cell)) => (None, Some(cell)),
        Some(proto::action_smart::Target::UnitTag(tag)) => {
            (Some(*tag), smart.fallback_cell.as_ref())
        }
        None => {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the click carries no target",
            ));
        }
    };
    let target = click::target(context.sim, &context.view, tag, cell)
        .map_err(|reason| failure(proto::ActionResultCode::ActionResultInvalidTarget, reason))?;
    let target = match target {
        click::Target::Cell { cell, in_sight } => ClickTarget {
            cell,
            object: None,
            cell_visible: in_sight,
        },
        click::Target::Object(id) => {
            let cell = context.sim.object_coords_cell(id).ok_or_else(|| {
                failure(
                    proto::ActionResultCode::ActionResultInvalidTarget,
                    "target is not readable",
                )
            })?;
            let cell_visible = client_reads::cell_in_sight(&context.view, cell.0, cell.1);
            ClickTarget {
                cell,
                object: cell_visible
                    .then(|| seat_cursor::hover_object_by_id(context.sim, id, context.house))
                    .flatten(),
                cell_visible,
            }
        }
    };
    let control = click::control(context.sim, context.seat, context.house).ok_or_else(|| {
        failure(
            proto::ActionResultCode::ActionResultNotParticipant,
            "the seat has no control projection",
        )
    })?;
    let keys = smart.modifiers.as_ref();
    let modifiers = ClickModifiers {
        ctrl: keys.is_some_and(|keys| keys.ctrl),
        shift: keys.is_some_and(|keys| keys.shift),
        alt: keys.is_some_and(|keys| keys.alt),
    };
    // The seat's tactical click path carries its formation locks for the
    // ordinary ground move too: `resolve_mobile_click` maps a locked
    // selection to `locked_move_cells`, and the stock group destination
    // otherwise. Planning Mode keeps its own click policy.
    let mode = ClickMode::Tactical {
        owner: context.house,
        order_mode: OrderMode::Move,
        planning: planning_active,
        formation_locks,
        select_friendly_clicks: !planning_active,
        full_visibility: false,
    };
    let resolution = seat_click::resolve_click(
        context.sim,
        context.rules,
        &control,
        &selected,
        target,
        modifiers,
        mode,
    );
    dispatch_click(
        context,
        action,
        selected,
        resolution,
        planning_active,
        plan_reservation,
    )
}

/// The commands a resolved click dispatches, as the windowed client's
/// `finish_order` queues them: the ordinary commands, or in Planning Mode the
/// planned-order producer's records after the selection-wide admission and
/// the path bound.
fn dispatch_click(
    context: &Context<'_>,
    action: &proto::Action,
    selected: Vec<u64>,
    resolution: vera20k_core::sim::seat_click::ClickResolution,
    planning_active: bool,
    plan_reservation: &mut PlanReservation,
) -> Result<CheckedAction, Failure> {
    use vera20k_core::sim::seat_planning::{PlanningOrder, plan_order};
    if !planning_active {
        return Ok(CheckedAction {
            action: action.clone(),
            units: selected,
            commands: resolution.commands,
            no_commands_ok: false,
            selection_command: None,
        });
    }
    // Planning Mode routes the click to the planned-order producer, as the
    // windowed client's `queue_orders` does: the selection-wide admission and
    // the press refusal, then one planned record per resolved per-unit order.
    if resolution.commands.is_empty() {
        return Ok(CheckedAction {
            action: action.clone(),
            units: selected,
            commands: Vec::new(),
            no_commands_ok: true,
            selection_command: None,
        });
    }
    seat_planning::admit_plan_selection_reserved(
        context.sim,
        context.house,
        &selected,
        plan_reservation,
    )
    .map_err(|refusal| plan_refusal(refusal))?;
    if let Some(refusal) = context.sim.planning_selection_refusal(&selected) {
        return Err(planning_press_failure(refusal));
    }
    // The client's own per-order split: direct issues stay ordinary commands,
    // unencodable orders are consumed (skipped), never refused.
    let mut commands = Vec::with_capacity(resolution.commands.len());
    let mut planned = Vec::new();
    for command in resolution.commands {
        match plan_order(
            context.sim,
            CommandEnvelope::new(context.house, 0, command),
            resolution.planning_cell,
        ) {
            PlanningOrder::Direct(order) => commands.push(order.payload),
            PlanningOrder::Planned(record) => planned.push(record),
            PlanningOrder::Skipped => {}
        }
    }
    // The records this click will add count against the path bound by the
    // progress each makes on its own actors' paths, with the batch's and the
    // ledger's reservations.
    let mut trial = plan_reservation.clone();
    trial.extend(
        context.sim,
        context.house,
        planned
            .iter()
            .cloned()
            .map(|record| Command::PlanningRecord { record }),
    );
    seat_planning::admit_plan_node_bound(context.sim, &selected, &trial)
        .map_err(|refusal| plan_refusal(refusal))?;
    *plan_reservation = trial;
    for record in planned {
        commands.push(Command::PlanningRecord { record });
    }
    let no_commands_ok = commands.is_empty();
    Ok(CheckedAction {
        action: action.clone(),
        units: selected,
        commands,
        no_commands_ok,
        selection_command: None,
    })
}

/// `ActionSelection` (RFC 0002 section 12, `ActionUI`): the non-spatial
/// selection actions. Each is the game's own policy, moved to the core seat
/// interface, and commits through the one `Command::Select` the windowed game
/// sends. The spatial `SelectPoint`/`SelectRect` are [`spatial`]'s.
fn check_selection(
    context: &Context<'_>,
    action: &proto::Action,
    selection: &proto::ActionSelection,
    owner: &mut SeatSelection,
    control_groups: &mut SeatControlGroups,
    order_modes: &mut SeatOrderModes,
    targeting: &mut SeatTargeting,
    planning_active: bool,
    camera: &mut SeatCamera,
) -> Result<CheckedAction, Failure> {
    use super::click;
    use proto::action_selection::Kind;

    let sim = context.sim;
    let house = context.house;
    let control = click::control(sim, context.seat, house).ok_or_else(|| {
        failure(
            proto::ActionResultCode::ActionResultNotParticipant,
            "the seat has no control projection",
        )
    })?;
    let current = owner.members(sim, house, &control);
    let kind = Kind::try_from(selection.kind).map_err(|_| {
        failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the selection action names no kind",
        )
    })?;
    let mutation = match kind {
        Kind::Unspecified => {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the selection action names no kind",
            ));
        }
        Kind::Tags => {
            let units = click::selection(sim, house, &selection.unit_tags).map_err(|reason| {
                failure(proto::ActionResultCode::ActionResultInvalidArgument, reason)
            })?;
            SelectionMutation {
                clear: !selection.additive,
                select: units,
                ..Default::default()
            }
        }
        Kind::Type => {
            let frame = PickFrame::of_simulation(sim, Some(context.rules));
            let map_order = seat_selection::map_entity_creation_order(sim.entities());
            let screen_order = camera.screen_order(sim, &frame.order);
            let seat_world = vera20k_core::sim::seat_pick::SeatWorld::new(
                sim,
                Some(context.rules),
                control.clone(),
            );
            seat_selection::compute_type_select_tap_with_playfield(
                seat_world,
                &screen_order,
                &map_order,
                &current,
                Some((sim.fog(), sim.house_alliances().as_map())),
                Some(sim.interner().resolve(house)),
                Some(context.rules),
                Some(sim.interner()),
                false,
                sim.playfield_bounds().is_some(),
            )
            .mutation
        }
        Kind::Combatants => {
            if !seat_selection::selection_navigation_allowed_for(sim, house) {
                return Err(failure(
                    proto::ActionResultCode::ActionResultNotPermitted,
                    "a defeated seat gives no combatant selection",
                ));
            }
            let frame = PickFrame::of_simulation(sim, Some(context.rules));
            let map_order = seat_selection::map_entity_creation_order(sim.entities());
            let screen_order = camera.screen_order(sim, &frame.order);
            seat_selection::combatant_selection(
                sim,
                context.rules,
                &control,
                &screen_order,
                &map_order,
                &current,
                !selection.additive,
                false,
            )
            .mutation
        }
        Kind::Next | Kind::Previous => {
            // 0x00536610/0x00536A80 have no A8B538 defeat guard: only P,
            // health and veterancy share it.
            let direction = if kind == Kind::Next {
                ObjectDirection::Next
            } else {
                ObjectDirection::Previous
            };
            let Some(next) = seat_selection::next_object(
                sim,
                house,
                Some(context.rules),
                &control,
                current.first().copied(),
                direction,
            ) else {
                // Native N/M with no candidate does nothing: no command.
                return Ok(CheckedAction {
                    action: action.clone(),
                    units: Vec::new(),
                    commands: Vec::new(),
                    no_commands_ok: true,
                    selection_command: None,
                });
            };
            SelectionMutation {
                clear: true,
                select: vec![next],
                ..Default::default()
            }
        }
        Kind::Health | Kind::Veterancy => {
            if !seat_selection::selection_navigation_allowed_for(sim, house) {
                return Err(failure(
                    proto::ActionResultCode::ActionResultNotPermitted,
                    "a defeated seat gives no category navigation",
                ));
            }
            let navigation_kind = if kind == Kind::Health {
                CategoryNavigationKind::Health
            } else {
                CategoryNavigationKind::Veterancy
            };
            let frame = PickFrame::of_simulation(sim, Some(context.rules));
            let screen_order = camera.screen_order(sim, &frame.order);
            let mut navigation = CategoryNavigation::default();
            seat_selection::category_selection(
                sim,
                context.rules,
                &control,
                &mut navigation,
                navigation_kind,
                false,
                &screen_order,
                current.clone(),
                !selection.additive,
            )
            .ok_or_else(|| {
                failure(
                    proto::ActionResultCode::ActionResultNotPermitted,
                    "the seat cannot navigate its selection now",
                )
            })?
            .mutation
        }
        Kind::GroupAssign
        | Kind::GroupAdd
        | Kind::GroupRecall
        | Kind::GroupRecallAdditive
        | Kind::GroupCenter => {
            // Recall, AddTeam and Center start by turning the armed map modes
            // off (NPatch: and the Super pointer); Assign and VERA's add keep
            // them, as the client's team keys do.
            if matches!(
                kind,
                Kind::GroupRecall | Kind::GroupRecallAdditive | Kind::GroupCenter
            ) {
                targeting.team_key_clear_modes(order_modes, context.rules.npatch_fixes());
            }
            return check_control_group(
                context,
                action,
                &control,
                kind,
                selection.group,
                &current,
                owner,
                control_groups,
                planning_active,
                camera,
            );
        }
    };
    let commands: Vec<Command> = apply_selection_mutation(
        context,
        owner,
        &control,
        current,
        &mutation,
        planning_active,
    )
    .into_iter()
    .collect();
    let no_commands_ok = commands.is_empty();
    Ok(CheckedAction {
        action: action.clone(),
        units: mutation.select,
        commands,
        no_commands_ok,
        selection_command: None,
    })
}

/// Native Select admission and Unselect_All run in the same core resolver
/// the windowed client calls. The seat keeps its own selection; an OFFLINE
/// seat is the windowed client's single-player case, so the same mutation
/// sends the client's `Command::Select` (the sim's selected byte gameplay
/// reads), which this returns. A LOCKSTEP seat's selection stays per-seat and
/// commits nothing, and a mutation that changes nothing sends nothing.
fn apply_selection_mutation(
    context: &Context<'_>,
    owner: &mut SeatSelection,
    control: &vera20k_core::sim::world::ControlProjection<'_>,
    current: Vec<u64>,
    mutation: &SelectionMutation,
    planning_active: bool,
) -> Option<Command> {
    let sim = context.sim;
    let house = context.house;
    let changes = mutation.clear || !mutation.deselect.is_empty() || !mutation.select.is_empty();
    let effects = seat_selection::resolve_selection_mutation_for(
        sim,
        Some(context.rules),
        current,
        None,
        false,
        planning_active,
        Some(house),
        Some(control),
        mutation,
    );
    owner.note_unselected_all(effects.unselected_all);
    owner.replace_for(sim, house, control, effects.ordered.clone());
    (changes && !sim.session().execution_topology().is_lockstep()).then(|| Command::Select {
        entity_ids: effects.ordered,
        additive: !mutation.clear,
    })
}

/// The control-group kinds of `ActionSelection` (RFC 0002 section 12).
///
/// `KIND_GROUP_ASSIGN` is Ctrl+digit and `KIND_GROUP_RECALL_ADDITIVE`
/// Shift+digit; `KIND_GROUP_RECALL` is the bare digit. Their membership and
/// selection effects are the windowed client's, from
/// `sim::seat_control_groups`.
///
/// An OFFLINE match is the windowed client's single-player case: assignment
/// and add commit the same `Command::AssignControlGroup` the Ctrl+digit path
/// schedules, with the shared slot->raw mapping, so Techno+214 (what
/// `Recruit6EAA90` and trigger action 84 read) receives the groups; recall
/// and observation read `Simulation::projected_control_groups`. A LOCKSTEP
/// match keeps the seat's own list, because its peers never see a player's
/// local group slot. `KIND_GROUP_ADD` has no keyboard binding offline; it is
/// an assign of the slot's existing members plus the selection.
fn check_control_group(
    context: &Context<'_>,
    action: &proto::Action,
    control: &vera20k_core::sim::world::ControlProjection<'_>,
    kind: proto::action_selection::Kind,
    slot: u32,
    current: &[u64],
    owner: &mut SeatSelection,
    control_groups: &mut SeatControlGroups,
    planning_active: bool,
    camera: &mut SeatCamera,
) -> Result<CheckedAction, Failure> {
    use proto::action_selection::Kind;

    let slot = usize::try_from(slot)
        .ok()
        .filter(|slot| *slot < 10)
        .ok_or_else(|| {
            failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the control-group slot is outside 0..9",
            )
        })?;
    let sim = context.sim;
    if !sim.session().execution_topology().is_lockstep() {
        return check_offline_control_group(
            context,
            action,
            control,
            kind,
            slot,
            current,
            owner,
            control_groups,
            planning_active,
            camera,
        );
    }
    let units = match kind {
        Kind::GroupAssign => {
            control_groups.assign(slot, current.iter().copied());
            current.to_vec()
        }
        Kind::GroupAdd => {
            control_groups.add(slot, current.iter().copied());
            current.to_vec()
        }
        Kind::GroupRecall | Kind::GroupRecallAdditive => {
            let members = control_groups.members(sim, control, slot);
            let effects = seat_selection::resolve_selection_mutation_for(
                sim,
                Some(context.rules),
                current.to_vec(),
                None,
                false,
                planning_active,
                Some(context.house),
                Some(control),
                &SelectionMutation {
                    clear: kind == Kind::GroupRecall,
                    select: members.clone(),
                    ..Default::default()
                },
            );
            owner.note_unselected_all(effects.unselected_all);
            owner.replace_for(sim, context.house, control, effects.ordered);
            members
        }
        Kind::GroupCenter => {
            let members = control_groups.members(sim, control, slot);
            center_on_group(
                context,
                control,
                &members,
                current,
                owner,
                planning_active,
                camera,
            )
        }
        _ => unreachable!("only the control-group kinds reach here"),
    };
    Ok(CheckedAction {
        action: action.clone(),
        units,
        commands: Vec::new(),
        no_commands_ok: true,
        selection_command: None,
    })
}

/// The OFFLINE arm: writes are the windowed client's
/// `Command::AssignControlGroup`, reads are the simulation projection.
fn check_offline_control_group(
    context: &Context<'_>,
    action: &proto::Action,
    control: &vera20k_core::sim::world::ControlProjection<'_>,
    kind: proto::action_selection::Kind,
    slot: usize,
    current: &[u64],
    owner: &mut SeatSelection,
    control_groups: &mut SeatControlGroups,
    planning_active: bool,
    camera: &mut SeatCamera,
) -> Result<CheckedAction, Failure> {
    use proto::action_selection::Kind;

    let sim = context.sim;
    match kind {
        Kind::GroupAssign | Kind::GroupAdd => {
            let entity_ids = if kind == Kind::GroupAssign {
                control_groups.assign(slot, current.iter().copied());
                current.to_vec()
            } else {
                // Add has no keyboard binding: assign the slot's existing
                // members plus the selection.
                control_groups.add(slot, current.iter().copied());
                control_groups.group(slot).to_vec()
            };
            let group = raw_group_for_slot(slot).expect("the slot is inside 0..9");
            Ok(CheckedAction {
                action: action.clone(),
                units: current.to_vec(),
                commands: vec![Command::AssignControlGroup { group, entity_ids }],
                no_commands_ok: false,
                selection_command: None,
            })
        }
        Kind::GroupRecall | Kind::GroupRecallAdditive => {
            let members = control_groups.members(sim, control, slot);
            let clear = kind == Kind::GroupRecall;
            let effects = seat_selection::resolve_selection_mutation_for(
                sim,
                Some(context.rules),
                current.to_vec(),
                None,
                false,
                planning_active,
                Some(context.house),
                Some(control),
                &SelectionMutation {
                    clear,
                    select: members.clone(),
                    ..Default::default()
                },
            );
            owner.note_unselected_all(effects.unselected_all);
            owner.replace_for(sim, context.house, control, effects.ordered.clone());
            // OFFLINE is the client's own recall, so it sends its
            // `Command::Select`; a LOCKSTEP seat's selection is per-seat.
            let commands = vec![Command::Select {
                entity_ids: effects.ordered,
                additive: !clear,
            }];
            Ok(CheckedAction {
                action: action.clone(),
                units: members,
                commands,
                no_commands_ok: false,
                selection_command: None,
            })
        }
        Kind::GroupCenter => {
            let members = control_groups.members(sim, control, slot);
            let team = vera20k_core::sim::seat_control_groups::team_selection(
                sim,
                control,
                GroupPressAction::Center,
                &members,
                current,
            );
            let had_team = team.is_some();
            let (ordered, clear) = match team {
                Some(selection) => {
                    let effects = seat_selection::resolve_selection_mutation_for(
                        sim,
                        Some(context.rules),
                        current.to_vec(),
                        None,
                        false,
                        planning_active,
                        Some(context.house),
                        Some(control),
                        &SelectionMutation {
                            clear: selection.clear,
                            select: selection.select,
                            ..Default::default()
                        },
                    );
                    owner.note_unselected_all(effects.unselected_all);
                    owner.replace_for(sim, context.house, control, effects.ordered.clone());
                    (effects.ordered, selection.clear)
                }
                None => (current.to_vec(), true),
            };
            // The windowed client's Center (`0x007313A0` -> `0x004AE290`)
            // sends its resulting selection through `Command::Select`; an
            // offline seat is that single-player case, so it commits the same
            // command. A lockstep seat's selection is per-seat interface
            // state and commits nothing.
            let commands = had_team
                .then(|| Command::Select {
                    entity_ids: ordered.clone(),
                    additive: !clear,
                })
                .into_iter()
                .collect();
            camera.focus_on_selection_clamped(
                sim,
                &owner.members(sim, context.house, control),
                context.bounds,
            );
            Ok(CheckedAction {
                action: action.clone(),
                units: ordered,
                commands,
                no_commands_ok: !had_team,
                selection_command: None,
            })
        }
        _ => unreachable!("only the control-group kinds reach here"),
    }
}

/// Centre the camera on the selection CenterCamera leaves, for a lockstep
/// (per-seat) group centre. Returns the resulting member list.
fn center_on_group(
    context: &Context<'_>,
    control: &vera20k_core::sim::world::ControlProjection<'_>,
    members: &[u64],
    current: &[u64],
    owner: &mut SeatSelection,
    planning_active: bool,
    camera: &mut SeatCamera,
) -> Vec<u64> {
    let team = vera20k_core::sim::seat_control_groups::team_selection(
        context.sim,
        control,
        GroupPressAction::Center,
        members,
        current,
    );
    let ordered = if let Some(selection) = team {
        let effects = seat_selection::resolve_selection_mutation_for(
            context.sim,
            Some(context.rules),
            current.to_vec(),
            None,
            false,
            planning_active,
            Some(context.house),
            Some(control),
            &SelectionMutation {
                clear: selection.clear,
                select: selection.select,
                ..Default::default()
            },
        );
        owner.note_unselected_all(effects.unselected_all);
        owner.replace_for(context.sim, context.house, control, effects.ordered.clone());
        effects.ordered
    } else {
        current.to_vec()
    };
    camera.focus_on_selection_clamped(
        context.sim,
        &owner.members(context.sim, context.house, control),
        context.bounds,
    );
    ordered
}

/// `ActionDiplomacy` (RFC 0002 section 8, "House and session actions"): the
/// Allies box's `Ally 0x00731840`, admitted only where the seat's Diplomacy
/// dialog offers an enabled box ([`allies_box`]; no WOL Quick Co-op offline;
/// the update `0x00658330` hides a defeated House's box) and the match allows
/// changing alliances ([`alliance_change_allowed`]).
fn check_diplomacy(
    context: &Context<'_>,
    action: &proto::Action,
    diplomacy: &proto::ActionDiplomacy,
) -> Result<CheckedAction, Failure> {
    let index = diplomacy.player_id as usize;
    let sim = context.sim;
    let Some(target) = sim.houses().order().get(index).copied() else {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            format!("house {} names no house in this match", diplomacy.player_id),
        ));
    };
    let seat_inactive = sim
        .houses()
        .get(&context.house)
        .is_none_or(|house| house.is_defeated());
    let target_defeated = sim
        .houses()
        .get(&target)
        .is_none_or(|house| house.is_defeated());
    let offered = allies_box(
        sim.session(),
        sim.houses(),
        sim.interner(),
        context.rules,
        context.house,
        target,
        AlliesBoxSwitches {
            allies_allowed: context.rules.general.allies_allowed,
            // WOL Quick Co-op is an online mode; a server match is offline.
            quick_coop: false,
            viewer_inactive: seat_inactive,
        },
    );
    if offered != Some(true) || target_defeated {
        return Err(failure(
            proto::ActionResultCode::ActionResultNotPermitted,
            "the seat's Diplomacy dialog offers no Allies box for that house",
        ));
    }
    if !alliance_change_allowed(sim.session(), context.rules) {
        return Err(failure(
            proto::ActionResultCode::ActionResultNotPermitted,
            "this match does not allow changing alliances",
        ));
    }
    let house_index = i32::try_from(index).map_err(|_| {
        failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            format!("house {} is not an addressable house", diplomacy.player_id),
        )
    })?;
    Ok(CheckedAction {
        action: action.clone(),
        units: Vec::new(),
        commands: vec![Command::Ally { house_index }],
        no_commands_ok: false,
        selection_command: None,
    })
}

/// `ActionRawPlan` (RFC 0002 section 9, "Plan"; open question 3): append
/// nodes, connect a loop, delete a node and/or commit. Every planned record
/// is built here, at issue, exactly as the windowed client's
/// `queue_orders`/`connect`/`delete` build it; the simulation applies the
/// receiver's checks on the frame that runs them.
fn check_plan(
    context: &Context<'_>,
    action: &proto::Action,
    plan: &proto::ActionRawPlan,
    reservation: &mut PlanReservation,
) -> Result<CheckedAction, Failure> {
    use proto::action_raw_plan_node::Target as NodeTarget;

    let sim = context.sim;
    let house = context.house;
    let delete_only = plan.nodes.is_empty()
        && plan.connect_cell.is_none()
        && !plan.commit
        && plan.delete_cell.is_some();
    let units = if delete_only {
        Vec::new()
    } else {
        super::click::selection(sim, house, &plan.unit_tags).map_err(|reason| {
            failure(proto::ActionResultCode::ActionResultInvalidArgument, reason)
        })?
    };
    if !plan.nodes.is_empty() || plan.connect_cell.is_some() {
        if units.is_empty() {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the plan names no units",
            ));
        }
    }
    // An append is LeftUp4ABF7F: the selection-wide admission, the press
    // refusal (0x00639DA0: aircraft, buildings, unknown) and the path bound.
    // A connect-only action is ConnectSelectionToNode 0x0063AD50, which runs
    // none of those checks.
    if !plan.nodes.is_empty() {
        seat_planning::admit_plan_selection_reserved(sim, house, &units, reservation)
            .map_err(|refusal| plan_refusal(refusal))?;
        if let Some(refusal) = sim.planning_selection_refusal(&units) {
            return Err(planning_press_failure(refusal));
        }
    }
    if plan.nodes.is_empty()
        && plan.connect_cell.is_none()
        && plan.delete_cell.is_none()
        && !plan.commit
    {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the plan carries no append, connect, delete or commit",
        ));
    }
    let mut records = Vec::new();
    // One planned record per unit per node, in node order (the windowed
    // client's queue sends its resolved per-unit orders the same way).
    for node in &plan.nodes {
        let Some((target_spec, value_spec, takes_units)) = row_spec(node.command) else {
            return Err(failure(
                proto::ActionResultCode::ActionResultNotSupported,
                format!(
                    "command {} is not in the game's command table",
                    node.command
                ),
            ));
        };
        if !takes_units || value_spec != ValueSpec::None {
            return Err(failure(
                proto::ActionResultCode::ActionResultNotSupported,
                format!("row {} is not a planned unit order", node.command),
            ));
        }
        let raw_target = match node.target.as_ref() {
            Some(NodeTarget::Cell(cell)) => Some(proto::action_raw_order::Target::Cell(*cell)),
            Some(NodeTarget::UnitTag(tag)) => Some(proto::action_raw_order::Target::UnitTag(*tag)),
            None => None,
        };
        let order = proto::ActionRawOrder {
            command: node.command,
            target: raw_target,
            value: None,
            unit_tags: units.clone(),
        };
        let target = encode_target(&order, target_spec, &context.view)?;
        let order_units = encode_units(&order, takes_units, sim, house)?;
        let kind = i32::try_from(node.command).map_err(|_| {
            failure(
                proto::ActionResultCode::ActionResultNotSupported,
                "the node's command is not in the table",
            )
        })?;
        let raw = Order {
            kind,
            target,
            // A planned node's row takes no value; `encode_value`'s
            // `ValueSpec::None` encoding is 0.
            value: 0,
            units: order_units,
        };
        let checked = match check_client_order(
            sim.entities(),
            sim.session(),
            sim.houses(),
            context.rules,
            house_ref(context.seat as usize),
            &raw,
        ) {
            Ok(Ok(checked)) => checked,
            Ok(Err(Status::Unsupported)) => {
                return Err(failure(
                    proto::ActionResultCode::ActionResultNotSupported,
                    "the game's command table does not run this node",
                ));
            }
            Ok(Err(Status::Gone | Status::NotFound)) => {
                return Err(failure(
                    proto::ActionResultCode::ActionResultInvalidTarget,
                    "the node names an object that is gone",
                ));
            }
            Ok(Err(Status::Refused | Status::Ok)) => {
                return Err(failure(
                    proto::ActionResultCode::ActionResultInvalidArgument,
                    "the game's command table refused the node",
                ));
            }
            Err(invalid) => {
                return Err(failure(
                    proto::ActionResultCode::ActionResultInvalidArgument,
                    invalid.0,
                ));
            }
        };
        let Some(commands) = checked.commands(sim, context.rules) else {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the node names a type this match does not have",
            ));
        };
        let clicked_cell = match &order.target {
            Some(proto::action_raw_order::Target::Cell(cell)) => {
                Some((cell.x as u16, cell.y as u16))
            }
            _ => None,
        };
        for command in commands {
            let Some(record) = sim.encode_planning_order_record(house, &command, clicked_cell)
            else {
                return Err(failure(
                    proto::ActionResultCode::ActionResultNotSupported,
                    "the game's planning producer does not carry this order",
                ));
            };
            records.push(record);
        }
    }
    if let Some(point) = plan.connect_cell.as_ref() {
        let cell = delete_or_connect_cell(context, point)?;
        let actors = sim.planning_connect_actors(&units);
        let mut connected = false;
        for actor in actors {
            if let Some(record) = sim.encode_plan_connect_record(house, actor, cell) {
                records.push(record);
                connected = true;
            }
        }
        if !connected {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidTarget,
                "no plan node at that cell this seat may connect to",
            ));
        }
    }
    if let Some(point) = plan.delete_cell.as_ref() {
        let cell = delete_or_connect_cell(context, point)?;
        let Some(record) = sim.encode_plan_node_delete_record_at_cell(house, cell) else {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidTarget,
                "no plan node at that cell this seat may delete",
            ));
        };
        records.push(record);
    }
    if plan.commit {
        let Some(record) = sim.encode_plan_commit_record(house) else {
            return Err(failure(
                proto::ActionResultCode::ActionResultNotParticipant,
                "the seat has no plan to commit",
            ));
        };
        records.push(record);
    }
    let commands: Vec<Command> = records
        .into_iter()
        .map(|record| Command::PlanningRecord { record })
        .collect();
    // Earlier plan actions in this batch (and the ledger's staged ones) count
    // against the next action's limits. The 16-node path bound counts the
    // progress each record makes on its own actors, not the records' number.
    let mut trial = reservation.clone();
    trial.extend(sim, house, commands.iter().cloned());
    if !plan.nodes.is_empty() {
        seat_planning::admit_plan_node_bound(sim, &units, &trial)
            .map_err(|refusal| plan_refusal(refusal))?;
    }
    *reservation = trial;
    Ok(CheckedAction {
        action: action.clone(),
        units,
        commands,
        no_commands_ok: false,
        selection_command: None,
    })
}

fn planning_press_failure(refusal: vera20k_core::sim::world::PlanningPressRefusal) -> Failure {
    use vera20k_core::sim::world::PlanningPressRefusal as Press;
    let details = match refusal {
        Press::InvalidNode => "the plan node is not one this seat may use",
        Press::NoAircraft => "aircraft cannot be planned",
        Press::NoBuildings => "buildings cannot be planned",
        Press::NoUnknowns => "the selection holds an object a plan cannot start",
    };
    failure(
        proto::ActionResultCode::ActionResultInvalidArgument,
        details,
    )
}

fn plan_refusal(refusal: PlanRefusal) -> Failure {
    let (code, details) = match refusal {
        PlanRefusal::Heterogeneous => (
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the selection mixes actors that may not share a plan",
        ),
        PlanRefusal::Silent => (
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the selection has no actor a plan can start",
        ),
        PlanRefusal::Capacity => (
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the seat's plan would pass the 128-unit accounting",
        ),
        PlanRefusal::NodeLimit => (
            proto::ActionResultCode::ActionResultInvalidArgument,
            "a path would pass its 16-node bound",
        ),
        PlanRefusal::Unsupported => (
            proto::ActionResultCode::ActionResultNotSupported,
            "the game's planning producer does not carry this order",
        ),
    };
    failure(code, details)
}

fn delete_or_connect_cell(
    context: &Context<'_>,
    point: &proto::CellPoint,
) -> Result<(u16, u16), Failure> {
    let x = u16::try_from(point.x).map_err(|_| {
        failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the plan cell is outside the map",
        )
    })?;
    let y = u16::try_from(point.y).map_err(|_| {
        failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the plan cell is outside the map",
        )
    })?;
    if context
        .sim
        .resolved_terrain()
        .is_none_or(|terrain| terrain.cell(x, y).is_none())
    {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the plan cell is outside the map",
        ));
    }
    Ok((x, y))
}

/// `ActionToggleMode` (RFC 0002 section 12, `ActionUI` ToggleMode): Display's
/// Repair, Sell and Power setters and the Planning Mode transition. These are
/// interface state, never commands; only leaving Planning Mode emits the
/// `PLANCOMMIT` the key emits.
fn check_toggle_mode(
    context: &Context<'_>,
    action: &proto::Action,
    mode: &proto::ActionToggleMode,
    selection: &mut SeatSelection,
    order_modes: &mut SeatOrderModes,
    planning: &mut SeatPlanningMode,
    targeting: &mut SeatTargeting,
    beacons: &BeaconManager,
) -> Result<CheckedAction, Failure> {
    use proto::action_toggle_mode::Mode;
    // The setters refuse while a placement TYPE is pending (`+0x11A8`).
    let placement_armed = targeting.armed_building_type().is_some();

    let sim = context.sim;
    let house = context.house;
    let kind = Mode::try_from(mode.mode).map_err(|_| {
        failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the toggle names no mode",
        )
    })?;
    let mut commands = Vec::new();
    let mut unselect = false;
    match kind {
        Mode::Unspecified => {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the toggle names no mode",
            ));
        }
        Mode::Repair | Mode::Sell => {
            let owned = seat_order_modes::house_has_manageable_building(sim, house);
            let mode = if matches!(kind, Mode::Repair) {
                seat_order_modes::SelectionMode::Repair
            } else {
                seat_order_modes::SelectionMode::Sell
            };
            unselect = order_modes.toggle_selection_mode(mode, placement_armed, i32::from(owned));
            // NPatch (NPExt item 89, #2940): turning either mode on also
            // drops the bare Super pointer, as the client's toggle does.
            if unselect {
                targeting.npatch_drop_super_weapon(context.rules.npatch_fixes());
            }
        }
        Mode::Online => {
            if !context.rules.ares() || !context.rules.ares_toggle_power_allowed() {
                return Err(failure(
                    proto::ActionResultCode::ActionResultNotSupported,
                    "TogglePower exists only while Ares allows it",
                ));
            }
            let owned = seat_order_modes::house_has_manageable_building(sim, house);
            unselect = order_modes.set_power_mode(true, placement_armed, i32::from(owned));
        }
        Mode::Planning => {
            if planning.active() {
                planning.set_active(false);
                let Some(record) = sim.encode_plan_commit_record(house) else {
                    return Err(failure(
                        proto::ActionResultCode::ActionResultNotParticipant,
                        "the seat has no plan to commit",
                    ));
                };
                commands.push(Command::PlanningRecord { record });
            } else {
                if sim
                    .houses()
                    .get(&house)
                    .is_some_and(|house| house.is_defeated())
                {
                    return Err(failure(
                        proto::ActionResultCode::ActionResultVetoed,
                        "a defeated seat cannot enter Planning Mode",
                    ));
                }
                planning.set_active(true);
            }
        }
        Mode::Beacon => {
            // `BeaconPlacementCommandClass::Execute 0x005370A0` refuses
            // single-player (`feedback_mode` = `!is_single_player()`); the key
            // exists only in a network match.
            if !sim.session().execution_topology().is_lockstep() {
                return Err(failure(
                    proto::ActionResultCode::ActionResultNotPermitted,
                    "the PlaceBeacon key needs a network match; this seat plays against computers",
                ));
            }
            // Enter_Beacon_Placement_Mode 0x00731A30 refuses once the seat's
            // house is out; entry needs a free slot in the seat's own manager
            // (`CanPlaceBeacon 0x00430F30` at `0x004AC9AD`). The cell is the
            // release's (`spatial_order`).
            if sim
                .houses()
                .get(&house)
                .is_some_and(|house| house.is_defeated())
            {
                return Err(failure(
                    proto::ActionResultCode::ActionResultVetoed,
                    "a defeated seat cannot place a beacon",
                ));
            }
            let can_place = sim
                .houses()
                .index_of(house)
                .is_some_and(|index| beacons.can_place(index));
            unselect = order_modes.set_beacon_mode(
                seat_order_modes::BeaconModeRequest::Toggle,
                placement_armed,
                can_place,
            ) == Some(true);
        }
    }
    if unselect {
        selection.clear();
        // `SetRepairMode 0x004AC8C0` / `SetSellMode 0x004AC660` /
        // `SetTogglePowerMode 0x004AC820` run `Unselect_All_With_Mode_Reset
        // 0x0048DC90` on entry, and `SetPlaceBeaconMode 0x004AC960` runs
        // `Unselect_All` (`0x004AC9EA`). OFFLINE the seat is the windowed
        // client, which sends its own empty `Command::Select`; a LOCKSTEP
        // seat's selection is per-seat state and commits nothing.
        if !context.sim.session().execution_topology().is_lockstep() {
            commands.push(Command::Select {
                entity_ids: Vec::new(),
                additive: false,
            });
        }
    }
    Ok(CheckedAction {
        action: action.clone(),
        units: Vec::new(),
        no_commands_ok: commands.is_empty(),
        selection_command: None,
        commands,
    })
}

fn sidebar_tab(tab: i32) -> Option<vera20k_core::sim::seat_sidebar::SidebarTab> {
    use vera20k_core::sim::seat_sidebar::SidebarTab as Tab;
    Some(match proto::SidebarTab::try_from(tab).ok()? {
        proto::SidebarTab::Unspecified => return None,
        proto::SidebarTab::Building => Tab::Building,
        proto::SidebarTab::Defense => Tab::Defense,
        proto::SidebarTab::Infantry => Tab::Infantry,
        proto::SidebarTab::Vehicle => Tab::Vehicle,
    })
}

/// `ActionSidebarTab`: the tab key; a strip with no entry refuses silently
/// (`StripClass::HasEntries 0x006ABAC0`). Interface state only.
fn check_sidebar_tab(
    _context: &Context<'_>,
    action: &proto::Action,
    tab: &proto::ActionSidebarTab,
    sidebar: &mut SeatSidebar,
) -> Result<CheckedAction, Failure> {
    let Some(tab) = sidebar_tab(tab.tab) else {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the action names no sidebar tab",
        ));
    };
    if sidebar
        .selectable_tab(i32::try_from(tab.tab_index()).unwrap_or(0))
        .is_some()
    {
        sidebar.set_active_tab(tab);
    }
    Ok(CheckedAction {
        action: action.clone(),
        units: Vec::new(),
        commands: Vec::new(),
        no_commands_ok: true,
        selection_command: None,
    })
}

/// `ActionSidebarScroll`: rows to scroll on the active strip, one per frame.
fn check_sidebar_scroll(
    _context: &Context<'_>,
    action: &proto::Action,
    scroll: &proto::ActionSidebarScroll,
    sidebar: &mut SeatSidebar,
) -> Result<CheckedAction, Failure> {
    if scroll.rows == 0 {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "scroll names no rows",
        ));
    }
    let rows = scroll.rows.unsigned_abs() as usize;
    sidebar.queue_scroll(
        sidebar.active_tab(),
        scroll.rows > 0,
        vera20k_core::sim::seat_sidebar::DEFAULT_VISIBLE_ROWS,
        rows.min(usize::from(u16::MAX)),
    );
    Ok(CheckedAction {
        action: action.clone(),
        units: Vec::new(),
        commands: Vec::new(),
        no_commands_ok: true,
        selection_command: None,
    })
}

/// `ActionCameoClick`: the game's own cameo press (`SelectClass::Action @
/// 0x006AAD00`), producing the client's native PRODUCE/SUSPEND/ABANDON/PLACE
/// records. A ready building's left press arms the seat's placement
/// (`HouseClass::Manual_Place 0x004FB840`); a Super cameo's press is the
/// armed pointer's own decision. Entering either clears the cursor-mode bytes
/// and the selection (`0x004FB883..0x004FB8A2`, `0x006AAF46..0x006AAF9D`),
/// as the windowed client's `dispatch::sidebar` and `press_super_weapon` do.
fn check_cameo_click(
    context: &Context<'_>,
    action: &proto::Action,
    click: &proto::ActionCameoClick,
    sidebar: &mut SeatSidebar,
    targeting: &mut SeatTargeting,
    order_modes: &mut SeatOrderModes,
    selection: &mut SeatSelection,
) -> Result<CheckedAction, Failure> {
    let Some(tab) = sidebar_tab(click.tab) else {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the cameo names no sidebar tab",
        ));
    };
    let button = proto::CameoButton::try_from(click.button).ok();
    let press = match button {
        Some(proto::CameoButton::Left) => CameoPress::Left,
        Some(proto::CameoButton::Right) => CameoPress::Right { shift: false },
        _ => {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the cameo names no button",
            ));
        }
    };
    let no_cameo = || {
        failure(
            proto::ActionResultCode::ActionResultInvalidTarget,
            "no cameo at that index in the seat's strip",
        )
    };
    let index = usize::try_from(click.index).unwrap_or(usize::MAX);
    let sim = context.sim;
    let rules = context.rules;
    let house = context.house;
    let mut commands = Vec::new();
    let mut unselect = false;
    match sidebar.cameo_at(house, tab, index).ok_or_else(no_cameo)? {
        CameoId::Object(type_id) => {
            let options = vera20k_core::sim::seat_sidebar::CameoClickOptions {
                building_production_queue: rules.general.building_production_queue,
                shift_queue: false,
                shift_queue_count: 1,
                ares: rules.ares(),
                shift: false,
                front: false,
            };
            let outcome = sidebar
                .press_cameo_type(sim, rules, house, type_id, press, options)
                .map_err(|_| no_cameo())?;
            // Select6AADC9..6AADF8 drops a placement with a current product.
            if outcome.click.clear_building_placement {
                targeting.cancel_building_placement();
            }
            commands = outcome.commands;
            if let Some(arm) = outcome.place_building
                && let Some(type_name) = sim.interner().try_resolve(arm.type_id)
                && targeting.begin_building_placement(type_name, arm.held, house)
            {
                order_modes.disable_cursor_modes();
                unselect = true;
            }
        }
        CameoId::SuperWeapon(type_id) => {
            let section = sim.interner().try_resolve(type_id).ok_or_else(no_cameo)?;
            let inputs = seat_targeting::super_weapon_press_inputs(sim, rules, house, section);
            let (view, sw_action) = inputs.as_ref().map(|(view, action)| (view, action)).unzip();
            match targeting.press_super_weapon(
                view,
                sw_action.and_then(|action| action.as_deref()),
                matches!(press, CameoPress::Right { .. }),
            ) {
                SuperWeaponClick::None => {}
                SuperWeaponClick::Refused => {
                    return Err(failure(
                        proto::ActionResultCode::ActionResultNotReady,
                        format!(
                            "{section} cannot fire now: not charged, not affordable, or its targeting refuses it"
                        ),
                    ));
                }
                SuperWeaponClick::Target => {
                    order_modes.disable_cursor_modes();
                    unselect = true;
                }
                // `0x006AAF10`: the press fires at (0,0) at once.
                SuperWeaponClick::Launch(sw_type) => {
                    commands.extend(seat_targeting::launch_command(
                        sim,
                        rules,
                        house,
                        sw_type,
                        (0, 0),
                        context.paid,
                    ));
                }
            }
        }
    }
    if unselect {
        selection.clear();
        // OFFLINE the seat is the windowed client, which sends its own empty
        // `Command::Select`; a LOCKSTEP seat's selection is its own state.
        if !sim.session().execution_topology().is_lockstep() {
            commands.push(Command::Select {
                entity_ids: Vec::new(),
                additive: false,
            });
        }
    }
    Ok(CheckedAction {
        action: action.clone(),
        units: Vec::new(),
        commands,
        no_commands_ok: true,
        selection_command: None,
    })
}

/// `ActionRightClick`: the right button's release on the tactical view
/// (`DisplayClass::RightUp 0x004AAE47`) with the native defaults: one armed
/// rung (`Display::Cancel 0x004AAD30`: placement, Repair/Sell, Power, the
/// Super), then the beacon mode, VERA's ferry and guard-zone clicks, else
/// `Unselect_All_With_Mode_Reset 0x0048DC90`, as the windowed client's
/// `cancel_armed_pointer_mode` and right release.
fn check_right_click(
    context: &Context<'_>,
    action: &proto::Action,
    selection: &mut SeatSelection,
    order_modes: &mut SeatOrderModes,
    input_modes: &mut SeatInputModes,
    targeting: &mut SeatTargeting,
) -> Result<CheckedAction, Failure> {
    let mut commands = Vec::new();
    if targeting.cancel_pointer_mode(order_modes).is_none() {
        // RightUp 0x004AAE47: the beacon mode is the last rung before
        // Unselect_All; a pending placement type refuses its setter, and the
        // rung is still consumed.
        if order_modes.beacon() {
            order_modes.set_beacon_mode(
                seat_order_modes::BeaconModeRequest::Off,
                targeting.armed_building_type().is_some(),
                true,
            );
        } else if input_modes.ferry() {
            input_modes.set_ferry(false);
        } else if input_modes.guard_zone() {
            input_modes.set_guard_zone(false);
        } else {
            selection.clear();
            if !context.sim.session().execution_topology().is_lockstep() {
                commands.push(Command::Select {
                    entity_ids: Vec::new(),
                    additive: false,
                });
            }
        }
    }
    Ok(CheckedAction {
        action: action.clone(),
        units: Vec::new(),
        no_commands_ok: commands.is_empty(),
        commands,
        selection_command: None,
    })
}

fn check_raw_order(
    context: &Context<'_>,
    action: &proto::Action,
    order: &proto::ActionRawOrder,
) -> Result<CheckedAction, Failure> {
    let Some((target_spec, value_spec, takes_units)) = row_spec(order.command) else {
        let details = if order.command == 15 {
            "row 15 EjectBunker is not supported".to_owned()
        } else {
            format!(
                "command {} is not in the game's command table",
                order.command
            )
        };
        return Err(failure(
            proto::ActionResultCode::ActionResultNotSupported,
            details,
        ));
    };
    let target = encode_target(order, target_spec, &context.view)?;
    let value = encode_value(order, value_spec, &context.view)?;
    let units = encode_units(order, takes_units, context.sim, context.house)?;
    let kind = i32::try_from(order.command).map_err(|_| {
        failure(
            proto::ActionResultCode::ActionResultNotSupported,
            format!("command {} is not in the table", order.command),
        )
    })?;
    let raw = Order {
        kind,
        target,
        value,
        units,
    };
    let checked = match check_client_order(
        context.sim.entities(),
        context.sim.session(),
        context.sim.houses(),
        context.rules,
        house_ref(context.seat as usize),
        &raw,
    ) {
        Ok(Ok(checked)) => checked,
        Ok(Err(Status::Unsupported)) => {
            return Err(failure(
                proto::ActionResultCode::ActionResultNotSupported,
                "the game's command table does not run this command",
            ));
        }
        Ok(Err(Status::Gone)) => {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidTarget,
                "the order names an object that is gone",
            ));
        }
        Ok(Err(Status::NotFound)) => {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidTarget,
                "the order names a target the game cannot find",
            ));
        }
        // `Ok` is never an error status; treat it as the refusal it stands in.
        Ok(Err(Status::Refused | Status::Ok)) => {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the game's command table refused the order",
            ));
        }
        Err(invalid) => {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                invalid.0,
            ));
        }
    };
    // `None` where a type the row names is gone from the match's interner;
    // the check above resolves every type through the same rules, so this
    // only reports a match that lost a rules type.
    let Some(commands) = checked.commands(context.sim, context.rules) else {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the order names a type this match does not have",
        ));
    };

    // Row 12 is the placement click's PLACE: an API seat is held to the
    // client's own local refusal before it sends one (`BandBox_LeftUp`
    // `0x004ABAA4`/`0x004ABAB2`), so it can neither build outside its area nor
    // probe what its shroud hides. The cell is the foundation's top left.
    if let [Command::PlaceReadyBuilding { type_id, rx, ry }] = commands.as_slice() {
        let sim = context.sim;
        let name = sim.interner().resolve(*type_id);
        let admitted = context.rules.object(name).is_some_and(|object| {
            seat_targeting::admits_placement(sim, context.rules, context.house, object, (*rx, *ry))
                && seat_targeting::foundation_visible(
                    sim,
                    context.rules,
                    context.house,
                    context.house,
                    name,
                    (*rx, *ry),
                )
        });
        if !admitted {
            return Err(failure(
                proto::ActionResultCode::ActionResultCannotPlace,
                format!(
                    "{name} cannot be placed at ({rx}, {ry}): outside the house's build area or not wholly explored"
                ),
            ));
        }
    }

    // Every admitted action must have something for the receiver to run: the
    // ledger counts an action's commands and would otherwise wait for ever.
    // The table's rows all become at least one command today; this keeps a
    // future row from being admitted as a silent no-op.
    if commands.is_empty() {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the order became no command for the receiver",
        ));
    }
    Ok(CheckedAction {
        action: action.clone(),
        units: checked.units().to_vec(),
        commands,
        no_commands_ok: false,
        selection_command: None,
    })
}

/// What the command table row takes in `target` (RFC 0001 appendix 8.3).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TargetSpec {
    None,
    Cell,
    Object,
    /// An object, a cell or nothing (`Guard`).
    Any,
}

/// What the row takes in `value`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ValueSpec {
    None,
    /// A TechnoType reference.
    Techno,
    /// A Building TechnoType reference (`PlaceReadyBuilding`).
    Building,
    /// A `[SuperWeaponTypes]` reference.
    SuperWeapon,
    /// Row 27: a factory kind, 2 Infantry to 5 Aircraft.
    FactoryKind,
    /// Row 31: a factory kind, 0 Building to 5 Aircraft.
    ProducerKind,
    /// Row 28: a plain 0-off/1-on switch.
    Switch,
}

/// The command table's row: target, value, and whether it lists units.
/// `None` for row 15, which this engine does not run, and every unknown row
/// (RFC 0001 appendix 8.3).
pub(super) const fn row_spec(row: u32) -> Option<(TargetSpec, ValueSpec, bool)> {
    use TargetSpec as T;
    use ValueSpec as V;
    Some(match row {
        0 | 4 | 8 | 21 | 26 => (T::Cell, V::None, true),
        1 | 3 | 17 | 18 | 25 => (T::Object, V::None, true),
        5 => (T::Any, V::None, true),
        2 | 6 | 7 | 13 | 14 | 16 | 20 | 23 | 24 => (T::None, V::None, true),
        9 | 10 | 11 => (T::None, V::Techno, false),
        12 => (T::Cell, V::Building, false),
        19 => (T::Cell, V::SuperWeapon, false),
        22 => (T::Cell, V::None, false),
        27 => (T::None, V::FactoryKind, false),
        28 => (T::None, V::Switch, true),
        29 => (T::Object, V::None, true),
        30 => (T::None, V::Techno, false),
        31 => (T::None, V::ProducerKind, false),
        _ => return None,
    })
}

/// The row's name in the command table (RFC 0001 appendix 8.3); empty for
/// an unknown row.
pub(crate) const fn row_name(row: u32) -> &'static str {
    match row {
        0 => "Move",
        1 => "MoveToObject",
        2 => "Stop",
        3 => "Attack",
        4 => "AttackMove",
        5 => "Guard",
        6 => "DeployMcv",
        7 => "UndeployBuilding",
        8 => "SetRally",
        9 => "QueueProduction",
        10 => "SuspendProduction",
        11 => "CancelProductionByType",
        12 => "PlaceReadyBuilding",
        13 => "SellBuilding",
        14 => "ToggleRepair",
        15 => "EjectBunker",
        16 => "UnloadPassengers",
        17 => "CaptureBuilding",
        18 => "PlantC4",
        19 => "LaunchSuperWeapon",
        20 => "ToggleInfantryDeploy",
        21 => "ForceAttackCell",
        22 => "SellWallAtCell",
        23 => "Scatter",
        24 => "TogglePrimaryFactory",
        25 => "Enter",
        26 => "Harvest",
        27 => "TakeProduct",
        28 => "SetOnline",
        29 => "ArchiveObject",
        30 => "CancelAllProduction",
        31 => "CycleProducer",
        _ => "",
    }
}

/// The row's `target` as a reference: a cell or the object's stable id.
fn encode_target(
    order: &proto::ActionRawOrder,
    spec: TargetSpec,
    view: &ClientView<'_>,
) -> Result<i64, Failure> {
    use proto::action_raw_order::Target as Raw;
    match (spec, order.target.as_ref()) {
        (TargetSpec::None, None) => Ok(0),
        (TargetSpec::None, Some(_)) => Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the row takes no target",
        )),
        (TargetSpec::Cell, Some(Raw::Cell(point))) => {
            let (x, y) = cell(point)?;
            Ok(client_cell_ref(x, y))
        }
        (TargetSpec::Cell, _) => Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the row takes a cell target",
        )),
        (TargetSpec::Object, Some(Raw::UnitTag(tag))) => object_target(*tag, view),
        (TargetSpec::Object, _) => Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the row takes an object target",
        )),
        (TargetSpec::Any, None) => Ok(0),
        (TargetSpec::Any, Some(Raw::Cell(point))) => {
            let (x, y) = cell(point)?;
            Ok(client_cell_ref(x, y))
        }
        (TargetSpec::Any, Some(Raw::UnitTag(tag))) => object_target(*tag, view),
    }
}

/// A named target must be one the seat can read now (RFC 0002 section 6):
/// its own, or another house's in sight. A hidden, dead or never-existing
/// tag is `InvalidTarget`.
fn object_target(tag: u64, view: &ClientView<'_>) -> Result<i64, Failure> {
    let reference = i64::try_from(tag).map_err(|_| {
        failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            format!("{tag} is not an object reference"),
        )
    })?;
    if !client_reads::sees_object(view, reference) {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidTarget,
            format!("object {tag} is not one this seat can read now"),
        ));
    }
    Ok(reference)
}

/// The row's `value`: a type reference, the plain factory kind of rows 27
/// and 31, or row 28's plain 0/1 switch.
fn encode_value(
    order: &proto::ActionRawOrder,
    spec: ValueSpec,
    view: &ClientView<'_>,
) -> Result<i64, Failure> {
    use proto::action_raw_order::Value as Raw;
    match (spec, order.value.as_ref()) {
        (ValueSpec::None, None) => Ok(0),
        (ValueSpec::None, Some(_)) => Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the row takes no value",
        )),
        (ValueSpec::FactoryKind, Some(Raw::FactoryKind(kind))) => Ok(i64::from(*kind)),
        (ValueSpec::FactoryKind, _) => Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the row takes a factory kind",
        )),
        (ValueSpec::ProducerKind, Some(Raw::FactoryKind(kind))) => match *kind {
            0..=5 => Ok(i64::from(*kind)),
            _ => Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the row takes a factory kind 0 to 5",
            )),
        },
        (ValueSpec::ProducerKind, _) => Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the row takes a factory kind",
        )),
        (ValueSpec::Switch, Some(Raw::FactoryKind(switch))) => match *switch {
            0 | 1 => Ok(i64::from(*switch)),
            _ => Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the row takes 0 (off) or 1 (on)",
            )),
        },
        (ValueSpec::Switch, _) => Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the row takes a 0/1 switch",
        )),
        (
            ValueSpec::Techno | ValueSpec::Building | ValueSpec::SuperWeapon,
            Some(Raw::Type(name)),
        ) => {
            let name_kind = if spec == ValueSpec::SuperWeapon {
                NAME_SUPER_WEAPON
            } else {
                NAME_TECHNO_TYPE
            };
            let (id, status) = client_reads::lookup(view, name_kind, name).map_err(|invalid| {
                failure(
                    proto::ActionResultCode::ActionResultInvalidArgument,
                    invalid.0,
                )
            })?;
            if status != Status::Ok || id < 0 {
                return Err(failure(
                    proto::ActionResultCode::ActionResultInvalidArgument,
                    format!("{name:?} is not a type this match has"),
                ));
            }
            let id = u32::try_from(id).map_err(|_| {
                failure(
                    proto::ActionResultCode::ActionResultInvalidArgument,
                    format!("{name:?} is not a type this match has"),
                )
            })?;
            Ok(type_ref(name_kind, id))
        }
        (ValueSpec::Techno | ValueSpec::Building | ValueSpec::SuperWeapon, _) => Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the row takes a type",
        )),
    }
}

/// The row's units, each an object of the seat's, duplicates counted once.
fn encode_units(
    order: &proto::ActionRawOrder,
    takes_units: bool,
    sim: &Simulation,
    house: InternedId,
) -> Result<Vec<i64>, Failure> {
    if order.unit_tags.is_empty() {
        return if takes_units {
            Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the row takes units",
            ))
        } else {
            Ok(Vec::new())
        };
    }
    if !takes_units {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the row takes no units",
        ));
    }
    let mut units = Vec::with_capacity(order.unit_tags.len());
    for &tag in &order.unit_tags {
        if units.iter().any(|unit| *unit == tag) {
            continue;
        }
        let owned = sim
            .entities()
            .get(tag)
            .is_some_and(|entity| entity.owner() == house);
        if !owned {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                format!("object {tag} is not one of the seat's objects"),
            ));
        }
        units.push(tag);
    }
    units
        .into_iter()
        .map(|tag| {
            i64::try_from(tag).map_err(|_| {
                failure(
                    proto::ActionResultCode::ActionResultInvalidArgument,
                    format!("{tag} is not an object reference"),
                )
            })
        })
        .collect()
}

/// A cell's reference: cells are `u16` and the protocol's are `u32`.
fn cell(point: &proto::CellPoint) -> Result<(u16, u16), Failure> {
    let x = u16::try_from(point.x).map_err(|_| {
        failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the cell's x is outside the map",
        )
    })?;
    let y = u16::try_from(point.y).map_err(|_| {
        failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the cell's y is outside the map",
        )
    })?;
    Ok((x, y))
}

fn failure(code: proto::ActionResultCode, details: impl Into<String>) -> Failure {
    (code, details.into())
}

/// The native command records a batch consumes (RFC 0002 section 8,
/// "Limits"): one per command, and one per producer for a rally order (the
/// `ARCHIVE` record `prepare_local_command` builds for each producer).
pub(super) fn native_command_count(commands: &[Command]) -> usize {
    commands
        .iter()
        .map(|command| match command {
            Command::SetRally { producer_ids, .. } => producer_ids.len(),
            _ => 1,
        })
        .sum()
}

/// The frame's command-list bound for the match's topology
/// (`sim::command_queue`, RFC 0002 section 8 "Limits").
fn frame_command_capacity(sim: &Simulation) -> usize {
    use vera20k_core::sim::command_queue::{
        NETWORK_SOURCE_COMMAND_CAPACITY, SINGLE_PLAYER_COMMAND_CAPACITY,
    };
    if sim.session().execution_topology().is_lockstep() {
        NETWORK_SOURCE_COMMAND_CAPACITY
    } else {
        SINGLE_PLAYER_COMMAND_CAPACITY
    }
}

fn result(
    action_id: u32,
    code: proto::ActionResultCode,
    details: impl Into<String>,
) -> proto::ActionResult {
    proto::ActionResult {
        action_id,
        code: code as i32,
        details: details.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto;
    use crate::proto::action_raw_order::{Target as RawTarget, Value as RawValue};
    use crate::raw::{Reader, fixture, seat_view};
    use vera20k_core::headless_scenario::{HeadlessScenario, SIM_TICK_MS};
    use vera20k_core::sim::command::{Command, CommandEnvelope, CommandRefusal};
    use vera20k_core::sim::command_queue::SINGLE_PLAYER_COMMAND_CAPACITY;
    use vera20k_core::sim::ext_modules::client_reads;
    use vera20k_core::sim::intern::InternedId;
    use vera20k_core::sim::production::{
        ProductionCategory, placement_preview_for_owner_with_overlays, ready_buildings_for_owner,
    };
    use vera20k_core::sim::world::{FrameEffects, TickLane};
    use vera20k_core::skirmish_launch::LaunchCountry;

    /// The old seven-argument check for tests that only exercise selection or
    /// control groups: the seat's order-mode and planning state start fresh.
    fn check_options(
        scenario: &HeadlessScenario,
        seat: u32,
        actions: &[proto::Action],
        staged_commands: usize,
        raw_affects_selection: bool,
        selection: &mut SeatSelection,
        control_groups: &mut SeatControlGroups,
    ) -> Result<Vec<CheckedAction>, Vec<proto::ActionResult>> {
        let mut order_modes = SeatOrderModes::default();
        let mut planning = SeatPlanningMode::default();
        check_actions_with_options(
            scenario,
            seat,
            actions,
            staged_commands,
            raw_affects_selection,
            selection,
            control_groups,
            &mut order_modes,
            &mut planning,
            &PlanReservation::default(),
            &mut SeatSidebar::default(),
            &mut SeatCamera::default(),
        )
    }

    /// A command table row as the test writes it.
    #[derive(Clone)]
    struct OrderAction {
        id: u32,
        command: u32,
        target: Option<RawTarget>,
        value: Option<RawValue>,
        units: Vec<u64>,
    }

    impl OrderAction {
        fn new(id: u32, command: u32) -> Self {
            Self {
                id,
                command,
                target: None,
                value: None,
                units: Vec::new(),
            }
        }

        fn cell(mut self, x: u16, y: u16) -> Self {
            self.target = Some(RawTarget::Cell(proto::CellPoint {
                x: u32::from(x),
                y: u32::from(y),
            }));
            self
        }

        fn tag(mut self, tag: u64) -> Self {
            self.target = Some(RawTarget::UnitTag(tag));
            self
        }

        fn kind(mut self, name: &str) -> Self {
            self.value = Some(RawValue::Type(name.to_owned()));
            self
        }

        fn factory(mut self, kind: u32) -> Self {
            self.value = Some(RawValue::FactoryKind(kind));
            self
        }

        fn units(mut self, tags: &[u64]) -> Self {
            self.units = tags.to_vec();
            self
        }

        fn proto(self) -> proto::Action {
            proto::Action {
                action_id: self.id,
                camera_revision: 0,
                action: Some(proto::action::Action::Order(proto::ActionRawOrder {
                    command: self.command,
                    unit_tags: self.units,
                    target: self.target,
                    value: self.value,
                })),
            }
        }
    }

    fn cheer(id: u32) -> proto::Action {
        proto::Action {
            action_id: id,
            camera_revision: 0,
            action: Some(proto::action::Action::Cheer(proto::ActionCheer {})),
        }
    }

    fn resign(id: u32) -> proto::Action {
        proto::Action {
            action_id: id,
            camera_revision: 0,
            action: Some(proto::action::Action::Resign(proto::ActionResign {})),
        }
    }

    /// The seat's house, its starting MCV and that MCV's cell.
    fn group_action(id: u32, kind: proto::action_selection::Kind, slot: u32) -> proto::Action {
        proto::Action {
            action_id: id,
            camera_revision: 0,
            action: Some(proto::action::Action::Selection(proto::ActionSelection {
                kind: kind as i32,
                unit_tags: Vec::new(),
                additive: false,
                group: slot,
            })),
        }
    }

    fn seat_state(scenario: &HeadlessScenario) -> (InternedId, u64, (u16, u16)) {
        let sim = scenario.sim();
        let house = *sim.houses().order().first().expect("a seat house");
        let mcv = sim
            .entities()
            .values_sorted()
            .find(|entity| {
                entity.owner() == house && sim.interner().resolve(entity.type_ref()) == "AMCV"
            })
            .expect("the seat starts with an MCV");
        (
            house,
            mcv.stable_id(),
            (mcv.position.rx(), mcv.position.ry()),
        )
    }

    /// A live object of another house.
    fn foreign_tag(scenario: &HeadlessScenario, house: InternedId) -> u64 {
        scenario
            .sim()
            .entities()
            .values_sorted()
            .find(|entity| entity.owner() != house)
            .map(|entity| entity.stable_id())
            .expect("the match has another house's object")
    }

    /// An action's issue-time result, or its checked form.
    fn check(
        scenario: &HeadlessScenario,
        action: proto::Action,
    ) -> Result<Vec<CheckedAction>, Vec<proto::ActionResult>> {
        check_actions(scenario, 0, &[action])
    }

    fn camera_move_action(id: u32, point: proto::Point) -> proto::Action {
        proto::Action {
            action_id: id,
            camera_revision: 0,
            action: Some(proto::action::Action::CameraMove(proto::ActionCameraMove {
                target: Some(proto::action_camera_move::Target::Center(point)),
            })),
        }
    }

    /// RFC 0002 section 10 `ActionUI` (protocol 0.16): camera kinds and the
    /// armed input modes change only the seat's interface state and commit no
    /// command. The PlaceBeacon key refuses single-player and FireTacticalSW
    /// needs the phase 6 superweapon sidebar: both answer their refusal.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn action_ui_interface_keys_and_phase_six_refusals() {
        use vera20k_core::sim::seat_camera::{CameraView, SeatCamera};
        use vera20k_core::sim::seat_formation::FormationLocks;
        use vera20k_core::sim::seat_input_modes::SeatInputModes;
        use vera20k_core::sim::seat_radar::events::RadarEvents;
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (house, _, _) = seat_state(&scenario);
            let bounds = scenario.runtime.view().playfield_authority().0;
            let mut camera =
                SeatCamera::opening(scenario.sim(), house, CameraView::stock(), bounds);
            let opening = camera.position();
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            let mut modes = SeatOrderModes::default();
            let mut planning = SeatPlanningMode::default();
            let mut sidebar = SeatSidebar::default();
            let mut input_modes = SeatInputModes::default();
            let mut locks = FormationLocks::default();
            let mut radar = RadarEvents::default();
            let camera_action = |id: u32, kind: proto::action_camera::Kind| proto::Action {
                action_id: id,
                camera_revision: 0,
                action: Some(proto::action::Action::Camera(proto::ActionCamera {
                    kind: kind as i32,
                    slot: 0,
                    dx: 200,
                    dy: 120,
                })),
            };
            let mode_action =
                |id: u32, mode: proto::action_ui_mode::Mode, on: bool| proto::Action {
                    action_id: id,
                    camera_revision: 0,
                    action: Some(proto::action::Action::UiMode(proto::ActionUiMode {
                        mode: mode as i32,
                        on,
                    })),
                };
            let actions = vec![
                camera_action(1, proto::action_camera::Kind::BookmarkSet),
                camera_action(2, proto::action_camera::Kind::Scroll),
                camera_action(3, proto::action_camera::Kind::BookmarkRecall),
                camera_action(4, proto::action_camera::Kind::CenterBase),
                mode_action(5, proto::action_ui_mode::Mode::FormationLine, true),
                mode_action(6, proto::action_ui_mode::Mode::Ferry, true),
            ];
            let checked = check_actions_with_interface(
                &scenario,
                0,
                &actions,
                0,
                &[],
                false,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &PlanReservation::default(),
                &mut sidebar,
                &mut SeatTargeting::default(),
                &mut SeatBeacons::default(),
                &mut camera,
                &mut input_modes,
                &mut locks,
                &mut SeatAutomation::default(),
                &mut radar,
                SpatialCameraSetup::stock(),
                None,
                false,
            )
            .expect("interface actions are admitted");
            assert_eq!(checked.len(), actions.len());
            assert!(
                checked
                    .iter()
                    .all(|action| action.commands.is_empty()
                        && action.selection_command.is_none()),
                "camera and input-mode keys commit no command"
            );
            assert!(input_modes.formation_line());
            assert!(
                !input_modes.ferry(),
                "an empty selection arms no transport"
            );
            assert!(
                camera.bookmark(0).is_some(),
                "SetView1 stored the view cell"
            );
            assert_eq!(camera.position(), opening, "View1 recalled it");

            let beacon = proto::Action {
                action_id: 7,
                camera_revision: 0,
                action: Some(proto::action::Action::Mode(proto::ActionToggleMode {
                    mode: proto::action_toggle_mode::Mode::Beacon as i32,
                })),
            };
            let refused = check_actions_with_interface(
                &scenario,
                0,
                &[beacon],
                0,
                &[],
                false,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &PlanReservation::default(),
                &mut sidebar,
                &mut SeatTargeting::default(),
                &mut SeatBeacons::default(),
                &mut camera,
                &mut input_modes,
                &mut locks,
                &mut SeatAutomation::default(),
                &mut radar,
                SpatialCameraSetup::stock(),
                None,
                false,
            )
            .expect_err("the PlaceBeacon key refuses single-player");
            assert_eq!(
                refused[0].code,
                proto::ActionResultCode::ActionResultNotPermitted as i32
            );
            assert!(!modes.beacon());

            let fire = proto::Action {
                action_id: 8,
                camera_revision: 0,
                action: Some(proto::action::Action::FireTacticalSw(
                    proto::ActionFireTacticalSw { index: 0 },
                )),
            };
            let refused = check_actions_with_interface(
                &scenario,
                0,
                &[fire],
                0,
                &[],
                false,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &PlanReservation::default(),
                &mut sidebar,
                &mut SeatTargeting::default(),
                &mut SeatBeacons::default(),
                &mut camera,
                &mut input_modes,
                &mut locks,
                &mut SeatAutomation::default(),
                &mut radar,
                SpatialCameraSetup::stock(),
                None,
                false,
            )
            .expect_err("the superweapon sidebar is phase 6");
            assert_eq!(
                refused[0].code,
                proto::ActionResultCode::ActionResultNotSupported as i32
            );
        });
    }

    /// `MODE_FORMATION_LOCK` runs the client's toggle: fewer than two units
    /// do nothing, two lock, a second press unlocks, and `off` unlocks.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn formation_lock_mode_runs_the_clients_toggle() {
        use vera20k_core::sim::seat_formation::FormationLocks;
        use vera20k_core::sim::seat_input_modes::SeatInputModes;
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, mcv, (mx, my)) = seat_state(&scenario);
            let owner = scenario.sim().interner().resolve(house).to_owned();
            let rules = &scenario.runtime.resources.rules;
            let gi = scenario
                .runtime
                .simulation
                .spawn_object("E1", &owner, mx + 2, my, 0, rules)
                .expect("a second unit");
            let mut selection = SeatSelection::default();
            let mut locks = FormationLocks::default();
            let mut input_modes = SeatInputModes::default();
            check_interface_actions(
                &scenario,
                &[selection_action(
                    1,
                    proto::action_selection::Kind::Tags,
                    &[mcv],
                    false,
                )],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("one unit selects");
            check_interface_actions(
                &scenario,
                &[ui_mode_action(
                    2,
                    proto::action_ui_mode::Mode::FormationLock,
                    true,
                )],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("a single unit's lock key does nothing");
            assert!(
                !locks.is_one_formation(&[mcv]),
                "fewer than two units cannot be locked"
            );
            check_interface_actions(
                &scenario,
                &[selection_action(
                    3,
                    proto::action_selection::Kind::Tags,
                    &[mcv, gi],
                    false,
                )],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("both units select");
            check_interface_actions(
                &scenario,
                &[ui_mode_action(
                    4,
                    proto::action_ui_mode::Mode::FormationLock,
                    true,
                )],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("the lock key locks the pair");
            assert!(locks.is_one_formation(&[mcv, gi]));
            check_interface_actions(
                &scenario,
                &[ui_mode_action(
                    5,
                    proto::action_ui_mode::Mode::FormationLock,
                    true,
                )],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("the next press unlocks");
            assert!(!locks.is_one_formation(&[mcv, gi]));
            check_interface_actions(
                &scenario,
                &[ui_mode_action(
                    6,
                    proto::action_ui_mode::Mode::FormationLock,
                    true,
                )],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("lock again");
            assert!(locks.is_one_formation(&[mcv, gi]));
            check_interface_actions(
                &scenario,
                &[ui_mode_action(
                    7,
                    proto::action_ui_mode::Mode::FormationLock,
                    false,
                )],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("off unlocks");
            assert!(!locks.is_one_formation(&[mcv, gi]));
        });
    }

    /// `MODE_GUARD_ZONE` arms for a selected factory too: the client's
    /// `find_selected_guard_candidates` accepts `factory_kind` as well as a
    /// mobile unit.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_guard_zone_arms_for_a_factory_selection() {
        use vera20k_core::sim::seat_formation::FormationLocks;
        use vera20k_core::sim::seat_input_modes::SeatInputModes;
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, _, (mx, my)) = seat_state(&scenario);
            let owner = scenario.sim().interner().resolve(house).to_owned();
            let rules = &scenario.runtime.resources.rules;
            // A building needs a free foundation: try cells around the MCV.
            let factory = [(2i16, 0i16), (0, 3), (4, 0), (0, -4), (5, 5)]
                .into_iter()
                .find_map(|(dx, dy)| {
                    let x = mx.checked_add_signed(dx)?;
                    let y = my.checked_add_signed(dy)?;
                    scenario
                        .runtime
                        .simulation
                        .spawn_object("GAPILE", &owner, x, y, 0, rules)
                })
                .expect("a factory");
            let mut selection = SeatSelection::default();
            let mut locks = FormationLocks::default();
            let mut input_modes = SeatInputModes::default();
            check_interface_actions(
                &scenario,
                &[
                    selection_action(
                        1,
                        proto::action_selection::Kind::Tags,
                        &[factory],
                        false,
                    ),
                    ui_mode_action(2, proto::action_ui_mode::Mode::GuardZone, true),
                ],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("the factory is selectable");
            assert!(
                input_modes.guard_zone(),
                "a selected factory arms the guard zone"
            );
        });
    }

    /// An ordinary (non-planning) smart ground move reads the seat's
    /// formation locks: a locked pair keeps its offsets, an unlocked pair
    /// takes the stock group destination.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn an_ordinary_smart_move_reads_the_seats_formation_locks() {
        use vera20k_core::sim::seat_formation::FormationLocks;
        use vera20k_core::sim::seat_input_modes::SeatInputModes;
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, mcv, (mx, my)) = seat_state(&scenario);
            let owner = scenario.sim().interner().resolve(house).to_owned();
            let rules = &scenario.runtime.resources.rules;
            let gi = scenario
                .runtime
                .simulation
                .spawn_object("E1", &owner, mx + 2, my, 0, rules)
                .expect("a second unit");
            let click = proto::Action {
                action_id: 1,
                camera_revision: 0,
                action: Some(proto::action::Action::Smart(proto::ActionSmart {
                    unit_tags: vec![mcv, gi],
                    target: Some(proto::action_smart::Target::Cell(proto::CellPoint {
                        x: u32::from(mx + 6),
                        y: u32::from(my),
                    })),
                    ..Default::default()
                })),
            };
            let commands = |checked: &[CheckedAction]| -> Vec<String> {
                checked[0]
                    .commands
                    .iter()
                    .map(|command| format!("{command:?}"))
                    .collect()
            };
            let mut selection = SeatSelection::default();
            let mut locks = FormationLocks::default();
            let mut input_modes = SeatInputModes::default();
            let unlocked = check_interface_actions(
                &scenario,
                std::slice::from_ref(&click),
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("an unlocked move");
            let mut selection = SeatSelection::default();
            let mut locks = FormationLocks::default();
            locks.lock(&[
                (mcv, (i32::from(mx), i32::from(my))),
                (gi, (i32::from(mx + 2), i32::from(my))),
            ]);
            let mut input_modes = SeatInputModes::default();
            let locked = check_interface_actions(
                &scenario,
                std::slice::from_ref(&click),
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("a locked move");
            assert_eq!(
                commands(&unlocked).len(),
                commands(&locked).len(),
                "one order per unit"
            );
            assert_ne!(
                commands(&unlocked),
                commands(&locked),
                "the locked offsets reach the move"
            );
        });
    }

    /// `MODE_FERRY` and `MODE_GUARD_ZONE` arm only with an eligible selection
    /// and disarm each other, as the client's keys do.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn ferry_and_guard_zone_arm_only_with_an_eligible_selection() {
        use vera20k_core::sim::seat_formation::FormationLocks;
        use vera20k_core::sim::seat_input_modes::SeatInputModes;
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, mcv, (mx, my)) = seat_state(&scenario);
            let owner = scenario.sim().interner().resolve(house).to_owned();
            let rules = &scenario.runtime.resources.rules;
            let transport = scenario
                .runtime
                .simulation
                .spawn_object("BFRT", &owner, mx + 2, my, 0, rules)
                .expect("a transport");
            let gi = scenario
                .runtime
                .simulation
                .spawn_object("E1", &owner, mx + 3, my, 0, rules)
                .expect("an armed unit");
            let mut selection = SeatSelection::default();
            let mut locks = FormationLocks::default();
            let mut input_modes = SeatInputModes::default();
            let select = |id: u32, tags: &[u64]| {
                selection_action(id, proto::action_selection::Kind::Tags, tags, false)
            };
            let ferry = |id: u32, on: bool| {
                ui_mode_action(id, proto::action_ui_mode::Mode::Ferry, on)
            };
            let guard = |id: u32, on: bool| {
                ui_mode_action(id, proto::action_ui_mode::Mode::GuardZone, on)
            };
            check_interface_actions(
                &scenario,
                &[select(1, &[mcv]), ferry(2, true)],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("a non-transport arms nothing");
            assert!(!input_modes.ferry(), "the MCV is not a transport");
            check_interface_actions(
                &scenario,
                &[select(3, &[transport]), ferry(4, true)],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("a transport arms the ferry");
            assert!(input_modes.ferry());
            check_interface_actions(
                &scenario,
                &[select(5, &[mcv]), guard(6, true)],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("an ineligible selection disarms the ferry and arms no guard zone");
            assert!(!input_modes.guard_zone() && !input_modes.ferry());
            check_interface_actions(
                &scenario,
                &[select(7, &[gi]), guard(8, true)],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("an armed unit arms the guard zone");
            assert!(input_modes.guard_zone() && !input_modes.ferry());
            check_interface_actions(
                &scenario,
                &[select(9, &[transport, gi]), ferry(10, true)],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("the ferry arms and disarms the guard zone");
            assert!(input_modes.ferry() && !input_modes.guard_zone());
            check_interface_actions(
                &scenario,
                &[guard(11, true)],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("the guard zone arms and disarms the ferry");
            assert!(input_modes.guard_zone() && !input_modes.ferry());
        });
    }

    /// `MODE_GUARD_SUPPORT` is the Guard key on support buildings
    /// (`guard_zone::try_support_hotkey_pressed`): a selection of a support
    /// building arms the Support click and disarms the Ferry; one that holds
    /// a unit taking retail AreaGuard arms nothing; `off` drops it.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn the_guard_key_arms_the_support_click_for_support_buildings_only() {
        use vera20k_core::sim::seat_formation::FormationLocks;
        use vera20k_core::sim::seat_input_modes::SeatInputModes;
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, _, (mx, my)) = seat_state(&scenario);
            let owner = scenario.sim().interner().resolve(house).to_owned();
            let rules = &scenario.runtime.resources.rules;
            let silo = scenario
                .runtime
                .simulation
                .spawn_object("NAMISL", &owner, mx + 6, my + 6, 0, rules)
                .expect("a missile silo");
            let gi = scenario
                .runtime
                .simulation
                .spawn_object("E1", &owner, mx + 3, my, 0, rules)
                .expect("an armed unit");
            let mut selection = SeatSelection::default();
            let mut locks = FormationLocks::default();
            let mut input_modes = SeatInputModes::default();
            let select = |id: u32, tags: &[u64]| {
                selection_action(id, proto::action_selection::Kind::Tags, tags, false)
            };
            let support = |id: u32, on: bool| {
                ui_mode_action(id, proto::action_ui_mode::Mode::GuardSupport, on)
            };
            check_interface_actions(
                &scenario,
                &[select(1, &[silo, gi]), support(2, true)],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("admitted");
            assert_eq!(input_modes.guard_mode(), None, "the GI takes retail Guard");
            input_modes.set_ferry(true);
            check_interface_actions(
                &scenario,
                &[select(3, &[silo]), support(4, true)],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("admitted");
            assert_eq!(input_modes.guard_mode(), Some(GuardMode::Support));
            assert!(!input_modes.ferry(), "arming disarms the Ferry");
            check_interface_actions(
                &scenario,
                &[support(5, false)],
                &mut selection,
                &mut locks,
                &mut input_modes,
            )
            .expect("admitted");
            assert_eq!(input_modes.guard_mode(), None, "off drops it");
        });
    }

    /// The seat camera is interface state: a move clamps like the client's
    /// centring, is admitted without a command, and a refused batch moves
    /// nothing. The camera stays out of the command list.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_camera_move_clamps_and_a_refused_batch_moves_nothing() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (house, _, _) = seat_state(&scenario);
            let bounds = scenario.runtime.view().playfield_authority().0;
            let mut camera = vera20k_core::sim::seat_camera::SeatCamera::opening(
                scenario.sim(),
                house,
                vera20k_core::sim::seat_camera::CameraView::stock(),
                bounds,
            );
            let opening = camera.position();
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            let mut modes = SeatOrderModes::default();
            let mut planning = SeatPlanningMode::default();
            let mut sidebar = SeatSidebar::default();
            let far = proto::Point {
                x: 100_000,
                y: 100_000,
                z: 0,
            };
            let checked = check_actions_with_options(
                &scenario,
                0,
                &[camera_move_action(1, far)],
                0,
                false,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &PlanReservation::default(),
                &mut sidebar,
                &mut camera,
            )
            .expect("a camera move is admitted");
            assert!(
                checked[0].commands.is_empty(),
                "the camera is not a command"
            );
            assert_ne!(camera.position(), opening, "the admitted move commits");
            let (area_x, area_y, area_w, area_h) = vera20k_core::sim::seat_camera::shown_world_rect(
                vera20k_core::sim::seat_camera::tactical_scroll_rect(
                    bounds.expect("the map has LocalSize"),
                ),
            );
            let (origin_x, origin_y) = camera.world_origin();
            assert!(
                origin_x >= area_x && origin_x <= area_x + area_w,
                "the off-map target lands on the horizontal bound"
            );
            assert!(
                origin_y >= area_y && origin_y <= area_y + area_h,
                "the off-map target lands on the vertical bound"
            );
            let clamped = camera.position();
            // A batch with one refused action moves nothing.
            let refused = check_actions_with_options(
                &scenario,
                0,
                &[
                    camera_move_action(2, proto::Point { x: 0, y: 0, z: 0 }),
                    proto::Action {
                        action_id: 3,
                        camera_revision: 0,
                        action: Some(proto::action::Action::CameraMove(proto::ActionCameraMove {
                            target: None,
                        })),
                    },
                ],
                0,
                false,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &PlanReservation::default(),
                &mut sidebar,
                &mut camera,
            );
            assert!(refused.is_err(), "the target-less move refuses the batch");
            assert_eq!(camera.position(), clamped, "a refused batch moves nothing");
        });
    }

    /// KIND_GROUP_CENTER walks the group into the selection as the client's
    /// Centre does and centres the camera on the result. Offline, the walk's
    /// selection is the client's own `Command::Select`.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn group_centre_selects_and_centres_the_camera() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (house, mcv, _) = seat_state(&scenario);
            let bounds = scenario.runtime.view().playfield_authority().0;
            let mut camera = vera20k_core::sim::seat_camera::SeatCamera::opening(
                scenario.sim(),
                house,
                vera20k_core::sim::seat_camera::CameraView::stock(),
                bounds,
            );
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            groups.assign(0, [mcv]);
            let mut modes = SeatOrderModes::default();
            let mut planning = SeatPlanningMode::default();
            let mut sidebar = SeatSidebar::default();
            let mcv_coord = {
                let entity = scenario.sim().entities().get(mcv).expect("the MCV");
                vera20k_core::sim::seat_camera::entity_lepton_coord(scenario.sim(), entity)
            };
            let expected = vera20k_core::util::lepton::absolute_leptons_to_screen(
                mcv_coord.0,
                mcv_coord.1,
                mcv_coord.2,
            );
            let checked = check_actions_with_options(
                &scenario,
                0,
                &[group_action(
                    1,
                    proto::action_selection::Kind::GroupCenter,
                    0,
                )],
                0,
                false,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &PlanReservation::default(),
                &mut sidebar,
                &mut camera,
            )
            .expect("the group centre is admitted");
            assert!(
                checked[0]
                    .commands
                    .iter()
                    .any(|command| matches!(command, Command::Select { .. })),
                "an offline centre sends the client's Select"
            );
            let centre = camera.centre_world();
            assert!(
                (centre.0 - expected.0).abs() <= 150.0 && (centre.1 - expected.1).abs() <= 150.0,
                "the camera centres on the group's native centroid, within the clamp"
            );
        });
    }

    fn codes(results: &[proto::ActionResult]) -> Vec<i32> {
        results.iter().map(|result| result.code).collect()
    }

    #[test]
    #[ignore = "requires the retail install: RA2_DIR with XMP29U2.MAP"]
    fn smart_rejects_another_houses_unit_as_an_actor() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (house, _, (x, y)) = seat_state(&scenario);
            let foreign = foreign_tag(&scenario, house);
            let action = proto::Action {
                action_id: 1,
                camera_revision: 0,
                action: Some(proto::action::Action::Smart(proto::ActionSmart {
                    unit_tags: vec![foreign],
                    target: Some(proto::action_smart::Target::Cell(proto::CellPoint {
                        x: u32::from(x),
                        y: u32::from(y),
                    })),
                    modifiers: None,
                    fallback_cell: None,
                })),
            };
            let failures = check(&scenario, action).expect_err("foreign actor is refused");
            assert_eq!(
                codes(&failures),
                vec![proto::ActionResultCode::ActionResultInvalidArgument as i32]
            );
        });
    }

    #[test]
    #[ignore = "requires the retail install: RA2_DIR with XMP29U2.MAP"]
    fn earlier_staged_commands_reserve_capacity_for_the_whole_batch() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let mut ledger = crate::raw::ledger::ActionLedger::default();
            ledger.stage(check_actions(&scenario, 0, &[cheer(1)]).unwrap(), 0, false);
            let capacity = frame_command_capacity(scenario.sim());
            let actions: Vec<_> = (0..capacity).map(|id| cheer(id as u32 + 2)).collect();
            let failures =
                check_actions_with_staged(&scenario, 0, &actions, ledger.staged_command_count())
                    .expect_err("the staged command leaves too little room for the batch");
            assert!(failures.iter().all(
                |result| result.code == proto::ActionResultCode::ActionResultRateLimited as i32
            ));
        });
    }

    #[test]
    #[ignore = "requires the retail install: RA2_DIR with XMP29U2.MAP"]
    fn smart_unreadable_object_uses_only_its_fallback_cell() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (_, mcv, (x, y)) = seat_state(&scenario);
            let point = proto::CellPoint {
                x: u32::from(x),
                y: u32::from(y),
            };
            let make = |target, fallback_cell| proto::Action {
                action_id: 1,
                camera_revision: 0,
                action: Some(proto::action::Action::Smart(proto::ActionSmart {
                    unit_tags: vec![mcv],
                    target: Some(target),
                    modifiers: None,
                    fallback_cell,
                })),
            };
            let direct = check(
                &scenario,
                make(proto::action_smart::Target::Cell(point.clone()), None),
            )
            .expect("the cell is valid");
            let fallback = check(
                &scenario,
                make(proto::action_smart::Target::UnitTag(u64::MAX), Some(point)),
            )
            .expect("the fallback is valid");
            assert_eq!(direct[0].commands, fallback[0].commands);
            assert_eq!(direct[0].units, fallback[0].units);
        });
    }

    #[test]
    #[ignore = "requires the retail install: RA2_DIR with XMP29U2.MAP"]
    fn smart_missing_or_unreadable_target_rejects_the_whole_batch() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (_, mcv, _) = seat_state(&scenario);
            for target in [None, Some(proto::action_smart::Target::UnitTag(u64::MAX))] {
                let expected = if target.is_none() {
                    proto::ActionResultCode::ActionResultInvalidArgument
                } else {
                    proto::ActionResultCode::ActionResultInvalidTarget
                };
                let smart = proto::Action {
                    action_id: 2,
                    camera_revision: 0,
                    action: Some(proto::action::Action::Smart(proto::ActionSmart {
                        unit_tags: vec![mcv],
                        target,
                        modifiers: None,
                        fallback_cell: None,
                    })),
                };
                let failures = check_actions(&scenario, 0, &[cheer(1), smart])
                    .expect_err("the batch is rejected");
                assert_eq!(
                    codes(&failures),
                    vec![
                        proto::ActionResultCode::ActionResultBatchRejected as i32,
                        expected as i32,
                    ]
                );
            }
        });
    }

    /// Issue the action, seal it, and run the next frame with the receiver's
    /// verdict observed (E4, `FrameEffects::with_command_outcome`).
    fn run_action(
        scenario: &mut HeadlessScenario,
        action: proto::Action,
    ) -> Vec<(Command, Result<(), CommandRefusal>)> {
        let checked = check_actions(scenario, 0, &[action]).expect("the action is admitted");
        let house = scenario.sim().houses().order()[0];
        let tick = scenario.sim().session().tick() + 1;
        let envelopes: Vec<CommandEnvelope> = checked
            .iter()
            .flat_map(|checked| {
                checked
                    .commands
                    .iter()
                    .cloned()
                    .map(|command| CommandEnvelope::new(house, tick, command))
            })
            .collect();
        let mut seen = Vec::new();
        // The command step that takes this tick's commands may be the next
        // frame's.
        let frames: [&[CommandEnvelope]; 2] = [&envelopes, &[]];
        for commands in frames {
            if !seen.is_empty() {
                break;
            }
            let mut observer =
                |envelope: &CommandEnvelope,
                 _from_player: bool,
                 outcome: Result<(), CommandRefusal>| {
                    seen.push((envelope.payload.clone(), outcome));
                };
            let mut effects = FrameEffects::default().with_command_outcome(&mut observer);
            scenario
                .runtime
                .advance_frame(commands, SIM_TICK_MS, TickLane::Ordinary, &mut effects)
                .expect("the frame finishes");
        }
        seen
    }

    /// A cell where `GAPOWR` may be placed for `house`, near its yard.
    fn placement_cell(scenario: &HeadlessScenario, house: InternedId) -> (u16, u16) {
        let sim = scenario.sim();
        let rules = &scenario.runtime.resources.rules;
        let owner = sim.interner().resolve(house).to_owned();
        let (cx, cy) = sim
            .entities()
            .values_sorted()
            .find(|entity| {
                entity.owner() == house && sim.interner().resolve(entity.type_ref()) == "GACNST"
            })
            .map(|entity| (entity.position.rx(), entity.position.ry()))
            .expect("the house has a construction yard");
        let overlays = Some(rules.overlay_registry());
        for dy in 0..=32u16 {
            for dx in 0..=32u16 {
                let x = cx.saturating_sub(16).saturating_add(dx);
                let y = cy.saturating_sub(16).saturating_add(dy);
                let Some(preview) = placement_preview_for_owner_with_overlays(
                    sim,
                    rules,
                    sim.session().current_house(),
                    &owner,
                    "GAPOWR",
                    x,
                    y,
                    overlays,
                ) else {
                    continue;
                };
                if preview.valid && preview.in_build_area {
                    return (x, y);
                }
            }
        }
        panic!("no cell beside the base admits GAPOWR");
    }

    fn gapowr_ready(scenario: &HeadlessScenario, house: InternedId, gapowr: InternedId) -> bool {
        let sim = scenario.sim();
        let owner = sim.interner().resolve(house);
        ready_buildings_for_owner(
            sim.interner(),
            sim.production(),
            &scenario.runtime.resources.rules,
            owner,
        )
        .iter()
        .any(|ready| ready.type_id == gapowr)
    }

    /// Every command table row: each is either checked into commands for a
    /// suitable seat unit, target and value, or refused at issue with the
    /// protocol's own code; then `DeployMcv`, `QueueProduction` and
    /// `PlaceReadyBuilding` run through the receiver, and a placement with
    /// nothing ready reports the receiver's refusal.
    /// The sidebar's own press policy produces the client's native records,
    /// and the observation reports the same strip.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn sidebar_click_and_observation_follow_the_strip() {
        fixture::on_game_stack(|| {
            use vera20k_core::sim::seat_sidebar::{
                CameoId, DEFAULT_VISIBLE_ROWS, SeatSidebar, SidebarTab as Tab,
            };
            let scenario = fixture::alamo();
            let (house, _mcv, _cell) = seat_state(&scenario);
            let sim = scenario.sim();
            let rules = &scenario.runtime.resources.rules;
            let gapowr = sim
                .interner()
                .get("GAPOWR")
                .expect("retail America's power plant");
            let mut sidebar = SeatSidebar::default();
            let options = vec![vera20k_core::sim::production::BuildOption {
                type_id: gapowr,
                cost: 800,
                object_category: vera20k_core::rules::object_type::ObjectCategory::Building,
                queue_category: ProductionCategory::Building,
                enabled: true,
                at_build_limit: false,
                reason: None,
            }];
            let candidates = vera20k_core::sim::seat_sidebar::cameo_candidates(
                sim,
                rules,
                None,
                house,
                &options,
                &[],
            );
            sidebar.reconcile_cameos(
                house,
                &candidates,
                DEFAULT_VISIBLE_ROWS,
                &[gapowr],
                rules.ares(),
            );
            let (tab, type_id, index) = Tab::all()
                .into_iter()
                .find_map(|tab| {
                    sidebar
                        .cameo_strips()
                        .items(tab)
                        .iter()
                        .position(|cameo| matches!(cameo.id, CameoId::Object(_)))
                        .map(|index| {
                            let CameoId::Object(type_id) =
                                sidebar.cameo_strips().items(tab)[index].id
                            else {
                                unreachable!()
                            };
                            (tab, type_id, index)
                        })
                })
                .expect("the seat starts with a build cameo");
            let click = |id: u32, button: proto::CameoButton| proto::Action {
                action_id: id,
                camera_revision: 0,
                action: Some(proto::action::Action::CameoClick(proto::ActionCameoClick {
                    tab: crate::session::sidebar_tab_proto(tab) as i32,
                    index: index as u32,
                    button: button as i32,
                })),
            };
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            let mut modes = SeatOrderModes::default();
            let mut planning = SeatPlanningMode::default();
            let checked = check_actions_with_options(
                &scenario,
                0,
                &[click(1, proto::CameoButton::Left)],
                0,
                false,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &PlanReservation::default(),
                &mut sidebar,
                &mut SeatCamera::default(),
            )
            .expect("the cameo press is admitted");
            assert_eq!(checked[0].commands.len(), 1);
            let Command::SynchronizedRecord { record } = &checked[0].commands[0] else {
                panic!("a cameo press sends a native production record");
            };
            // EventClass type 14 is PRODUCE.
            assert_eq!(record.bytes().first(), Some(&14));
            let observed = sidebar
                .observe(
                    sim,
                    rules,
                    house,
                    DEFAULT_VISIBLE_ROWS,
                    &SeatTargeting::default(),
                )
                .expect("the seat's strip is observable");
            assert!(
                observed.strips[tab.tab_index()]
                    .iter()
                    .any(|cameo| matches!(cameo.id, CameoId::Object(_)))
            );
        });
    }

    /// A superweapon cameo's left press is the game's own Super click
    /// (`SelectClass::Action 0x006AAE6D..0x006AAFB8`): an uncharged
    /// superweapon is refused NOT_READY and selects nothing.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn an_uncharged_superweapon_cameo_selects_nothing() {
        fixture::on_game_stack(|| {
            use vera20k_core::sim::seat_sidebar::{DEFAULT_VISIBLE_ROWS, SidebarTab as Tab};
            let mut scenario = fixture::alamo();
            let house = scenario.sim().houses().order()[0];
            let storm = scenario
                .sim()
                .interner()
                .get("LightningStormSpecial")
                .expect("retail's Weather Storm");
            let mut instance =
                vera20k_core::sim::superweapon::SuperWeaponInstance::new(storm, house, 0);
            instance.set_is_active_for_test(true);
            instance.set_is_ready_for_test(false);
            scenario
                .runtime
                .simulation
                .super_weapons_mut_for_test()
                .entry(house)
                .or_default()
                .insert(storm, instance);
            let sim = scenario.sim();
            let rules = &scenario.runtime.resources.rules;
            let supers =
                vera20k_core::sim::superweapon::superweapon_views_for_owner(sim, rules, &house);
            let candidates = vera20k_core::sim::seat_sidebar::cameo_candidates(
                sim,
                rules,
                None,
                house,
                &[],
                &supers,
            );
            let mut sidebar = SeatSidebar::default();
            sidebar.reconcile_cameos(house, &candidates, DEFAULT_VISIBLE_ROWS, &[], rules.ares());
            let index = sidebar
                .cameo_strips()
                .items(Tab::Defense)
                .iter()
                .position(|cameo| cameo.id == CameoId::SuperWeapon(storm))
                .expect("the storm's cameo");
            let press = proto::Action {
                action_id: 1,
                camera_revision: 0,
                action: Some(proto::action::Action::CameoClick(proto::ActionCameoClick {
                    tab: crate::session::sidebar_tab_proto(Tab::Defense) as i32,
                    index: index as u32,
                    button: proto::CameoButton::Left as i32,
                })),
            };
            let mut targeting = SeatTargeting::default();
            let refused = check_actions_with_interface(
                &scenario,
                0,
                &[press],
                0,
                &[],
                false,
                &mut SeatSelection::default(),
                &mut SeatControlGroups::default(),
                &mut SeatOrderModes::default(),
                &mut SeatPlanningMode::default(),
                &PlanReservation::default(),
                &mut sidebar,
                &mut targeting,
                &mut SeatBeacons::default(),
                &mut SeatCamera::default(),
                &mut SeatInputModes::default(),
                &mut FormationLocks::default(),
                &mut SeatAutomation::default(),
                &mut RadarEvents::default(),
                SpatialCameraSetup::stock(),
                None,
                false,
            )
            .expect_err("an uncharged superweapon cannot be selected");
            assert_eq!(
                refused[0].code,
                proto::ActionResultCode::ActionResultNotReady as i32
            );
            assert_eq!(targeting.armed_super_weapon_type(), None);
        });
    }

    /// NPatch (NPExt item 89): an API seat's Repair turn-on and its team
    /// recall, AddTeam and Center drop the selected superweapon as the
    /// windowed client's do, so it cannot fire on the next empty-selection
    /// release; a stock match keeps it, and Assign keeps it in both.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn npatch_mode_and_team_keys_drop_the_selected_superweapon() {
        fixture::on_game_stack(|| {
            use proto::action_selection::Kind;
            let mut scenario = fixture::alamo();
            let (house, _, (mx, my)) = seat_state(&scenario);
            let owner = scenario.sim().interner().resolve(house).to_owned();
            let rules = &scenario.runtime.resources.rules;
            [(2i16, 0i16), (0, 3), (4, 0), (0, -4), (5, 5)]
                .into_iter()
                .find_map(|(dx, dy)| {
                    let x = mx.checked_add_signed(dx)?;
                    let y = my.checked_add_signed(dy)?;
                    scenario
                        .runtime
                        .simulation
                        .spawn_object("GAPOWR", &owner, x, y, 0, rules)
                })
                .expect("a power plant");
            fixture::run(&mut scenario, 1);
            assert!(seat_order_modes::house_has_manageable_building(
                scenario.sim(),
                house
            ));
            let superweapon = scenario
                .runtime
                .resources
                .rules
                .super_weapon_order
                .first()
                .cloned()
                .expect("retail superweapons");
            let repair = proto::Action {
                action_id: 1,
                camera_revision: 0,
                action: Some(proto::action::Action::Mode(proto::ActionToggleMode {
                    mode: proto::action_toggle_mode::Mode::Repair as i32,
                })),
            };
            let cases = [
                (repair, true),
                (selection_action(1, Kind::GroupRecall, &[], false), true),
                (
                    selection_action(1, Kind::GroupRecallAdditive, &[], false),
                    true,
                ),
                (selection_action(1, Kind::GroupCenter, &[], false), true),
                (selection_action(1, Kind::GroupAssign, &[], false), false),
            ];
            for npatch in [false, true] {
                scenario
                    .runtime
                    .resources_mut()
                    .rules
                    .set_npatch_fixes_for_test(npatch);
                for (action, drops) in &cases {
                    let mut targeting = SeatTargeting::default();
                    targeting.select_super_weapon(superweapon.clone());
                    check_actions_with_interface(
                        &scenario,
                        0,
                        std::slice::from_ref(action),
                        0,
                        &[],
                        false,
                        &mut SeatSelection::default(),
                        &mut SeatControlGroups::default(),
                        &mut SeatOrderModes::default(),
                        &mut SeatPlanningMode::default(),
                        &PlanReservation::default(),
                        &mut SeatSidebar::default(),
                        &mut targeting,
                        &mut SeatBeacons::default(),
                        &mut SeatCamera::default(),
                        &mut SeatInputModes::default(),
                        &mut FormationLocks::default(),
                        &mut SeatAutomation::default(),
                        &mut RadarEvents::default(),
                        SpatialCameraSetup::stock(),
                        None,
                        false,
                    )
                    .expect("the key is admitted");
                    assert_eq!(
                        targeting.armed_super_weapon_type().is_none(),
                        npatch && *drops,
                        "npatch {npatch}: {action:?}"
                    );
                }
            }
        });
    }

    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn order_table() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, mcv, (mx, my)) = seat_state(&scenario);
            let gapowr = scenario
                .sim()
                .interner()
                .get("GAPOWR")
                .expect("retail America's power plant");
            let superweapon = scenario
                .runtime
                .resources
                .rules
                .super_weapon_order
                .first()
                .cloned()
                .expect("retail superweapons");

            // Rows 0 to 31, 15 excepted (it is not supported) and 12 checked
            // below: with no construction yard the seat may build nowhere.
            let rows = vec![
                OrderAction::new(0, 0).cell(mx, my).units(&[mcv]),
                OrderAction::new(1, 1).tag(mcv).units(&[mcv]),
                OrderAction::new(2, 2).units(&[mcv]),
                OrderAction::new(3, 3).tag(mcv).units(&[mcv]),
                OrderAction::new(4, 4).cell(mx, my).units(&[mcv]),
                OrderAction::new(5, 5).cell(mx, my).units(&[mcv]),
                OrderAction::new(6, 6).units(&[mcv]),
                OrderAction::new(7, 7).units(&[mcv]),
                OrderAction::new(8, 8).cell(mx, my).units(&[mcv]),
                OrderAction::new(9, 9).kind("GAPOWR"),
                OrderAction::new(10, 10).kind("GAPOWR"),
                OrderAction::new(11, 11).kind("GAPOWR"),
                OrderAction::new(13, 13).units(&[mcv]),
                OrderAction::new(14, 14).units(&[mcv]),
                OrderAction::new(16, 16).units(&[mcv]),
                OrderAction::new(17, 17).tag(mcv).units(&[mcv]),
                OrderAction::new(18, 18).tag(mcv).units(&[mcv]),
                OrderAction::new(19, 19).cell(mx, my).kind(&superweapon),
                OrderAction::new(20, 20).units(&[mcv]),
                OrderAction::new(21, 21).cell(mx, my).units(&[mcv]),
                OrderAction::new(22, 22).cell(mx, my),
                OrderAction::new(23, 23).units(&[mcv]),
                OrderAction::new(24, 24).units(&[mcv]),
                OrderAction::new(25, 25).tag(mcv).units(&[mcv]),
                OrderAction::new(26, 26).cell(mx, my).units(&[mcv]),
                OrderAction::new(27, 27).factory(3),
                OrderAction::new(28, 28).factory(1).units(&[mcv]),
                OrderAction::new(29, 29).tag(mcv).units(&[mcv]),
                OrderAction::new(30, 30).kind("GAPOWR"),
                OrderAction::new(31, 31).factory(3),
            ];
            let actions: Vec<proto::Action> = rows.iter().map(|row| row.clone().proto()).collect();
            let checked = check_actions(&scenario, 0, &actions).expect("every row checks");
            assert_eq!(checked.len(), rows.len());
            for (checked, row) in checked.iter().zip(&rows) {
                assert_eq!(checked.action.action_id, row.id);
                assert!(
                    !checked.commands.is_empty(),
                    "row {} became no command",
                    row.command
                );
                if row.units.is_empty() {
                    assert!(
                        checked.units.is_empty(),
                        "row {} is house-wide",
                        row.command
                    );
                } else {
                    assert_eq!(checked.units, vec![mcv], "row {}", row.command);
                }
            }
            let commands = |id: u32| {
                checked
                    .iter()
                    .find(|checked| checked.action.action_id == id)
                    .map(|checked| checked.commands.clone())
                    .expect("the row was checked")
            };
            assert_eq!(
                commands(0),
                vec![Command::Move {
                    entity_id: mcv,
                    target_rx: mx,
                    target_ry: my,
                }]
            );
            assert_eq!(commands(2), vec![Command::Stop { entity_id: mcv }]);
            assert_eq!(commands(6), vec![Command::DeployMcv { entity_id: mcv }]);
            assert_eq!(
                commands(7),
                vec![Command::UndeployBuilding { entity_id: mcv }]
            );
            assert_eq!(
                commands(8),
                vec![Command::SetRally {
                    rx: mx,
                    ry: my,
                    producer_ids: vec![mcv],
                }]
            );
            assert_eq!(
                commands(9),
                vec![Command::QueueProduction { type_id: gapowr }]
            );
            // Row 12 holds the seat to the client's own local refusal
            // (`BandBox_LeftUp 0x004ABAA4`): outside its build area the
            // placement is CANNOT_PLACE at issue, never sent.
            let refused = check_actions(
                &scenario,
                0,
                &[OrderAction::new(12, 12).cell(mx, my).kind("GAPOWR").proto()],
            )
            .expect_err("a placement outside the build area is refused");
            assert_eq!(
                refused[0].code,
                proto::ActionResultCode::ActionResultCannotPlace as i32
            );
            // The placement owner reads the seat's own shroud: with another
            // house standing as the session's current house, the seat still
            // may not place where its own map is unexplored.
            {
                let view = seat_view(&scenario, Reader::Seat(0));
                let (at, other) = scenario
                    .sim()
                    .entities()
                    .values_sorted()
                    .filter(|entity| entity.owner() != house)
                    .map(|entity| ((entity.position.rx(), entity.position.ry()), entity.owner()))
                    .find(|&((rx, ry), _)| {
                        super::super::observe::read(&view, client_cell_ref(rx, ry), "Revealed")
                            == Some(0)
                    })
                    .expect("another house stands under the seat's shroud");
                scenario
                    .runtime
                    .simulation
                    .session_mut_for_test()
                    .set_current_house_for_test(Some(other));
                let visible = seat_targeting::foundation_visible(
                    &scenario.runtime.simulation,
                    &scenario.runtime.resources.rules,
                    house,
                    house,
                    "GAPOWR",
                    at,
                );
                scenario
                    .runtime
                    .simulation
                    .session_mut_for_test()
                    .set_current_house_for_test(Some(house));
                assert!(!visible, "the enemy base is under the seat's shroud");
            }
            assert_eq!(
                commands(27),
                vec![Command::PlaceProducedMobile {
                    category: ProductionCategory::Vehicle,
                }]
            );
            assert_eq!(
                commands(28),
                vec![Command::SetBuildingOnLine {
                    entity_id: mcv,
                    on: true,
                }]
            );
            assert_eq!(
                commands(29),
                vec![Command::ArchiveObject {
                    entity_id: mcv,
                    target_id: mcv,
                }]
            );
            assert_eq!(
                commands(30),
                vec![Command::CancelProductionByType {
                    type_id: gapowr,
                    all: true,
                }]
            );
            assert_eq!(
                commands(31),
                vec![Command::CycleProducerFocus {
                    category: ProductionCategory::Vehicle,
                }]
            );

            // Rows 28 and 31 take a plain number: 0 is off and Building,
            // not "no value".
            let off = check(
                &scenario,
                OrderAction::new(32, 28).factory(0).units(&[mcv]).proto(),
            )
            .expect("the off switch is admitted");
            assert_eq!(
                off[0].commands,
                vec![Command::SetBuildingOnLine {
                    entity_id: mcv,
                    on: false,
                }]
            );
            let producer = check(&scenario, OrderAction::new(33, 31).factory(0).proto())
                .expect("the building producer is admitted");
            assert_eq!(
                producer[0].commands,
                vec![Command::CycleProducerFocus {
                    category: ProductionCategory::Building,
                }]
            );

            // House actions, not orders.
            let house_actions = check_actions(&scenario, 0, &[cheer(40), resign(41)])
                .expect("the house actions are admitted");
            assert_eq!(house_actions[0].commands, vec![Command::Cheer]);
            assert!(house_actions[0].units.is_empty());
            assert_eq!(house_actions[1].commands, vec![Command::Destruct]);
            assert!(house_actions[1].units.is_empty());

            // The Allies box toggles another house's alliance (RFC 0002
            // section 8): another house is a valid player id, and the moved
            // gate admits the change in this skirmish.
            let other = scenario.add_human_house("SecondPlayer", LaunchCountry::Germany);
            let other_index = u32::try_from(
                scenario
                    .sim()
                    .houses()
                    .index_of(other)
                    .expect("the second house is in the order"),
            )
            .expect("a small house index");
            let diplomacy = |id: u32, player_id: u32| proto::Action {
                action_id: id,
                camera_revision: 0,
                action: Some(proto::action::Action::Diplomacy(proto::ActionDiplomacy {
                    player_id,
                })),
            };
            let admitted = check_actions(&scenario, 0, &[diplomacy(42, other_index)])
                .expect("the other house's Allies box is admitted");
            assert_eq!(
                admitted[0].commands,
                vec![Command::Ally {
                    house_index: other_index as i32,
                }]
            );
            assert!(admitted[0].units.is_empty());
            // Row 0 is the dialog's own row and shows no Allies box.
            let results = check(&scenario, diplomacy(43, 0))
                .expect_err("the seat's own row has no Allies box");
            assert_eq!(
                codes(&results),
                vec![proto::ActionResultCode::ActionResultNotPermitted as i32]
            );
            // A player id the match does not have is malformed.
            let results =
                check(&scenario, diplomacy(44, 0xFFFF)).expect_err("the unknown house is refused");
            assert_eq!(
                codes(&results),
                vec![proto::ActionResultCode::ActionResultInvalidArgument as i32]
            );
            // The computer's row shows a disabled box: a player cannot ally
            // with a house no human controls.
            let results = check(&scenario, diplomacy(45, 1))
                .expect_err("the computer's Allies box is disabled");
            assert_eq!(
                codes(&results),
                vec![proto::ActionResultCode::ActionResultNotPermitted as i32]
            );

            // A batch over the frame's command list is refused whole.
            let over = u32::try_from(SINGLE_PLAYER_COMMAND_CAPACITY).expect("a small capacity") + 1;
            let batch: Vec<proto::Action> = (0..over).map(|id| cheer(id + 1_000)).collect();
            let results =
                check_actions(&scenario, 0, &batch).expect_err("the batch exceeds the capacity");
            assert_eq!(results.len(), over as usize);
            assert!(
                results
                    .iter()
                    .all(|result| result.code
                        == proto::ActionResultCode::ActionResultRateLimited as i32),
                "every action of the refused batch is RateLimited"
            );

            // Row 15 is not supported, and neither is a row the table lacks.
            for action in [
                OrderAction::new(50, 15).units(&[mcv]).proto(),
                OrderAction::new(51, 40).units(&[mcv]).proto(),
            ] {
                let results = check(&scenario, action).expect_err("row 15 is not supported");
                assert_eq!(
                    codes(&results),
                    vec![proto::ActionResultCode::ActionResultNotSupported as i32]
                );
            }

            // A duplicate tag counts once.
            let duplicate = check(
                &scenario,
                OrderAction::new(52, 2).units(&[mcv, mcv]).proto(),
            )
            .expect("the duplicate is admitted");
            assert_eq!(duplicate[0].units, vec![mcv]);
            assert_eq!(duplicate[0].commands.len(), 1);

            // A foreign or gone unit is not the seat's object.
            let foreign = foreign_tag(&scenario, house);
            let results = check(&scenario, OrderAction::new(53, 2).units(&[foreign]).proto())
                .expect_err("a foreign unit is refused");
            assert_eq!(
                codes(&results),
                vec![proto::ActionResultCode::ActionResultInvalidArgument as i32]
            );

            // A target the seat cannot read is InvalidTarget, whether hidden
            // or never there.
            let results = check(
                &scenario,
                OrderAction::new(54, 3)
                    .tag(1u64 << 40)
                    .units(&[mcv])
                    .proto(),
            )
            .expect_err("an unknown target is refused");
            assert_eq!(
                codes(&results),
                vec![proto::ActionResultCode::ActionResultInvalidTarget as i32]
            );
            let enemy = foreign_tag(&scenario, house);
            if !client_reads::sees_object(
                &seat_view(&scenario, Reader::Seat(0)),
                i64::try_from(enemy).expect("a small tag"),
            ) {
                let results = check(
                    &scenario,
                    OrderAction::new(55, 3).tag(enemy).units(&[mcv]).proto(),
                )
                .expect_err("a hidden target is refused");
                assert_eq!(
                    codes(&results),
                    vec![proto::ActionResultCode::ActionResultInvalidTarget as i32]
                );
            }

            // Malformed rows: a missing target, a value where none fits, and
            // an unknown type.
            for action in [
                OrderAction::new(56, 0).units(&[mcv]).proto(),
                OrderAction::new(57, 9).factory(3).proto(),
                OrderAction::new(58, 9).kind("NOSUCHTYPE").proto(),
                OrderAction::new(59, 12).factory(3).proto(),
            ] {
                let results = check(&scenario, action).expect_err("the row is malformed");
                assert_eq!(
                    codes(&results),
                    vec![proto::ActionResultCode::ActionResultInvalidArgument as i32]
                );
            }

            // One failed action rejects the rest of its batch, in order.
            let batch = check_actions(
                &scenario,
                0,
                &[
                    OrderAction::new(60, 2).units(&[mcv]).proto(),
                    OrderAction::new(61, 15).units(&[mcv]).proto(),
                    OrderAction::new(62, 2).units(&[foreign]).proto(),
                ],
            )
            .expect_err("the batch has a refused action");
            assert_eq!(
                codes(&batch),
                vec![
                    proto::ActionResultCode::ActionResultBatchRejected as i32,
                    proto::ActionResultCode::ActionResultNotSupported as i32,
                    proto::ActionResultCode::ActionResultInvalidArgument as i32,
                ]
            );
            assert_eq!(
                batch
                    .iter()
                    .map(|result| result.action_id)
                    .collect::<Vec<_>>(),
                vec![60, 61, 62]
            );

            // DeployMcv executes: the MCV becomes the seat's construction
            // yard, through the same receiver a player's click reaches.
            let seen = run_action(&mut scenario, OrderAction::new(70, 6).units(&[mcv]).proto());
            assert_eq!(
                seen,
                vec![(Command::DeployMcv { entity_id: mcv }, Ok(()))],
                "the MCV deploys"
            );
            // The receiver starts the deploy; the yard stands once the MCV
            // has unpacked, some frames later.
            let owns_yard = |scenario: &HeadlessScenario| {
                scenario.sim().entities().values_sorted().any(|entity| {
                    entity.owner() == house
                        && scenario.sim().interner().resolve(entity.type_ref()) == "GACNST"
                })
            };
            let mut waited = 0;
            while !owns_yard(&scenario) && waited < 600 {
                fixture::run(&mut scenario, 1);
                waited += 1;
            }
            assert!(
                owns_yard(&scenario),
                "the seat owns a construction yard after the deploy"
            );

            // QueueProduction executes once the yard is online; retry while
            // its build-up still refuses the order as a prerequisite.
            let mut queued = false;
            for _ in 0..900 {
                let seen = run_action(
                    &mut scenario,
                    OrderAction::new(71, 9).kind("GAPOWR").proto(),
                );
                if seen.iter().any(|(_, outcome)| outcome.is_ok()) {
                    queued = true;
                    break;
                }
            }
            assert!(queued, "the construction yard never accepted GAPOWR");

            // Wait for the product.
            let mut frames = 0;
            while !gapowr_ready(&scenario, house, gapowr) {
                fixture::run(&mut scenario, 1);
                frames += 1;
                assert!(frames < 3000, "GAPOWR never finished building");
            }

            // PlaceReadyBuilding executes at a free cell beside the base.
            let (px, py) = placement_cell(&scenario, house);
            let seen = run_action(
                &mut scenario,
                OrderAction::new(72, 12).cell(px, py).kind("GAPOWR").proto(),
            );
            assert_eq!(
                seen,
                vec![(
                    Command::PlaceReadyBuilding {
                        type_id: gapowr,
                        rx: px,
                        ry: py,
                    },
                    Ok(()),
                )],
                "the ready GAPOWR is placed"
            );

            // Nothing is ready now: the receiver's own reason comes back.
            let seen = run_action(
                &mut scenario,
                OrderAction::new(73, 12).cell(px, py).kind("GAPOWR").proto(),
            );
            assert_eq!(
                seen,
                vec![(
                    Command::PlaceReadyBuilding {
                        type_id: gapowr,
                        rx: px,
                        ry: py,
                    },
                    Err(CommandRefusal::NotReady),
                )],
                "a placement with nothing ready is refused"
            );
        });
    }
    fn selection_action(
        id: u32,
        kind: proto::action_selection::Kind,
        tags: &[u64],
        additive: bool,
    ) -> proto::Action {
        proto::Action {
            action_id: id,
            camera_revision: 0,
            action: Some(proto::action::Action::Selection(proto::ActionSelection {
                kind: kind as i32,
                unit_tags: tags.to_vec(),
                additive,
                group: 0,
            })),
        }
    }

    fn ui_mode_action(id: u32, mode: proto::action_ui_mode::Mode, on: bool) -> proto::Action {
        proto::Action {
            action_id: id,
            camera_revision: 0,
            action: Some(proto::action::Action::UiMode(proto::ActionUiMode {
                mode: mode as i32,
                on,
            })),
        }
    }

    /// One interface batch with only the persisted seat state passed in: the
    /// selection, formation locks and armed input modes. The rest starts
    /// fresh for each call.
    fn check_interface_actions(
        scenario: &vera20k_core::headless_scenario::HeadlessScenario,
        actions: &[proto::Action],
        selection: &mut SeatSelection,
        locks: &mut vera20k_core::sim::seat_formation::FormationLocks,
        input_modes: &mut vera20k_core::sim::seat_input_modes::SeatInputModes,
    ) -> Result<Vec<CheckedAction>, Vec<proto::ActionResult>> {
        check_actions_with_interface(
            scenario,
            0,
            actions,
            0,
            &[],
            false,
            selection,
            &mut SeatControlGroups::default(),
            &mut SeatOrderModes::default(),
            &mut SeatPlanningMode::default(),
            &PlanReservation::default(),
            &mut SeatSidebar::default(),
            &mut SeatTargeting::default(),
            &mut SeatBeacons::default(),
            &mut vera20k_core::sim::seat_camera::SeatCamera::default(),
            input_modes,
            locks,
            &mut SeatAutomation::default(),
            &mut vera20k_core::sim::seat_radar::events::RadarEvents::default(),
            SpatialCameraSetup::stock(),
            None,
            false,
        )
    }

    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_rejected_batch_leaves_the_seats_selection_unchanged() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (house, mcv, _) = seat_state(&scenario);
            let second = scenario
                .sim()
                .entities()
                .values_sorted()
                .find(|entity| entity.owner() == house && entity.stable_id() != mcv)
                .map(|entity| entity.stable_id())
                .expect("the seat starts with another unit");
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            use crate::raw::click;
            selection.replace_for(
                scenario.sim(),
                house,
                &click::control(scenario.sim(), 0, house).unwrap(),
                [mcv],
            );
            let before = selection.ordered().to_vec();
            let invalid = OrderAction::new(2, 999).units(&[mcv]).proto();
            let failures = check_options(
                &scenario,
                0,
                &[
                    selection_action(1, proto::action_selection::Kind::Tags, &[second], false),
                    invalid,
                ],
                0,
                false,
                &mut selection,
                &mut groups,
            )
            .expect_err("the invalid row rejects the batch");
            assert_eq!(
                failures[0].code,
                proto::ActionResultCode::ActionResultBatchRejected as i32
            );
            assert_eq!(selection.ordered(), before);
            // Rate-limited: a selection action plus a command that does not
            // fit the remaining capacity.
            let limited = check_options(
                &scenario,
                0,
                &[
                    selection_action(3, proto::action_selection::Kind::Tags, &[second], false),
                    cheer(4),
                ],
                usize::MAX,
                false,
                &mut selection,
                &mut groups,
            )
            .expect_err("the batch exceeds the frame");
            assert_eq!(
                limited[0].code,
                proto::ActionResultCode::ActionResultRateLimited as i32
            );
            assert_eq!(selection.ordered(), before);
        });
    }

    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn offline_control_groups_write_the_clients_native_assignment() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, mcv, _) = seat_state(&scenario);
            let second = scenario
                .sim()
                .entities()
                .values_sorted()
                .find(|entity| entity.owner() == house && entity.stable_id() != mcv)
                .map(|entity| entity.stable_id())
                .expect("the seat starts with another unit");
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            use proto::action_selection::Kind;
            let checked = check_options(
                &scenario,
                0,
                &[
                    selection_action(1, Kind::Tags, &[mcv], false),
                    group_action(2, Kind::GroupAssign, 3),
                ],
                0,
                false,
                &mut selection,
                &mut groups,
            )
            .expect("the seat may group its own object");
            // Slot3 is raw group 2, the client's Ctrl+3 (digit0 is raw9).
            assert!(matches!(
                checked[1].commands.as_slice(),
                [Command::AssignControlGroup { group: 2, entity_ids }]
                    if entity_ids == &[mcv]
            ));
            run_commands(&mut scenario, house, &checked[1].commands);
            // Recruit6EAA90 and trigger action 84 read this same +214.
            assert_eq!(
                scenario.sim().entities().get(mcv).unwrap().object_group(),
                2
            );
            assert_eq!(scenario.sim().projected_control_groups()[3], [mcv]);

            let added = check_options(
                &scenario,
                0,
                &[
                    selection_action(3, Kind::Tags, &[second], false),
                    group_action(4, Kind::GroupAdd, 3),
                ],
                0,
                false,
                &mut selection,
                &mut groups,
            )
            .expect("add is an assign of the slot plus the selection");
            let mut expected = vec![mcv, second];
            expected.sort_unstable();
            assert!(matches!(
                added[1].commands.as_slice(),
                [Command::AssignControlGroup { group: 2, entity_ids }]
                    if entity_ids == &expected
            ));
            run_commands(&mut scenario, house, &added[1].commands);
            assert_eq!(scenario.sim().projected_control_groups()[3], expected);

            let recalled = check_options(
                &scenario,
                0,
                &[
                    selection_action(5, Kind::Tags, &[second], false),
                    group_action(6, Kind::GroupRecallAdditive, 3),
                    group_action(7, Kind::GroupRecall, 3),
                ],
                0,
                false,
                &mut selection,
                &mut groups,
            )
            .expect("recall reads the simulation projection");
            assert!(
                recalled
                    .iter()
                    .all(|checked| matches!(checked.commands.as_slice(), [Command::Select { .. }]))
            );
            let mut selected = selection.ordered().to_vec();
            selected.sort_unstable();
            assert_eq!(selected, expected);

            let before = scenario.sim().projected_control_groups()[3].clone();
            let refused = check_options(
                &scenario,
                0,
                &[
                    selection_action(8, Kind::Tags, &[mcv], false),
                    group_action(9, Kind::GroupAssign, 3),
                    group_action(10, Kind::GroupAssign, 10),
                ],
                0,
                false,
                &mut selection,
                &mut groups,
            )
            .expect_err("the slot is outside the groups");
            assert_eq!(
                refused[1].code,
                proto::ActionResultCode::ActionResultBatchRejected as i32
            );
            assert_eq!(
                refused[2].code,
                proto::ActionResultCode::ActionResultInvalidArgument as i32
            );
            assert_eq!(
                scenario.sim().projected_control_groups()[3],
                before,
                "a refused batch commits no command"
            );
        });
    }

    /// The seat's interface for one chain-4c batch: the click's modes and the
    /// seat's opening camera.
    struct ModeSeat {
        selection: SeatSelection,
        modes: SeatOrderModes,
        input_modes: SeatInputModes,
        planning: SeatPlanningMode,
        targeting: SeatTargeting,
        camera: SeatCamera,
        automation: SeatAutomation,
    }

    impl ModeSeat {
        fn new(scenario: &HeadlessScenario, house: InternedId) -> Self {
            Self {
                selection: SeatSelection::default(),
                modes: SeatOrderModes::default(),
                input_modes: SeatInputModes::default(),
                automation: SeatAutomation::default(),
                planning: SeatPlanningMode::default(),
                targeting: SeatTargeting::default(),
                camera: SeatCamera::opening(
                    scenario.sim(),
                    house,
                    vera20k_core::sim::seat_camera::CameraView::stock(),
                    scenario.runtime.view().playfield_authority().0,
                ),
            }
        }

        fn check(
            &mut self,
            scenario: &HeadlessScenario,
            actions: &[proto::Action],
        ) -> Result<Vec<CheckedAction>, Vec<proto::ActionResult>> {
            check_actions_with_interface(
                scenario,
                0,
                actions,
                0,
                &[],
                false,
                &mut self.selection,
                &mut SeatControlGroups::default(),
                &mut self.modes,
                &mut self.planning,
                &PlanReservation::default(),
                &mut SeatSidebar::default(),
                &mut self.targeting,
                &mut SeatBeacons::default(),
                &mut self.camera,
                &mut self.input_modes,
                &mut FormationLocks::default(),
                &mut self.automation,
                &mut RadarEvents::default(),
                SpatialCameraSetup::stock(),
                None,
                false,
            )
        }

        /// The stock screen bin holding `id`'s pick anchor.
        fn bin_of(&self, scenario: &HeadlessScenario, id: u64) -> proto::SpatialPoint {
            let entity = scenario.sim().entities().get(id).expect("the object");
            let (x, y) = vera20k_core::sim::visual_position::screen_position(entity);
            let (i, j) = vera20k_core::sim::seat_spatial::SpatialProjection::new(
                SpatialCameraSetup::stock(),
                &self.camera,
            )
            .screen_world_point_bin(x, y)
            .expect("the object is on screen");
            proto::SpatialPoint { x: j, y: i }
        }

        fn order(&self, id: u32, point: proto::SpatialPoint) -> proto::Action {
            proto::Action {
                action_id: id,
                camera_revision: self.camera.revision(),
                action: Some(proto::action::Action::SpatialOrder(
                    proto::ActionSpatialOrder {
                        point: Some(point),
                        ..Default::default()
                    },
                )),
            }
        }
    }

    /// Spawn `type_id` for `owner` on the first free cell near `(mx, my)`.
    fn spawn_near(
        scenario: &mut HeadlessScenario,
        type_id: &str,
        owner: InternedId,
        (mx, my): (u16, u16),
        offsets: &[(i16, i16)],
    ) -> u64 {
        let owner = scenario.sim().interner().resolve(owner).to_owned();
        let rules = scenario.runtime.resources.rules.clone();
        offsets
            .iter()
            .find_map(|&(dx, dy)| {
                let x = mx.checked_add_signed(dx)?;
                let y = my.checked_add_signed(dy)?;
                scenario
                    .runtime
                    .simulation
                    .spawn_object(type_id, &owner, x, y, 0, &rules)
            })
            .unwrap_or_else(|| panic!("a free cell for {type_id}"))
    }

    /// Chain 4c: Sell and Repair own an empty selection's release
    /// (`sim::seat_mode_click`; entering the mode unselects): the seat's own
    /// building under its pick takes the SELL or REPAIR event, another
    /// house's takes nothing, and the mode stays armed.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn sell_and_repair_clicks_take_only_the_seats_own_building() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, _, cell) = seat_state(&scenario);
            let enemy = scenario.sim().houses().order()[1];
            let around = [(3, 0), (0, 3), (-3, 0), (0, -3), (4, 4), (-4, 4)];
            let own = spawn_near(&mut scenario, "GAPOWR", house, cell, &around);
            let theirs = spawn_near(&mut scenario, "NAPOWR", enemy, cell, &around[1..]);
            fixture::run(&mut scenario, 1);
            let mut seat = ModeSeat::new(&scenario, house);
            seat.modes.toggle_selection_mode(
                vera20k_core::sim::seat_order_modes::SelectionMode::Sell,
                false,
                1,
            );
            let at_own = seat.bin_of(&scenario, own);
            let checked = seat
                .check(&scenario, &[seat.order(1, at_own.clone())])
                .expect("the sell click is admitted");
            assert_eq!(
                checked[0].commands,
                vec![Command::SellBuilding { entity_id: own }]
            );
            assert!(seat.modes.sell(), "the mode is sticky");
            assert!(seat.selection.ordered().is_empty(), "no selection change");
            let at_theirs = seat.bin_of(&scenario, theirs);
            let checked = seat
                .check(&scenario, &[seat.order(2, at_theirs)])
                .expect("a refused target is an admitted click");
            assert!(
                checked[0].commands.is_empty(),
                "another house's building: {:?}",
                checked[0].commands
            );

            scenario
                .runtime
                .simulation
                .entity_mut_for_test(own)
                .expect("the plant")
                .health
                .set_for_test(100);
            seat.modes.toggle_selection_mode(
                vera20k_core::sim::seat_order_modes::SelectionMode::Repair,
                false,
                1,
            );
            let checked = seat
                .check(&scenario, &[seat.order(3, at_own)])
                .expect("the repair click is admitted");
            assert_eq!(
                checked[0].commands,
                vec![Command::ToggleRepair { entity_id: own }]
            );
        });
    }

    /// Chain 4c: Planning Mode's node click (PlanMgr `0x0063A8E0`): with
    /// nothing selected it retains the node as the seat's highlight; with the
    /// node's unit selected it sends the connect record.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_planning_node_click_highlights_or_connects() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, mcv, (mx, my)) = seat_state(&scenario);
            let plan = plan_action(
                1,
                &[mcv],
                proto::ActionRawPlan {
                    nodes: vec![
                        plan_node(0, mx + 2, my),
                        plan_node(0, mx + 2, my + 3),
                        plan_node(0, mx + 5, my + 3),
                    ],
                    ..Default::default()
                },
            );
            let checked = check_actions(&scenario, 0, &[plan]).expect("the plan is admitted");
            let commands: Vec<_> = checked.iter().flat_map(|c| c.commands.clone()).collect();
            run_commands(&mut scenario, house, &commands);
            let mut seat = ModeSeat::new(&scenario, house);
            seat.planning.set_active(true);
            // The screen bin whose sample point hits a node.
            let projection = vera20k_core::sim::seat_spatial::SpatialProjection::new(
                SpatialCameraSetup::stock(),
                &seat.camera,
            );
            let (width, height) = SpatialCameraSetup::stock().screen();
            let (point, node) = (0..height)
                .flat_map(|y| (0..width).map(move |x| (x, y)))
                .find_map(|(x, y)| {
                    let world = projection.screen_bin_world_sample(y, x)?;
                    let native = [world.0.floor() as i32, world.1.floor() as i32];
                    let node = scenario
                        .sim()
                        .planning_input_node_at_screen(house, None, native)?;
                    Some((proto::SpatialPoint { x, y }, node))
                })
                .expect("a planned node on screen");
            let checked = seat
                .check(&scenario, &[seat.order(2, point.clone())])
                .expect("the node click is admitted");
            assert!(checked[0].commands.is_empty());
            assert_eq!(
                seat.planning.highlighted_node(),
                Some(node),
                "the node is retained"
            );

            seat.selection.replace([mcv]);
            let checked = seat
                .check(&scenario, &[seat.order(3, point)])
                .expect("the connect is admitted");
            assert!(
                matches!(
                    checked[0].commands.as_slice(),
                    [Command::SynchronizedRecord { .. }]
                ),
                "the connect record: {:?}",
                checked[0].commands
            );
            // A press PlanMgr refuses (`0x0063A5A0`) arms nothing: the
            // release over that node does nothing.
            let refused = (0..height)
                .flat_map(|y| (0..width).map(move |x| (x, y)))
                .find_map(|(x, y)| {
                    let world = projection.screen_bin_world_sample(y, x)?;
                    let native = [world.0.floor() as i32, world.1.floor() as i32];
                    scenario
                        .sim()
                        .planning_press_refusal(&[mcv], native)
                        .map(|_| proto::SpatialPoint { x, y })
                })
                .expect("a node the MCV's press is refused at");
            let checked = seat
                .check(&scenario, &[seat.order(4, refused.clone())])
                .expect("the refused press is an admitted no-op");
            assert!(checked[0].commands.is_empty(), "{:?}", checked[0].commands);
            // A formation drag pressed there is refused too, though it is
            // released over open ground: the press point decides.
            let ground = seat.bin_of(&scenario, mcv);
            let second = spawn_near(
                &mut scenario,
                "E1",
                house,
                (mx, my),
                &[(-2, 0), (0, -2), (-2, -2), (2, -2)],
            );
            seat.selection.replace([mcv, second]);
            seat.input_modes.set_formation_line(true);
            let drag = proto::Action {
                action_id: 6,
                camera_revision: seat.camera.revision(),
                action: Some(proto::action::Action::FormationLine(
                    proto::ActionFormationLine {
                        path: vec![refused.clone(), ground.clone()],
                        block: false,
                    },
                )),
            };
            let checked = seat
                .check(&scenario, &[drag])
                .expect("the refused press is an admitted no-op");
            assert!(checked[0].commands.is_empty(), "{:?}", checked[0].commands);
            seat.input_modes.set_formation_line(false);
            // A building selected: the press refuses it anywhere (NoBuildings),
            // so a click on open ground does nothing either.
            let plant = spawn_near(
                &mut scenario,
                "GAPOWR",
                house,
                (mx, my),
                &[(-3, 0), (0, -3), (-4, -4), (4, -4)],
            );
            seat.selection.replace([plant]);
            let ground = seat.bin_of(&scenario, mcv);
            let checked = seat
                .check(&scenario, &[seat.order(5, ground)])
                .expect("the refused press is an admitted no-op");
            assert!(checked[0].commands.is_empty(), "{:?}", checked[0].commands);
        });
    }

    /// Chain 4c: VERA's formation line. With the key held, a drag over the
    /// selection's units gives each its own point; without the key it is a
    /// band box, refused; a drag too short is the ordinary release.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_formation_line_spreads_the_selection_along_the_drag() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, mcv, cell) = seat_state(&scenario);
            let around = [(2, 0), (2, 1), (2, 2), (3, 0), (3, 1), (3, 2), (4, 0)];
            let units: Vec<u64> = (0..3)
                .map(|index| spawn_near(&mut scenario, "E1", house, cell, &around[index..]))
                .collect();
            fixture::run(&mut scenario, 1);
            let mut seat = ModeSeat::new(&scenario, house);
            seat.selection.replace(units.iter().copied());
            let start = seat.bin_of(&scenario, mcv);
            let path: Vec<_> = (0..6)
                .map(|step| proto::SpatialPoint {
                    x: start.x + step * 2,
                    y: start.y + 4,
                })
                .collect();
            let revision = seat.camera.revision();
            let line = |id, path: Vec<proto::SpatialPoint>| proto::Action {
                action_id: id,
                camera_revision: revision,
                action: Some(proto::action::Action::FormationLine(
                    proto::ActionFormationLine { path, block: false },
                )),
            };
            let refused = seat
                .check(&scenario, &[line(1, path.clone())])
                .expect_err("without the key the drag is a band box");
            assert_eq!(
                refused[0].code,
                proto::ActionResultCode::ActionResultNotPermitted as i32
            );
            seat.input_modes.set_formation_line(true);
            let checked = seat
                .check(&scenario, &[line(2, path.clone())])
                .expect("the line is admitted");
            let destinations: std::collections::BTreeSet<_> = checked[0]
                .commands
                .iter()
                .filter_map(|command| match command {
                    Command::Move {
                        entity_id,
                        target_rx,
                        target_ry,
                        ..
                    } if units.contains(entity_id) => Some((*target_rx, *target_ry)),
                    _ => None,
                })
                .collect();
            assert_eq!(
                destinations.len(),
                3,
                "each unit its own point: {:?}",
                checked[0].commands
            );
            // One bin is no line: the ordinary release, everyone to one cell.
            let checked = seat
                .check(&scenario, &[line(3, path[..1].to_vec())])
                .expect("a click is admitted");
            assert!(
                checked[0]
                    .commands
                    .iter()
                    .any(|command| matches!(command, Command::Move { .. })),
                "the ordinary release orders: {:?}",
                checked[0].commands
            );
        });
    }

    /// The formation line's press is the client's (`left_press`): an armed
    /// placement keeps the drag a click, so its release places at the last
    /// point and orders no line.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn an_armed_placement_turns_a_formation_drag_into_its_click() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, mcv, cell) = seat_state(&scenario);
            let around = [(2, 0), (2, 1), (2, 2), (3, 0), (3, 1)];
            let units: Vec<u64> = (0..2)
                .map(|index| spawn_near(&mut scenario, "E1", house, cell, &around[index..]))
                .collect();
            fixture::run(&mut scenario, 1);
            let mut seat = ModeSeat::new(&scenario, house);
            seat.selection.replace(units.iter().copied());
            seat.input_modes.set_formation_line(true);
            assert!(seat.targeting.begin_building_placement("GAPOWR", 1, house));
            let start = seat.bin_of(&scenario, mcv);
            let path: Vec<_> = (0..6)
                .map(|step| proto::SpatialPoint {
                    x: start.x + step * 2,
                    y: start.y + 4,
                })
                .collect();
            let drag = proto::Action {
                action_id: 1,
                camera_revision: seat.camera.revision(),
                action: Some(proto::action::Action::FormationLine(
                    proto::ActionFormationLine { path, block: false },
                )),
            };
            let outcome = seat.check(&scenario, &[drag]);
            let moves = outcome.as_ref().map_or(0, |checked| {
                checked[0]
                    .commands
                    .iter()
                    .filter(|command| matches!(command, Command::Move { .. }))
                    .count()
            });
            assert_eq!(moves, 0, "the placement takes the release: {outcome:?}");
            assert_eq!(
                seat.targeting.armed_building_type(),
                Some("GAPOWR"),
                "the placement's click, not a line"
            );
        });
    }

    /// Run an action's commands through the frame route the session uses.
    fn run_commands(scenario: &mut HeadlessScenario, owner: InternedId, commands: &[Command]) {
        let mut due = scenario.runtime.simulation.take_due_commands();
        let tick = scenario.sim().session().tick() + 1;
        due.extend(
            commands
                .iter()
                .cloned()
                .map(|payload| CommandEnvelope::new(owner, tick, payload)),
        );
        scenario
            .runtime
            .advance_frame_for_tooling(&due, SIM_TICK_MS)
            .expect("the frame finishes");
    }

    /// The seat camera's screen stage is the simulation's display order
    /// filtered to the camera window (the client's 32-pixel margin). It stops
    /// staging the start force after a move into an empty part of the map and
    /// stages it again after moving back.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn the_seat_camera_screen_stage_follows_camera_moves() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (house, mcv, _) = seat_state(&scenario);
            let bounds = scenario.runtime.view().playfield_authority().0;
            let mut camera = vera20k_core::sim::seat_camera::SeatCamera::opening(
                scenario.sim(),
                house,
                vera20k_core::sim::seat_camera::CameraView::stock(),
                bounds,
            );
            let frame =
                PickFrame::of_simulation(scenario.sim(), Some(&scenario.runtime.resources.rules));
            assert!(
                camera
                    .screen_order(scenario.sim(), &frame.order)
                    .contains(&mcv),
                "the opening view shows the MCV"
            );
            camera.focus_on_lepton([100_000, 100_000, 0]);
            camera.clamp(bounds);
            assert!(
                !camera
                    .screen_order(scenario.sim(), &frame.order)
                    .contains(&mcv),
                "the far camera window no longer stages the MCV"
            );
            let coord = {
                let entity = scenario.sim().entities().get(mcv).expect("the MCV");
                vera20k_core::sim::seat_camera::entity_lepton_coord(scenario.sim(), entity)
            };
            camera.focus_on_lepton([coord.0, coord.1, coord.2]);
            camera.clamp(bounds);
            assert!(
                camera
                    .screen_order(scenario.sim(), &frame.order)
                    .contains(&mcv),
                "the moved camera stages the MCV again"
            );
        });
    }

    /// An OFFLINE API seat is the windowed client's single-player case: its
    /// selection mutation must reach the simulation's selected byte through
    /// the client's own `Command::Select`, because gameplay reads that byte
    /// (e.g. `infantry_idle_comment` draws no RNG for a selected unit).
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn offline_selection_sends_the_client_select_and_sets_the_shared_flag() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, mcv, _) = seat_state(&scenario);
            assert!(
                !scenario
                    .sim()
                    .entities()
                    .get(mcv)
                    .expect("the MCV")
                    .seldom
                    .selection
                    .is_selected(),
                "the MCV starts unselected"
            );
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            let checked = check_options(
                &scenario,
                0,
                &[selection_action(
                    1,
                    proto::action_selection::Kind::Tags,
                    &[mcv],
                    false,
                )],
                0,
                false,
                &mut selection,
                &mut groups,
            )
            .expect("the seat owns the MCV");
            assert!(
                matches!(
                    checked[0].commands.as_slice(),
                    [Command::Select { entity_ids, additive: false }] if entity_ids == &vec![mcv]
                ),
                "an offline selection sends the client's Select"
            );
            run_commands(&mut scenario, house, &checked[0].commands);
            assert!(
                scenario
                    .sim()
                    .entities()
                    .get(mcv)
                    .expect("the MCV")
                    .seldom
                    .selection
                    .is_selected(),
                "the step applied the Select to the shared simulation"
            );
        });
    }

    /// A house-wide order with no unit list is not the raw order that
    /// `raw_affects_selection` reads: the last unit-naming order still
    /// selects its units.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn raw_affects_selection_ignores_a_later_house_wide_order() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, mcv, (rx, ry)) = seat_state(&scenario);
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            let mut modes = SeatOrderModes::default();
            let mut planning = SeatPlanningMode::default();
            let mut sidebar = SeatSidebar::default();
            let checked = check_actions_with_options(
                &scenario,
                0,
                &[
                    OrderAction::new(1, 0).cell(rx, ry).units(&[mcv]).proto(),
                    // Row 31, CycleProducerFocus: house-wide, no unit list.
                    OrderAction::new(2, 31).factory(0).proto(),
                ],
                0,
                true,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &PlanReservation::default(),
                &mut sidebar,
                &mut SeatCamera::default(),
            )
            .expect("the batch is admitted");
            assert_eq!(
                selection.ordered(),
                &[mcv],
                "the last unit-naming order selects the MCV"
            );
            let commands: Vec<_> = checked
                .iter()
                .flat_map(|c| c.commands.iter().chain(c.selection_command.iter()).cloned())
                .collect();
            run_commands(&mut scenario, house, &commands);
            assert!(
                scenario
                    .sim()
                    .entities()
                    .get(mcv)
                    .expect("the MCV")
                    .seldom
                    .selection
                    .is_selected(),
                "the sim's selected byte follows the same order"
            );
        });
    }

    /// `raw_affects_selection`'s replacement is a box Select, whose
    /// Unselect_All clears the seat's beacon selection (`0x0048DCB8`), so a
    /// later Delete key cannot reach a beacon selected before the order.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn raw_affects_selection_clears_the_selected_beacon() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (house, mcv, (rx, ry)) = seat_state(&scenario);
            let index = scenario
                .sim()
                .houses()
                .index_of(house)
                .expect("the seat's house index");
            let mut beacons = SeatBeacons::default();
            let slot = beacons
                .store
                .store(index, [128, 128, 0], None)
                .expect("a free slot");
            beacons.store.set_selected(index, slot);
            check_actions_with_interface(
                &scenario,
                0,
                &[OrderAction::new(1, 0).cell(rx, ry).units(&[mcv]).proto()],
                0,
                &[],
                true,
                &mut SeatSelection::default(),
                &mut SeatControlGroups::default(),
                &mut SeatOrderModes::default(),
                &mut SeatPlanningMode::default(),
                &PlanReservation::default(),
                &mut SeatSidebar::default(),
                &mut SeatTargeting::default(),
                &mut beacons,
                &mut SeatCamera::default(),
                &mut SeatInputModes::default(),
                &mut FormationLocks::default(),
                &mut SeatAutomation::default(),
                &mut RadarEvents::default(),
                SpatialCameraSetup::stock(),
                None,
                false,
            )
            .expect("the order is admitted");
            assert_eq!(
                beacons.store.selected_of(index),
                None,
                "the order's selection replaced the beacon's"
            );
        });
    }

    /// `raw_affects_selection` takes effect where the last raw order sits:
    /// a later selection action overrides it in the seat store and in the
    /// command stream alike, so both end on the same selected byte.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn raw_affects_selection_and_a_later_selection_agree() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, mcv, (rx, ry)) = seat_state(&scenario);
            let second = scenario
                .sim()
                .entities()
                .values_sorted()
                .find(|entity| entity.owner() == house && entity.stable_id() != mcv)
                .map(|entity| entity.stable_id())
                .expect("the seat starts with another unit");
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            let mut modes = SeatOrderModes::default();
            let mut planning = SeatPlanningMode::default();
            let mut sidebar = SeatSidebar::default();
            let checked = check_actions_with_options(
                &scenario,
                0,
                &[
                    OrderAction::new(1, 0).cell(rx, ry).units(&[mcv]).proto(),
                    selection_action(2, proto::action_selection::Kind::Tags, &[second], false),
                ],
                0,
                true,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &PlanReservation::default(),
                &mut sidebar,
                &mut SeatCamera::default(),
            )
            .expect("the batch is admitted");
            assert_eq!(
                selection.ordered(),
                &[second],
                "the later selection action replaces the raw selection"
            );
            let commands: Vec<_> = checked.iter().flat_map(|c| c.commands.clone()).collect();
            run_commands(&mut scenario, house, &commands);
            let selected = |id: u64| {
                scenario
                    .sim()
                    .entities()
                    .get(id)
                    .map(|entity| entity.seldom.selection.is_selected())
                    .unwrap_or(false)
            };
            assert!(
                selected(second),
                "the sim's byte matches the seat's selection"
            );
            assert!(!selected(mcv), "the raw order's selection was overridden");
        });
    }

    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn selection_tags_replace_then_add() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (house, mcv, _) = seat_state(&scenario);
            let second = scenario
                .sim()
                .entities()
                .values_sorted()
                .find(|entity| entity.owner() == house && entity.stable_id() != mcv)
                .map(|entity| entity.stable_id())
                .expect("the seat starts with another unit");
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            let first = check_options(
                &scenario,
                0,
                &[selection_action(
                    1,
                    proto::action_selection::Kind::Tags,
                    &[mcv],
                    false,
                )],
                0,
                false,
                &mut selection,
                &mut groups,
            )
            .expect("the tags are the seat's");
            assert!(
                matches!(
                    first[0].commands.as_slice(),
                    [Command::Select { entity_ids, additive: false }] if entity_ids == &vec![mcv]
                ),
                "an offline selection sends the client's Select"
            );
            assert_eq!(selection.ordered(), &[mcv]);
            let added = check_options(
                &scenario,
                0,
                &[selection_action(
                    2,
                    proto::action_selection::Kind::Tags,
                    &[second],
                    true,
                )],
                0,
                false,
                &mut selection,
                &mut groups,
            )
            .expect("the tags are the seat's");
            assert!(
                matches!(
                    added[0].commands.as_slice(),
                    [Command::Select { additive: true, .. }]
                ),
                "additive tags send the client's additive Select"
            );
            assert!(selection.contains(mcv) && selection.contains(second));
            assert_eq!(selection.ordered().len(), 2);
        });
    }

    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn selection_next_and_type_read_the_seats_objects() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            check_options(
                &scenario,
                0,
                &[selection_action(
                    1,
                    proto::action_selection::Kind::Next,
                    &[],
                    false,
                )],
                0,
                false,
                &mut selection,
                &mut groups,
            )
            .expect("object navigation is admitted");
            assert_eq!(selection.ordered().len(), 1);
            check_options(
                &scenario,
                0,
                &[selection_action(
                    2,
                    proto::action_selection::Kind::Type,
                    &[],
                    false,
                )],
                0,
                false,
                &mut selection,
                &mut groups,
            )
            .expect("type select is admitted");
        });
    }

    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn raw_affects_selection_takes_the_last_orders_units() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (house, mcv, (mx, my)) = seat_state(&scenario);
            let second = scenario
                .sim()
                .entities()
                .values_sorted()
                .find(|entity| entity.owner() == house && entity.stable_id() != mcv)
                .map(|entity| entity.stable_id())
                .expect("the seat starts with another unit");
            let first = OrderAction::new(1, 0).cell(mx, my).units(&[mcv]).proto();
            let last = OrderAction::new(2, 0)
                .cell(mx.saturating_add(1), my)
                .units(&[second])
                .proto();
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            check_options(
                &scenario,
                0,
                &[first, last],
                0,
                true,
                &mut selection,
                &mut groups,
            )
            .expect("both orders are admitted");
            assert_eq!(selection.ordered(), &[second]);
            let without = check_options(
                &scenario,
                0,
                &[OrderAction::new(3, 0).cell(mx, my).units(&[mcv]).proto()],
                0,
                false,
                &mut selection,
                &mut groups,
            )
            .expect("the order is admitted");
            assert_eq!(
                selection.ordered(),
                &[second],
                "off, raw orders leave selection alone"
            );
            assert!(!matches!(
                without[0].commands.last(),
                Some(Command::Select { .. })
            ));
        });
    }
    fn plan_node(command: u32, x: u16, y: u16) -> proto::ActionRawPlanNode {
        proto::ActionRawPlanNode {
            command,
            target: Some(proto::action_raw_plan_node::Target::Cell(
                proto::CellPoint {
                    x: u32::from(x),
                    y: u32::from(y),
                },
            )),
        }
    }

    fn plan_action(id: u32, units: &[u64], plan: proto::ActionRawPlan) -> proto::Action {
        proto::Action {
            action_id: id,
            camera_revision: 0,
            action: Some(proto::action::Action::Plan(proto::ActionRawPlan {
                unit_tags: units.to_vec(),
                ..plan
            })),
        }
    }

    /// RFC 0002 section 9: one planned record per unit per node, then
    /// PLANCOMMIT, built at issue with the planning flag.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn plan_appends_one_record_per_unit_per_node_and_commits() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (_, mcv, (mx, my)) = seat_state(&scenario);
            let action = plan_action(
                1,
                &[mcv],
                proto::ActionRawPlan {
                    nodes: vec![plan_node(0, mx, my), plan_node(0, mx + 1, my)],
                    commit: true,
                    ..Default::default()
                },
            );
            let checked = check_actions(&scenario, 0, &[action]).expect("the plan is admitted");
            assert_eq!(checked.len(), 1);
            assert_eq!(checked[0].commands.len(), 3, "two nodes and the commit");
            for command in &checked[0].commands[..2] {
                let Command::PlanningRecord { record } = command else {
                    panic!("a node is not a planning record");
                };
                assert_eq!(record.opcode(), 0x04);
                assert_eq!(record.payload()[22], 1, "the planning flag");
            }
            let Command::PlanningRecord { record } = checked[0].commands.last().unwrap() else {
                panic!("the commit is not a planning record");
            };
            assert_eq!(record.opcode(), 0x2b, "PLANCOMMIT is header only");
        });
    }

    /// A plan over the 16-node path bound is refused whole, before any record.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_plan_over_the_path_bound_is_refused_whole() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (_, mcv, (mx, my)) = seat_state(&scenario);
            let nodes = (0..17).map(|i| plan_node(0, mx + i, my)).collect();
            let action = plan_action(
                1,
                &[mcv],
                proto::ActionRawPlan {
                    nodes,
                    ..Default::default()
                },
            );
            let refused = check_actions(&scenario, 0, &[action])
                .expect_err("seventeen nodes pass the path bound");
            assert_eq!(
                refused[0].code,
                proto::ActionResultCode::ActionResultInvalidArgument as i32
            );
        });
    }

    /// A Planning Mode click with many units at one waypoint adds one node to
    /// each unit's own path (`planning_append` shares the same-frame,
    /// same-coordinate node), not the click's total record count to every
    /// selection's path: seventeen units are admitted at their first waypoint.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_planning_click_with_many_units_counts_one_node_per_path() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, mcv, (mx, my)) = seat_state(&scenario);
            let owner = scenario.sim().interner().resolve(house).to_owned();
            let rules = &scenario.runtime.resources.rules;
            // Place nineteen GIs on the first free cells around the MCV: a
            // spawn refuses a cell that cannot take the object.
            let mut units = vec![mcv];
            'place: for dy in -12i16..=12 {
                for dx in -12i16..=12 {
                    if units.len() >= 20 {
                        break 'place;
                    }
                    let (Some(x), Some(y)) = (mx.checked_add_signed(dx), my.checked_add_signed(dy))
                    else {
                        continue;
                    };
                    if let Some(id) = scenario.runtime.simulation.spawn_object(
                        "E1",
                        owner.as_str(),
                        x,
                        y,
                        0,
                        rules,
                    ) {
                        units.push(id);
                    }
                }
            }
            assert!(
                units.len() >= 18,
                "placed {} units around the MCV",
                units.len()
            );
            let click = proto::Action {
                action_id: 2,
                camera_revision: 0,
                action: Some(proto::action::Action::Smart(proto::ActionSmart {
                    unit_tags: units,
                    target: Some(proto::action_smart::Target::Cell(proto::CellPoint {
                        x: u32::from(mx),
                        y: u32::from(my),
                    })),
                    ..Default::default()
                })),
            };
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            let mut modes = SeatOrderModes::default();
            let mut planning = SeatPlanningMode::default();
            let checked = check_actions_with_options(
                &scenario,
                0,
                &[planning_toggle(1), click],
                0,
                false,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &PlanReservation::default(),
                &mut SeatSidebar::default(),
                &mut SeatCamera::default(),
            )
            .expect("many units at their first waypoint pass the path bound");
            let records = checked[1]
                .commands
                .iter()
                .filter(|command| matches!(command, Command::PlanningRecord { .. }))
                .count();
            assert!(
                records >= 17,
                "the click produced {records} planned records"
            );
        });
    }

    /// An append fans out over the live tail membership, so a reservation
    /// counts each affected path: three one-node appends from two units that
    /// share a fourteen-node tail pass the old source-only accounting and
    /// fail at execution; they are refused whole at issue instead.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn reserved_plan_nodes_fan_out_over_each_tail_member() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, mcv, (mx, my)) = seat_state(&scenario);
            let owner = scenario.sim().interner().resolve(house).to_owned();
            let rules = &scenario.runtime.resources.rules;
            let second = scenario
                .runtime
                .simulation
                .spawn_object("E1", owner.as_str(), mx + 2, my + 2, 0, rules)
                .expect("a second planned unit");
            let first_batch = plan_action(
                1,
                &[mcv, second],
                proto::ActionRawPlan {
                    nodes: (0..14).map(|i| plan_node(0, mx + 3 + i, my)).collect(),
                    ..Default::default()
                },
            );
            let checked = check_actions(&scenario, 0, &[first_batch])
                .expect("fourteen nodes fit under the bound");
            let commands: Vec<_> = checked.iter().flat_map(|c| c.commands.clone()).collect();
            run_commands(&mut scenario, house, &commands);
            assert_eq!(scenario.sim().planning_path_node_count(mcv), 14);
            assert_eq!(
                scenario.sim().planning_path_node_count(second),
                14,
                "the two units share the tail"
            );
            let batch = [
                plan_action(
                    2,
                    &[mcv],
                    proto::ActionRawPlan {
                        nodes: vec![plan_node(0, mx + 3, my + 6)],
                        ..Default::default()
                    },
                ),
                plan_action(
                    3,
                    &[second],
                    proto::ActionRawPlan {
                        nodes: vec![plan_node(0, mx + 4, my + 6)],
                        ..Default::default()
                    },
                ),
                plan_action(
                    4,
                    &[mcv],
                    proto::ActionRawPlan {
                        nodes: vec![plan_node(0, mx + 5, my + 6)],
                        ..Default::default()
                    },
                ),
            ];
            let refused = check_actions(&scenario, 0, &batch)
                .expect_err("three appends over a shared fourteen-node tail pass the path bound");
            assert_eq!(
                refused[2].code,
                proto::ActionResultCode::ActionResultInvalidArgument as i32
            );
            assert!(
                refused[2].details.contains("16-node bound"),
                "{}",
                refused[2].details
            );
        });
    }

    /// Entering Repair, Sell or Power mode runs `Unselect_All_With_Mode_Reset
    /// 0x0048DC90`: OFFLINE the client sends its empty `Command::Select`, so
    /// the simulation's selected byte clears with the seat's own selection.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn entering_an_order_mode_offline_unselects_the_simulation() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let (house, mcv, _) = seat_state(&scenario);
            // Repair and Sell entry needs a tracked building (House+2F0):
            // deploy the MCV, whose type change registers the construction
            // yard.
            let deploy = OrderAction::new(1, 6).units(&[mcv]).proto();
            let checked = check_actions(&scenario, 0, std::slice::from_ref(&deploy))
                .expect("deploy admitted");
            let commands: Vec<_> = checked.iter().flat_map(|c| c.commands.clone()).collect();
            run_commands(&mut scenario, house, &commands);
            let mut frames = 0;
            while scenario
                .sim()
                .houses()
                .get(&house)
                .is_none_or(|house| house.tracking().buildings() == 0)
                && frames < 1200
            {
                fixture::run(&mut scenario, 10);
                frames += 10;
            }
            let building = scenario
                .sim()
                .entities()
                .values_sorted()
                .find(|entity| {
                    entity.owner() == house
                        && entity.category()
                            == vera20k_core::map::entities::EntityCategory::Structure
                })
                .map(|entity| entity.stable_id())
                .expect("the deployed construction yard");
            let repair = proto::Action {
                action_id: 2,
                camera_revision: 0,
                action: Some(proto::action::Action::Mode(proto::ActionToggleMode {
                    mode: proto::action_toggle_mode::Mode::Repair as i32,
                })),
            };
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            let mut modes = SeatOrderModes::default();
            let mut planning = SeatPlanningMode::default();
            let checked = check_actions_with_options(
                &scenario,
                0,
                &[
                    selection_action(1, proto::action_selection::Kind::Tags, &[building], false),
                    repair,
                ],
                0,
                false,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &PlanReservation::default(),
                &mut SeatSidebar::default(),
                &mut SeatCamera::default(),
            )
            .expect("the building is selected and Repair mode enters");
            assert!(
                selection.ordered().is_empty(),
                "the seat's selection clears"
            );
            assert!(
                matches!(
                    checked[1].commands.as_slice(),
                    [Command::Select { entity_ids, additive: false }] if entity_ids.is_empty()
                ),
                "the mode entry sends the client's empty Select: {:?}",
                checked[1].commands
            );
            let commands: Vec<_> = checked.iter().flat_map(|c| c.commands.clone()).collect();
            run_commands(&mut scenario, house, &commands);
            assert!(
                !scenario
                    .sim()
                    .entities()
                    .get(building)
                    .expect("the construction yard")
                    .seldom
                    .selection
                    .is_selected(),
                "the simulation's selected byte cleared"
            );
        });
    }

    /// A raw order's `raw_affects_selection` Select reaches the frame beside
    /// the order but never decides its success: a refused order reports a
    /// refusal, not an executed action, though its selection applied.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_refused_raw_order_is_not_executed_by_its_selection() {
        use crate::raw::ledger::ActionLedger;
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (house, mcv, (rx, ry)) = seat_state(&scenario);
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            let mut modes = SeatOrderModes::default();
            let mut planning = SeatPlanningMode::default();
            let checked = check_actions_with_options(
                &scenario,
                0,
                &[OrderAction::new(1, 0).cell(rx, ry).units(&[mcv]).proto()],
                0,
                true,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &PlanReservation::default(),
                &mut SeatSidebar::default(),
                &mut SeatCamera::default(),
            )
            .expect("the order is admitted at issue");
            assert!(
                checked[0]
                    .commands
                    .iter()
                    .all(|command| !matches!(command, Command::Select { .. })),
                "the selection Select is not one of the order's commands"
            );
            assert!(matches!(
                checked[0].selection_command,
                Some(Command::Select { .. })
            ));
            let mut ledger = ActionLedger::default();
            ledger.stage(checked, 0, false);
            let envelopes = ledger.seal(house, 1, 0, 0);
            let (order, selection) = envelopes.split_at(envelopes.len() - 1);
            for envelope in order {
                ledger.outcome(envelope, true, Err(CommandRefusal::Other), 1);
            }
            ledger.outcome(&selection[0], true, Ok(()), 1);
            let (executed, errors) = ledger.take_report();
            assert!(
                executed.is_empty(),
                "a refused order is not executed: {executed:?}"
            );
            assert_eq!(errors.len(), 1, "the refusal is reported");
        });
    }

    /// Entering Planning Mode is only interface state; leaving it emits the
    /// PLANCOMMIT the key emits, and neither is a command on entry.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn the_planning_toggle_commits_on_exit() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (_, mcv, (mx, my)) = seat_state(&scenario);
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            let mut modes = SeatOrderModes::default();
            let mut planning = SeatPlanningMode::default();
            let enter = proto::Action {
                action_id: 1,
                camera_revision: 0,
                action: Some(proto::action::Action::Mode(proto::ActionToggleMode {
                    mode: proto::action_toggle_mode::Mode::Planning as i32,
                })),
            };
            let checked = check_actions_with_options(
                &scenario,
                0,
                std::slice::from_ref(&enter),
                0,
                false,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &PlanReservation::default(),
                &mut SeatSidebar::default(),
                &mut SeatCamera::default(),
            )
            .expect("entering is admitted");
            assert!(checked[0].commands.is_empty());
            assert!(planning.active());
            let append = plan_action(
                2,
                &[mcv],
                proto::ActionRawPlan {
                    nodes: vec![plan_node(0, mx, my)],
                    ..Default::default()
                },
            );
            let _ = check_actions_with_options(
                &scenario,
                0,
                &[append],
                0,
                false,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &PlanReservation::default(),
                &mut SeatSidebar::default(),
                &mut SeatCamera::default(),
            )
            .expect("the append is admitted");
            let leave = proto::Action {
                action_id: 3,
                camera_revision: 0,
                action: Some(proto::action::Action::Mode(proto::ActionToggleMode {
                    mode: proto::action_toggle_mode::Mode::Planning as i32,
                })),
            };
            let checked = check_actions_with_options(
                &scenario,
                0,
                &[leave],
                0,
                false,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &PlanReservation::default(),
                &mut SeatSidebar::default(),
                &mut SeatCamera::default(),
            )
            .expect("leaving is admitted");
            assert!(!planning.active());
            assert_eq!(checked[0].commands.len(), 1);
            let Command::PlanningRecord { record } = &checked[0].commands[0] else {
                panic!("leaving did not commit");
            };
            assert_eq!(record.opcode(), 0x2b);
        });
    }
    /// A batch's own earlier plan action reserves its nodes: the second one
    /// over the path bound refuses the batch whole.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_batch_of_plan_actions_counts_its_own_nodes() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (_, mcv, (mx, my)) = seat_state(&scenario);
            // Distinct waypoints: the same cells would share one node per
            // frame (`planning_append`'s Joined) and add nothing.
            let nine = |id, y| proto::Action {
                action_id: id,
                camera_revision: 0,
                action: Some(proto::action::Action::Plan(proto::ActionRawPlan {
                    unit_tags: vec![mcv],
                    nodes: (0..9).map(|i| plan_node(0, mx + i, y)).collect(),
                    ..Default::default()
                })),
            };
            let refused = check_actions(&scenario, 0, &[nine(1, my), nine(2, my + 1)])
                .expect_err("two nine-node plans pass the sixteen-node bound");
            assert_eq!(
                refused[1].code,
                proto::ActionResultCode::ActionResultInvalidArgument as i32
            );
        });
    }
    fn smart_planning_move(mcv: u64, x: u16, y: u16) -> proto::Action {
        proto::Action {
            action_id: 2,
            camera_revision: 0,
            action: Some(proto::action::Action::Smart(proto::ActionSmart {
                unit_tags: vec![mcv],
                target: Some(proto::action_smart::Target::Cell(proto::CellPoint {
                    x: u32::from(x),
                    y: u32::from(y),
                })),
                ..Default::default()
            })),
        }
    }

    fn planning_toggle(id: u32) -> proto::Action {
        proto::Action {
            action_id: id,
            camera_revision: 0,
            action: Some(proto::action::Action::Mode(proto::ActionToggleMode {
                mode: proto::action_toggle_mode::Mode::Planning as i32,
            })),
        }
    }

    /// A Planning Mode `smart` click resolves through the client's tactical
    /// planning path and its own direct/planned split: a ground move is
    /// admitted, never refused as an unencodable MoveFlash.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_smart_ground_move_in_planning_mode_takes_the_client_path() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (_, mcv, (mx, my)) = seat_state(&scenario);
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            let mut modes = SeatOrderModes::default();
            let mut planning = SeatPlanningMode::default();
            let mut reservation = PlanReservation::default();
            let checked = check_actions_with_options(
                &scenario,
                0,
                &[planning_toggle(1), smart_planning_move(mcv, mx + 1, my)],
                0,
                false,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &mut reservation,
                &mut SeatSidebar::default(),
                &mut SeatCamera::default(),
            )
            .expect("the planning click is admitted");
            assert!(planning.active());
            assert!(
                !checked[1].commands.is_empty(),
                "the click produced records"
            );
            assert!(
                checked[1]
                    .commands
                    .iter()
                    .any(|command| matches!(command, Command::MoveFlash { .. })),
                "the MoveFlash stays an ordinary direct command"
            );
            assert!(
                checked[1].commands.iter().any(|command| matches!(
                    command,
                    Command::PlanningRecord { record }
                        if record.opcode() == 0x04 && record.payload()[22] == 1
                )),
                "the ground move is a planned record"
            );
        });
    }

    /// A lone self-click in Planning Mode is the client's consumed NoDeploy
    /// (`Planning__AllowsAction(4)`, `0x00637DB0`): no command. With the
    /// click-mode planning flag clear it resolves the deploy instead.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_smart_self_click_in_planning_mode_is_consumed() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (_, mcv, _) = seat_state(&scenario);
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            let mut modes = SeatOrderModes::default();
            let mut planning = SeatPlanningMode::default();
            let mut reservation = PlanReservation::default();
            let self_click = proto::Action {
                action_id: 2,
                camera_revision: 0,
                action: Some(proto::action::Action::Smart(proto::ActionSmart {
                    unit_tags: vec![mcv],
                    target: Some(proto::action_smart::Target::UnitTag(mcv)),
                    ..Default::default()
                })),
            };
            let checked = check_actions_with_options(
                &scenario,
                0,
                &[planning_toggle(1), self_click],
                0,
                false,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &mut reservation,
                &mut SeatSidebar::default(),
                &mut SeatCamera::default(),
            )
            .expect("the self-click is consumed");
            assert!(planning.active());
            assert!(
                checked[1].commands.is_empty(),
                "Planning Mode refuses the self action: {:?}",
                checked[1].commands
            );
        });
    }

    /// A smart planning click counts the nodes the batch's earlier plan
    /// action reserved; over the bound the batch is refused whole.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_plan_and_smart_in_one_batch_share_the_node_bound() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (_, mcv, (mx, my)) = seat_state(&scenario);
            let sixteen = proto::Action {
                action_id: 2,
                camera_revision: 0,
                action: Some(proto::action::Action::Plan(proto::ActionRawPlan {
                    unit_tags: vec![mcv],
                    nodes: (0..16).map(|i| plan_node(0, mx + i, my)).collect(),
                    ..Default::default()
                })),
            };
            let mut selection = SeatSelection::default();
            let mut groups = SeatControlGroups::default();
            let mut modes = SeatOrderModes::default();
            let mut planning = SeatPlanningMode::default();
            let mut reservation = PlanReservation::default();
            let refused = check_actions_with_options(
                &scenario,
                0,
                &[
                    planning_toggle(1),
                    sixteen,
                    // A cell no pending node names: a click on (mx + 1, my)
                    // would join that same-frame node and add nothing.
                    smart_planning_move(mcv, mx, my + 1),
                ],
                0,
                false,
                &mut selection,
                &mut groups,
                &mut modes,
                &mut planning,
                &mut reservation,
                &mut SeatSidebar::default(),
                &mut SeatCamera::default(),
            )
            .expect_err("the smart click passes the node bound");
            assert_eq!(
                refused[2].code,
                proto::ActionResultCode::ActionResultInvalidArgument as i32
            );
        });
    }
}
