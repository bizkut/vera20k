//! The screen spatial actions (RFC 0002 section 11, phase 6 chains 4a and
//! 4b): `SelectPoint`, `SelectRect`, `Order` (`ActionSpatialOrder`),
//! `UnitCommand`, `PlaceBuilding`, `SuperWeaponTarget` and the two point forms
//! of `CameraMove`.
//!
//! Each is the windowed game's own input for the seat. A point names a bin of
//! the seat's `SpatialCameraSetup` grid; the game sees the bin's sample point
//! through the seat camera's window ([`SpatialProjection`]), resolves the
//! clicked cell through the tactical inverse (`ScreenPixelToCell
//! @ 0x006D6590`, [`seat_pick::world_point_to_cell`]) and the object through
//! the seat's own pick (`Tactical::PickObjectAtScreenPoint @ 0x006DA380`,
//! [`seat_pick::hover_object_at_point`] over the seat's fog), so a click on
//! an object the seat cannot see resolves as that pick does: as nothing, or
//! the cell. The release's decisions are the core owners the windowed
//! client's `tactical_left_up` calls: [`seat_click::resolve_click`] for the
//! context order and [`seat_selection`] for the click, band and type
//! selections. Commands go through the same batch draft and ledger as every
//! other action; an OFFLINE seat commits the client's `Command::Select`, a
//! LOCKSTEP seat keeps its selection per seat.

use vera20k_core::sim::command::Command;
use vera20k_core::sim::ext_modules::client_reads;
use vera20k_core::sim::seat_beacons::{self, BeaconRelay, PlacementFeedback};
use vera20k_core::sim::seat_click::{self, ClickMode, ClickModifiers, ClickTarget, LeftRelease};
use vera20k_core::sim::seat_cursor::{self, HoverObject, OrderMode};
use vera20k_core::sim::seat_ferry;
use vera20k_core::sim::seat_formation_line::{
    FormationPath, LeftPress, LeftPressState, formation_line_orders, left_press,
};
use vera20k_core::sim::seat_guard_zone;
use vera20k_core::sim::seat_input_modes;
use vera20k_core::sim::seat_mode_click;
use vera20k_core::sim::seat_order_modes::BeaconModeRequest;
use vera20k_core::sim::seat_pick::{self, SeatWorld};
use vera20k_core::sim::seat_planning;
use vera20k_core::sim::seat_radar::geometry::NativeRadarSurfaceGeometry;
use vera20k_core::sim::seat_radar::{self, action::RadarAction};
use vera20k_core::sim::seat_spatial::{self, SpatialProjection};
use vera20k_core::sim::seat_targeting::{
    self, PlaceAction, PlacementClick, SeatTargeting, TacticalPointerMode,
};
use vera20k_core::sim::world::ControlProjection;

use super::{
    CheckedAction, Context, Failure, FormationLocks, PickFrame, PlanReservation, SeatAutomation,
    SeatCamera, SeatInputModes, SeatOrderModes, SeatPlanningMode, SeatSelection, SeatSidebar,
    TargetSpec, ValueSpec, apply_selection_mutation, check_raw_order, dispatch_click, failure,
    row_spec, seat_selection,
};
use crate::proto;
use crate::raw::beacons::SeatBeacons;

/// Whether `action` is spatial: it names a point of the seat's grid, so a
/// stale `Action.camera_revision` refuses it (RFC 0002 section 11).
pub(super) fn is_spatial(action: &proto::action::Action) -> bool {
    use proto::action::Action;
    use proto::action_camera_move::Target;
    match action {
        Action::SelectPoint(_)
        | Action::SelectRect(_)
        | Action::SpatialOrder(_)
        | Action::UnitCommand(_)
        | Action::PlaceBuilding(_)
        | Action::SuperWeaponTarget(_)
        | Action::FormationLine(_) => true,
        Action::CameraMove(move_) => matches!(
            move_.target,
            Some(Target::MinimapPoint(_) | Target::ScreenPoint(_))
        ),
        _ => false,
    }
}

/// The world pixel a screen point names: its bin's sample point through the
/// seat camera's window.
fn screen_world_point(
    context: &Context<'_>,
    camera: &SeatCamera,
    point: Option<&proto::SpatialPoint>,
) -> Result<(f32, f32), Failure> {
    let point = point.ok_or_else(|| {
        failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the action names no screen point",
        )
    })?;
    SpatialProjection::new(context.spatial, camera)
        .screen_bin_world_sample(point.y, point.x)
        .ok_or_else(|| {
            failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                format!(
                    "({}, {}) is outside the seat's {:?} screen grid",
                    point.x,
                    point.y,
                    context.spatial.screen()
                ),
            )
        })
}

/// The seat's control projection, or `NotParticipant`.
fn seat_control<'a>(context: &Context<'a>) -> Result<ControlProjection<'a>, Failure> {
    super::click::control(context.sim, context.seat, context.house).ok_or_else(|| {
        failure(
            proto::ActionResultCode::ActionResultNotParticipant,
            "the seat has no control projection",
        )
    })
}

/// The cell a click at `world` names (`0x006D6590`), as the client's cursor
/// takes it.
fn clicked_cell(context: &Context<'_>, world: (f32, f32)) -> (u16, u16) {
    let cells = context
        .sim
        .resolved_terrain()
        .map(|terrain| terrain as &dyn vera20k_core::map::terrain::TacticalCellLookup);
    seat_pick::world_point_to_cell(world.0, world.1, cells)
}

/// The seat's pick at `world`: the object `ProcessClickCoords @ 0x00692300`
/// hands DetermineAction, over the seat's own fog and ownership.
fn picked_object(context: &Context<'_>, world: (f32, f32)) -> Option<HoverObject> {
    let control = super::click::control(context.sim, context.seat, context.house)?;
    seat_pick::hover_object_at_point(
        SeatWorld::new(context.sim, Some(context.rules), control),
        None,
        world.0,
        world.1,
        context.sim.interner().resolve(context.house),
        false,
    )
}

/// `ActionSelectPoint`: the release's click selection at a screen point.
pub(super) fn check_select_point(
    context: &Context<'_>,
    action: &proto::Action,
    select: &proto::ActionSelectPoint,
    owner: &mut SeatSelection,
    camera: &SeatCamera,
    planning: &SeatPlanningMode,
    beacons: &mut SeatBeacons,
) -> Result<CheckedAction, Failure> {
    use proto::action_select_point::Mode;
    let no_mode = || {
        failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the point selection names no mode",
        )
    };
    let mode = Mode::try_from(select.mode).map_err(|_| no_mode())?;
    let world = screen_world_point(context, camera, select.point.as_ref())?;
    let control = seat_control(context)?;
    let sim = context.sim;
    let rules = Some(context.rules);
    let interner = Some(sim.interner());
    let owner_name = sim.interner().resolve(context.house);
    let seat_world = SeatWorld::new(sim, rules, control.clone());
    let click_order = PickFrame::of_simulation(sim, rules).order;
    let current = owner.members(sim, context.house, &control);
    // A click over a beacon with nothing selected answers 0x3D
    // (`0x006927C5`), whatever the held keys: the release selects the beacon.
    if current.is_empty() && select_beacon(context, clicked_cell(context, world), owner, beacons) {
        return Ok(no_change(action));
    }
    let playfield = sim.playfield_bounds().is_some();
    let terrain = sim.resolved_terrain();
    let fog = sim.fog();
    let plain_click = |additive: bool| {
        seat_selection::compute_click_selection_snapshot_with_playfield(
            seat_world,
            &click_order,
            &current,
            Some(fog),
            Some(owner_name),
            world.0,
            world.1,
            additive,
            rules,
            interner,
            playfield,
            terrain,
        )
    };
    let mutation = match mode {
        Mode::Unspecified => return Err(no_mode()),
        Mode::Select => plain_click(false),
        // Shift: the toggle arm (action 8, `0x004ABD24`).
        Mode::Toggle => plain_click(true),
        // VERA's right-click-orders double-click (`dispatch::
        // double_click_type_select`): TypeSelect's defeat guard `0x00732961`
        // and a pick it cannot widen leave the plain click.
        Mode::AllTypeScreen => seat_selection::selection_navigation_allowed_for(sim, context.house)
            .then(|| {
                let screen_order = camera.screen_order(sim, &click_order);
                seat_selection::compute_double_click_type_select_with_playfield(
                    seat_world,
                    &click_order,
                    &screen_order,
                    Some((fog, sim.house_alliances().as_map())),
                    Some(owner_name),
                    world.0,
                    world.1,
                    rules,
                    interner,
                    playfield,
                    terrain,
                )
            })
            .flatten()
            .or_else(|| plain_click(false)),
        // The held TypeSelect key's click over the map scope
        // (`tactical_left_up`'s held arm): the pick's type group, or the
        // plain click when nothing is picked.
        Mode::AllTypeMap => match seat_pick::pick_entity_at_point(
            seat_world,
            &click_order,
            Some(fog),
            Some(owner_name),
            world.0,
            world.1,
            interner,
            terrain,
        ) {
            Some(clicked) => Some(
                seat_selection::compute_type_select_click_mutation_with_playfield(
                    seat_world,
                    &seat_selection::map_entity_creation_order(sim.entities()),
                    &current,
                    clicked,
                    false,
                    Some(owner_name),
                    rules,
                    interner,
                    playfield,
                ),
            ),
            None => plain_click(false),
        },
    };
    let Some(mutation) = mutation else {
        // A Shift click on nothing, or a click on nothing with nothing
        // selected, leaves the selection as it was.
        return Ok(no_change(action));
    };
    let commands: Vec<_> = apply_selection_mutation(
        context,
        owner,
        &control,
        current,
        &mutation,
        planning.active(),
    )
    .into_iter()
    .collect();
    Ok(CheckedAction {
        action: action.clone(),
        units: mutation.select,
        no_commands_ok: commands.is_empty(),
        commands,
        selection_command: None,
    })
}

