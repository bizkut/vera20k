//! Tactical and radar action resolution for a seat.

use super::{
    ActionDistanceTarget, CursorAction as CursorFeedbackKind, HoverObject, HoverTargetKind,
    HoverTargetKindWithId, OrderMode, select_best_for_action,
};
use crate::sim::combat;
/// What the selection's best object is asked with besides the Cell and the
/// object: DetermineAction's (`0x00692610`) for the tactical cursor, and
/// RadarClass::Action's (`0x006539D0`) for the radar. Both resolve one object
/// for the whole selection (`SelectBestObjectForAction @ 0x005353D0`) and
/// answer its What_Action, which reads the modifier keys itself.
pub struct ActionQuery<'a> {
    pub sim: &'a crate::sim::world::Simulation,
    pub control: crate::sim::world::ControlProjection<'a>,
    pub rules: Option<&'a crate::rules::ruleset::RuleSet>,
    pub overlays: Option<&'a crate::rules::overlay_types::OverlayTypeRegistry>,
    pub viewer: Option<crate::sim::intern::InternedId>,
    pub selected: &'a [u64],
    pub modifier: super::context_order::OrderModifier,
    pub force_move_key: bool,
    /// The force-fire key's own state, which Ares' Ivan rung reads
    /// ([`super::context_order::ares_ivan_grinds`]); [`Self::modifier`]
    /// drops it from a Ctrl+Shift chord the selection cannot attack-move.
    pub force_fire_key: bool,
    pub order_mode: OrderMode,
    pub planning: bool,
    /// The Cell What_Action's mouse-over argument
    /// ([`crate::sim::world::CellActionQuery::mouse_over`]): 1 from the
    /// cursor update (`0x0069300B`), 0 from the radar (`0x00653C9A`).
    pub mouse_over: bool,
    /// The sandbox's full-visibility switch, under which no Cell is hidden.
    pub full_visibility: bool,
}

impl<'a> ActionQuery<'a> {
    /// Whether the named viewer sees the cell, using the same isolated map
    /// query as tactical presentation.
    pub fn cell_visible(&self, (rx, ry): (u16, u16)) -> bool {
        if self.full_visibility {
            return true;
        }
        let Some(viewer) = self.viewer else {
            return true;
        };
        let fog = self.sim.fog();
        self.sim.resolved_terrain().map_or_else(
            || fog.is_cell_revealed(viewer, rx, ry),
            |terrain| {
                !crate::sim::vision::cell_is_shrouded(
                    fog,
                    &crate::map::resolved_terrain::NativeCellQuery::isolated(terrain),
                    viewer,
                    (rx, ry),
                )
            },
        )
    }

    /// Whether the local player's map shrouds `cell`
    /// (`MapClass::IsShrouded @ 0x00586360`), which the tactical cursor
    /// (`0x00692480`) and the radar (`0x00653B1E`) hand SetCursorFromAction.
    /// Nothing is shrouded under the sandbox's full visibility.
    pub fn cell_shrouded(&self, cell: (u16, u16)) -> bool {
        !self.full_visibility
            && self
                .viewer
                .is_some_and(|viewer| self.sim.clicked_cell_is_shrouded(viewer, cell) == Ok(true))
    }

    /// Whether the first selected object's type has MoveToShroud, which the
    /// shrouded switch reads for NoMove (`0x004AB3EC..0x004AB42B`).
    pub fn lead_moves_to_shroud(&self) -> bool {
        self.selected.first().is_some_and(|&id| {
            self.sim.entities().get(id).is_some_and(|entity| {
                self.rules
                    .and_then(|rules| self.sim.interner().object_type(entity.type_ref(), rules))
                    .is_some_and(|object| object.move_to_shroud)
            })
        })
    }

    /// Foot's Cell wrapper (`FootClass::What_Action_OnCell @ 0x004DDDE0`,
    /// [`Simulation::foot_cell_shroud_action`]) for object `id`'s Cell Attack
    /// rung answer, as the cursor shows it: Move or NoMove over a Cell its
    /// player's map shrouds. `None` keeps the answer, as a Building's wrapper
    /// (`0x00447540`) does, and under the sandbox's full visibility.
    ///
    /// [`Simulation::foot_cell_shroud_action`]: crate::sim::world::Simulation::foot_cell_shroud_action
    fn foot_cell_shroud_feedback(&self, id: u64, cell: (u16, u16)) -> Option<CursorFeedbackKind> {
        if self.full_visibility {
            return None;
        }
        let action = self
            .sim
            .foot_cell_shroud_action(self.viewer?, id, cell, self.rules?)?;
        Some(move_action_feedback(action, self.modifier, self.order_mode))
    }

    /// The best selected object's What_Action on `hover_object`, or on the
    /// Cell `(cell_rx, cell_ry)` when nothing is picked, as the cursor shows
    /// it: Move and Attack become AttackMove while the attack-move chord or
    /// mode is active (`0x0070F0B0`, which `SetCursorFromAction` calls for
    /// the tactical map and the radar alike). `None` is Action0, the arrow.
    /// The selection is not empty. Beside the answer, the Ares cursor
    /// overrides this query wrote, which only the Ares cursor readers take.
    pub fn selection_action(
        &self,
        cell: (u16, u16),
        hover_object: Option<HoverObject>,
    ) -> (
        Option<CursorFeedbackKind>,
        super::ares_cursor::CursorOverrides,
    ) {
        // Ares writes its cursor overrides while the best object answers
        // ([`super::ares_cursor`]): the Techno entry's (hooks 0x6FFEC0,
        // 0x700600, 0x7000CD, 0x7400F0) before, the Attack ones (0x70055D,
        // 0x700AA8, 10057F10's range test) after, while Ares plays.
        if !self.rules.is_some_and(|rules| rules.ares()) {
            let mut overrides = super::ares_cursor::CursorOverrides::default();
            let kind = self.best_object_action(cell, hover_object, &mut overrides);
            return (kind, overrides);
        }
        let best_id = select_best_for_action(
            self.sim,
            self.selected,
            hover_object.map_or(ActionDistanceTarget::CellCentre(cell.0, cell.1), |object| {
                ActionDistanceTarget::Object(object.id())
            }),
            self.rules,
        );
        let mut overrides = super::ares_cursor::what_action_entry(self, best_id, hover_object);
        let kind = self.best_object_action(cell, hover_object, &mut overrides);
        if let Some(kind) = kind {
            let target = hover_object.map_or(combat::TargetKind::Cell(cell.0, cell.1), |object| {
                combat::TargetKind::Entity(object.id())
            });
            super::ares_cursor::what_action_attack(self, best_id, target, kind, &mut overrides);
        }
        (kind, overrides)
    }

