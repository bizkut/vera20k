//! The player's armed tactical pointer: a ready building waiting to be placed
//! and the selected Super (`0x008809A0`), for any seat.
//!
//! The windowed client holds one for the local player in its input state; an
//! API seat holds its own. It is interface state: never a command, the frame,
//! the replay or the state hash. Its writers are the sidebar's cameo press
//! (`SelectClass::Action @ 0x006AAD00`, building placement through
//! `HouseClass::Manual_Place @ 0x004FB840`, the Super clicks
//! `0x006AAE6D..0x006AAFB8`), the tactical release (`DisplayClass::BandBox_LeftUp
//! @ 0x004AB9B0`), the right button's cancel rungs (`DisplayClass::Cancel
//! 0x004AAD30`, `RightUp 0x004AAE47`), the placement receiver's lifecycle facts
//! (`HouseClass::Place 0x004FB0E0`) and `SuperClass::Launch`'s tails.
//! Presentation (the cursor preview's drawing, sounds, EVA and messages) stays
//! with each caller; the decisions are here.

use crate::rules::ruleset::RuleSet;
use crate::rules::superweapon_type::SuperWeaponKind;
use crate::sim::command::Command;
use crate::sim::intern::InternedId;
use crate::sim::production::BuildingPlacementPreview;
use crate::sim::seat_order_modes::{BeaconModeRequest, SeatOrderModes};
use crate::sim::seat_sidebar::SeatSidebar;
use crate::sim::superweapon::SuperWeaponView;
use crate::sim::world::{LifecycleOutput, SimSoundEvent, Simulation};

/// The handles `HouseClass::Manual_Place @ 0x004FB840` installs. The House
/// factory remains the owner of the completed object; these are cursor
/// references, not a second ready-object registry. The type is independent of
/// the product pointer's lifetime (`DispatchPointerExpired 0x007258D0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildingPlacementTarget {
    type_id: String,
    product_id: Option<u64>,
    /// House+30 at `0x004FB8C4`: the issuing House.
    owner: InternedId,
}

impl BuildingPlacementTarget {
    /// A target restored from a saved view (`MouseClass::Load @ 0x005BDF70`).
    pub fn restored(type_id: String, product_id: Option<u64>, owner: InternedId) -> Self {
        Self {
            type_id,
            product_id,
            owner,
        }
    }

    pub fn type_id(&self) -> &str {
        &self.type_id
    }

    pub fn product_id(&self) -> Option<u64> {
        self.product_id
    }

    pub fn owner(&self) -> InternedId {
        self.owner
    }
}

/// The armed pointer: placement OR a Super. Arming one clears the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetingMode {
    /// A ready building waiting to be placed.
    BuildingPlacement(BuildingPlacementTarget),
    /// The selected Super's `[SuperWeaponTypes]` section.
    SuperWeapon(String),
}

impl TargetingMode {
    pub fn as_building_placement(&self) -> Option<&str> {
        match self {
            Self::BuildingPlacement(target) => Some(target.type_id()),
            Self::SuperWeapon(_) => None,
        }
    }

    pub fn as_super_weapon(&self) -> Option<&str> {
        match self {
            Self::SuperWeapon(name) => Some(name.as_str()),
            Self::BuildingPlacement(_) => None,
        }
    }
}

/// `BandBox_LeftUp 0x004ABBF5` saves the current placement independently of
/// its active cursor. A later `HousePlace 0x004FB35F` failure restores this
/// transaction rather than inferring the target from the failing event.
#[derive(Debug, Clone)]
struct SavedBuildingPlacement {
    target: BuildingPlacementTarget,
    preview: Option<BuildingPlacementPreview>,
}

/// Read-only current and deferred placement references.
pub struct BuildingPlacementInputView<'a> {
    pub current: Option<&'a BuildingPlacementTarget>,
    pub saved_retry: Option<&'a BuildingPlacementTarget>,
    pub current_preview_present: bool,
    pub saved_preview_present: bool,
}

/// One seat's armed pointer and its placement transaction.
#[derive(Debug, Clone, Default)]
pub struct SeatTargeting {
    mode: Option<TargetingMode>,
    /// The armed building's cursor preview. Each caller derives it from its
    /// own cursor; the windowed client draws it.
    preview: Option<BuildingPlacementPreview>,
    saved: Option<SavedBuildingPlacement>,
    /// How many placements a click handed to the simulation, and the last
    /// one's type (a client module's `PlacementEnded`).
    submits: (u32, Option<String>),
}

/// Which armed pointer takes an empty selection's tactical release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TacticalPointerMode<'a> {
    Ordinary,
    SuperWeapon(&'a str),
    RepairSell,
    /// Display `+0x11B2`, Ares' TogglePower.
    Power,
}

/// What [`SeatTargeting::cancel_pointer_mode`]'s rung consumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelRung {
    Placement,
    RepairSell,
    Power,
    SuperWeapon,
}