/// `ActionSelectRect`: the band box release over each rectangle in turn.
pub(super) fn check_select_rect(
    context: &Context<'_>,
    action: &proto::Action,
    select: &proto::ActionSelectRect,
    owner: &mut SeatSelection,
    camera: &SeatCamera,
    planning: &SeatPlanningMode,
) -> Result<CheckedAction, Failure> {
    if select.rects.is_empty() {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the band selection names no rectangle",
        ));
    }
    let mut corners = Vec::with_capacity(select.rects.len());
    for rect in &select.rects {
        let a = screen_world_point(context, camera, rect.p0.as_ref())?;
        let b = screen_world_point(context, camera, rect.p1.as_ref())?;
        corners.push((a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)));
    }
    let control = seat_control(context)?;
    let sim = context.sim;
    let rules = Some(context.rules);
    let owner_name = sim.interner().resolve(context.house);
    let seat_world = SeatWorld::new(sim, rules, control.clone());
    let order = PickFrame::of_simulation(sim, rules).order;
    // The band's candidates are the screen list; whether it caught anything
    // asks the screen list plus the bulk-registered buildings (`0x006D9CE0`).
    let screen_order = camera.screen_order(sim, &order);
    let preflight_order = camera.band_preflight_order(sim, context.rules, context.house, &order);
    let playfield = sim.playfield_bounds().is_some();
    let mut units = Vec::new();
    let mut commands = Vec::new();
    for (min_x, min_y, max_x, max_y) in corners {
        let current = owner.members(sim, context.house, &control);
        let Some(mutation) = seat_selection::compute_box_selection_snapshot_with_playfield(
            seat_world,
            &preflight_order,
            &screen_order,
            &current,
            Some((sim.fog(), sim.house_alliances().as_map())),
            Some(owner_name),
            min_x,
            min_y,
            max_x,
            max_y,
            select.add,
            rules,
            Some(sim.houses()),
            Some(sim.interner()),
            playfield,
        ) else {
            // An empty band leaves the selection; the release's fall-through
            // click is the agent's own `SelectPoint` or `Order`.
            continue;
        };
        commands.extend(apply_selection_mutation(
            context,
            owner,
            &control,
            current,
            &mutation,
            planning.active(),
        ));
        units.extend(mutation.select);
    }
    Ok(CheckedAction {
        action: action.clone(),
        units,
        no_commands_ok: commands.is_empty(),
        commands,
        selection_command: None,
    })
}

/// The seat interface an `ActionSpatialOrder` reads and writes.
pub(super) struct OrderInterface<'a> {
    pub selection: &'a mut SeatSelection,
    pub camera: &'a mut SeatCamera,
    pub order_modes: &'a mut SeatOrderModes,
    pub sidebar: &'a mut SeatSidebar,
    pub targeting: &'a mut SeatTargeting,
    pub beacons: &'a mut SeatBeacons,
    pub input_modes: &'a mut SeatInputModes,
    pub planning: &'a mut SeatPlanningMode,
    pub plan_reservation: &'a mut PlanReservation,
    pub formation_locks: &'a FormationLocks,
    pub automation: &'a mut SeatAutomation,
}

/// `ActionSpatialOrder`: the tactical left release at a screen point
/// (`DisplayClass::BandBox_LeftUp @ 0x004AB9B0`, the windowed client's
/// `left_up_branches` and `tactical_left_up`): an armed building's placement
/// whatever the selection (`0x004ABA16`), the selected Super's SPECIAL_PLACE
/// with nothing selected (`0x00692610..0x00692673`), the Repair, Sell or
/// Power mode's click, Planning Mode's node click, the beacon arms, else the
/// context dispatch for the seat's selection and, where DetermineAction
/// answers Select or leaves the click to selection, the release's click
/// selection.
pub(super) fn check_spatial_order(
    context: &Context<'_>,
    action: &proto::Action,
    order: &proto::ActionSpatialOrder,
    seat: OrderInterface<'_>,
) -> Result<CheckedAction, Failure> {
    if order.on_minimap {
        return radar_release(
            context,
            action,
            order.point.as_ref(),
            order.modifiers.as_ref(),
            seat,
        );
    }
    // In Planning Mode PlanMgr's press (`0x0063A5A0`, run before the press
    // takes the capture at `0x00693187`) may refuse it: the press arms
    // nothing and its release finds no capture (`0x00693232`), so the click
    // does nothing.
    let world = screen_world_point(context, seat.camera, order.point.as_ref())?;
    if planning_press(context, seat.selection, seat.planning, world)?.0 {
        return Ok(no_change(action));
    }
    left_release(context, action, order, seat)
}

/// PlanMgr's press at `world` in Planning Mode: whether it refuses the press
/// (`0x0063A5A0`) and whether it lands on the hover node (`AC4CCC`,
/// `0x0063A736`). Both are false outside Planning Mode.
fn planning_press(
    context: &Context<'_>,
    selection: &SeatSelection,
    planning: &SeatPlanningMode,
    world: (f32, f32),
) -> Result<(bool, bool), Failure> {
    if !planning.active() {
        return Ok((false, false));
    }
    let control = seat_control(context)?;
    let sim = context.sim;
    let selected = seat_planning::planning_actors(
        sim,
        &control,
        selection.members(sim, context.house, &control),
    );
    let point = planning_point(world);
    if sim.planning_press_refusal(&selected, point).is_some() {
        return Ok((true, false));
    }
    let on_node = sim
        .planning_input_node_at_screen(context.house, None, point)
        .and_then(|_| sim.planning_hover_node(context.house, &selected, point))
        .is_some();
    Ok((false, on_node))
}

/// `DisplayClass::BandBox_LeftUp @ 0x004AB9B0` for a release whose press
/// held the capture and armed no band, at `order`'s point.
fn left_release(
    context: &Context<'_>,
    action: &proto::Action,
    order: &proto::ActionSpatialOrder,
    seat: OrderInterface<'_>,
) -> Result<CheckedAction, Failure> {
    // A pending placement takes the clicked Cell, whatever the action
    // (`0x004ABA16..0x004ABC67`).
    if seat.targeting.armed_building_type().is_some() {
        return check_place_building(
            context,
            action,
            order.point.as_ref(),
            seat.camera,
            seat.targeting,
            seat.sidebar,
        );
    }
    let control = seat_control(context)?;
    let sim = context.sim;
    let current = seat.selection.members(sim, context.house, &control);
    // DetermineAction answers the selected Super only with nothing selected;
    // with a selection the click is the selection's own.
    if current.is_empty() && seat.targeting.armed_super_weapon_type().is_some() {
        return check_super_weapon_target(
            context,
            action,
            order.point.as_ref(),
            seat.camera,
            seat.selection,
            seat.targeting,
        );
    }
    let world = screen_world_point(context, seat.camera, order.point.as_ref())?;
    let cell = clicked_cell(context, world);
    // Repair, Sell and Power own the click (`sim::seat_mode_click`): the
    // target is the seat's own pick, the command the release's; the mode
    // stays armed and the selection is kept.
    let pointer = seat
        .targeting
        .tactical_pointer_mode(*seat.order_modes, current.is_empty());
    if matches!(
        pointer,
        TacticalPointerMode::RepairSell | TacticalPointerMode::Power
    ) {
        let answer = seat_mode_click::mode_click(
            sim,
            context.rules,
            context.rules.overlay_registry(),
            &control,
            Some(context.house),
            pointer,
            seat.order_modes.repair(),
            picked_object(context, world)
                .and_then(HoverObject::techno)
                .map(|target| target.stable_id),
            cell,
            false,
        );
        let commands: Vec<_> = answer
            .and_then(|answer| answer.command(sim))
            .into_iter()
            .collect();
        return Ok(CheckedAction {
            action: action.clone(),
            units: Vec::new(),
            no_commands_ok: commands.is_empty(),
            commands,
            selection_command: None,
        });
    }
    // VERA's ferry click takes the click next (`dispatch.rs`'s left-button
    // tools): with no transport left selected it is an ordinary click.
    if seat.input_modes.ferry()
        && let Some(checked) = ferry_click(
            context,
            action,
            &control,
            cell,
            seat.selection,
            seat.input_modes,
            seat.automation,
        )
    {
        return Ok(checked);
    }
    // VERA's guard-zone click takes it next (`dispatch.rs`): with nothing
    // selected that the armed mode takes it is an ordinary click.
    if seat.input_modes.guard_zone()
        && let Some(checked) = guard_zone_click(
            context,
            action,
            &control,
            cell,
            seat.selection,
            seat.input_modes,
            seat.automation,
        )
    {
        return Ok(checked);
    }
    // PlanMgr's release (`0x0063A8E0`): the hover node takes the click.
    if seat.planning.active()
        && let Some(checked) = planning_node_click(
            context,
            action,
            &control,
            world,
            seat.selection,
            seat.planning,
        )
    {
        return Ok(checked);
    }
    // With nothing selected DetermineAction answers 0x3C in beacon mode
    // (`0x006929AF`), else 0x3D over a beacon (`0x006927BC..0x006927C5`).
    if current.is_empty() {
        if seat.order_modes.beacon() {
            place_beacon(context, cell, seat.order_modes, seat.beacons);
            return Ok(no_change(action));
        }
        if select_beacon(context, cell, seat.selection, seat.beacons) {
            return Ok(no_change(action));
        }
    }
    let keys = order.modifiers.as_ref();
    let modifiers = ClickModifiers {
        ctrl: keys.is_some_and(|keys| keys.ctrl),
        shift: keys.is_some_and(|keys| keys.shift),
        alt: keys.is_some_and(|keys| keys.alt),
    };
    let resolution = seat_click::resolve_click(
        sim,
        context.rules,
        &control,
        &current,
        ClickTarget {
            cell,
            object: picked_object(context, world),
            cell_visible: client_reads::cell_in_sight(&context.view, cell.0, cell.1),
        },
        modifiers,
        // The client's release: the ordinary order mode, friendly clicks
        // left to selection (`try_queue_context_order(.., true)`).
        ClickMode::Tactical {
            owner: context.house,
            order_mode: OrderMode::Move,
            planning: seat.planning.active(),
            formation_locks: seat.formation_locks,
            select_friendly_clicks: !seat.planning.active(),
            full_visibility: false,
        },
    );
    // `queue_context_order`: a click the dispatch leaves to selection takes
    // the click pick, toggling under Shift; DetermineAction's Select clears
    // first, so Shift toggles nothing (`0x004ABDD3`).
    let toggle = if resolution.pick {
        Some(modifiers.shift)
    } else {
        match resolution.release {
            LeftRelease::Select => Some(false),
            LeftRelease::Nothing => return Ok(no_change(action)),
            LeftRelease::Dispatch => None,
        }
    };
    let Some(toggle) = toggle else {
        let mut checked = dispatch_click(
            context,
            action,
            current,
            resolution,
            seat.planning.active(),
            seat.plan_reservation,
        )?;
        // A dispatch the receivers admit no command for still consumes the
        // click, as the client's does.
        checked.no_commands_ok = checked.commands.is_empty();
        return Ok(checked);
    };
    let rules = Some(context.rules);
    let mutation = seat_selection::compute_click_selection_snapshot_with_playfield(
        SeatWorld::new(sim, rules, control.clone()),
        &PickFrame::of_simulation(sim, rules).order,
        &current,
        Some(sim.fog()),
        Some(sim.interner().resolve(context.house)),
        world.0,
        world.1,
        toggle,
        rules,
        Some(sim.interner()),
        sim.playfield_bounds().is_some(),
        sim.resolved_terrain(),
    );
    let Some(mutation) = mutation else {
        return Ok(no_change(action));
    };
    let commands: Vec<_> = apply_selection_mutation(
        context,
        seat.selection,
        &control,
        current,
        &mutation,
        seat.planning.active(),
    )
    .into_iter()
    .collect();
    Ok(CheckedAction {
        action: action.clone(),
        units: mutation.select,
        no_commands_ok: commands.is_empty(),
        commands,
        selection_command: None,
    })
}