    fn best_object_action(
        &self,
        (cell_rx, cell_ry): (u16, u16),
        hover_object: Option<HoverObject>,
        overrides: &mut super::ares_cursor::CursorOverrides,
    ) -> Option<CursorFeedbackKind> {
        let sim = self.sim;
        let selected = self.selected;
        let modifier = self.modifier;
        let force_move_key = self.force_move_key;
        let hover = hover_object.and_then(HoverObject::techno);
        // gamemd's DetermineAction resolves ONE object for the whole selection and
        // shows that object's action, for the cell branch as well as the object
        // branch. Resolve it before the split so every branch below reads the same
        // object instead of taking `.any()` over the selection.
        let action_target = hover_object.map_or(
            ActionDistanceTarget::CellCentre(cell_rx, cell_ry),
            |object| ActionDistanceTarget::Object(object.id()),
        );
        let best_id = select_best_for_action(sim, selected, action_target, self.rules);
        let attack_move = modifier == super::context_order::OrderModifier::AttackMove
            || self.order_mode == OrderMode::AttackMove;

        if let Some(hover) = hover.as_ref() {
            let kind = capability_cursor_for_hover(
                sim,
                &self.control,
                selected,
                best_id,
                hover,
                self.rules,
                self.overlays,
                modifier,
                force_move_key,
                self.planning,
                overrides,
            );
            // Ares `100254B0` (hook `0x0051EB48`) answers at the head of the
            // Ivan arm, the only row that answers IvanBomb or NoIvanBomb.
            let kind = if matches!(
                kind,
                CursorFeedbackKind::IvanBomb | CursorFeedbackKind::NoIvanBomb
            ) && let (Some(id), Some(rules)) = (best_id, self.rules)
                && super::context_order::ares_ivan_grinds(
                    sim,
                    rules,
                    id,
                    hover.stable_id,
                    self.force_fire_key,
                ) {
                CursorFeedbackKind::Grind
            } else {
                kind
            };
            return Some(promote_attack_move_feedback(kind, attack_move));
        }

        // Shift, Alt and Ctrl+Alt over a Terrain object take the object's key
        // rungs ([`super::context_order::object_key_action`]).
        if let Some(HoverObject::Terrain(terrain_id)) = hover_object
            && let (Some(id), Some(rules)) = (best_id, self.rules)
            && let Some(action) = super::context_order::object_key_action_with(
                sim,
                &self.control,
                rules,
                id,
                terrain_id,
                None,
                modifier,
                force_move_key,
            )
        {
            let kind = match action {
                super::context_order::ObjectKeyAction::ToggleSelect => CursorFeedbackKind::Select,
                // A healer's AttackSupport, the arrow, replaces the other key
                // answers ([`super::context_order::healer_supports_over_terrain`]).
                _ if super::context_order::healer_supports_over_terrain(
                    sim,
                    &self.control,
                    rules,
                    id,
                    terrain_id,
                ) =>
                {
                    CursorFeedbackKind::Default
                }
                super::context_order::ObjectKeyAction::GuardArea => CursorFeedbackKind::GuardArea,
                super::context_order::ObjectKeyAction::Move => {
                    key_move_feedback(sim, rules, id, terrain_id)
                }
                super::context_order::ObjectKeyAction::NoMove => CursorFeedbackKind::Invalid,
            };
            return Some(promote_attack_move_feedback(kind, attack_move));
        }
        // When they refuse, as under a plain, Ctrl or Ctrl+Shift hover, the
        // object's later rungs answer.
        let forced = modifier == super::context_order::OrderModifier::ForceFire;
        let terrain_forced = super::context_order::terrain_forced(modifier);
        if let Some(HoverObject::Terrain(terrain_id)) = hover_object
            && let Some(feedback) = best_id.and_then(|id| {
                terrain_object_feedback(
                    sim,
                    &self.control,
                    selected,
                    id,
                    terrain_id,
                    terrain_forced,
                    selected.len(),
                    self.rules,
                    self.overlays,
                )
            })
        {
            return Some(promote_attack_move_feedback(feedback, attack_move));
        }
        // Force-fire override: with Ctrl held the cell path takes the attack branch
        // over allies, own units and empty ground. Ctrl+Shift is attack-move and
        // Ctrl+Alt is guard area — neither force-fires — so this reads the resolved
        // modifier verb rather than raw Ctrl. The armed test runs on the one
        // resolved object, matching gamemd's single-object dispatch.
        //
        // The armed predicate is the native one: `TechnoClass::What_Action_OnCell
        // @ 0x00700600` inlines `TechnoClass::Is_Armed` at `0x007008BD` and skips
        // every ACTION_ATTACK arm when it fails. It consults ONE weapon slot, so
        // `Primary=`/`Secondary=` is the wrong test for a `TurretCount>0` type —
        // it hid the force-fire cursor for the Prism Tank and the Gattling Cannon.
        // Over a shrouded Cell a Foot's wrapper turns either rung's nonzero
        // answer into Move or NoMove; a Building keeps it.
        let cell = (cell_rx, cell_ry);
        if forced {
            let target = combat::TargetKind::Cell(cell_rx, cell_ry);
            if let Some((id, feedback)) = best_id.and_then(|id| {
                force_fire_feedback(
                    sim,
                    &self.control,
                    selected,
                    id,
                    &target,
                    selected.len(),
                    self.rules,
                    self.overlays,
                )
                .map(|feedback| (id, feedback))
            }) {
                return feedback
                    .map(|kind| self.foot_cell_shroud_feedback(id, cell).unwrap_or(kind));
            }
        }
        if let Some((id, feedback)) = best_id.and_then(|id| {
            unforced_cell_attack_feedback(
                sim,
                &self.control,
                selected,
                id,
                cell,
                modifier,
                selected.len(),
                self.rules,
                self.overlays,
            )
            .map(|feedback| (id, feedback))
        }) {
            return Some(self.foot_cell_shroud_feedback(id, cell).unwrap_or(feedback));
        }
        Some(self.empty_cell(best_id, cell))
    }

    /// The cursor over a Cell with no object offered: the resolved object's
    /// What_Action on the Cell, a Unit's harvest rungs included.
    fn empty_cell(&self, best_id: Option<u64>, cell: (u16, u16)) -> CursorFeedbackKind {
        empty_cell_cursor(
            self.sim,
            &self.control,
            self.rules,
            self.viewer,
            best_id,
            cell,
            self.modifier,
            self.order_mode,
            self.mouse_over,
        )
    }
}

