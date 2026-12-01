//! A host's debug commands (RFC 0002 section 16) as recorded service inputs.
//!
//! Each command is applied between frames, as the scenario and cheat
//! services are ([`crate::sim::replay::RecordedServiceInput`]), and records
//! as `RecordedServiceInput::Debug` so a replay applies it again at the same
//! place. Each runs a deterministic write path modules already have: the
//! atomic actions of [`crate::sim::ext_modules::run_action`] (`CreateObject`,
//! `Kill`, `AddMoney`, `SetProperty`, `EndFor`, `SetScore`, or any action
//! for `TriggerAction`), called as a direct action from the mod source, and
//! the map reveal the Spy Satellite runs (`reveal_map_for_owner`).
//!
//! The caller lends the actions the process boundaries a frame of its would
//! (`FrameEffects`: sound, radar, outcome wait, the production strip). They
//! hold no simulation state, so the writes are the same whatever is lent: a
//! replay, which has none, lends `FrameEffects::empty()`.

use serde::{Deserialize, Serialize};
use vera20k_wasm_ext::{ActionParams, Status, property_id};

use crate::rules::ruleset::RuleSet;
use crate::sim::ext_modules::{
    ACTION_ADD_MONEY, ACTION_CREATE_OBJECT, ACTION_END_FOR, ACTION_KILL, ACTION_SET_PROPERTY,
    ACTION_SET_SCORE, ActionContext, ModuleSource, client_cell_ref, house_ref, run_action,
};
use crate::sim::world::{FrameEffects, Simulation};

/// The most objects one `CreateUnits` places.
pub const MAX_CREATE: u32 = 1_000;
/// How far from its cell `CreateUnits` looks for room, in cells.
const CREATE_RADIUS: i32 = 16;

/// An object property a debug command writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebugUnitProperty {
    Health,
    Ammo,
    Rank,
    /// A house index.
    Owner,
    Mission,
}

/// A house switch a debug command writes (RFC 0001 appendix 7.5, held
/// module controls).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebugHouseControl {
    IgnorePrerequisites,
    InstantProduction,
}

/// One debug command. Houses are house array indices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum DebugServiceInput {
    /// `count` objects of rules type `type_name` for `house`, at `cell` or
    /// the nearest cells with room.
    CreateUnits {
        type_name: String,
        house: u32,
        cell: (u16, u16),
        count: u32,
    },
    KillUnits {
        tags: Vec<u64>,
    },
    SetUnitValue {
        tag: u64,
        property: DebugUnitProperty,
        value: i64,
    },
    AddCredits {
        house: u32,
        amount: i32,
    },
    HouseControl {
        house: u32,
        control: DebugHouseControl,
        on: bool,
    },
    /// The house wins, or loses (`EndFor`).
    EndGame {
        house: u32,
        win: bool,
    },
    SetScore {
        house: u32,
        value: i32,
    },
    /// The house's map revealed, as a Spy Satellite or the Reveal crate
    /// reveals it (`MapClass::Reveal @ 0x00577D90`).
    RevealMap {
        house: u32,
    },
    /// Any stock or atomic action, as a module's direct `action` call with
    /// no text (`run_action`).
    TriggerAction {
        kind: i32,
        target: i64,
        params: ActionParams,
    },
}

/// What one debug command did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DebugOutcome {
    /// The objects `CreateUnits` placed.
    pub created: Vec<u64>,
    /// The writes the game refused (an occupied cell, a dead unit, a value
    /// out of range): counted, not errors.
    pub refused: u32,
}