/// What a Super cameo press did (`SelectClass::Action 0x006AAE6D..0x006AAFB8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuperWeaponClick {
    None,
    Refused,
    /// The Super is selected for a target click. The caller clears the
    /// cursor-mode bytes (`0x006AAF46..0x006AAF9D`) and the selection.
    Target,
    /// The press fires the type at once ([`launch_command`] at (0,0)).
    Launch(InternedId),
}

impl SuperWeaponClick {
    /// `0x006AAEC0` plays GUIBuildSound before CanFire, even on refusal.
    pub fn gui_sound(self) -> bool {
        self != Self::None
    }
}

/// The building placement branch's decision (`BandBox_LeftUp
/// 0x004ABA16..0x004ABC67`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlacementClick {
    /// No current product (`0x004ABA16`): nothing happens.
    NoProduct,
    /// Proximity (+0x1180) or visibility (+0x1181) refused the cell: the
    /// client speaks CannotDeployHere (`0x004ABC76`) and stays armed.
    Refused {
        owner: InternedId,
        type_id: String,
        origin: (u16, u16),
    },
    /// The PLACE event, queued; the transaction moved to the saved retry copy.
    Placed {
        owner: InternedId,
        type_id: String,
        origin: (u16, u16),
        command: Command,
    },
}

impl SeatTargeting {
    /// A targeting owner holding `mode` (a saved view's restoration, or a
    /// test's arming).
    pub fn restored(mode: Option<TargetingMode>) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }

    pub fn mode(&self) -> Option<&TargetingMode> {
        self.mode.as_ref()
    }

    pub fn armed_building_type(&self) -> Option<&str> {
        self.mode
            .as_ref()
            .and_then(TargetingMode::as_building_placement)
    }

    pub fn armed_super_weapon_type(&self) -> Option<&str> {
        self.mode.as_ref().and_then(TargetingMode::as_super_weapon)
    }

    /// The current placement's issuer. `BandBox_LeftUp 0x004AB9B0` requires
    /// the current product, independently of current type/foundation.
    pub fn building_placement_issuer(&self) -> Option<InternedId> {
        let Some(TargetingMode::BuildingPlacement(target)) = &self.mode else {
            return None;
        };
        target.product_id.map(|_| target.owner)
    }

    pub fn preview(&self) -> Option<&BuildingPlacementPreview> {
        self.preview.as_ref()
    }

    pub fn set_preview(&mut self, preview: Option<BuildingPlacementPreview>) {
        self.preview = preview;
    }

    /// How many placements a click handed to the simulation, and the last
    /// one's type.
    pub fn building_placement_submits(&self) -> (u32, Option<&str>) {
        let (count, kind) = &self.submits;
        (*count, kind.as_deref())
    }

    /// The pending grid's foundation: `SetPendingFoundation @ 0x004A8D50`
    /// marks the saved transaction's cells at the click, and HousePlace
    /// (`0x004FB328`, `0x004FB48F`) and PointerExpired (`0x006DA58C`) unmark
    /// them as they drop it.
    pub fn pending_building_placement_preview(&self) -> Option<&BuildingPlacementPreview> {
        self.saved.as_ref().and_then(|saved| saved.preview.as_ref())
    }

    /// `HouseClass::Manual_Place 0x004FB852..0x004FB859` refuses every new
    /// entry while a building placement is pending. Returns whether the
    /// placement was entered; on entry the caller centres the view, clears the
    /// selection and the cursor-mode bytes (`0x004FB883..0x004FB8A2`).
    pub fn begin_building_placement(
        &mut self,
        type_id: &str,
        product_id: u64,
        owner: InternedId,
    ) -> bool {
        if self.armed_building_type().is_some() {
            return false;
        }
        self.mode = Some(TargetingMode::BuildingPlacement(BuildingPlacementTarget {
            type_id: type_id.to_owned(),
            product_id: Some(product_id),
            owner,
        }));
        self.preview = None;
        true
    }

    /// `Display::Cancel 0x004AAD30`'s building rung and `Select 0x006AADC9`'s
    /// own-factory prefix: both need the current product, not the type.
    pub fn cancel_building_placement(&mut self) -> bool {
        if self.building_placement_issuer().is_none() {
            return false;
        }
        self.clear_building_placement()
    }

    /// Explicit House placement/abandon tails clear the type and foundation
    /// even when pointer expiry has already cleared the current product.
    pub fn clear_building_placement(&mut self) -> bool {
        if self.armed_building_type().is_none() {
            return false;
        }
        self.mode = None;
        self.preview = None;
        true
    }

    /// `DispatchPointerExpired 0x007258D0` clears a matching current product
    /// without dropping its type or active foundation;
    /// `TacticalPointerExpired 0x006DA57D..0x006DA5A5` drops the whole saved
    /// transaction when its product matches.
    pub fn building_placement_pointer_expired(&mut self, stable_id: u64) {
        if let Some(TargetingMode::BuildingPlacement(target)) = &mut self.mode
            && target.product_id == Some(stable_id)
        {
            target.product_id = None;
        }
        if self
            .saved
            .as_ref()
            .is_some_and(|saved| saved.target.product_id == Some(stable_id))
        {
            self.saved = None;
        }
    }

    /// `BandBox_LeftUp 0x004ABBD7` clears the tab reference before
    /// `0x004ABBF5..0x004ABC5D` transfers the current placement to the one
    /// saved transaction and drops the active cursor, even if OutList is full.
    pub fn submit_building_placement(&mut self, sidebar: &mut SeatSidebar) {
        if let Some(TargetingMode::BuildingPlacement(target)) = &self.mode {
            sidebar.clear_ready_building(target.product_id);
        }
        match self.mode.take() {
            Some(TargetingMode::BuildingPlacement(target)) => {
                self.submits = (self.submits.0.wrapping_add(1), Some(target.type_id.clone()));
                self.saved = Some(SavedBuildingPlacement {
                    target,
                    preview: self.preview.take(),
                });
            }
            other => self.mode = other,
        }
    }

    /// `HousePlace 0x004FB395..0x004FB49A` restores the saved transaction,
    /// including an empty one left by an earlier success, and consumes it.
    fn retry_building_placement(&mut self) -> bool {
        self.clear_building_placement();
        let Some(saved) = self.saved.take() else {
            return false;
        };
        self.mode = Some(TargetingMode::BuildingPlacement(saved.target));
        self.preview = saved.preview;
        true
    }

    /// `HousePlace 0x004FB328..0x004FB33F` clears both current and saved
    /// placement after a successful Unlimbo and BuildingSlam.
    fn finish_building_placement(&mut self) {
        self.clear_building_placement();
        self.saved = None;
    }

    /// The placement receiver's ordered lifecycle facts for `house`, the
    /// seat's own. Returns true when a retry restored the placement, so the
    /// caller refreshes the preview from its cursor.
    pub fn apply_lifecycle_output(
        &mut self,
        output: &LifecycleOutput,
        house: Option<InternedId>,
    ) -> bool {
        match *output {
            LifecycleOutput::BuildingPlacementRetry { owner } if house == Some(owner) => {
                return self.retry_building_placement();
            }
            LifecycleOutput::BuildingPlacementSucceeded { owner } if house == Some(owner) => {
                self.finish_building_placement();
            }
            LifecycleOutput::BuildingProductionAbandoned { owner }
            | LifecycleOutput::ConstructionYardCaptured { owner }
                if house == Some(owner) =>
            {
                self.clear_building_placement();
            }
            LifecycleOutput::ObjectPointerExpired { stable_id } => {
                self.building_placement_pointer_expired(stable_id);
            }
            _ => {}
        }
        false
    }

    /// A new scenario discards references into the outgoing world.
    pub fn reset(&mut self) {
        self.mode = None;
        self.preview = None;
        self.saved = None;
    }

    /// A loaded view's pointer. The preview is derived from the cursor, and
    /// the BandBoxLeftUp retry copy (+1190..+1198) loads raw and is never
    /// swizzled by `MouseClass::Load 0x005BDF70`, so it is dropped.
    pub fn restore(&mut self, mode: Option<TargetingMode>) {
        self.mode = mode;
        self.preview = None;
        self.saved = None;
    }

    pub fn building_placement_view(&self) -> BuildingPlacementInputView<'_> {
        BuildingPlacementInputView {
            current: self.mode.as_ref().and_then(|mode| match mode {
                TargetingMode::BuildingPlacement(target) => Some(target),
                TargetingMode::SuperWeapon(_) => None,
            }),
            saved_retry: self.saved.as_ref().map(|saved| &saved.target),
            current_preview_present: self.preview.is_some(),
            saved_preview_present: self
                .saved
                .as_ref()
                .is_some_and(|saved| saved.preview.is_some()),
        }
    }

    /// Select `name` as the Super (`0x008809A0`): a press's target arm, or the
    /// Chrono Warp Launch case 3 selects.
    pub fn select_super_weapon(&mut self, name: String) {
        self.mode = Some(TargetingMode::SuperWeapon(name));
        self.preview = None;
    }

    /// Drop the selected Super (`Right 0x006AAE94`, Cancel's last rung,
    /// NPatch's selection-mode toggle). Building placement is kept.
    pub fn clear_super_weapon(&mut self) -> bool {
        if self.armed_super_weapon_type().is_none() {
            return false;
        }
        self.mode = None;
        self.preview = None;
        true
    }

    /// NPatch (NPExt item 89, #2940): turning Repair or Sell on, and the
    /// Recall, Center and AddTeam keys, also drop the bare Super pointer, so
    /// its reference ring does not stay attached. Stock keeps it.
    /// `npatch_fixes` is the match's `RuleSet::npatch_fixes`. Returns whether
    /// the pointer was dropped.
    pub fn npatch_drop_super_weapon(&mut self, npatch_fixes: bool) -> bool {
        npatch_fixes && self.clear_super_weapon()
    }

    /// `Recall731205`, `CenterCamera7313DE` and `AddTeam7314FD` each start by
    /// turning off every armed map mode on DisplayClass `0x87F7E8`:
    /// `SetTogglePowerMode(0) 0x4AC820` (`0x7311D3`, `0x7313AC`, `0x7314CB`),
    /// `SetWaypointMode(0,0) 0x4AC700` (its +0x11B3 byte is never armed in
    /// YR), `SetRepairMode(0) 0x4AC8C0` and `SetSellMode(0) 0x4AC660`, then
    /// `SetPlaceBeaconMode(0) 0x4AC960`; each setter refuses under a pending
    /// placement. NPatch then also drops the Super pointer
    /// ([`Self::npatch_drop_super_weapon`]). `TeamAssign 731060` clears no
    /// mode, and the PlanMgr's planning mode is a separate owner these setters
    /// do not cancel.
    pub fn team_key_clear_modes(&mut self, modes: &mut SeatOrderModes, npatch_fixes: bool) {
        let placement_armed = self.armed_building_type().is_some();
        modes.set_power_mode(false, placement_armed, 0);
        modes.disable_selection_modes(placement_armed);
        self.npatch_drop_super_weapon(npatch_fixes);
        modes.set_beacon_mode(BeaconModeRequest::Off, placement_armed, false);
    }

    /// `DisplayClass::DetermineAction @ 0x00692610` returns the selected
    /// object's action early. With no selection, the selected Super overrides
    /// Repair/Sell and Power (`0x00692B06..0x00692B24`). Those bytes are never
    /// on together (their setters clear each other), so their arms' order is
    /// moot. Cursor feedback and the release share this decision.
    pub fn tactical_pointer_mode(
        &self,
        modes: SeatOrderModes,
        selection_empty: bool,
    ) -> TacticalPointerMode<'_> {
        if !selection_empty {
            return TacticalPointerMode::Ordinary;
        }
        if let Some(section) = self.armed_super_weapon_type() {
            return TacticalPointerMode::SuperWeapon(section);
        }
        if modes.repair() || modes.sell() {
            return TacticalPointerMode::RepairSell;
        }
        if modes.power() {
            return TacticalPointerMode::Power;
        }
        TacticalPointerMode::Ordinary
    }

    /// `Display::Cancel 0x004AAD30` consumes one represented cursor rung:
    /// current placement product, Repair/Sell, Power (`0x004AADD0`), then the
    /// Super. The mode setters still refuse a retained placement TYPE after its
    /// product expires. The caller handles the beacon rung (`0x004AAE47`) and
    /// the final Unselect_All rung.
    pub fn cancel_pointer_mode(&mut self, modes: &mut SeatOrderModes) -> Option<CancelRung> {
        if self.cancel_building_placement() {
            return Some(CancelRung::Placement);
        }
        let placement_armed = self.armed_building_type().is_some();
        if modes.repair() || modes.sell() {
            modes.disable_selection_modes(placement_armed);
            return Some(CancelRung::RepairSell);
        }
        if modes.power() {
            modes.set_power_mode(false, placement_armed, 0);
            return Some(CancelRung::Power);
        }
        self.clear_super_weapon().then_some(CancelRung::SuperWeapon)
    }

    /// The Super clicks of `SelectClass::Action` (`0x006AAE6D..0x006AAFB8`)
    /// against the live Super `view` and its type's `Action=`. A right press
    /// clears only the selected Super (`0x006AAE94`). CanFire is owned by
    /// `sim::superweapon`; presentation charge flags are not admission. Ares'
    /// sidebar hook `10034E75` and Phobos' LaunchSuper also refuse a
    /// `SW.UseAITargeting` type whose constraints fail, and Ares' select hook
    /// `10034DA0` an AutoFire-only type. Ares' `10034F3F` sends SPECIAL_PLACE
    /// at once for UseAI, and a type with no action fires at (0,0)
    /// (`0x006AAF10`).
    pub fn press_super_weapon(
        &mut self,
        view: Option<&SuperWeaponView>,
        action: Option<&str>,
        right: bool,
    ) -> SuperWeaponClick {
        if right {
            self.clear_super_weapon();
            return SuperWeaponClick::None;
        }
        let Some(view) = view else {
            return SuperWeaponClick::None;
        };
        if !view.can_fire || !view.can_afford || view.constraints_blocked {
            return SuperWeaponClick::Refused;
        }
        if view.ares_refusal.is_some() {
            return SuperWeaponClick::Refused;
        }
        if fires_on_press(view.use_ai_targeting, action) {
            return SuperWeaponClick::Launch(view.type_id);
        }
        self.select_super_weapon(view.display_name.clone());
        SuperWeaponClick::Target
    }

    /// Whether the selected Super is the Chrono Warp ([`chrono_warp_selected`]).
    pub fn chrono_warp_selected(&self, rules: &RuleSet) -> bool {
        chrono_warp_selected(self.mode.as_ref(), rules)
    }

    /// The selection writes of `house`'s Supers this frame: Launch case 3
    /// selects the Chrono Warp (`0x006CC46E`), every other case clears the
    /// selection on its player's tail (`0x006CDE16`, `0x006CD04F`,
    /// `0x006CCD9A`, `0x006CCD1C`, `0x006CD50F` for both paradrops,
    /// `0x006CCE41`, `0x006CD6F8`, `0x006CDA53`, `0x006CD2CB`, `0x006CD7D3`),
    /// and the revoke/suspend pass clears it when the selected Super's hold
    /// changes or it is lost (`HouseClass @ 0x0050AF10`,
    /// `0x0050B181..0x0050B190`). Other houses' Supers leave it alone. The
    /// stock nuclear tail also runs without a silo.
    pub fn follow_super_weapon_events(
        &mut self,
        events: &[SimSoundEvent],
        sim: &Simulation,
        rules: &RuleSet,
        house: InternedId,
    ) {
        let ares = rules.ares_form();
        for event in events {
            let (SimSoundEvent::SuperWeaponLaunched { owner, sw_type, .. }
            | SimSoundEvent::NuclearLaunchFinished { owner, sw_type }
            | SimSoundEvent::SuperWeaponStatusChanged { owner, sw_type }) = event
            else {
                continue;
            };
            if *owner != house {
                continue;
            }
            let selected = self.armed_super_weapon_type();
            let selected_is_fired = selected
                .is_some_and(|name| name.eq_ignore_ascii_case(sim.interner().resolve(*sw_type)));
            // 6CDCC3 / 6CDE16 writes -1 for any selected Super. Ares can
            // resume this stock tail after its nuclear handler refuses
            // (100355FE).
            if matches!(event, SimSoundEvent::NuclearLaunchFinished { .. }) {
                if selected.is_some() {
                    self.mode = None;
                }
                continue;
            }
            if let SimSoundEvent::SuperWeaponStatusChanged { .. } = event {
                // An old cancel/hold can precede a new Begin in one slow-frame
                // batch. The saved current ticket wins over that transient
                // event; do not clear the newly selected destination.
                if sim
                    .paid_super_weapon_selection(*owner)
                    .is_some_and(|selection| selection.destination == *sw_type)
                {
                    continue;
                }
                if selected_is_fired {
                    self.mode = None;
                }
                continue;
            }
            if sim
                .next_paid_super_weapon_selection(rules, *owner, *sw_type)
                .is_some()
            {
                // Extension source selection is saved and may have been
                // cancelled later in this same command batch. Never revive
                // that old event.
                if let Some(selection) = sim
                    .paid_super_weapon_selection(*owner)
                    .filter(|selection| selection.source == *sw_type)
                    && selected_is_fired
                {
                    self.mode = Some(TargetingMode::SuperWeapon(
                        sim.interner().resolve(selection.destination).to_owned(),
                    ));
                }
                continue;
            }
            // When the Rules were read the Ares way (`RuleSet::ares_form`),
            // Ares (SWTypeExt::Launch 10033201) clears a redirected Nuke's,
            // Dominator's or Genetic Mutator's selection only when it is the
            // fired type.
            if ares
                && rules
                    .super_weapon(sim.interner().resolve(*sw_type))
                    .is_some_and(|sw| {
                        matches!(
                            sw.kind,
                            SuperWeaponKind::MultiMissile
                                | SuperWeaponKind::PsychicDominator
                                | SuperWeaponKind::GeneticConverter
                        )
                    })
            {
                if selected_is_fired {
                    self.mode = None;
                }
                continue;
            }
            match rules
                .super_weapon(sim.interner().resolve(*sw_type))
                .map(|sw| {
                    if ares {
                        sw.kind.ares_handler_kind()
                    } else {
                        sw.kind
                    }
                }) {
                Some(
                    SuperWeaponKind::GenericWarhead
                    | SuperWeaponKind::UnitDelivery
                    | SuperWeaponKind::HunterSeeker
                    | SuperWeaponKind::Protect
                    | SuperWeaponKind::Battery
                    | SuperWeaponKind::SonarPulse
                    | SuperWeaponKind::EMPulse
                    | SuperWeaponKind::Firestorm
                    | SuperWeaponKind::DropPod,
                ) if ares => {
                    // Ares new-type cleanup only clears the fired selection:
                    // an automatic launch must not disarm a different SW.
                    if selected_is_fired {
                        self.mode = None;
                    }
                }
                Some(SuperWeaponKind::ChronoSphere) => {
                    // SW_ChronoSphere::Activate (1006ED30) selects its own warp.
                    let warp = if ares {
                        rules
                            .super_weapon(sim.interner().resolve(*sw_type))
                            .and_then(|sphere| {
                                crate::sim::superweapon::ares_chrono_warp_for(rules, sphere)
                            })
                    } else {
                        chrono_warp_selection(rules)
                    };
                    self.mode = warp.map(|name| TargetingMode::SuperWeapon(name.to_string()));
                }
                Some(
                    SuperWeaponKind::IronCurtain
                    | SuperWeaponKind::LightningStorm
                    | SuperWeaponKind::ChronoWarp
                    | SuperWeaponKind::ParaDrop
                    | SuperWeaponKind::AmerParaDrop
                    | SuperWeaponKind::PsychicDominator
                    | SuperWeaponKind::SpyPlane
                    | SuperWeaponKind::GeneticConverter
                    | SuperWeaponKind::ForceShield
                    | SuperWeaponKind::PsychicReveal
                    // Firestorm 2.0 SuperClass::Place case 3 (0x60BE8D).
                    | SuperWeaponKind::IonCannon,
                ) if selected.is_some() => {
                    self.mode = None;
                }
                _ => {}
            }
        }
    }

    /// The cancellation a dropped paid-Super pointer submits: every cursor
    /// cancellation or reselection of a two-click paid power is a ticketed
    /// command, never a direct Simulation write. `owner` is the command House;
    /// `staged` its commands issued but not yet queued in `sim` (a headless
    /// seat's ledger; the windowed client queues at once and passes none).
    /// The windowed client reconciles after every input and every frame
    /// (`app::input::commands::reconcile_paid_super_weapon_cursor`).
    pub fn paid_cursor_cancellation(
        &self,
        sim: &Simulation,
        rules: &RuleSet,
        owner: InternedId,
        staged: &[Command],
    ) -> Option<Command> {
        let (selection, in_queue) =
            sim.projected_paid_super_weapon_selection_after(owner, rules, staged)?;
        let expected = if in_queue {
            selection.source
        } else {
            selection.destination
        };
        (!self
            .armed_super_weapon_type()
            .is_some_and(|name| name.eq_ignore_ascii_case(sim.interner().resolve(expected))))
        .then_some(Command::CancelPaidSuperWeapon { selection })
    }

    /// `BandBox_LeftUp`'s placement branch (`0x004ABA16..0x004ABC67`) for the
    /// clicked `cursor_cell`. `0x004ABA16..0x004ABA59` recomputes proximity
    /// (+0x1180) at the fresh origin rather than latching the last draw;
    /// `foundation_visible` answers +0x1181 at that origin (the windowed
    /// client's latch, `UpdateFoundationCenter 0x004A94DA`; a headless seat's
    /// own shroud at the click, [`foundation_visible`]). A refusal reaches
    /// `0x004ABC76` and keeps the placement armed; otherwise the PLACE event
    /// is returned and the transaction submitted ([`Self::submit_building_placement`]).
    /// `None` when no building is armed. Red terrain still emits PLACE;
    /// `HousePlace 0x004FB0E0`/Unlimbo refuses it and restores the saved
    /// product through the lifecycle facts.
    ///
    /// RESIDUAL (dormant, no retail type sets `PowersUpBuilding=`): LeftUp
    /// `0x004ABA64..0x004ABA9D` also sets proximity when the clicked Building
    /// takes this upgrade (`0x00452670`); this recompute leaves that out.
    pub fn click_placement(
        &mut self,
        sim: &Simulation,
        rules: &RuleSet,
        cursor_cell: (u16, u16),
        foundation_visible: impl FnOnce(InternedId, &str, (u16, u16)) -> bool,
        sidebar: &mut SeatSidebar,
    ) -> Option<PlacementClick> {
        let type_id = self.armed_building_type()?.to_owned();
        let Some(owner) = self.building_placement_issuer() else {
            return Some(PlacementClick::NoProduct);
        };
        let Some(object) = rules.object(&type_id) else {
            return Some(PlacementClick::NoProduct);
        };
        let origin = object.foundation.placement_origin_at_cursor(cursor_cell);
        let admitted = admits_placement(sim, rules, owner, object, origin)
            && foundation_visible(owner, &type_id, origin);
        let Some(type_interned) = sim.interner().get(&type_id).filter(|_| admitted) else {
            return Some(PlacementClick::Refused {
                owner,
                type_id,
                origin,
            });
        };
        self.submit_building_placement(sidebar);
        Some(PlacementClick::Placed {
            owner,
            type_id,
            origin,
            command: Command::PlaceReadyBuilding {
                type_id: type_interned,
                rx: origin.0,
                ry: origin.1,
            },
        })
    }
}