/// The most points an `ActionFormationLine` path takes.
const MAX_FORMATION_PATH: usize = 256;

/// `ActionFormationLine`: VERA's formation line drag (the windowed client's
/// `begin_formation_line` press and its release, `sim::seat_formation_line`).
/// Each path point is its bin's sample point, in world pixels, as the
/// client's cursor trail is, so the client's own spacing and length rules
/// decide. A line too short to be one, or Planning Mode, is the ordinary
/// release at the last point.
pub(super) fn check_formation_line(
    context: &Context<'_>,
    action: &proto::Action,
    line: &proto::ActionFormationLine,
    seat: OrderInterface<'_>,
) -> Result<CheckedAction, Failure> {
    if line.path.is_empty() || line.path.len() > MAX_FORMATION_PATH {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            format!("a formation line names 1..={MAX_FORMATION_PATH} points"),
        ));
    }
    let worlds = line
        .path
        .iter()
        .map(|point| screen_world_point(context, seat.camera, Some(point)))
        .collect::<Result<Vec<_>, _>>()?;
    let control = seat_control(context)?;
    let sim = context.sim;
    let current = seat.selection.members(sim, context.house, &control);
    // The press at the path's first point decides the drag, as the
    // client's (`sim::seat_formation_line::left_press`).
    let (planning_refused, on_planning_node) =
        planning_press(context, seat.selection, seat.planning, worlds[0])?;
    let mut units = 0;
    let press = left_press(
        LeftPressState {
            planning_refused,
            on_planning_node,
            pointer_armed: seat.targeting.mode().is_some(),
            modes: *seat.order_modes,
            ferry_or_guard_armed: seat.input_modes.ferry() || seat.input_modes.guard_zone(),
            formation_key: seat.input_modes.formation_line(),
        },
        || {
            units = vera20k_core::sim::seat_formation::formation_units(
                sim,
                &control,
                &current,
                vera20k_core::sim::seat_formation::standing_cell,
                context.rules.ares(),
            )
            .len();
            units
        },
    );
    let release = proto::ActionSpatialOrder {
        point: line.path.last().cloned(),
        ..Default::default()
    };
    match press {
        // The refused press arms nothing and the release finds no capture.
        LeftPress::Refused => return Ok(no_change(action)),
        // An armed mode or the Planning hover node keeps no drag: the release
        // is that click at the release point.
        LeftPress::Click => return left_release(context, action, &release, seat),
        LeftPress::BandBox if !seat.input_modes.formation_line() => {
            return Err(failure(
                proto::ActionResultCode::ActionResultNotPermitted,
                "without the Formation Line key held the drag is a band box (select_rect)",
            ));
        }
        LeftPress::BandBox => {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "a formation line needs two or more selected units that take a point; \
                 the drag is a band box (select_rect)",
            ));
        }
        LeftPress::FormationLine => {}
    }
    let mut path = FormationPath::new(worlds[0], units, line.block);
    for &world in &worlds[1..] {
        path.push(world);
    }
    if path.is_order()
        && let Some(orders) = formation_line_orders(
            sim,
            context.rules,
            &control,
            context.house,
            0,
            &current,
            &path,
            OrderMode::Move,
            seat.planning.active(),
        )
    {
        return Ok(CheckedAction {
            action: action.clone(),
            units: orders.receivers,
            commands: orders
                .commands
                .into_iter()
                .map(|command| command.payload)
                .collect(),
            no_commands_ok: false,
            selection_command: None,
        });
    }
    // A line too short, or Planning Mode: the release at the last point,
    // whose press was the path's first.
    left_release(context, action, &release, seat)
}

/// `ActionUnitCommand`: one command-table row for the seat's selected units,
/// targeted at the seat's pick, through the raw order's own check.
pub(super) fn check_unit_command(
    context: &Context<'_>,
    action: &proto::Action,
    command: &proto::ActionUnitCommand,
    selection: &SeatSelection,
    camera: &SeatCamera,
) -> Result<CheckedAction, Failure> {
    use proto::action_raw_order::Target;
    let target_spec = match row_spec(command.command) {
        // Unknown rows answer as the raw order does.
        None => None,
        Some((target, ValueSpec::None, true)) if target != TargetSpec::None => Some(target),
        Some(_) => {
            return Err(failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                format!(
                    "row {} takes no point for units: use the raw or interface action",
                    command.command
                ),
            ));
        }
    };
    // The pick: the seat's at a screen point, or its radar's at a minimap
    // point (`GetObjectAtRadarPixel 0x00656750`).
    let (clicked, picked) = if command.on_minimap {
        let Some(pick) = radar_pick(context, command.point.as_ref(), camera)? else {
            return Ok(no_change(action));
        };
        pick
    } else {
        let world = screen_world_point(context, camera, command.point.as_ref())?;
        (clicked_cell(context, world), picked_object(context, world))
    };
    let control = seat_control(context)?;
    let sim = context.sim;
    // The row's units are the selection's own objects: the command table
    // names only the seat's house's units.
    let units: Vec<u64> = selection
        .members(sim, context.house, &control)
        .into_iter()
        .filter(|&id| {
            sim.entities()
                .get(id)
                .is_some_and(|entity| entity.owner() == context.house)
        })
        .collect();
    if units.is_empty() && target_spec.is_some() {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the seat has no selected units of its own",
        ));
    }
    // `Selection__DispatchMultiUnitOrder` clamps the shared Cell
    // (`0x004AE77E`, `Clamp_To_Playfield @ 0x00586E50`).
    let cell = sim.clamped_click_cell(clicked);
    let cell = Target::Cell(proto::CellPoint {
        x: u32::from(cell.0),
        y: u32::from(cell.1),
    });
    let object = || {
        picked
            .and_then(HoverObject::techno)
            .map(|target| Target::UnitTag(target.stable_id))
    };
    let target = match target_spec {
        None | Some(TargetSpec::None) => None,
        Some(TargetSpec::Cell) => Some(cell),
        Some(TargetSpec::Object) => Some(object().ok_or_else(|| {
            failure(
                proto::ActionResultCode::ActionResultInvalidTarget,
                "the seat picks no object at the point",
            )
        })?),
        Some(TargetSpec::Any) => Some(object().unwrap_or(cell)),
    };
    check_raw_order(
        context,
        action,
        &proto::ActionRawOrder {
            command: command.command,
            target,
            value: None,
            unit_tags: units,
        },
    )
}