impl DebugServiceInput {
    /// Applies the command between frames. `Err` names an argument the
    /// match cannot have (an unknown house, type or property): nothing was
    /// written.
    pub fn apply(
        &self,
        sim: &mut Simulation,
        rules: &RuleSet,
        effects: &mut FrameEffects<'_>,
    ) -> Result<DebugOutcome, String> {
        let houses = sim.houses().order().len();
        let house = |index: u32| -> Result<i64, String> {
            if (index as usize) < houses {
                Ok(house_ref(index as usize))
            } else {
                Err(format!("house {index} is not in this match"))
            }
        };
        let mut outcome = DebugOutcome::default();
        match self {
            Self::CreateUnits {
                type_name,
                house: index,
                cell,
                count,
            } => {
                let owner = house(*index)?;
                let type_index = rules
                    .all_objects()
                    .position(|object| object.id.eq_ignore_ascii_case(type_name))
                    .ok_or_else(|| format!("{type_name} is not a type of these rules"))?;
                let id = i32::try_from(type_index).map_err(|_| "type index out of range")?;
                let wanted = (*count).min(MAX_CREATE);
                let center = (i32::from(cell.0), i32::from(cell.1));
                'cells: for (x, y) in nearest_cells(center) {
                    let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
                        continue;
                    };
                    // Infantry share a cell; a refusal moves on to the next.
                    loop {
                        if outcome.created.len() as u32 >= wanted {
                            break 'cells;
                        }
                        let params = ActionParams {
                            id,
                            arg: 255,
                            house: owner,
                            ..ActionParams::default()
                        };
                        match act(
                            sim,
                            rules,
                            effects,
                            ACTION_CREATE_OBJECT,
                            client_cell_ref(x, y),
                            &params,
                        )? {
                            (created, Status::Ok) if created > 0 => {
                                outcome.created.push(created as u64);
                            }
                            _ => break,
                        }
                    }
                }
                outcome.refused = wanted - outcome.created.len() as u32;
            }
            Self::KillUnits { tags } => {
                for &tag in tags {
                    let Ok(target) = i64::try_from(tag) else {
                        outcome.refused += 1;
                        continue;
                    };
                    let (_, status) = act(
                        sim,
                        rules,
                        effects,
                        ACTION_KILL,
                        target,
                        &ActionParams::default(),
                    )?;
                    outcome.refused += u32::from(status != Status::Ok);
                }
            }
            Self::SetUnitValue {
                tag,
                property,
                value,
            } => {
                let target = i64::try_from(*tag).map_err(|_| format!("no unit {tag}"))?;
                let (name, value) = match property {
                    DebugUnitProperty::Health => ("Health", *value),
                    DebugUnitProperty::Ammo => ("Ammo", *value),
                    DebugUnitProperty::Rank => ("Rank", *value),
                    DebugUnitProperty::Mission => ("Mission", *value),
                    DebugUnitProperty::Owner => {
                        let index = u32::try_from(*value)
                            .map_err(|_| format!("house {value} is not in this match"))?;
                        ("Owner", house(index)?)
                    }
                };
                outcome.refused +=
                    u32::from(set_property(sim, rules, effects, target, name, value)?);
            }
            Self::AddCredits {
                house: index,
                amount,
            } => {
                let params = ActionParams {
                    value: i64::from(*amount),
                    ..ActionParams::default()
                };
                let (_, status) = act(
                    sim,
                    rules,
                    effects,
                    ACTION_ADD_MONEY,
                    house(*index)?,
                    &params,
                )?;
                outcome.refused += u32::from(status != Status::Ok);
            }
            Self::HouseControl {
                house: index,
                control,
                on,
            } => {
                let name = match control {
                    DebugHouseControl::IgnorePrerequisites => "IgnorePrerequisites",
                    DebugHouseControl::InstantProduction => "InstantProduction",
                };
                let target = house(*index)?;
                outcome.refused += u32::from(set_property(
                    sim,
                    rules,
                    effects,
                    target,
                    name,
                    i64::from(*on),
                )?);
            }
            Self::EndGame { house: index, win } => {
                let params = ActionParams {
                    arg: i32::from(!*win),
                    ..ActionParams::default()
                };
                let (_, status) =
                    act(sim, rules, effects, ACTION_END_FOR, house(*index)?, &params)?;
                outcome.refused += u32::from(status != Status::Ok);
            }
            Self::SetScore {
                house: index,
                value,
            } => {
                let params = ActionParams {
                    value: i64::from(*value),
                    ..ActionParams::default()
                };
                let (_, status) = act(
                    sim,
                    rules,
                    effects,
                    ACTION_SET_SCORE,
                    house(*index)?,
                    &params,
                )?;
                outcome.refused += u32::from(status != Status::Ok);
            }
            Self::RevealMap { house: index } => {
                let owner = *sim
                    .houses()
                    .order()
                    .get(*index as usize)
                    .ok_or_else(|| format!("house {index} is not in this match"))?;
                sim.note_revision();
                sim.reveal_map_for_owner(owner, rules);
            }
            Self::TriggerAction {
                kind,
                target,
                params,
            } => {
                if params.text_len != 0 || params.extra_len != 0 {
                    return Err("a debug action takes no text".into());
                }
                match act(sim, rules, effects, *kind, *target, params)? {
                    (handle, Status::Ok) => {
                        if let Ok(handle) = u64::try_from(handle)
                            && handle != 0
                        {
                            outcome.created.push(handle);
                        }
                    }
                    _ => outcome.refused += 1,
                }
            }
        }
        Ok(outcome)
    }
}