/// `BandBox_LeftUp`'s proximity test (+0x1180, `0x004ABA16..0x004ABAA4`):
/// whether `owner` may place `object` with its foundation's top left at
/// `origin` (`Display 0x004A8EB0`).
pub fn admits_placement(
    sim: &Simulation,
    rules: &RuleSet,
    owner: InternedId,
    object: &crate::rules::object_type::ObjectType,
    origin: (u16, u16),
) -> bool {
    sim.is_within_build_area(
        rules,
        sim.interner().resolve(owner),
        object,
        origin.0,
        origin.1,
    )
}

/// +0x1181 for `viewer` placing `owner`'s `type_id` at `origin`: the
/// foundation's declared rectangle unshrouded for the viewer (`0x004A9070`),
/// through the placement preview owner.
pub fn foundation_visible(
    sim: &Simulation,
    rules: &RuleSet,
    viewer: InternedId,
    owner: InternedId,
    type_id: &str,
    origin: (u16, u16),
) -> bool {
    crate::sim::production::placement_preview_for_owner_with_overlays(
        sim,
        rules,
        Some(viewer),
        sim.interner().resolve(owner),
        type_id,
        origin.0,
        origin.1,
        Some(rules.overlay_registry()),
    )
    .is_some_and(|preview| preview.foundation_visible)
}