/// `ActionPlaceBuilding`: `BandBox_LeftUp`'s placement branch
/// (`0x004ABA16..0x004ABC67`) at the clicked cell
/// ([`SeatTargeting::click_placement`]). The visibility byte (+0x1181) is the
/// seat's own: its shroud over the foundation at the clicked origin, which a
/// player's cursor resting at the point latches (`UpdateFoundationCenter
/// 0x004A94DA`). A local refusal is the client's CannotDeployHere
/// (`0x004ABC76`): the placement stays armed and the action answers
/// `CANNOT_PLACE`.
pub(super) fn check_place_building(
    context: &Context<'_>,
    action: &proto::Action,
    point: Option<&proto::SpatialPoint>,
    camera: &SeatCamera,
    targeting: &mut SeatTargeting,
    sidebar: &mut SeatSidebar,
) -> Result<CheckedAction, Failure> {
    let world = screen_world_point(context, camera, point)?;
    let cell = clicked_cell(context, world);
    place_at_cell(context, action, cell, targeting, sidebar)
}

/// `ActionPlaceBuilding{on_minimap}`: the radar's click with a building
/// armed ([`radar_release`]). Its release places at the pick's Cell
/// (`0x004ABA16`) only where the radar answers an action: with nothing
/// selected it answers none (`0x00653B91..0x00653BD3` exits to
/// `0x00653D62`) and the press recentres the view instead.
pub(super) fn check_place_building_on_minimap(
    context: &Context<'_>,
    action: &proto::Action,
    point: Option<&proto::SpatialPoint>,
    seat: OrderInterface<'_>,
) -> Result<CheckedAction, Failure> {
    if seat.targeting.armed_building_type().is_none() {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "no building is armed for placement",
        ));
    }
    radar_release(context, action, point, None, seat)
}

/// `ActionSuperWeaponTarget{on_minimap}`: the radar's click with the
/// selected Super and nothing selected ([`radar_release`]): the armed
/// type's index answers the action (`0x00653B3A..0x00653C63`, Ares
/// `10034D00`), whose release launches at the pick's Cell (`0x004AC20C`). A
/// type the radar keeps no action for is refused.
pub(super) fn check_super_weapon_target_on_minimap(
    context: &Context<'_>,
    action: &proto::Action,
    point: Option<&proto::SpatialPoint>,
    seat: OrderInterface<'_>,
) -> Result<CheckedAction, Failure> {
    let armed = seat.targeting.armed_super_weapon_type().ok_or_else(|| {
        failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "no superweapon is selected",
        )
    })?;
    let control = seat_control(context)?;
    if !seat
        .selection
        .members(context.sim, context.house, &control)
        .is_empty()
    {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the seat has a selection: its release is the selection's Order",
        ));
    }
    if let Some(click) = radar_click(context, point, None, &seat)?
        && click.action.and_then(RadarAction::place_action).is_none()
    {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            format!("the radar keeps no targeting action for {armed}"),
        ));
    }
    radar_release(context, action, point, None, seat)
}

/// `BandBox_LeftUp`'s placement branch at `cell` (`0x004ABA16..0x004ABC67`).
fn place_at_cell(
    context: &Context<'_>,
    action: &proto::Action,
    cell: (u16, u16),
    targeting: &mut SeatTargeting,
    sidebar: &mut SeatSidebar,
) -> Result<CheckedAction, Failure> {
    let (sim, rules, seat) = (context.sim, context.rules, context.house);
    let click = targeting
        .click_placement(
            sim,
            rules,
            cell,
            |owner, type_id, origin| {
                seat_targeting::foundation_visible(sim, rules, seat, owner, type_id, origin)
            },
            sidebar,
        )
        .ok_or_else(|| {
            failure(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "no building is armed for placement",
            )
        })?;
    match click {
        // `0x004ABA16`: an expired product leaves the type armed and the
        // click does nothing.
        PlacementClick::NoProduct => Ok(no_change(action)),
        PlacementClick::Refused {
            type_id, origin, ..
        } => Err(failure(
            proto::ActionResultCode::ActionResultCannotPlace,
            format!(
                "{type_id} cannot be placed at ({}, {}): outside the build area or not wholly explored",
                origin.0, origin.1
            ),
        )),
        PlacementClick::Placed { command, .. } => Ok(CheckedAction {
            action: action.clone(),
            units: Vec::new(),
            commands: vec![command],
            no_commands_ok: false,
            selection_command: None,
        }),
    }
}

/// `ActionSuperWeaponTarget`: the tactical release's SPECIAL_PLACE
/// (`BandBox_LeftUp 0x004AC20C`) with nothing selected, at the clicked cell,
/// as the windowed client's `launch_super_weapon_at_cursor`: the pointer gate
/// over the seat's pick (`SuperWeaponType::GetAction 0x006CEF80`), then the
/// type the armed `Action=` names and its launch command. The Super stays
/// selected until its launch's tail drops it.
pub(super) fn check_super_weapon_target(
    context: &Context<'_>,
    action: &proto::Action,
    point: Option<&proto::SpatialPoint>,
    camera: &SeatCamera,
    selection: &SeatSelection,
    targeting: &SeatTargeting,
) -> Result<CheckedAction, Failure> {
    let armed = targeting.armed_super_weapon_type().ok_or_else(|| {
        failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "no superweapon is selected",
        )
    })?;
    let control = seat_control(context)?;
    let (sim, rules, seat) = (context.sim, context.rules, context.house);
    if !selection.members(sim, seat, &control).is_empty() {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the seat has a selection: its release is the selection's Order",
        ));
    }
    let world = screen_world_point(context, camera, point)?;
    let Some(super_weapon) = rules.super_weapon(armed) else {
        return Ok(no_change(action));
    };
    let picked = picked_object(context, world)
        .and_then(HoverObject::techno)
        .map(|target| target.stable_id);
    if !seat_targeting::super_weapon_pointer_target_is_valid(sim, seat, super_weapon.kind, picked) {
        return Ok(no_change(action));
    }
    let type_action = super_weapon.action.as_deref().unwrap_or("None");
    let Some((_, command)) = seat_targeting::special_place_command(
        sim,
        rules,
        seat,
        armed,
        PlaceAction::Stock(type_action),
        clicked_cell(context, world),
        context.paid,
    ) else {
        // `0x004AC294`: an action that names no type queues nothing.
        return Ok(no_change(action));
    };
    Ok(CheckedAction {
        action: action.clone(),
        units: Vec::new(),
        commands: vec![command],
        no_commands_ok: false,
        selection_command: None,
    })
}

/// `CameraMove{screen_point}` (VERA): centre the view on the screen bin's
/// sample point, then clamp.
pub(super) fn move_camera_to_screen_point(
    context: &Context<'_>,
    point: &proto::SpatialPoint,
    camera: &mut SeatCamera,
) -> Result<(), Failure> {
    let world = screen_world_point(context, camera, Some(point))?;
    camera.focus_on_world_clamped(world, context.bounds);
    Ok(())
}

/// `CameraMove{minimap_point}`: the radar's camera click
/// (`RadarClass::Action @ 0x006539D0`). It does nothing while the seat's
/// radar is offline (`HouseClass::Has_Radar @ 0x00508DF0`,
/// `0x006539E6..0x00653A0A`) or on the empty Cell (0,0) the radar's pick
/// starts from (`0x00653D84..0x00653D8C`); otherwise it centres on the
/// clamped cell's centre ([`seat_spatial::focus_camera_on_minimap_pixel`]).
pub(super) fn move_camera_to_minimap_point(
    context: &Context<'_>,
    point: &proto::SpatialPoint,
    camera: &mut SeatCamera,
) -> Result<(), Failure> {
    let sim = context.sim;
    let pixel = (point.x, point.y);
    let (width, height) = context.spatial.minimap();
    if pixel.0 >= width || pixel.1 >= height {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            format!(
                "({}, {}) is outside the seat's {:?} minimap grid",
                point.x,
                point.y,
                context.spatial.minimap()
            ),
        ));
    }
    let owner = sim.interner().resolve(context.house);
    if !vera20k_core::sim::radar::has_radar_for_owner(sim, context.rules, owner) {
        return Ok(());
    }
    let (Some(terrain), Some(bounds), Some(map_size)) = (
        sim.resolved_terrain(),
        sim.playfield_bounds(),
        sim.map_size_diamond(),
    ) else {
        return Ok(());
    };
    let Some(surface) = NativeRadarSurfaceGeometry::from_playfield(terrain, bounds) else {
        return Ok(());
    };
    let projection = SpatialProjection::new(context.spatial, camera);
    if projection.minimap_pixel_cell(pixel, surface) == Some((0, 0)) {
        return Ok(());
    }
    seat_spatial::focus_camera_on_minimap_pixel(
        camera,
        context.spatial,
        surface,
        pixel,
        map_size,
        Some(terrain),
        context.bounds,
    );
    Ok(())
}

