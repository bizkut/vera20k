//! Actions checked at issue and the commands they become for the seat's
//! house (RFC 0002 section 8, "Checks", and section 9).
//!
//! An action is the engine's own command table row (RFC 0001 appendix 8.3)
//! plus the two house actions, `Cheer` and `Resign`. Checking is the module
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
use vera20k_core::sim::command::{Command, CommandRefusal};
use vera20k_core::sim::ext_modules::client_reads::{self, ClientView};
use vera20k_core::sim::ext_modules::{check_client_order, client_cell_ref, house_ref, type_ref};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::world::Simulation;
use vera20k_wasm_ext::{NAME_SUPER_WEAPON, NAME_TECHNO_TYPE, Order, Status};

use super::{Reader, seat_view};
use crate::proto;

/// An action admitted at issue: the commands it becomes for the seat's house.
#[derive(Debug)]
pub(crate) struct CheckedAction {
    /// The action as sent, echoed in every result and the executed list.
    pub action: proto::Action,
    /// The seat's objects the action named, as checked (the engine's
    /// `CheckedOrder::units`); empty for a house-wide action.
    pub units: Vec<u64>,
    /// The player commands the action becomes, in order.
    pub commands: Vec<Command>,
}

/// What a failed check answers back, before the action id is attached.
type Failure = (proto::ActionResultCode, String);

/// Checks `actions` for `seat` (RFC 0002 section 8, "Checks") and returns
/// each one's commands, in order. A batch is admitted whole or not at all:
/// when one action fails, every result is returned in action order, the
/// failed action with its own code and the others `BatchRejected`.
pub(crate) fn check_actions(
    scenario: &HeadlessScenario,
    seat: u32,
    actions: &[proto::Action],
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
    };
    let mut outcomes: Vec<Result<CheckedAction, proto::ActionResult>> = actions
        .iter()
        .map(|action| {
            check_action(&context, action)
                .map_err(|(code, details)| result(action.action_id, code, details))
        })
        .collect();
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
struct Context<'a> {
    view: ClientView<'a>,
    sim: &'a Simulation,
    rules: &'a RuleSet,
    seat: u32,
    house: InternedId,
}

fn check_action(context: &Context<'_>, action: &proto::Action) -> Result<CheckedAction, Failure> {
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
        }),
        // EVENT_DESTRUCT for the command House: the seat's house leaves as
        // a player who aborts (`0x0048CA34`).
        proto::action::Action::Resign(_) => Ok(CheckedAction {
            action: action.clone(),
            units: Vec::new(),
            commands: vec![Command::Destruct],
        }),
        proto::action::Action::Order(order) => check_raw_order(context, action, order),
    }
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
    })
}

/// What the command table row takes in `target` (RFC 0001 appendix 8.3).
#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetSpec {
    None,
    Cell,
    Object,
    /// An object, a cell or nothing (`Guard`).
    Any,
}

/// What the row takes in `value`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueSpec {
    None,
    /// A TechnoType reference.
    Techno,
    /// A Building TechnoType reference (`PlaceReadyBuilding`).
    Building,
    /// A `[SuperWeaponTypes]` reference.
    SuperWeapon,
    /// Row 27: a factory kind, 2 Infantry to 5 Aircraft.
    FactoryKind,
}

/// The command table's row: target, value, and whether it lists units.
/// `None` for row 15, which this engine does not run, and every unknown row
/// (RFC 0001 appendix 8.3).
const fn row_spec(row: u32) -> Option<(TargetSpec, ValueSpec, bool)> {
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
        _ => return None,
    })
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

/// The row's `value`: a type reference, or row 27's plain factory kind.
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
    use vera20k_core::sim::ext_modules::client_reads;
    use vera20k_core::sim::intern::InternedId;
    use vera20k_core::sim::production::{
        ProductionCategory, placement_preview_for_owner_with_overlays, ready_buildings_for_owner,
    };
    use vera20k_core::sim::world::{FrameEffects, TickLane};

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
            action: Some(proto::action::Action::Cheer(proto::ActionCheer {})),
        }
    }

    fn resign(id: u32) -> proto::Action {
        proto::Action {
            action_id: id,
            action: Some(proto::action::Action::Resign(proto::ActionResign {})),
        }
    }

    /// The seat's house, its starting MCV and that MCV's cell.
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

    fn codes(results: &[proto::ActionResult]) -> Vec<i32> {
        results.iter().map(|result| result.code).collect()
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
                    sim, rules, &owner, "GAPOWR", x, y, overlays,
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

            // Rows 0 to 27, 15 excepted (it is not supported).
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
                OrderAction::new(12, 12).cell(mx, my).kind("GAPOWR"),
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
            assert_eq!(
                commands(12),
                vec![Command::PlaceReadyBuilding {
                    type_id: gapowr,
                    rx: mx,
                    ry: my,
                }]
            );
            assert_eq!(
                commands(27),
                vec![Command::PlaceProducedMobile {
                    category: ProductionCategory::Vehicle,
                }]
            );

            // House actions, not orders.
            let house_actions = check_actions(&scenario, 0, &[cheer(40), resign(41)])
                .expect("the house actions are admitted");
            assert_eq!(house_actions[0].commands, vec![Command::Cheer]);
            assert!(house_actions[0].units.is_empty());
            assert_eq!(house_actions[1].commands, vec![Command::Destruct]);
            assert!(house_actions[1].units.is_empty());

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
}