/// Whether a Super cameo's left press fires the type at once instead of
/// selecting it for a target click: Ares' `SW.UseAITargeting` (`10034F3F`
/// sends SPECIAL_PLACE at once) or a type with no target `Action=`
/// (`0x006AAF10` fires at (0,0)).
pub fn fires_on_press(use_ai_targeting: bool, action: Option<&str>) -> bool {
    use_ai_targeting || !action.is_some_and(|action| !action.eq_ignore_ascii_case("none"))
}

/// [`fires_on_press`] for the `[SuperWeaponTypes]` section `section`.
pub fn super_weapon_fires_on_press(rules: &RuleSet, section: &str) -> bool {
    fires_on_press(
        rules.super_weapon_uses_ai_targeting(section),
        rules
            .super_weapon(section)
            .and_then(|super_weapon| super_weapon.action.as_deref()),
    )
}

/// The live view and `Action=` a Super press reads for `owner`'s `section`.
pub fn super_weapon_press_inputs(
    sim: &Simulation,
    rules: &RuleSet,
    owner: InternedId,
    section: &str,
) -> Option<(SuperWeaponView, Option<String>)> {
    let type_id = sim.interner().get(section)?;
    let view = crate::sim::superweapon::superweapon_views_for_owner(sim, rules, &owner)
        .into_iter()
        .find(|view| view.type_id == type_id)?;
    Some((view, rules.super_weapon(section)?.action.clone()))
}