/// A radar click at a minimap point (`RadarClass::Action @ 0x006539D0`):
/// the pick (`GetObjectAtRadarPixel @ 0x00656750` over the seat's dot
/// tracker) and the action the radar answers there
/// ([`seat_radar::action::radar_action`]). `None` while the seat's radar is
/// offline (`HouseClass::Has_Radar @ 0x00508DF0`, `0x006539E6..0x00653A0A`),
/// without a radar picture, or on the empty Cell (0,0) the pick starts from
/// (`0x00653AC6`).
struct RadarClick {
    cell: (u16, u16),
    object: Option<HoverObject>,
    action: Option<RadarAction>,
}

fn radar_click(
    context: &Context<'_>,
    point: Option<&proto::SpatialPoint>,
    keys: Option<&proto::CursorModifiers>,
    seat: &OrderInterface<'_>,
) -> Result<Option<RadarClick>, Failure> {
    let Some((cell, object)) = radar_pick(context, point, seat.camera)? else {
        return Ok(None);
    };
    let (sim, rules, house) = (context.sim, context.rules, context.house);
    let control = seat_control(context)?;
    let current = seat.selection.members(sim, house, &control);
    // Radar653C6A asks the projected order selection's What_Action for the
    // tracker identity, without mouse-over (`0x00653C9A`).
    let selected = vera20k_core::sim::seat_interface::projected_order_selection(
        sim,
        Some(rules),
        &current,
        object
            .and_then(HoverObject::techno)
            .map(|target| target.stable_id),
    );
    let modifier = vera20k_core::sim::seat_interface::resolve_order_modifiers_for_selection(
        sim,
        Some(rules),
        &selected,
        keys.is_some_and(|keys| keys.ctrl),
        keys.is_some_and(|keys| keys.shift),
        keys.is_some_and(|keys| keys.alt),
    );
    let query = seat_cursor::ActionQuery {
        sim,
        rules: Some(rules),
        overlays: Some(rules.overlay_registry()),
        control,
        viewer: Some(house),
        selected: &selected,
        modifier,
        force_move_key: keys.is_some_and(|keys| keys.alt),
        force_fire_key: keys.is_some_and(|keys| keys.ctrl),
        order_mode: OrderMode::Move,
        planning: seat.planning.active(),
        mouse_over: false,
        full_visibility: false,
    };
    let armed_super_weapon = seat.targeting.armed_super_weapon_type();
    let action = seat_radar::action::with_minimap_beacon(
        seat_radar::action::radar_action(
            &query,
            armed_super_weapon.and_then(|section| rules.super_weapon_index(section)),
            cell,
            object,
        ),
        context.minimap_beacons,
        seat.order_modes.beacon(),
        selected.is_empty(),
        armed_super_weapon.is_some(),
    );
    Ok(Some(RadarClick {
        cell,
        object,
        action,
    }))
}

/// The radar's pick at a minimap point: the object the seat's minimap draws
/// there and its Cell, else the pixel's Cell
/// ([`vera20k_core::sim::seat_radar::seat::SeatRadar::pick_minimap_pixel`]);
/// `None` as [`radar_click`].
fn radar_pick(
    context: &Context<'_>,
    point: Option<&proto::SpatialPoint>,
    camera: &SeatCamera,
) -> Result<Option<((u16, u16), Option<HoverObject>)>, Failure> {
    let point = point.ok_or_else(|| {
        failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            "the action names no minimap point",
        )
    })?;
    let pixel = (point.x, point.y);
    let (width, height) = context.spatial.minimap();
    if pixel.0 >= width || pixel.1 >= height {
        return Err(failure(
            proto::ActionResultCode::ActionResultInvalidArgument,
            format!(
                "({}, {}) is outside the seat's {:?} minimap grid",
                point.x,
                point.y,
                context.spatial.minimap()
            ),
        ));
    }
    let (sim, rules, house) = (context.sim, context.rules, context.house);
    if !vera20k_core::sim::radar::has_radar_for_owner(sim, rules, sim.interner().resolve(house)) {
        return Ok(None);
    }
    let (Some(radar), Some(terrain), Some(bounds)) = (
        context.seat_radar,
        sim.resolved_terrain(),
        sim.playfield_bounds(),
    ) else {
        return Ok(None);
    };
    let Some(surface) = NativeRadarSurfaceGeometry::from_playfield(terrain, bounds) else {
        return Ok(None);
    };
    let projection = SpatialProjection::new(context.spatial, camera);
    let Some(target) =
        radar.pick_minimap_pixel(sim, rules, house, surface, &projection, pixel)
    else {
        return Ok(None);
    };
    if target.cell == (0, 0) {
        return Ok(None);
    }
    let object = target
        .tracker_hit
        .and_then(|id| seat_cursor::hover_object_by_id(sim, id, house));
    Ok(Some((target.cell, object)))
}

/// The radar's left click (`RadarClass::Action @ 0x006539D0`), the
/// windowed client's `app/input/radar.rs` press and release. Without an
/// action the press recentres the view on the pick
/// (`0x00653D7A..0x00653EA0`, [`move_camera_to_minimap_point`]); with one
/// the release hands the pick to `BandBox_LeftUp @ 0x004AB9B0`
/// (`0x00653D58`): an armed building's placement at the pick's Cell
/// whatever the action (`0x004ABA16`), VERA's minimap beacon, else the
/// selection's context dispatch at the pick, which never selects, and for a
/// superweapon action its SPECIAL_PLACE (`0x004AC20C`). An Ares superweapon's
/// NoCursor action does nothing (hook `0x4D7524`).
fn radar_release(
    context: &Context<'_>,
    action: &proto::Action,
    point: Option<&proto::SpatialPoint>,
    keys: Option<&proto::CursorModifiers>,
    seat: OrderInterface<'_>,
) -> Result<CheckedAction, Failure> {
    let Some(click) = radar_click(context, point, keys, &seat)? else {
        return Ok(no_change(action));
    };
    let Some(radar_action) = click.action else {
        let point = point.expect("radar_click needs a point");
        move_camera_to_minimap_point(context, point, seat.camera)?;
        return Ok(no_change(action));
    };
    if !radar_action.releases() {
        return Ok(no_change(action));
    }
    let (sim, rules, house) = (context.sim, context.rules, context.house);
    if seat.targeting.armed_building_type().is_some() {
        return place_at_cell(context, action, click.cell, seat.targeting, seat.sidebar);
    }
    if radar_action == RadarAction::PlaceBeacon {
        place_beacon(context, click.cell, seat.order_modes, seat.beacons);
        return Ok(no_change(action));
    }
    let control = seat_control(context)?;
    let current = seat.selection.members(sim, house, &control);
    let mut commands = Vec::new();
    let mut units = Vec::new();
    if !current.is_empty() {
        let modifiers = ClickModifiers {
            ctrl: keys.is_some_and(|keys| keys.ctrl),
            shift: keys.is_some_and(|keys| keys.shift),
            alt: keys.is_some_and(|keys| keys.alt),
        };
        let resolution = seat_click::resolve_click(
            sim,
            rules,
            &control,
            &current,
            ClickTarget {
                cell: click.cell,
                object: click.object,
                cell_visible: client_reads::cell_in_sight(
                    &context.view,
                    click.cell.0,
                    click.cell.1,
                ),
            },
            modifiers,
            // The client's radar release: `try_queue_context_order(..,
            // ContextOrderTarget::Radar(..), true)`.
            ClickMode::Tactical {
                owner: house,
                order_mode: OrderMode::Move,
                planning: seat.planning.active(),
                formation_locks: seat.formation_locks,
                select_friendly_clicks: true,
                full_visibility: false,
            },
        );
        if !resolution.pick && resolution.release == LeftRelease::Dispatch {
            let checked = dispatch_click(
                context,
                action,
                current,
                resolution,
                seat.planning.active(),
                seat.plan_reservation,
            )?;
            commands = checked.commands;
            units = checked.units;
        }
    }
    if let Some(place) = radar_action.place_action()
        && let Some(armed) = seat.targeting.armed_super_weapon_type()
        && let Some((_, command)) = seat_targeting::special_place_command(
            sim,
            rules,
            house,
            armed,
            place,
            click.cell,
            context.paid,
        )
    {
        commands.push(command);
    }
    Ok(CheckedAction {
        action: action.clone(),
        units,
        no_commands_ok: commands.is_empty(),
        commands,
        selection_command: None,
    })
}

/// BandBox_LeftUp's action 0x3C (`0x004AC033..0x004AC0B9`): PlaceBeacon for
/// the seat's house at the clicked Cell unless it is out (`[0x00A8B538]`),
/// then the beacon mode is left whatever happened. The seat's own placement
/// is queued for the other seats (record `0x20`).
fn place_beacon(
    context: &Context<'_>,
    cell: (u16, u16),
    order_modes: &mut SeatOrderModes,
    beacons: &mut SeatBeacons,
) {
    let sim = context.sim;
    let defeated = sim
        .houses()
        .get(&context.house)
        .is_none_or(|house| house.is_defeated());
    if !defeated
        && let Some(index) = sim.houses().index_of(context.house)
        && let Some(placement) = beacons.store.place(
            sim,
            Some(context.house),
            crate::raw::beacons::network(sim),
            index,
            seat_beacons::cell_coord(sim, cell),
            None,
        )
        && placement.feedback == PlacementFeedback::Local
    {
        beacons.outbox.push(BeaconRelay::Placed {
            house: placement.house,
            slot: placement.slot,
            coord: placement.coord,
        });
    }
    // The click's arm already passed a pending placement (`+0x11A8`).
    order_modes.set_beacon_mode(BeaconModeRequest::Off, false, false);
}