/// `SetProperty` of property `name`; whether the game refused it.
fn set_property(
    sim: &mut Simulation,
    rules: &RuleSet,
    effects: &mut FrameEffects<'_>,
    target: i64,
    name: &str,
    value: i64,
) -> Result<bool, String> {
    let id = property_id(name).ok_or_else(|| format!("no property {name}"))?;
    let params = ActionParams {
        id,
        value,
        ..ActionParams::default()
    };
    let (_, status) = act(sim, rules, effects, ACTION_SET_PROPERTY, target, &params)?;
    Ok(status != Status::Ok)
}

/// One atomic action as a direct call from the mod source.
fn act(
    sim: &mut Simulation,
    rules: &RuleSet,
    effects: &mut FrameEffects<'_>,
    kind: i32,
    target: i64,
    params: &ActionParams,
) -> Result<(i64, Status), String> {
    // These write the world outside a frame step.
    sim.note_revision();
    let ctx = ActionContext {
        rules,
        overlay_registry: Some(rules.overlay_registry()),
        frame_effects: effects,
        text: "",
        trigger_house: None,
        source: ModuleSource::Mod,
    };
    run_action(sim, kind, target, params, ctx).map_err(|invalid| invalid.0)
}

/// `center`, then the square rings around it out to [`CREATE_RADIUS`].
fn nearest_cells(center: (i32, i32)) -> impl Iterator<Item = (i32, i32)> {
    std::iter::once(center).chain((1..=CREATE_RADIUS).flat_map(move |radius| {
        let (cx, cy) = center;
        (-radius..=radius).flat_map(move |dx| {
            (-radius..=radius)
                .filter(move |&dy| dx.abs() == radius || dy.abs() == radius)
                .map(move |dy| (cx + dx, cy + dy))
        })
    }))
}

#[cfg(all(test, tests_sim_c_g))]
mod tests {
    use super::*;

    /// The command batch a host sends, in order: create, set values, add
    /// credits, kill, end the game.
    #[test]
    fn a_debug_batch_creates_sets_pays_kills_and_ends_the_game() {
        let Some((retail, _)) = crate::rules::retail_ini_fixture::retail_assets() else {
            return;
        };
        let mut scene = crate::headless_scenario::load(&retail, "Hills.mmx", 17).unwrap();
        let rules = scene.runtime.resources.rules.clone();
        let sim = &mut scene.runtime.simulation;
        let seat = sim.session.current_house().unwrap();
        let index = sim.houses().index_of(seat).unwrap() as u32;
        let base = sim.houses[&seat].base_center().unwrap_or((60, 60));
        let created = DebugServiceInput::CreateUnits {
            type_name: "E1".into(),
            house: index,
            cell: base,
            count: 3,
        }
        .apply(sim, &rules, &mut FrameEffects::empty())
        .unwrap();
        assert_eq!(created.created.len(), 3, "{created:?}");
        let tag = created.created[0];
        let set = DebugServiceInput::SetUnitValue {
            tag,
            property: DebugUnitProperty::Health,
            value: 50,
        }
        .apply(sim, &rules, &mut FrameEffects::empty())
        .unwrap();
        assert_eq!(set.refused, 0);
        assert_eq!(sim.entities().get(tag).unwrap().health.current(), 50);
        let credits = sim.houses[&seat].economy().credits();
        DebugServiceInput::AddCredits {
            house: index,
            amount: 1000,
        }
        .apply(sim, &rules, &mut FrameEffects::empty())
        .unwrap();
        assert_eq!(sim.houses[&seat].economy().credits(), credits + 1000);
        // Any action: AddScore (1032) on the house.
        let score = sim.houses[&seat].economy().score();
        DebugServiceInput::TriggerAction {
            kind: 1032,
            target: house_ref(index as usize),
            params: ActionParams {
                value: 7,
                ..ActionParams::default()
            },
        }
        .apply(sim, &rules, &mut FrameEffects::empty())
        .unwrap();
        assert_eq!(sim.houses[&seat].economy().score(), score + 7);
        DebugServiceInput::RevealMap { house: index }
            .apply(sim, &rules, &mut FrameEffects::empty())
            .unwrap();
        let killed = DebugServiceInput::KillUnits {
            tags: vec![created.created[1], u64::MAX],
        }
        .apply(sim, &rules, &mut FrameEffects::empty())
        .unwrap();
        assert_eq!(killed.refused, 1, "the unknown tag is refused");
        assert!(
            DebugServiceInput::CreateUnits {
                type_name: "NOSUCHTYPE".into(),
                house: index,
                cell: base,
                count: 1,
            }
            .apply(sim, &rules, &mut FrameEffects::empty())
            .is_err()
        );
        DebugServiceInput::EndGame {
            house: index,
            win: false,
        }
        .apply(sim, &rules, &mut FrameEffects::empty())
        .unwrap();
        assert!(sim.houses[&seat].has_lost());
    }
}