/// The superweapon action a release hands `BandBox_LeftUp`'s SPECIAL_PLACE
/// (`0x004AC20C`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceAction<'a> {
    /// A stock action, by its ActionType name (`0x007E4C50`).
    Stock(&'a str),
    /// An Ares superweapon action, above `SuperWeaponDisallowed`, which only
    /// the radar's Ares superweapon answer hands over.
    Ares,
}

/// The type `BandBox_LeftUp`'s SPECIAL_PLACE names for `action`, with
/// `armed` the armed type (`0x004AC20C..0x004AC21A`): the first
/// `[SuperWeaponTypes]` entry whose `Action=` it is
/// ([`crate::sim::superweapon::first_super_type_with_action`]), or none, and
/// none queues no event (`0x004AC294`). Ares replaces that lookup (hook
/// `0x4AC20C`, `DisplayClass_LeftMouseButtonUp` 10034BF0): an Ares action
/// above `SuperWeaponDisallowed` (0x7E) names its current type, the armed one
/// (resuming at `0x4AC21C`); a stock action names the armed type when it is
/// that type's `Action=` (`+0xBC`); anything else names none (`0x4AC294`). It
/// is superweapon code, so it follows [`RuleSet::ares_form`].
pub fn special_place_type<'a>(
    rules: &'a RuleSet,
    armed: &'a str,
    action: PlaceAction<'_>,
) -> Option<&'a str> {
    match action {
        PlaceAction::Ares => Some(armed),
        PlaceAction::Stock(action) if rules.ares_form() => rules
            .super_weapon(armed)
            .is_some_and(|sw| sw.has_action(action))
            .then_some(armed),
        PlaceAction::Stock(action) => {
            crate::sim::superweapon::first_super_type_with_action(rules, action)
        }
    }
}