/// BandBox_LeftUp's action 0x3D (`0x004ABE88..0x004ABED7`): `SelectBeacon
/// 0x00430F70` at the clicked Cell. Its Unselect_All empties the seat's
/// (already empty) selection; returns whether a beacon was there.
fn select_beacon(
    context: &Context<'_>,
    cell: (u16, u16),
    selection: &mut SeatSelection,
    beacons: &mut SeatBeacons,
) -> bool {
    let selected = beacons
        .store
        .select_at(seat_beacons::cell_coord(context.sim, cell));
    if selected {
        selection.replace(std::iter::empty());
    }
    selected
}

/// The native screen point Planning Mode's node tests read: the world point
/// under the click, floored (`input_native_screen`, the overlay's hit
/// point). RESIDUAL: the windowed client rounds its camera before the
/// inverse; a seat's camera sample is used as is, which can differ by a
/// pixel at a node rectangle's edge.
fn planning_point(world: (f32, f32)) -> [i32; 2] {
    [world.0.floor() as i32, world.1.floor() as i32]
}

/// PlanMgr's release `0x0063A8E0`: at the hover node (`AC4CCC`,
/// `0x00638E60`) `Planning__ConnectSelectionToNode 0x0063AD50` retains the
/// node as the seat's highlight when nothing is selected
/// (`0x0063AD79 -> 0x0063B02F`), else sends each selected actor's connect
/// record; a release over a node the selection may not connect to is
/// swallowed. `None` leaves the click to the release's later arms.
fn planning_node_click(
    context: &Context<'_>,
    action: &proto::Action,
    control: &ControlProjection<'_>,
    world: (f32, f32),
    selection: &SeatSelection,
    planning: &mut SeatPlanningMode,
) -> Option<CheckedAction> {
    let sim = context.sim;
    let point = planning_point(world);
    let selected = seat_planning::planning_actors(
        sim,
        control,
        selection.members(sim, context.house, control),
    );
    let node = sim
        .planning_input_node_at_screen(context.house, None, point)
        .and_then(|_| sim.planning_hover_node(context.house, &selected, point));
    let Some(node) = node else {
        return sim
            .planning_release_refused(&selected, point)
            .then(|| no_change(action));
    };
    if selected.is_empty() {
        planning.retain_clicked_node(node);
        return Some(no_change(action));
    }
    let commands: Vec<_> = sim
        .planning_connect_actors(&selected)
        .into_iter()
        .filter_map(|actor| sim.encode_plan_connect_record_at_screen(context.house, actor, point))
        .map(|record| Command::SynchronizedRecord { record })
        .collect();
    Some(CheckedAction {
        action: action.clone(),
        units: selected,
        no_commands_ok: true,
        commands,
        selection_command: None,
    })
}

/// An admitted action that changed nothing, as the click it stands for.
/// The armed Ferry click (`app::input::ferry::drop_click`, VERA). With the
/// waypoint key held it is a waypoint click: a cell one of the selected
/// transports can move to joins the route and the click stays armed.
/// Otherwise the click is disarmed and each selected transport that can
/// ferry there gets a route ([`seat_ferry::drop_routes`]) through the
/// waypoints; the routes' orders follow from the seat's frames. `None` when
/// no transport is selected: the click is then an ordinary one.
fn ferry_click(
    context: &Context<'_>,
    action: &proto::Action,
    control: &ControlProjection<'_>,
    cell: (u16, u16),
    selection: &SeatSelection,
    input_modes: &mut SeatInputModes,
    automation: &mut SeatAutomation,
) -> Option<CheckedAction> {
    let sim = context.sim;
    let transports: Vec<u64> = selection
        .members(sim, context.house, control)
        .into_iter()
        .filter(|&id| {
            seat_input_modes::ferry_candidate(sim, control, context.rules, id, context.house)
        })
        .collect();
    if input_modes.ferry_waypoint() {
        if seat_ferry::waypoint_accepted(
            sim,
            control,
            context.rules,
            context.house,
            &transports,
            cell,
        ) {
            input_modes.push_ferry_via(cell);
        }
        return Some(no_change(action));
    }
    let via = input_modes.ferry_via().to_vec();
    input_modes.set_ferry(false);
    if transports.is_empty() {
        return None;
    }
    for route in seat_ferry::drop_routes(
        sim,
        control,
        context.rules,
        context.house,
        &transports,
        cell,
        &via,
    ) {
        // A ferry order overrides the transport's guard zone
        // (`ferry::drop_click`).
        automation.guard_zones.end_for(&[route.transport()]);
        automation.ferry.add(route);
    }
    Some(no_change(action))
}

/// The armed Guard click (`app::input::guard_zone::zone_click`, VERA): the
/// click is disarmed, and the selected objects the armed mode takes get their
/// zones at the clicked cell ([`seat_guard_zone::GuardZones::assign`]); the
/// assigned units' ferry routes end, and the zones' first look, aimed with
/// the seat's own sight, is the action's commands, as the client sends it at
/// once. `None` when nothing selected is taken: the click is then an
/// ordinary one.
fn guard_zone_click(
    context: &Context<'_>,
    action: &proto::Action,
    control: &ControlProjection<'_>,
    cell: (u16, u16),
    selection: &SeatSelection,
    input_modes: &mut SeatInputModes,
    automation: &mut SeatAutomation,
) -> Option<CheckedAction> {
    let sim = context.sim;
    let mode = input_modes.guard_mode()?;
    input_modes.set_guard_zone(false);
    let candidates: Vec<_> = selection
        .members(sim, context.house, control)
        .into_iter()
        .filter_map(|id| seat_guard_zone::candidate(sim, control, context.rules, id, context.house))
        .filter(|candidate| candidate.matches(mode))
        .collect();
    if candidates.is_empty() {
        return None;
    }
    let Some(units) = automation.guard_zones.assign(
        sim,
        context.rules,
        control,
        context.house,
        mode,
        &candidates,
        cell,
    ) else {
        return Some(no_change(action));
    };
    automation.ferry.end_for(&units);
    let commands = automation.guard_zones.check(
        sim,
        context.rules,
        control,
        context.house,
        context.house,
        sim.session().tick(),
    );
    automation.zone_clicked = true;
    Some(CheckedAction {
        action: action.clone(),
        units: Vec::new(),
        no_commands_ok: true,
        commands,
        selection_command: None,
    })
}