/// A hover over a Terrain object that no key rung answered: the resolved object's
/// What_Action on it ([`attack_action`](super::context_order::attack_action)),
/// then Infantry's weapon cursors and Crazy Ivan arm (`0x0051EA59..`).
/// Unforced, the Techno rung refuses a Terrain object that is not a legal
/// target, and every class's tail turns that 0 into its own answer: NoMove
/// for a player's Unit (`0x0073FD50`) or Infantryman (`0x0051F05E`), an
/// Aircraft's Cell action under the object (`0x00417D7C`), and 0 for a
/// Building (`0x00447210`), which shows no rally. With Ctrl an armed object
/// answers Attack, which an `Immune=` type turns into NoMove.
///
/// Shift, Alt and Ctrl+Alt answer before it
/// ([`super::context_order::object_key_action`]).
///
/// A player's Crazy Ivan with Ctrl answers IvanBomb (`0x0051EB48..0x0051EB66`)
/// over every retail Terrain object
/// ([`super::context_order::ivan_bomb_object_refused`]).
///
/// Ctrl+Shift and the sticky attack-move mode take the unforced answer,
/// whose Move ClickedMission promotes to attack-move (`0x006FFC09..0x006FFC1E`).
pub fn terrain_object_feedback(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    selected: &[u64],
    actor_id: u64,
    terrain_id: u64,
    forced: bool,
    selected_count: usize,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> Option<CursorFeedbackKind> {
    let target = combat::TargetKind::Entity(terrain_id);
    let action = super::context_order::attack_action_with(
        sim,
        control,
        selected,
        rules?,
        actor_id,
        &target,
        forced,
        overlay_registry,
    );
    let kind = action_feedback(
        sim,
        actor_id,
        &target,
        action,
        selected_count,
        rules,
        overlay_registry,
    )
    .unwrap_or(CursorFeedbackKind::Default);
    let is_ivan = sim
        .entities()
        .get(actor_id)
        .and_then(|actor| rules.and_then(|r| sim.interner().object_type(actor.type_ref(), r)))
        .is_some_and(|object| object.ivan);
    Some(
        infantry_weapon_feedback(sim, control, rules, actor_id, terrain_id, kind).unwrap_or_else(
            || {
                ivan_attack_feedback(kind, is_ivan, || {
                    rules.is_none_or(|rules| {
                        super::context_order::ivan_bomb_object_refused(sim, rules, terrain_id)
                    })
                })
            },
        ),
    )
}

/// Techno What_Action on a Cell's unforced Attack rung
/// ([`Simulation::cell_attack_rung_admits`]) precedes its Shift and Move
/// rungs, so it answers under every chord but Ctrl (the forced rung above)
/// and Ctrl+Alt. Its tail is the forced shot's; an answer other than Attack
/// or a healing Unit's AttackSupport (the arrow, `0x007404FD`) falls through
/// to the Move rungs. Foot's shroud wrapper comes after it
/// ([`ActionQuery::foot_cell_shroud_feedback`]).
///
/// [`Simulation::cell_attack_rung_admits`]: crate::sim::world::Simulation::cell_attack_rung_admits
pub fn unforced_cell_attack_feedback(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    selected: &[u64],
    id: u64,
    cell: (u16, u16),
    modifier: super::context_order::OrderModifier,
    selected_count: usize,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> Option<CursorFeedbackKind> {
    use super::context_order::OrderModifier;
    if matches!(
        modifier,
        OrderModifier::ForceFire | OrderModifier::GuardArea
    ) || !sim.cell_attack_rung_admits(id, cell, rules?, overlay_registry)
    {
        return None;
    }
    let target = combat::TargetKind::Cell(cell.0, cell.1);
    // The arrow here is a healing Unit's AttackSupport, which stops the rungs.
    match force_fire_feedback(
        sim,
        control,
        selected,
        id,
        &target,
        selected_count,
        rules,
        overlay_registry,
    )? {
        Some(
            feedback @ (CursorFeedbackKind::EnemyUnit
            | CursorFeedbackKind::EnemyOutOfRange
            | CursorFeedbackKind::GuardArea
            | CursorFeedbackKind::Default),
        ) => Some(feedback),
        _ => None,
    }
}

pub fn empty_cell_cursor(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    viewer: Option<crate::sim::intern::InternedId>,
    best_id: Option<u64>,
    cell: (u16, u16),
    modifier: super::context_order::OrderModifier,
    order_mode: OrderMode,
    mouse_over: bool,
) -> CursorFeedbackKind {
    use crate::sim::world::MoveAction;
    if modifier == super::context_order::OrderModifier::GuardArea
        && let (Some(rules), Some(id)) = (rules, best_id)
        && super::context_order::cell_guard_area_action_with(sim, control, rules, id, viewer, cell)
    {
        return CursorFeedbackKind::GuardArea;
    }
    let action = what_action_on_cell(sim, viewer, best_id, cell, modifier, rules, mouse_over);
    match action {
        MoveAction::None => return CursorFeedbackKind::Default,
        MoveAction::NoMove => return CursorFeedbackKind::Invalid,
        MoveAction::EnterTunnel => return CursorFeedbackKind::EnterTunnel,
        MoveAction::Move | MoveAction::Harvest => {}
    }
    // The one resolved object's harvest rungs, not the whole selection's.
    if action == MoveAction::Harvest {
        return CursorFeedbackKind::Harvest;
    }
    let shrouded =
        viewer.is_some_and(|viewer| sim.clicked_cell_is_shrouded(viewer, cell) == Ok(true));
    // Building447563..4475EE: an UndeploysInto resource gatherer/destination
    //shows Harvest over mapped Tiberium land; its click still archives + sells.
    let refinery_harvest = !shrouded
        && best_id.is_some_and(|id| {
            sim.entities().get(id).is_some_and(|entity| {
                entity.category() == crate::map::entities::EntityCategory::Structure
                    && rules
                        .and_then(|rules| sim.interner().object_type(entity.type_ref(), rules))
                        .is_some_and(|object| {
                            object.undeploys_into.is_some()
                                && object.resource_gatherer
                                && object.resource_destination
                        })
                    && sim.resolved_terrain().is_some_and(|terrain| {
                        let cells =
                            crate::map::resolved_terrain::NativeCellQuery::isolated(terrain);
                        cells.land_type(cells.lookup((cell.0 as i16, cell.1 as i16))) == 5
                    })
            })
        });
    if refinery_harvest {
        return CursorFeedbackKind::Harvest;
    }
    move_action_feedback(MoveAction::Move, modifier, order_mode)
}

/// A Move rung's answer as the cursor shows it: 0 the arrow, NoMove its row,
/// and Move attack-move while the attack-move chord or mode is active.
fn move_action_feedback(
    action: crate::sim::world::MoveAction,
    modifier: super::context_order::OrderModifier,
    order_mode: OrderMode,
) -> CursorFeedbackKind {
    use crate::sim::world::MoveAction;
    match (action, order_mode) {
        (MoveAction::None, _) => CursorFeedbackKind::Default,
        (MoveAction::NoMove, _) => CursorFeedbackKind::Invalid,
        (MoveAction::Harvest, _) => CursorFeedbackKind::Harvest,
        (MoveAction::EnterTunnel, _) => CursorFeedbackKind::EnterTunnel,
        (MoveAction::Move, OrderMode::Move)
            if modifier == super::context_order::OrderModifier::AttackMove =>
        {
            CursorFeedbackKind::AttackMove
        }
        (MoveAction::Move, OrderMode::Move) => CursorFeedbackKind::Move,
        (MoveAction::Move, OrderMode::AttackMove) => CursorFeedbackKind::AttackMove,
    }
}

/// The resolved object's What_Action on an empty Cell. The cursor update
/// asks it with `mouse_over`: DetermineAction (`0x00692610`) from
/// `0x0069300B` sets the mouse-over argument, so the sim's
/// [`Simulation::cell_move_action`] never asks Can_Enter_Cell there and a
/// Cell the click will redirect shows Move. The radar asks without it
/// (`0x00653C9A`). A selected UndeploysInto building drops that argument and
/// asks Can_Enter_Cell even here (`0x004475A0`).
/// Without a local House, a resolved object or rules, or for a query the sim
/// cannot answer (no map cells), the cursor keeps Move: VERA-internal, as a
/// live gamemd session always has a map and a selection here.
///
/// [`Simulation::cell_move_action`]: crate::sim::world::Simulation::cell_move_action
pub fn what_action_on_cell(
    sim: &crate::sim::world::Simulation,
    viewer: Option<crate::sim::intern::InternedId>,
    best_id: Option<u64>,
    cell: (u16, u16),
    modifier: super::context_order::OrderModifier,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    mouse_over: bool,
) -> crate::sim::world::MoveAction {
    use crate::sim::world::{CellActionQuery, MoveAction};
    // gamemd only asks the selected object's What_Action when a selection exists:
    // `DisplayClass__DetermineAction @ 0x00692610` returns the vtable `+0x70` answer
    // from inside `if (g_CurrentObjects_Count != 0)`, so hovering a bare Cell with an
    // empty selection yields no action and keeps the plain arrow.
    let Some(id) = best_id else {
        return MoveAction::None;
    };
    let (Some(viewer), Some(rules)) = (viewer, rules) else {
        return MoveAction::Move;
    };
    let query = CellActionQuery {
        mouse_over,
        shift: modifier == super::context_order::OrderModifier::Shift,
    };
    sim.cell_move_action(viewer, id, cell, query, rules)
        .unwrap_or(MoveAction::Move)
}

/// Determine the cursor feedback kind for a hover target, checking ObjectType
/// capability flags from rules.ini before falling back to the generic attack/select logic.
///
/// The original engine picks a single "best" selected object
/// ([`select_best_for_action`], `SelectBestObjectForAction`) and uses that
/// object's `What_Action_OnObject` to determine the cursor for the entire
/// group.
///
/// Priority (highest first):
/// 1. Self-hover: deploy/unload capabilities or an own factory's primary action.
/// 2. Infantry class capabilities, then admitted weapon cursor overrides.
/// 3. Engineer capturing: selected Engineer hovering capturable enemy building.
/// 4. Engineer repairing: selected Engineer hovering damaged friendly building.
/// 5. Entry (Enter/NoEnter): a Unit's Select over a friendly building whose
///    CAN_LOAD admits it, an Infantryman's over a Grinder, either's over a
///    friendly passenger carrier, and an Aircraft's NoEnter over a
///    `UnitRepair=` building.
/// 6. Infantry garrisoning: selected Occupier infantry hovering friendly CanBeOccupied building.
/// 7. Admitted friendly Attack: consume the shared Techno grant and class action.
/// 9. Generic friendly/enemy/in-range/out-of-range fallback.
///
/// The Ares hooks on these rungs write their cursors into `overrides`, the
/// query's table ([`super::ares_cursor::CursorOverrides`]).
pub fn capability_cursor_for_hover(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    selected: &[u64],
    best_id: Option<u64>,
    hover: &HoverTargetKindWithId,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
    modifier: super::context_order::OrderModifier,
    force_move_key: bool,
    planning: bool,
    overrides: &mut super::ares_cursor::CursorOverrides,
) -> CursorFeedbackKind {
    use super::context_order::OrderModifier;
    use crate::map::entities::EntityCategory;
    // Ares hooks at the head of each class What_Action over an object: an
    // EMP'd deployer answers NoDeploy over himself, and a Deactivated cursor
    // owner answers GetDeactivatedAction alone.
    if let (Some(actor), Some(rules)) = (best_id, rules)
        && super::context_order::ares_emp_deployer_refuses_itself(
            sim,
            rules,
            actor,
            hover.stable_id,
        )
    {
        return CursorFeedbackKind::NoDeploy;
    }
    if let (Some(actor), Some(rules)) = (best_id, rules)
        && let Some(action) = super::context_order::ares_deactivated_action_with(
            sim,
            control,
            rules,
            selected,
            actor,
            hover.stable_id,
        )
    {
        use super::context_order::AresDeactivatedAction;
        return match action {
            AresDeactivatedAction::Detonate => CursorFeedbackKind::Detonate,
            AresDeactivatedAction::Select => CursorFeedbackKind::Select,
            AresDeactivatedAction::None => CursorFeedbackKind::Default,
        };
    }
    // Ares 3.0 100171B0 (hook 0x44725F): Building What_Action answers Enter
    // before Techno What_Action when the building's occupants may traverse
    // into the hovered one (canTraverseTo 10011690).
    if let (Some(best_id), Some(rules)) = (best_id, rules)
        && super::context_order::ares_trench_enter_with(
            sim,
            control,
            rules,
            best_id,
            hover.stable_id,
        )
    {
        return CursorFeedbackKind::Enter;
    }
    // Techno's key rungs ([`super::context_order::object_key_action`]):
    // Shift answers ToggleSelect before every class row.
    let key_action = rules.and_then(|rules| {
        super::context_order::object_key_action_with(
            sim,
            control,
            rules,
            best_id?,
            hover.stable_id,
            Some(hover.stable_id),
            modifier,
            force_move_key,
        )
    });
    if key_action == Some(super::context_order::ObjectKeyAction::ToggleSelect) {
        return CursorFeedbackKind::Select;
    }

    let viewer = if control.is_named_seat() {
        control.local_command_house()
    } else {
        sim.session().current_house()
    };
    if let Some(kind) = unit_repair_feedback(
        sim,
        control,
        selected,
        best_id,
        hover,
        rules,
        viewer,
        modifier,
        force_move_key,
        overrides,
    ) {
        return kind;
    }

    let hovered_entity = sim.entities().get(hover.stable_id);
    let hovered_obj = rules
        .and_then(|r| hovered_entity.and_then(|e| sim.interner().object_type(e.type_ref(), r)));

    // Infantry51E462's disarm prefix precedes self post-processing too.
    if let Some(actor) = best_id.and_then(|id| sim.entities().get(id))
        && actor.category() == EntityCategory::Infantry
        && control.can_order(actor.owner())
        && rules
            .and_then(|rules| sim.interner().object_type(actor.type_ref(), rules))
            .is_some_and(|object| object.engineer)
        && hovered_entity.is_some_and(|target| target.bomb().is_some())
        // Ares hook 0x51E488 (10056C00): an undetachable bomb is skipped.
        && rules.is_some_and(|rules| sim.bomb_detachable(hover.stable_id, rules))
        && sim.bomb_seen_by(hover.stable_id, actor.owner())
    {
        return CursorFeedbackKind::DisarmBomb;
    }

    // Infantry's healer self arm (`0x0051E748`) follows the Engineer's
    // DisarmBomb and replaces Foot's Detonate and self answers. Over itself
    // the lone selected object answers Self (`0x007000B9`) before Ctrl can
    // force the Attack a healing Engineer refuses.
    if best_id == Some(hover.stable_id)
        && let Some(rules) = rules
        && super::context_order::healer_guards_itself(
            sim,
            control,
            selected,
            rules,
            hover.stable_id,
            selected != [hover.stable_id]
                && super::context_order::ctrl_forces_attack_rung(modifier, key_action),
        )
    {
        return CursorFeedbackKind::GuardArea;
    }

    if let Some(rules) = rules
        && super::context_order::self_detonates(sim, rules, selected, hover.stable_id)
    {
        return CursorFeedbackKind::Detonate;
    }

    // Techno7000B9's self action precedes Ctrl/Alt. All self consumers share
    // admission with click/deploy-key, including loaded mobile transports.
    if selected == [hover.stable_id]
        && let (Some(rules), Some(entity), Some(viewer)) = (rules, hovered_entity, viewer)
        && control.can_order_from(entity.owner(), viewer)
        && !entity.berserk.is_active()
        && !entity.is_warped_out()
    {
        if super::context_order::self_click_command_with(
            sim,
            control,
            rules,
            overlay_registry,
            viewer,
            selected,
            Some(hover),
            planning,
        )
        .is_some()
        {
            return CursorFeedbackKind::Deploy;
        }
        if super::context_order::self_answers_no_deploy_with(
            sim,
            control,
            rules,
            overlay_registry,
            viewer,
            selected,
            hover,
            planning,
        ) {
            return CursorFeedbackKind::NoDeploy;
        }

        // Aircraft417DCD..417DF4: the Self (4) of an Aircraft carrying no
        // passengers (+0x114) is 0, the arrow.
        let empty_aircraft = entity.category() == EntityCategory::Aircraft
            && entity
                .passenger_role()
                .cargo()
                .is_none_or(|cargo| cargo.count() == 0);
        return if entity.category() == EntityCategory::Structure || empty_aircraft {
            CursorFeedbackKind::Default
        } else {
            CursorFeedbackKind::Invalid
        };
    }

    // The caller already resolved the single object whose action drives the
    // cursor for the whole selection, matching gamemd's DetermineAction. A
    // single selected object over itself takes the self action (4,
    // `TechnoClass::What_Action_OnObject`), never IvanBomb.
    let single_self = selected.len() == 1 && selected[0] == hover.stable_id;
    let best_is_ivan = !single_self
        && best_id
            .and_then(|id| sim.entities().get(id))
            .and_then(|e| rules.and_then(|r| sim.interner().object_type(e.type_ref(), r)))
            .is_some_and(|obj| obj.ivan);
    if let Some(best_id) = best_id
        && let (Some(sel_entity), Some(_)) = (
            sim.entities().get(best_id),
            sim.entities()
                .get(best_id)
                .and_then(|e| rules.and_then(|r| sim.interner().object_type(e.type_ref(), r))),
        )
    {
        // Object51E3B0 hut arm returns action29/32 unconditionally;
        // Display4AAE90 selects Repair/NoRepair, independently of owner.
        if matches!(
            hover.kind,
            HoverTargetKind::FriendlyStructure | HoverTargetKind::EnemyStructure
        ) && let Some(action) = rules.and_then(|rules| {
            sim.engineer_building_action(sel_entity.stable_id(), hover.stable_id, rules)
        }) {
            return match action {
                crate::sim::world::EngineerBuildingAction::Repair(valid) => {
                    // Ares 10025420 (hook 0x51E635): a rubble's GRepair
                    // shows RepairTrench (0x5E).
                    if valid
                        && rules.is_some_and(|rules| {
                            rules.ares()
                                && sim.ares_engineer_repairs_rubble(
                                    sel_entity.stable_id(),
                                    hover.stable_id,
                                    rules,
                                )
                        })
                    {
                        overrides.set_cursor(
                            crate::rules::ares_mouse_cursor::index::REPAIR_TRENCH,
                            super::ares_cursor::action::GREPAIR,
                        );
                    }
                    CursorFeedbackKind::RepairAction(valid)
                }
                crate::sim::world::EngineerBuildingAction::Damage => {
                    // Ares 10025550 (hook 0x51E5E1): EngineerDamage (0x57).
                    overrides.set_cursor(
                        crate::rules::ares_mouse_cursor::index::ENGINEER_DAMAGE,
                        super::ares_cursor::action::DAMAGE,
                    );
                    CursorFeedbackKind::EngineerDamage
                }
                crate::sim::world::EngineerBuildingAction::Capture => {
                    overrides.note_capture();
                    CursorFeedbackKind::Enter
                }
                crate::sim::world::EngineerBuildingAction::EnterHospital => {
                    CursorFeedbackKind::Enter
                }
                crate::sim::world::EngineerBuildingAction::EnterGrinder => {
                    CursorFeedbackKind::Grind
                }
                crate::sim::world::EngineerBuildingAction::NoEnter => CursorFeedbackKind::NoEnter,
            };
        }

        if rules.is_some_and(|rules| {
            super::context_order::vehicle_capture_action(
                sim,
                control,
                rules,
                best_id,
                hover.stable_id,
                modifier,
                force_move_key,
            )
        }) {
            // Ares 10049690 (hook 0x51E7BF): Capture with TakeVehicle
            // (0x5C), whose default copies Enter's descriptor.
            overrides.set_cursor(
                crate::rules::ares_mouse_cursor::index::TAKE_VEHICLE,
                super::ares_cursor::action::CAPTURE,
            );
            overrides.note_capture();
            return CursorFeedbackKind::Enter;
        }

        // 5. Entry: a Unit's Select over a friendly building it may enter
        //    (refinery, Service Depot, Tank Bunker, Grinder), an Infantryman's
        //    over a Grinding= building, either's over a friendly passenger
        //    carrier, Alt's Move included, an Aircraft's NoEnter over a
        //    UnitRepair= building and a Carryall's Tote over a Unit
        //    (`context_order::entry_action`).
        if let Some(action) = rules.and_then(|rules| {
            super::context_order::hovered_entry_action(
                sim,
                control,
                selected,
                rules,
                best_id,
                hover,
                modifier,
                force_move_key,
                overlay_registry,
            )
        }) {
            return match action {
                crate::sim::world::EntryClickAction::NoEnter => CursorFeedbackKind::NoEnter,
                crate::sim::world::EntryClickAction::Grind => CursorFeedbackKind::Grind,
                crate::sim::world::EntryClickAction::Enter => CursorFeedbackKind::Enter,
                crate::sim::world::EntryClickAction::Tote => CursorFeedbackKind::Tote,
                crate::sim::world::EntryClickAction::Nothing => CursorFeedbackKind::Default,
            };
        }

        let is_infantry = sel_entity.category() == EntityCategory::Infantry;

        // 6. Infantry's garrison arm, shared with the click.
        if is_infantry
            && rules.is_some_and(|rules| {
                super::context_order::infantry_garrisons_with(
                    sim,
                    control,
                    rules,
                    best_id,
                    hover.stable_id,
                    modifier,
                    force_move_key,
                )
            })
        {
            // Infantry51E3B0's occupy arm answers Capture (9).
            overrides.note_capture();
            return CursorFeedbackKind::Enter;
        }

        if key_action == Some(super::context_order::ObjectKeyAction::GuardArea) {
            return CursorFeedbackKind::GuardArea;
        }
        if key_action == Some(super::context_order::ObjectKeyAction::Move)
            && let Some(rules) = rules
        {
            return key_move_feedback(sim, rules, best_id, hover.stable_id);
        }
        if key_action == Some(super::context_order::ObjectKeyAction::NoMove) {
            return CursorFeedbackKind::Invalid;
        }
        // Ctrl+Alt's refused key rungs leave Ctrl forcing the attack rung
        // (`0x00700191..0x0070021A`).
        if modifier == OrderModifier::ForceFire
            || (modifier == OrderModifier::GuardArea && key_action.is_none())
        {
            if let Some(kind) = force_fire_feedback(
                sim,
                control,
                selected,
                best_id,
                &combat::TargetKind::Entity(hover.stable_id),
                selected.len(),
                rules,
                overlay_registry,
            ) {
                let kind = kind.unwrap_or(CursorFeedbackKind::Default);
                return infantry_weapon_feedback(
                    sim,
                    control,
                    rules,
                    best_id,
                    hover.stable_id,
                    kind,
                )
                .unwrap_or_else(|| {
                    ivan_attack_feedback(kind, best_is_ivan, || {
                        !hovered_entity.is_some_and(|target| {
                            !super::context_order::ivan_bomb_refused(target, hovered_obj)
                        })
                    })
                });
            }
        }

        // Native garrison precedes C4, which precedes the late infiltration
        // arm. C4 can terminate with ordinary Attack, not just Sabotage.
        // Both need the Attack the click's arms need too.
        let arm_attacks = rules.is_some_and(|rules| {
            super::context_order::infantry_arm_attacks_with(
                sim,
                control,
                selected,
                rules,
                best_id,
                hover.stable_id,
                modifier,
                force_move_key,
                overlay_registry,
            )
        });
        let c4_action = rules.and_then(|rules| {
            super::context_order::infantry_c4_action_with(
                sim,
                control,
                rules,
                best_id,
                hover,
                arm_attacks,
            )
        });
        if c4_action == Some(super::context_order::InfantryC4Action::Sabotage) {
            return CursorFeedbackKind::Demolish;
        }
        if c4_action.is_none()
            && arm_attacks
            && matches!(
                hover.kind,
                HoverTargetKind::FriendlyStructure | HoverTargetKind::EnemyStructure
            )
            && rules.is_some_and(|rules| {
                sim.infiltrator_building_action(best_id, hover.stable_id, rules)
            })
        {
            // Ares 10025FC0 (hook 0x51EE6B): Cursor.Spy or Sabotage.
            if let Some(rules) = rules {
                super::ares_cursor::infiltration(sim, rules, best_id, hover.stable_id, overrides);
            }
            return CursorFeedbackKind::Enter;
        }

        // 7. Consume the admitted action, including AttackFriendlies and the
        //    qualified weapon grants. Infantry51EB24..7E's Ivan consumer does
        //    not require AttackCursorOnFriendlies a second time. A lone
        //    selected object over itself takes its self action first.
        if !single_self
            && matches!(
                hover.kind,
                HoverTargetKind::FriendlyUnit | HoverTargetKind::FriendlyStructure
            )
            && let Some(rules) = rules
            && super::context_order::attack_action_with(
                sim,
                control,
                selected,
                rules,
                best_id,
                &combat::TargetKind::Entity(hover.stable_id),
                false,
                overlay_registry,
            ) == super::context_order::AttackAction::Attack
        {
            let in_range = attack_cursor_is_in_range(
                sim,
                best_id,
                &combat::TargetKind::Entity(hover.stable_id),
                selected.len(),
                Some(rules),
                overlay_registry,
            );
            let kind = if in_range {
                if hover.kind == HoverTargetKind::FriendlyUnit {
                    CursorFeedbackKind::EnemyUnit
                } else {
                    CursorFeedbackKind::EnemyStructure
                }
            } else {
                CursorFeedbackKind::EnemyOutOfRange
            };
            return infantry_weapon_feedback(
                sim,
                control,
                Some(rules),
                best_id,
                hover.stable_id,
                kind,
            )
            .unwrap_or_else(|| {
                ivan_attack_feedback(kind, best_is_ivan, || {
                    !hovered_entity.is_some_and(|target| {
                        !super::context_order::ivan_bomb_refused(target, hovered_obj)
                    })
                })
            });
        }
    }

    // 9. Generic fallback.
    //
    // A selected object under the cursor of a larger selection takes
    // Techno's tail, whose 0 over a selected object (`0x007005BF`) the class
    // tails answer: NoMove for a player's Unit or Infantryman it may control
    // (`0x007403EB`, `0x0051F05E`), an Aircraft's Cell action (`0x00417D7C`)
    // and a Building's 0 (`0x0044750D`). The click dispatches the same
    // answer ([`super::context_order::attack_action`]).
    match hover.kind {
        HoverTargetKind::FriendlyUnit
        | HoverTargetKind::FriendlyStructure
        | HoverTargetKind::EnemyUnit
        | HoverTargetKind::EnemyStructure => {
            // The cursor owner's class tail is shared with click dispatch
            // ([`super::context_order::object_action_answers_friendly`]).
            // Another allied House is not an own-object Select: Techno70059B
            // answers 0, which Unit7403EB and Infantry51F05E turn into
            // NoMove and a Building keeps. Ivan's admitted Attack was handled
            // above; its refused attack still follows the shared
            // Select/NoMove tail instead of inventing one.
            let friendly = matches!(
                hover.kind,
                HoverTargetKind::FriendlyUnit | HoverTargetKind::FriendlyStructure
            );
            if friendly
                && !best_is_ivan
                && !best_id.is_some_and(|id| {
                    super::context_order::object_action_answers_friendly(
                        sim,
                        selected,
                        id,
                        hover.stable_id,
                    )
                })
            {
                return if hover.kind == HoverTargetKind::FriendlyUnit {
                    CursorFeedbackKind::FriendlyUnit
                } else {
                    CursorFeedbackKind::FriendlyStructure
                };
            }
            if let (Some(rules), Some(id)) = (rules, best_id) {
                use super::context_order::AttackAction;
                match super::context_order::attack_action_with(
                    sim,
                    control,
                    selected,
                    rules,
                    id,
                    &combat::TargetKind::Entity(hover.stable_id),
                    false,
                    overlay_registry,
                ) {
                    AttackAction::None | AttackAction::AttackSupport => {
                        return CursorFeedbackKind::Default;
                    }
                    AttackAction::NoMove => return CursorFeedbackKind::Invalid,
                    AttackAction::Select => return CursorFeedbackKind::FriendlyUnit,
                    AttackAction::GuardArea => return CursorFeedbackKind::GuardArea,
                    AttackAction::Rally | AttackAction::Move => return CursorFeedbackKind::Move,
                    AttackAction::Attack => {}
                }
            } else if friendly {
                return if hover.kind == HoverTargetKind::FriendlyUnit {
                    CursorFeedbackKind::FriendlyUnit
                } else {
                    CursorFeedbackKind::FriendlyStructure
                };
            }
            let in_range = best_id.is_some_and(|id| {
                attack_cursor_is_in_range(
                    sim,
                    id,
                    &combat::TargetKind::Entity(hover.stable_id),
                    selected.len(),
                    rules,
                    overlay_registry,
                )
            });
            let kind = if in_range {
                if matches!(
                    hover.kind,
                    HoverTargetKind::FriendlyUnit | HoverTargetKind::EnemyUnit
                ) {
                    CursorFeedbackKind::EnemyUnit
                } else {
                    CursorFeedbackKind::EnemyStructure
                }
            } else {
                CursorFeedbackKind::EnemyOutOfRange
            };
            best_id
                .and_then(|id| {
                    infantry_weapon_feedback(sim, control, rules, id, hover.stable_id, kind)
                })
                .unwrap_or_else(|| {
                    ivan_attack_feedback(kind, best_is_ivan, || {
                        !hovered_entity.is_some_and(|target| {
                            !super::context_order::ivan_bomb_refused(target, hovered_obj)
                        })
                    })
                })
        }
        HoverTargetKind::HiddenEnemy => CursorFeedbackKind::Invalid,
    }
}

/// Alt's Move over the object `target` ([`super::context_order::ObjectKeyAction::Move`]),
/// which a building's factory rungs (`0x0044744E..0x0044750B`) can turn
/// into NoMove.
fn key_move_feedback(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    actor_id: u64,
    target: u64,
) -> CursorFeedbackKind {
    let factory_refuses =
        sim.entities().get(actor_id).is_some_and(|actor| {
            actor.category() == crate::map::entities::EntityCategory::Structure
        }) && sim
            .building_object_move_action(actor_id, target, rules)
            .is_ok_and(|action| action == crate::sim::world::MoveAction::NoMove);
    if factory_refuses {
        CursorFeedbackKind::Invalid
    } else {
        CursorFeedbackKind::Move
    }
}

/// Techno70F0B0 promotes only Move1/Attack5, never Enter/C4/Select.
pub fn promote_attack_move_feedback(kind: CursorFeedbackKind, enabled: bool) -> CursorFeedbackKind {
    if enabled
        && matches!(
            kind,
            CursorFeedbackKind::Move
                | CursorFeedbackKind::EnemyUnit
                | CursorFeedbackKind::EnemyStructure
                | CursorFeedbackKind::EnemyOutOfRange
        )
    {
        CursorFeedbackKind::AttackMove
    } else {
        kind
    }
}

/// Infantry51EA59..51EB21, before Ivan. Select the actual weapon for this
/// target (including rank/IFV/naval choice); distance does not bar these rows.
pub fn infantry_weapon_feedback(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    actor_id: u64,
    target_id: u64,
    base: CursorFeedbackKind,
) -> Option<CursorFeedbackKind> {
    use super::context_order::InfantryAttackAction;
    if !matches!(
        base,
        CursorFeedbackKind::EnemyUnit
            | CursorFeedbackKind::EnemyStructure
            | CursorFeedbackKind::EnemyOutOfRange
    ) {
        return None;
    }
    Some(
        match super::context_order::infantry_attack_action_with(
            sim, control, rules?, actor_id, target_id,
        )? {
            InfantryAttackAction::Attack => base,
            InfantryAttackAction::Sabotage => CursorFeedbackKind::Demolish,
            InfantryAttackAction::WeaponDemolish => CursorFeedbackKind::WeaponDemolish,
            InfantryAttackAction::AirStrike => CursorFeedbackKind::AirStrike,
            InfantryAttackAction::Select => CursorFeedbackKind::Select,
            InfantryAttackAction::Infiltrate => CursorFeedbackKind::Enter,
            InfantryAttackAction::NoMove => CursorFeedbackKind::Invalid,
        },
    )
}

/// The display mapping for a healer's object action
/// ([`super::context_order::healer_object_action`]). Unit's repair rows
/// (Display4AAE90 rows33/17/19) are saved in bunker_attack_action
/// repair_rows. An Infantryman's AttackSupport shows the arrow, and its Heal
/// SetCursorFromAction's row 0x3C (`0x004AB45A`).
///
/// With `ares` the healer arms (`1004E5A0` at `0x73FDBD`, `1004E2E0` at
/// `0x51E710`) set InfantryHeal (0x5A) over an Organic or Infantry target and
/// UnitRepair (0x5B) otherwise: a Unit's GRepair (0x1D) takes the override, an
/// Infantryman's Heal (0x1B) shows it.
#[allow(clippy::too_many_arguments)]
fn unit_repair_feedback(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    selected: &[u64],
    best_id: Option<u64>,
    hover: &HoverTargetKindWithId,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    issuing_house: Option<crate::sim::intern::InternedId>,
    modifier: super::context_order::OrderModifier,
    force_move_key: bool,
    overrides: &mut super::ares_cursor::CursorOverrides,
) -> Option<CursorFeedbackKind> {
    use super::context_order::HealerAction;
    use crate::sim::world::{InfantryHealAction, UnitRepairAction};
    if selected == [hover.stable_id] || hover.kind == HoverTargetKind::HiddenEnemy {
        return None;
    }
    let id = best_id?;
    let rules = rules?;
    let house = issuing_house?;
    let heal_cursor = |organic: bool| {
        if organic {
            crate::rules::ares_mouse_cursor::index::INFANTRY_HEAL
        } else {
            crate::rules::ares_mouse_cursor::index::UNIT_REPAIR
        }
    };
    Some(
        match super::context_order::healer_object_action_with(
            sim,
            control,
            selected,
            rules,
            id,
            hover.stable_id,
            house,
            modifier,
            force_move_key,
        )? {
            HealerAction::Unit(UnitRepairAction::Repair) => {
                if rules.ares() {
                    let organic = sim.entities().get(hover.stable_id).is_some_and(|target| {
                        target.category() == crate::map::entities::EntityCategory::Infantry
                            || sim
                                .interner()
                                .object_type(target.type_ref(), rules)
                                .is_some_and(|object| object.organic)
                    });
                    overrides.set_cursor(heal_cursor(organic), super::ares_cursor::action::GREPAIR);
                }
                CursorFeedbackKind::RepairAction(true)
            }
            HealerAction::Unit(UnitRepairAction::Select)
            | HealerAction::Infantry(InfantryHealAction::Select) => {
                CursorFeedbackKind::FriendlyUnit
            }
            HealerAction::Unit(UnitRepairAction::Move) => CursorFeedbackKind::Invalid,
            HealerAction::Infantry(InfantryHealAction::AttackSupport) => {
                CursorFeedbackKind::Default
            }
            HealerAction::Infantry(InfantryHealAction::Heal { organic }) if rules.ares() => {
                CursorFeedbackKind::AresAction(u16::try_from(heal_cursor(organic)).ok()?)
            }
            HealerAction::Infantry(InfantryHealAction::Heal { .. }) => CursorFeedbackKind::Heal,
        },
    )
}

/// `InfantryClass::What_Action_OnObject` (`0x0051EB24..0x0051EB7E`) for a
/// Crazy Ivan (`Ivan=`) whose action is Attack: IvanBomb unless `refused`
/// ([`super::context_order::ivan_bomb_refused`]). A shot
/// ILLEGAL to him, such as one at a target that already carries a bomb
/// (`0x006FCBAD`), never reaches it unforced: [`super::context_order::attack_action`]
/// answers the Techno tail there.
pub fn ivan_attack_feedback(
    kind: CursorFeedbackKind,
    selector_is_ivan: bool,
    refused: impl FnOnce() -> bool,
) -> CursorFeedbackKind {
    let attack = matches!(
        kind,
        CursorFeedbackKind::EnemyUnit
            | CursorFeedbackKind::EnemyStructure
            | CursorFeedbackKind::EnemyOutOfRange
    );
    if !selector_is_ivan || !attack {
        return kind;
    }
    // The Crazy Ivan's arm itself (`0x0051EB24`,
    // [`super::context_order::ivan_bomb_refused`]): IvanBomb, or NoIvanBomb
    // (NoMove's row).
    if refused() {
        CursorFeedbackKind::NoIvanBomb
    } else {
        CursorFeedbackKind::IvanBomb
    }
}

/// Ordinary Display attack arm (`gamemd` 0x004AB4EE..0x004AB54B): row20
/// requires one selected Techno and its CanFireAtTarget verdict; otherwise row21.
/// Display4AAE90 resolves valid empty ground to CellClass* at4AAFF1, so both
/// Cell and Object targets participate. Native evidence:
/// tools/spatial_oracle/bunker_attack_action.json (full Display entry plus
/// selected-count controls; range verdict supplied, not range arithmetic).
fn attack_cursor_is_in_range(
    sim: &crate::sim::world::Simulation,
    actor_id: u64,
    target: &combat::TargetKind,
    selected_count: usize,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> bool {
    selected_count == 1
        && super::context_order::resolved_unit_in_range(
            sim,
            actor_id,
            target,
            rules,
            sim.resolved_terrain(),
            overlay_registry,
            Some(target),
        )
}

/// Ctrl action feedback. Outer None retains an unarmed receiver's fallback,
/// and a rejected Cell attack rung's movement tail (`0x00700AB7`);
/// Some(None) is native Action0 and preserves the default arrow.
pub fn force_fire_feedback(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    selected: &[u64],
    actor_id: u64,
    target: &combat::TargetKind,
    selected_count: usize,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> Option<Option<CursorFeedbackKind>> {
    use super::context_order::{AttackAction, armed_action_with};
    let action = armed_action_with(
        sim,
        control,
        selected,
        rules?,
        actor_id,
        target,
        true,
        overlay_registry,
    )?;
    if action == AttackAction::None && matches!(target, combat::TargetKind::Cell(..)) {
        // The rejected attack rung still reaches the Cell movement owner.
        // Techno700AB7..700C08 returns Move for mouse_over=true; the
        // caller resolves that tail, separately from the clicked query.
        return None;
    }
    Some(action_feedback(
        sim,
        actor_id,
        target,
        action,
        selected_count,
        rules,
        overlay_registry,
    ))
}

/// The cursor row of an attack-rung answer; None is Action0, the arrow.
fn action_feedback(
    sim: &crate::sim::world::Simulation,
    actor_id: u64,
    target: &combat::TargetKind,
    action: super::context_order::AttackAction,
    selected_count: usize,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    overlay_registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
) -> Option<CursorFeedbackKind> {
    use super::context_order::AttackAction;
    match action {
        AttackAction::None => None,
        AttackAction::NoMove => Some(CursorFeedbackKind::Invalid),
        AttackAction::Rally | AttackAction::Move => Some(CursorFeedbackKind::Move),
        AttackAction::Select => Some(CursorFeedbackKind::FriendlyUnit),
        AttackAction::AttackSupport => Some(CursorFeedbackKind::Default),
        AttackAction::GuardArea => Some(CursorFeedbackKind::GuardArea),
        AttackAction::Attack => Some(
            if attack_cursor_is_in_range(
                sim,
                actor_id,
                target,
                selected_count,
                rules,
                overlay_registry,
            ) {
                CursorFeedbackKind::EnemyUnit
            } else {
                CursorFeedbackKind::EnemyOutOfRange
            },
        ),
    }
}