/// `SuperWeaponType::GetAction @ 0x006CEF80`'s pointer gate, shared by the
/// cursor and the release: a ForceShield (type 10) accepts only the picked
/// Building whose owner considers `viewer` allied (`0x004F9A50`, called with
/// the target House as ECX). The launch body and non-pointer producers do not
/// have this gate.
pub fn super_weapon_pointer_target_is_valid(
    sim: &Simulation,
    viewer: InternedId,
    kind: SuperWeaponKind,
    picked: Option<u64>,
) -> bool {
    if kind != SuperWeaponKind::ForceShield {
        return true;
    }
    picked
        .and_then(|id| sim.entities().get(id))
        .is_some_and(|target| {
            target.category() == crate::map::entities::EntityCategory::Structure
                && crate::map::houses::is_allied_with(
                    sim.house_alliances().as_map(),
                    sim.interner().resolve(target.owner()),
                    sim.interner().resolve(viewer),
                )
        })
}

/// The SPECIAL_PLACE `owner` queues for `sw_type_id` at `cell`. A paid
/// two-click power's source and final clicks are explicit extension commands;
/// stock commands and native payloads are unchanged. A source click takes a
/// sequence past every Begin of `owner`'s still queued, including `staged`:
/// its commands issued but not yet queued in `sim` (a headless seat's ledger
/// and batch so far; the windowed client queues at once and passes none), so
/// a re-armed source click is never the stale twin of a cancelled one.
pub fn launch_command(
    sim: &Simulation,
    rules: &RuleSet,
    owner: InternedId,
    sw_type_id: InternedId,
    cell: (u16, u16),
    staged: &[Command],
) -> Option<Command> {
    let ticket = sim
        .paid_super_weapon_selection(owner)
        .filter(|ticket| ticket.destination == sw_type_id);
    let command = if let Some(selection) = ticket {
        Command::CompletePaidSuperWeapon {
            selection,
            target_rx: cell.0,
            target_ry: cell.1,
        }
    } else if let Some(mut selection) =
        sim.next_paid_super_weapon_selection(rules, owner, sw_type_id)
    {
        if let Some(queued) =
            sim.pending_paid_super_weapon_sequence(owner, sw_type_id, rules, staged)
        {
            let next = queued.checked_add(1)?;
            selection.sequence = selection.sequence.max(next);
        }
        Command::BeginPaidSuperWeapon {
            selection,
            target_rx: cell.0,
            target_ry: cell.1,
        }
    } else {
        Command::LaunchSuperWeapon {
            sw_type_id,
            target_rx: cell.0,
            target_ry: cell.1,
        }
    };
    Some(command)
}