fn no_change(action: &proto::Action) -> CheckedAction {
    CheckedAction {
        action: action.clone(),
        units: Vec::new(),
        commands: Vec::new(),
        no_commands_ok: true,
        selection_command: None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::check_actions_with_options;
    use super::*;
    use crate::raw::{Reader, fixture, seat_view};
    use vera20k_core::headless_scenario::HeadlessScenario;
    use vera20k_core::sim::command::Command;
    use vera20k_core::sim::intern::InternedId;
    use vera20k_core::sim::seat_camera::CameraView;
    use vera20k_core::sim::seat_control_groups::SeatControlGroups;
    use vera20k_core::sim::seat_spatial::SpatialCameraSetup;

    /// The seat's house and its starting MCV.
    fn seat_mcv(scenario: &HeadlessScenario) -> (InternedId, u64) {
        let sim = scenario.sim();
        let house = *sim.houses().order().first().expect("a seat house");
        let mcv = sim
            .entities()
            .values_sorted()
            .find(|entity| {
                entity.owner() == house && sim.interner().resolve(entity.type_ref()) == "AMCV"
            })
            .expect("the seat starts with an MCV")
            .stable_id();
        (house, mcv)
    }

    fn opening_camera(scenario: &HeadlessScenario, house: InternedId) -> SeatCamera {
        SeatCamera::opening(
            scenario.sim(),
            house,
            CameraView::stock(),
            scenario.runtime.view().playfield_authority().0,
        )
    }

    /// The stock screen bin holding `id`'s pick anchor.
    fn bin_of(scenario: &HeadlessScenario, camera: &SeatCamera, id: u64) -> proto::SpatialPoint {
        let entity = scenario.sim().entities().get(id).expect("the object");
        let (x, y) = vera20k_core::sim::visual_position::screen_position(entity);
        let (i, j) = SpatialProjection::new(SpatialCameraSetup::stock(), camera)
            .screen_world_point_bin(x, y)
            .expect("the object is on screen");
        proto::SpatialPoint { x: j, y: i }
    }

    fn spatial(id: u32, revision: u64, action: proto::action::Action) -> proto::Action {
        proto::Action {
            action_id: id,
            camera_revision: revision,
            action: Some(action),
        }
    }

    fn select_point(
        id: u32,
        point: proto::SpatialPoint,
        mode: proto::action_select_point::Mode,
    ) -> proto::Action {
        spatial(
            id,
            0,
            proto::action::Action::SelectPoint(proto::ActionSelectPoint {
                point: Some(point),
                mode: mode as i32,
            }),
        )
    }

    fn check(
        scenario: &HeadlessScenario,
        actions: &[proto::Action],
        selection: &mut SeatSelection,
        camera: &mut SeatCamera,
    ) -> Result<Vec<CheckedAction>, Vec<proto::ActionResult>> {
        check_actions_with_options(
            scenario,
            0,
            actions,
            0,
            false,
            selection,
            &mut SeatControlGroups::default(),
            &mut SeatOrderModes::default(),
            &mut SeatPlanningMode::default(),
            &PlanReservation::default(),
            &mut SeatSidebar::default(),
            camera,
        )
    }

    /// `SelectPoint` and `SelectRect` select the seat's own MCV through the
    /// seat's pick, offline with the client's `Command::Select`; a click on
    /// an enemy the seat cannot see picks nothing, as the seat's pick does.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn screen_selection_goes_through_the_seats_pick() {
        use proto::action_select_point::Mode;
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (house, mcv) = seat_mcv(&scenario);
            let mut camera = opening_camera(&scenario, house);
            let mut selection = SeatSelection::default();
            let at_mcv = bin_of(&scenario, &camera, mcv);
            let checked = check(
                &scenario,
                &[select_point(1, at_mcv, Mode::Select)],
                &mut selection,
                &mut camera,
            )
            .expect("a point selection is admitted");
            assert!(
                matches!(
                    checked[0].commands.as_slice(),
                    [Command::Select { entity_ids, additive: false }] if entity_ids == &vec![mcv]
                ),
                "the click selects the MCV with the client's Select: {:?}",
                checked[0].commands
            );
            assert_eq!(selection.ordered(), &[mcv]);
            check(
                &scenario,
                &[select_point(2, at_mcv, Mode::Toggle)],
                &mut selection,
                &mut camera,
            )
            .expect("a toggle is admitted");
            assert!(selection.ordered().is_empty(), "Shift+click deselects it");
            let band = spatial(
                3,
                0,
                proto::action::Action::SelectRect(proto::ActionSelectRect {
                    rects: vec![proto::SpatialRect {
                        p0: Some(proto::SpatialPoint { x: 63, y: 63 }),
                        p1: Some(proto::SpatialPoint { x: 0, y: 0 }),
                    }],
                    add: false,
                }),
            );
            check(&scenario, &[band], &mut selection, &mut camera).expect("a band is admitted");
            assert!(
                selection.contains(mcv)
                    && selection.ordered().iter().all(|&id| {
                        scenario
                            .sim()
                            .entities()
                            .get(id)
                            .is_some_and(|entity| entity.owner() == house)
                    }),
                "the screen band catches the seat's start force: {:?}",
                selection.ordered()
            );

            // An enemy under the seat's shroud: the pick finds nothing there.
            let sim = scenario.sim();
            let enemy = sim
                .entities()
                .values_sorted()
                .find(|entity| entity.owner() != house && entity.health.current() > 0)
                .expect("the computer has an object");
            let (rx, ry) = (enemy.position.rx(), enemy.position.ry());
            assert!(
                !client_reads::cell_in_sight(&seat_view(&scenario, Reader::Seat(0)), rx, ry),
                "the computer's base starts outside the seat's sight"
            );
            let coord = vera20k_core::sim::seat_camera::entity_lepton_coord(sim, enemy);
            camera.focus_on_lepton([coord.0, coord.1, coord.2]);
            let at_enemy = bin_of(&scenario, &camera, enemy.stable_id());
            let mut empty = SeatSelection::default();
            let checked = check(
                &scenario,
                &[select_point(4, at_enemy, Mode::Select)],
                &mut empty,
                &mut camera,
            )
            .expect("a click on nothing is admitted");
            assert!(
                checked[0].commands.is_empty() && empty.ordered().is_empty(),
                "an unseen object is not picked: {:?}",
                checked[0].commands
            );
        });
    }

    /// RFC 0002 section 11, `SuperWeaponTarget`: with nothing selected the
    /// release fires the selected Super at the clicked cell (SPECIAL_PLACE
    /// `0x004AC20C`), and `Order` routes the same release there; with a
    /// selection the release is the selection's own click and the Super stays
    /// selected.
    /// A paid two-click source re-targeted before the seat steps: its first
    /// Begin, the right click's cancel and the re-armed second Begin all wait
    /// unqueued (the batch so far, then the seat's ledger), so each source
    /// click allocates its ticket sequence past the ones still waiting; equal
    /// sequences would make the receiver refuse the second as stale.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_retargeted_paid_source_takes_a_newer_ticket_sequence() {
        fixture::on_game_stack(|| {
            use vera20k_core::sim::seat_sidebar::{CameoId, DEFAULT_VISIBLE_ROWS, SidebarTab};
            let mut scenario = fixture::alamo();
            let (house, mcv) = seat_mcv(&scenario);
            let sphere = "ChronoSphereSpecial";
            {
                let rules = &mut scenario.runtime.resources_mut().rules;
                rules.set_ares_form_for_test(true);
                rules
                    .super_weapons
                    .get_mut(sphere)
                    .expect("retail's Chronosphere")
                    .money_amount = -500;
            }
            let source = scenario.sim().interner().get(sphere).expect("interned");
            let mut instance =
                vera20k_core::sim::superweapon::SuperWeaponInstance::new(source, house, 0);
            instance.set_is_active_for_test(true);
            instance.set_is_ready_for_test(true);
            scenario
                .runtime
                .simulation
                .super_weapons_mut_for_test()
                .entry(house)
                .or_default()
                .insert(source, instance);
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
                .items(SidebarTab::Defense)
                .iter()
                .position(|cameo| cameo.id == CameoId::SuperWeapon(source))
                .expect("the Chronosphere's cameo");
            let camera = opening_camera(&scenario, house);
            let at_mcv = bin_of(&scenario, &camera, mcv);
            let target = |id| {
                spatial(
                    id,
                    0,
                    proto::action::Action::SuperWeaponTarget(proto::ActionSuperWeaponTarget {
                        on_minimap: false,
                        point: Some(at_mcv.clone()),
                    }),
                )
            };
            let right = spatial(
                2,
                0,
                proto::action::Action::RightClick(proto::ActionRightClick {}),
            );
            let rearm = spatial(
                3,
                0,
                proto::action::Action::CameoClick(proto::ActionCameoClick {
                    tab: crate::session::sidebar_tab_proto(SidebarTab::Defense) as i32,
                    index: index as u32,
                    button: proto::CameoButton::Left as i32,
                }),
            );
            let check = |actions: &[proto::Action], staged: &[Command]| {
                let mut targeting = SeatTargeting::default();
                targeting.select_super_weapon(sphere.into());
                let checked = super::super::check_actions_with_interface(
                    &scenario,
                    0,
                    actions,
                    0,
                    staged,
                    false,
                    &mut SeatSelection::default(),
                    &mut SeatControlGroups::default(),
                    &mut SeatOrderModes::default(),
                    &mut SeatPlanningMode::default(),
                    &PlanReservation::default(),
                    &mut sidebar.clone(),
                    &mut targeting,
                    &mut SeatBeacons::default(),
                    &mut camera.clone(),
                    &mut SeatInputModes::default(),
                    &mut FormationLocks::default(),
                    &mut super::super::SeatAutomation::default(),
                    &mut vera20k_core::sim::seat_radar::events::RadarEvents::default(),
                    SpatialCameraSetup::stock(),
                    None,
                    false,
                )
                .expect("the batch is admitted");
                checked
                    .into_iter()
                    .flat_map(|checked| checked.commands)
                    .filter_map(|command| match command {
                        Command::BeginPaidSuperWeapon { selection, .. } => Some(selection),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            // One batch: Begin, right click, re-arm, Begin.
            let begins = check(&[target(1), right.clone(), rearm.clone(), target(4)], &[]);
            assert_eq!(begins.len(), 2, "two source clicks begin tickets");
            assert!(
                begins[1].sequence > begins[0].sequence,
                "the batch's second Begin is newer: {begins:?}"
            );
            // The first Begin and its cancel still staged from an earlier batch.
            let staged = [
                Command::BeginPaidSuperWeapon {
                    selection: begins[0],
                    target_rx: 0,
                    target_ry: 0,
                },
                Command::CancelPaidSuperWeapon {
                    selection: begins[0],
                },
            ];
            let later = check(&[target(1)], &staged);
            assert!(
                later[0].sequence > begins[0].sequence,
                "a later batch's Begin is newer than the staged one: {later:?}"
            );
        });
    }

    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_selected_superweapon_takes_an_empty_selections_release() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (house, mcv) = seat_mcv(&scenario);
            let mut camera = opening_camera(&scenario, house);
            let storm = scenario
                .sim()
                .interner()
                .get("LightningStormSpecial")
                .expect("retail's Weather Storm");
            let at_mcv = bin_of(&scenario, &camera, mcv);
            let world = SpatialProjection::new(SpatialCameraSetup::stock(), &camera)
                .screen_bin_world_sample(at_mcv.y, at_mcv.x)
                .expect("the bin is on screen");
            let cell = seat_pick::world_point_to_cell(
                world.0,
                world.1,
                scenario
                    .sim()
                    .resolved_terrain()
                    .map(|terrain| terrain as &dyn vera20k_core::map::terrain::TacticalCellLookup),
            );
            let launch = Command::LaunchSuperWeapon {
                sw_type_id: storm,
                target_rx: cell.0,
                target_ry: cell.1,
            };
            let mut targeting = SeatTargeting::default();
            targeting.select_super_weapon("LightningStormSpecial".into());
            let check = |actions: &[proto::Action],
                         selection: &mut SeatSelection,
                         camera: &mut SeatCamera,
                         targeting: &mut SeatTargeting| {
                super::super::check_actions_with_interface(
                    &scenario,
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
                    targeting,
                    &mut SeatBeacons::default(),
                    camera,
                    &mut SeatInputModes::default(),
                    &mut FormationLocks::default(),
                    &mut super::super::SeatAutomation::default(),
                    &mut vera20k_core::sim::seat_radar::events::RadarEvents::default(),
                    SpatialCameraSetup::stock(),
                    None,
                    false,
                )
            };
            let target = spatial(
                1,
                0,
                proto::action::Action::SuperWeaponTarget(proto::ActionSuperWeaponTarget {
                    on_minimap: false,
                    point: Some(at_mcv.clone()),
                }),
            );
            let order = spatial(
                2,
                0,
                proto::action::Action::SpatialOrder(proto::ActionSpatialOrder {
                    point: Some(at_mcv.clone()),
                    ..Default::default()
                }),
            );
            let mut empty = SeatSelection::default();
            let checked = check(
                &[target.clone(), order.clone()],
                &mut empty,
                &mut camera,
                &mut targeting,
            )
            .expect("the release fires the selected Super");
            assert_eq!(checked[0].commands, vec![launch.clone()]);
            assert_eq!(checked[1].commands, vec![launch]);
            assert_eq!(
                targeting.armed_super_weapon_type(),
                Some("LightningStormSpecial"),
                "the launch's tail, not the click, drops the selection"
            );

            // With the MCV selected the release is the selection's.
            let mut selected = SeatSelection::default();
            check(
                &[select_point(
                    3,
                    at_mcv.clone(),
                    proto::action_select_point::Mode::Select,
                )],
                &mut selected,
                &mut camera,
                &mut targeting,
            )
            .expect("the MCV is selected");
            let checked = check(&[order], &mut selected, &mut camera, &mut targeting)
                .expect("the selection's click is admitted");
            assert!(
                !checked[0]
                    .commands
                    .iter()
                    .any(|command| matches!(command, Command::LaunchSuperWeapon { .. })),
                "a selection takes the click: {:?}",
                checked[0].commands
            );
            let refused = check(&[target], &mut selected, &mut camera, &mut targeting)
                .expect_err("a selection's release is not the Super's");
            assert_eq!(
                refused[0].code,
                proto::ActionResultCode::ActionResultInvalidArgument as i32
            );
        });
    }

    /// RFC 0002 section 11: a spatial action stamped with a revision the
    /// camera moved past is refused STALE_CAMERA, including a move earlier in
    /// its own batch; an unstamped one and a non-spatial one are not.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_stale_camera_stamp_refuses_only_spatial_actions() {
        use proto::action_select_point::Mode;
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (house, mcv) = seat_mcv(&scenario);
            let mut camera = opening_camera(&scenario, house);
            let revision = camera.revision();
            assert_ne!(revision, 0, "the opening view is a committed move");
            let at_mcv = bin_of(&scenario, &camera, mcv);
            let mut selection = SeatSelection::default();
            let stamped = |id: u32, stamp: u64| {
                let mut action = select_point(id, at_mcv.clone(), Mode::Select);
                action.camera_revision = stamp;
                action
            };
            let refused = check(
                &scenario,
                &[stamped(1, revision + 1)],
                &mut selection,
                &mut camera,
            )
            .expect_err("a stamp the camera never had is stale");
            assert_eq!(
                refused[0].code,
                proto::ActionResultCode::ActionResultStaleCamera as i32
            );
            assert!(selection.ordered().is_empty(), "nothing is staged");
            let cheer = spatial(
                2,
                revision + 1,
                proto::action::Action::Cheer(proto::ActionCheer {}),
            );
            check(
                &scenario,
                &[cheer, stamped(3, 0), stamped(4, revision)],
                &mut selection,
                &mut camera,
            )
            .expect("non-spatial, unstamped and current stamps are admitted");
            assert_eq!(selection.ordered(), &[mcv]);
            // A screen-point camera move earlier in the batch makes the
            // batch's old stamp stale, and the refusal moves nothing.
            let position = camera.position();
            let refused = check(
                &scenario,
                &[
                    spatial(
                        5,
                        revision,
                        proto::action::Action::CameraMove(proto::ActionCameraMove {
                            target: Some(proto::action_camera_move::Target::ScreenPoint(
                                proto::SpatialPoint { x: 0, y: 0 },
                            )),
                        }),
                    ),
                    stamped(6, revision),
                ],
                &mut selection,
                &mut camera,
            )
            .expect_err("the moved draft camera makes the stamp stale");
            assert_eq!(
                refused[1].code,
                proto::ActionResultCode::ActionResultStaleCamera as i32
            );
            assert_eq!(camera.position(), position, "a refused batch moves nothing");
        });
    }

    /// `Order` resolves the release as the client does: a ground click moves
    /// the selected MCV and a click on the MCV itself deploys it.
    /// `UnitCommand` sends its row at the pick: Move to the clicked cell, and
    /// an Attack with no object there is refused. The radar form does nothing
    /// while the seat's radar is offline (`0x006539E6..0x00653A0A`).
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn screen_orders_resolve_at_the_seats_pick() {
        use proto::action_select_point::Mode;
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (house, mcv) = seat_mcv(&scenario);
            let mut camera = opening_camera(&scenario, house);
            let at_mcv = bin_of(&scenario, &camera, mcv);
            let ground = proto::SpatialPoint {
                x: if at_mcv.x < 32 {
                    at_mcv.x + 12
                } else {
                    at_mcv.x - 12
                },
                y: at_mcv.y,
            };
            let order = |id: u32, point: proto::SpatialPoint, on_minimap: bool| {
                spatial(
                    id,
                    0,
                    proto::action::Action::SpatialOrder(proto::ActionSpatialOrder {
                        point: Some(point),
                        on_minimap,
                        modifiers: None,
                    }),
                )
            };
            let command = |id: u32, row: u32, point: proto::SpatialPoint| {
                spatial(
                    id,
                    0,
                    proto::action::Action::UnitCommand(proto::ActionUnitCommand {
                        command: row,
                        point: Some(point),
                        on_minimap: false,
                    }),
                )
            };
            let mut selection = SeatSelection::default();
            let checked = check(
                &scenario,
                &[
                    select_point(1, at_mcv.clone(), Mode::Select),
                    order(2, ground.clone(), false),
                    order(3, at_mcv.clone(), false),
                    command(4, 0, ground.clone()),
                ],
                &mut selection,
                &mut camera,
            )
            .expect("the orders are admitted");
            assert!(
                checked[1]
                    .commands
                    .iter()
                    .any(|command| super::super::command_unit(command) == Some(mcv)),
                "the ground click orders the MCV: {:?}",
                checked[1].commands
            );
            assert!(
                checked[2]
                    .commands
                    .contains(&Command::DeployMcv { entity_id: mcv }),
                "the self-click deploys: {:?}",
                checked[2].commands
            );
            let world = SpatialProjection::new(SpatialCameraSetup::stock(), &camera)
                .screen_bin_world_sample(ground.y, ground.x)
                .expect("in the grid");
            let sim = scenario.sim();
            let cell = sim.clamped_click_cell(seat_pick::world_point_to_cell(
                world.0,
                world.1,
                sim.resolved_terrain()
                    .map(|t| t as &dyn vera20k_core::map::terrain::TacticalCellLookup),
            ));
            assert_eq!(
                checked[3].commands,
                vec![Command::Move {
                    entity_id: mcv,
                    target_rx: cell.0,
                    target_ry: cell.1,
                }],
                "UnitCommand Move goes to the clicked cell"
            );
            let refused = check(
                &scenario,
                &[command(5, 3, ground)],
                &mut selection,
                &mut camera,
            )
            .expect_err("no object to attack");
            assert_eq!(
                refused[0].code,
                proto::ActionResultCode::ActionResultInvalidTarget as i32
            );
            let checked = check(
                &scenario,
                &[order(6, at_mcv, true)],
                &mut selection,
                &mut camera,
            )
            .expect("an offline radar's click is admitted");
            assert!(
                checked[0].commands.is_empty(),
                "an offline radar orders nothing: {:?}",
                checked[0].commands
            );
        });
    }

    /// The radar's camera click does nothing while the seat's radar is
    /// offline (`0x006539E6..0x00653A0A`); a screen point centres the view.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_minimap_camera_click_needs_the_seats_radar() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (house, _) = seat_mcv(&scenario);
            let mut camera = opening_camera(&scenario, house);
            let opening = camera.position();
            let mut selection = SeatSelection::default();
            let mv = |target| {
                spatial(
                    1,
                    0,
                    proto::action::Action::CameraMove(proto::ActionCameraMove {
                        target: Some(target),
                    }),
                )
            };
            assert!(
                !vera20k_core::sim::radar::has_radar_for_owner(
                    scenario.sim(),
                    &scenario.runtime.resources.rules,
                    scenario.sim().interner().resolve(house),
                ),
                "the seat starts without a radar"
            );
            check(
                &scenario,
                &[mv(proto::action_camera_move::Target::MinimapPoint(
                    proto::SpatialPoint { x: 10, y: 50 },
                ))],
                &mut selection,
                &mut camera,
            )
            .expect("the radar click is admitted");
            assert_eq!(camera.position(), opening, "an offline radar moves nothing");
            check(
                &scenario,
                &[mv(proto::action_camera_move::Target::ScreenPoint(
                    proto::SpatialPoint { x: 0, y: 0 },
                ))],
                &mut selection,
                &mut camera,
            )
            .expect("a screen-point move is admitted");
            assert_ne!(
                camera.position(),
                opening,
                "the screen point centres the view"
            );
        });
    }
}