/// `BandBox_LeftUp`'s SPECIAL_PLACE (`0x004AC20C`) for `action` with `armed`
/// the selected Super, at the clicked `cell`: the type the action names, then
/// its launch command for `owner`. `None` queues nothing.
pub fn special_place_command(
    sim: &Simulation,
    rules: &RuleSet,
    owner: InternedId,
    armed: &str,
    action: PlaceAction<'_>,
    cell: (u16, u16),
    staged: &[Command],
) -> Option<(String, Command)> {
    let section = special_place_type(rules, armed, action)?;
    let sw_type_id = sim.interner().get(section)?;
    let command = launch_command(sim, rules, owner, sw_type_id, cell, staged)?;
    Some((section.to_owned(), command))
}

/// The `[SuperWeaponTypes]` entry Launch case 3 selects for the player's next
/// click (`0x006CC46E`, the literal index 4: retail ChronoWarpSpecial).
fn chrono_warp_selection(rules: &RuleSet) -> Option<&str> {
    rules
        .super_weapon_order
        .get(crate::sim::superweapon::CHRONO_WARP_SELECTION_INDEX)
        .map(String::as_str)
}

/// Whether the selection is the Chrono Warp (`0x008809A0 == 4`). The Ares
/// hook 6CBCDE (10035870), when the Rules were read the Ares way
/// (`RuleSet::ares_form`), asks instead whether the selected type's `Type=`
/// is ChronoWarp.
pub fn chrono_warp_selected(targeting: Option<&TargetingMode>, rules: &RuleSet) -> bool {
    let selected = targeting.and_then(TargetingMode::as_super_weapon);
    if rules.ares_form() {
        selected.is_some_and(|name| {
            rules
                .super_weapon(name)
                .is_some_and(|sw| sw.kind == SuperWeaponKind::ChronoWarp)
        })
    } else {
        selected.is_some_and(|name| {
            chrono_warp_selection(rules).is_some_and(|warp| warp.eq_ignore_ascii_case(name))
                || rules.super_weapon(name).is_some_and(|warp| {
                    warp.kind == SuperWeaponKind::ChronoWarp
                        && crate::sim::superweapon::paid_pair_source(rules, warp).is_some()
                })
        })
    }
}

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    use super::fires_on_press;

    /// A Super cameo's press fires a type with no target `Action=` (none
    /// named, or `none`) or with Ares' `SW.UseAITargeting`; a type with a
    /// target action is selected for its click (`0x006AAF10`).
    #[test]
    fn a_press_fires_only_a_type_with_no_target_action() {
        assert!(!fires_on_press(false, Some("Nuke")));
        assert!(fires_on_press(false, None));
        assert!(fires_on_press(false, Some("None")));
        assert!(fires_on_press(true, Some("Nuke")));
    }
}
