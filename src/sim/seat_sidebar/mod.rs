//! Seat-facing sidebar state and decisions (RFC 0002 E10, phase 5).
//!
//! Moved from `app/sidebar_projection.rs`, `ui/sidebar/cameo_order.rs` and
//! `app/input/sidebar_eva.rs`. One owner per player: the windowed client holds
//! the local player's in its projection, and an API seat holds its own in
//! `SeatBook::sidebar`.
//!
//! Native addresses: `SelectClass::Action @ 0x006AAD00` (cameo clicks),
//! `SidebarClass::AddCameo @ 0x006A63E0` / `StripClass::InsertEntry @
//! 0x006A8710` (membership/order), `StripClass::Recalculate @ 0x006AA600`,
//! `StripClass::AI @ 0x006A8DC6`, `StripClass::Draw @ 0x006A9540`,
//! `SidebarClass::Scroll @ 0x006A6A00`, `StripClass::HasEntries @ 0x006ABAC0`,
//! `SidebarClass::LinkFactory @ 0x006A6140`, PRODUCE event 14
//! (`HouseClass::Begin_Production @ 0x004FA350`), SUSPEND 15
//! (`HouseClass::Suspend_Production @ 0x004FA910`) and ABANDON 16 /
//! ABANDON_ALL 46 (`HouseClass::Abandon_Production @ 0x004FAA10`).
//!
//! This module is the only owner of the per-player sidebar: tab, scroll,
//! retained cameo order, request words, Factory links, prediction gates and
//! ready buildings. It is interface state, never the shared simulation's and
//! never part of the state hash; the commands a cameo click produces are.
//!
//! ## Dependency rules
//! - Part of sim/; no window, GPU or audio.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::assets::csf_file::CsfFile;
use crate::map::entities::EntityCategory;
use crate::rules::object_type::ObjectCategory;
use crate::rules::ruleset::RuleSet;
use crate::sim::intern::InternedId;
use crate::sim::command::{Command, ProductionEvent};
use crate::sim::production::{FactoryView, ProductionCategory, ProductionFactoryVisit};
use crate::sim::world::{LifecycleOutput, Simulation};

pub mod cameo_order;
pub mod click;

pub use click::{
    CameoClick, CameoOrder, CameoPress, EVA_BUILDING, EVA_CANCELED, EVA_CANNOT_DEPLOY_HERE,
    EVA_NEW_CONSTRUCTION_OPTIONS, EVA_ON_HOLD, EVA_SELECT_TARGET, EVA_TRAINING,
    EVA_UNABLE_TO_COMPLY, cameo_click_with_queue,
};
pub use cameo_order::{
    Cameo, CameoId, CameoKey, CameoReconcile, CameoRequestState, CameoStrips, CameoTransitions,
    STRIP_RECORDS, StripColumns, pending_production_affordability,
    pending_production_prediction_rate, pending_production_smoothed_stage, strip_rejects_entry,
};

/// Read-only drawing inputs from one retained cameo's Factory link and pending
/// request/clock. The same Factory can appear on multiple cameos after a rearm;
/// queue badges still use the separate House/type count.
#[derive(Debug, Clone, Copy)]
pub struct CameoFactoryStatus {
    pub type_id: InternedId,
    pub progress: u16,
    pub is_ready: bool,
    pub is_building: bool,
    pub is_on_hold: bool,
}

/// One retained object cameo's live inputs to `StripClass::Draw @ 0x006A9540`.
#[derive(Debug, Clone, Copy)]
pub struct ObjectCameoDrawInputs {
    /// A live Factory link, which clears the unavailable overlay (Draw6A98D3).
    pub linked: bool,
    /// The retained strip's request word for this entry.
    pub request: Option<CameoRequestState>,
    /// Draw's own `FindFactory(1, 1, 1)`, `CanBuild(type, 0, 0)` and
    /// `CheckBuildLimit` answers.
    pub draw: crate::sim::production::CameoDrawState,
    /// Draw6A978C: another BuildingType entry of this strip is pending or
    /// producing.
    pub strip_blocks: bool,
    /// The linked Factory's or pending request's stage, Ready and Hold.
    pub status: Option<CameoFactoryStatus>,
    /// The armed building placement names this type.
    pub armed: bool,
    /// The House's primary Factory for this type's kind holds this type,
    /// finished or not (`0x006A9CB0..0x006A9CC3`).
    pub primary_holds_type: bool,
}

/// The drawn fields of one object cameo.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ObjectCameoState {
    pub enabled: bool,
    pub at_build_limit: bool,
    pub progress: f32,
    pub is_ready: bool,
    pub is_building_this_type: bool,
    pub is_held_this_type: bool,
    pub is_on_hold: bool,
    pub is_armed: bool,
}

/// The one rule for a retained object cameo's drawn state: the unavailable
/// overlay, the build-limit gate a press reads, the clock, Ready, Hold and the
/// armed placement. Executed controls: tools/sidebar_oracle/draw_availability.json
/// and factory_sale_sidebar.json.
pub fn draw_object_cameo(inputs: &ObjectCameoDrawInputs) -> ObjectCameoState {
    let status = inputs.status.as_ref();
    ObjectCameoState {
        enabled: inputs.linked
            || inputs.request == Some(CameoRequestState::Started)
            || (inputs.request.is_none() && inputs.draw.enabled && !inputs.strip_blocks),
        at_build_limit: inputs.draw.at_build_limit,
        progress: status
            .map_or(0.0, |status| {
                f32::from(status.progress) / f32::from(crate::sim::production::PRODUCTION_STEPS)
            })
            .clamp(0.0, 1.0),
        is_ready: status.is_some_and(|status| status.is_ready),
        is_building_this_type: status.is_some_and(|status| status.is_building),
        is_held_this_type: inputs.primary_holds_type,
        is_on_hold: status.is_some_and(|status| status.is_on_hold),
        is_armed: status.is_some_and(|status| status.is_ready) && inputs.armed,
    }
}

/// Whether `owner`'s sidebar facts belong to a sidebar this session runs:
/// the local command house offline (the windowed player, or an offline API
/// seat's session house), and every human house in a lockstep match (each
/// seat's own client). Checks membership without allocating.
pub fn sidebar_fact_house(
    session: &crate::sim::scenario_session::ScenarioSession,
    houses: &crate::sim::houses::Houses,
    owner: InternedId,
) -> bool {
    if session.execution_topology().is_lockstep() {
        return houses.get(&owner).is_some_and(|state| state.is_human());
    }
    crate::sim::world::control_projection(session, houses).local_command_house() == Some(owner)
}

/// One changed `CreditsClass::AI` step: the `animating(+0xA)` latch plus the
/// `counting_up(+0x9)` direction that `CreditsClass::Draw @ 0x004A2370` reads
/// to pick `CreditTicks[0]` (up) or `[1]` (down).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreditTick {
    pub counting_up: bool,
}

/// for the local player whether or not a sidebar is drawn: the view
/// ([`SidebarProjectionState`]) and its drawing only read it, so hiding,
/// replacing or failing to draw the sidebar never changes it. The production
/// queue's PLACE publication follows its strips
/// ([`SeatSidebar::production_factory_visits`]).
#[derive(Debug, Default, Clone)]
pub struct SeatSidebar {
    /// The strip the player is looking at (`ActiveTab +0x539C`). Interface
    /// state, never the simulation's.
    active_tab: SidebarTab,
    /// The cameo a left press armed (building placement or superweapon
    /// targeting). The client keeps its own richer aiming state; an API seat
    /// keeps it here for the phase 6 spatial click and the observation.
    armed: Option<CameoId>,
    displayed_credits: HashMap<String, i32>,
    /// Retained native strip order, keyed to the local house. `None` is the
    /// scenario-init window (`[0xA8E7AC] != 0`), where insertions are silent.
    cameos: Option<(InternedId, CameoStrips)>,
    /// The layout's cameo columns, which every strip counts its rows in.
    cameo_columns: cameo_order::StripColumns,
    /// A saved strip replacement must bind its buttons before its first
    /// refreshed view. Cleared by that reconciliation or a fresh seed/reset.
    pending_tab_initialization: bool,
    /// Pending local House4F92E2 handoff. Rendering refreshes comparison and
    /// drawing inputs every frame, but does not manufacture a House +1FC pass.
    pending_cameo_recheck: Option<InternedId>,
    /// Ordered AddCameo attempts captured by the House pass, rather than
    /// recomputed from later-frame readiness or retention. Cleared on the
    /// membership pass, seed/reset and save restoration.
    pending_cameo_additions: Vec<InternedId>,
    /// Foreign Factory references belonging to retained strip entries. The
    /// simulation registry owns Factory lifetime/state; only original local
    /// Begin/House abandonment facts and validated save restoration write these
    /// foreign handles.
    factory_links: HashMap<InternedId, CameoFactoryLink>,
    /// House5005B0/500700/5007A0 gate repeated local prediction, independently
    /// of each entry's retained request. Begin clears this before FindFactory,
    /// including refusal. These are presentation gates, never Factory state.
    prediction_categories: HashSet<ProductionCategory>,
    /// Local734250/734270 history, read by7342A0/B0 for tab commands.
    /// These references are independent of Factory completion and the one
    /// current/saved placement transaction. They are not serialized.
    ready_buildings: [Option<u64>; 2],
    /// Phobos `ScenarioExt::SWSidebar_Enable` off: the superweapon column is
    /// collapsed (it starts expanded). Saved and restored with the strips,
    /// in the local presentation envelope rather than the simulation hash.
    #[cfg(feature = "phobos")]
    sw_sidebar_collapsed: bool,
}

/// The object types whose build options and drawn states a frame captures
/// for the sidebar, sorted: the cameos the strips hold and those about to be
/// added ([`SeatSidebar::asked_types`]). The original asks no
/// other: `StripClass::Recalculate @ 0x006AA600` and `StripClass::Draw @
/// 0x006A9540` walk the strip's entries, and AddCameo asks its candidate.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SidebarTypes(Arc<[InternedId]>);

impl SidebarTypes {
    pub fn of(types: impl IntoIterator<Item = InternedId>) -> Self {
        let mut types: Vec<_> = types.into_iter().collect();
        types.sort_unstable();
        types.dedup();
        Self(types.into())
    }

    /// Every type a rules list builds, for a test frame that has no sidebar
    /// to ask for its own.
    #[cfg(any(test, feature = "test-support"))]
    pub fn every_rules_type(sim: &Simulation, rules: &RuleSet) -> Self {
        Self::of(
            [
                &rules.building_ids,
                &rules.infantry_ids,
                &rules.vehicle_ids,
                &rules.aircraft_ids,
            ]
            .into_iter()
            .flatten()
            .filter_map(|id| sim.interner().get(id)),
        )
    }

    pub fn iter(&self) -> impl Iterator<Item = InternedId> + '_ {
        self.0.iter().copied()
    }

    /// Whether every type of `other` is one of these.
    pub fn covers(&self, other: &Self) -> bool {
        other.0.iter().all(|id| self.0.binary_search(id).is_ok())
    }

    /// These types and `other`'s.
    pub fn union(&self, other: &Self) -> Self {
        Self::of(self.iter().chain(other.iter()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CameoFactoryLink {
    pub owner: InternedId,
    pub category: ProductionCategory,
    pub construction_order: u64,
}

/// The sidebar owner prepares a complete replacement before the load
/// transaction commits. Keep its validated state opaque to persistence.
pub struct PreparedSidebarOrder {
    owner: InternedId,
    strips: CameoStrips,
    factory_links: HashMap<InternedId, CameoFactoryLink>,
    prediction_categories: HashSet<ProductionCategory>,
    active_tab: SidebarTab,
    #[cfg(feature = "phobos")]
    pub sw_sidebar_expanded: bool,
}

/// The tab a loaded game opens on: Mouse Load 5BDF70 restores the saved
/// ActiveTab (+0x539C), and Load_Game_From_File's Sidebar Init 6A5310 shows it
/// again through ToggleSidebar 6A7D70; nothing after the load resets it. A
/// save without strips opens Init_Clear 6A5030's first tab.
pub fn loaded_active_tab(order: Option<&PreparedSidebarOrder>) -> SidebarTab {
    order.map_or_else(SidebarTab::default_active_tab, |order| order.active_tab)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidebarTab {
    #[default]
    Building,
    Defense,
    Infantry,
    Vehicle,
}

impl SidebarTab {
    /// TypeToTab 6ABC60 / GetObjectTabIdx 6ABCD0: buildings 0, or 1 with a
    /// combat BuildCat (production_tech's Defense), infantry 2, units and
    /// aircraft 3. Super weapons take strip 1 in `CameoStrips`.
    pub fn for_category(category: ProductionCategory) -> Self {
        match category {
            ProductionCategory::Building => Self::Building,
            ProductionCategory::Defense => Self::Defense,
            ProductionCategory::Infantry => Self::Infantry,
            ProductionCategory::Vehicle
            | ProductionCategory::Aircraft
            | ProductionCategory::Ship => Self::Vehicle,
        }
    }

    pub fn all() -> [Self; 4] {
        [Self::Building, Self::Defense, Self::Infantry, Self::Vehicle]
    }

    pub fn category(self) -> ProductionCategory {
        match self {
            Self::Building => ProductionCategory::Building,
            Self::Defense => ProductionCategory::Defense,
            Self::Infantry => ProductionCategory::Infantry,
            Self::Vehicle => ProductionCategory::Vehicle,
        }
    }

    pub fn default_active_tab() -> Self {
        default_active_tab()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Building => "Build",
            Self::Defense => "Def",
            Self::Infantry => "Inf",
            Self::Vehicle => "Veh",
        }
    }

    /// Index into tab00..tab03 SHP array.
    pub fn tab_index(self) -> usize {
        match self {
            Self::Building => 0,
            Self::Defense => 1,
            Self::Infantry => 2,
            Self::Vehicle => 3,
        }
    }
}
/// VERA options a cameo press reads. The windowed client supplies its
/// Options profile; an API seat uses the native defaults.
#[derive(Debug, Clone, Copy)]
pub struct CameoClickOptions {
    /// `[General] BuildingProductionQueue=`: a busy structure strip accepts
    /// a queued building instead of refusing.
    pub building_production_queue: bool,
    /// VERA `[VERA] ShiftQueue=`: Shift expands a press and Shift+right
    /// cancels a running build.
    pub shift_queue: bool,
    pub shift_queue_count: u32,
    /// Ares plays in the game (`RuleSet::ares`).
    pub ares: bool,
    /// Shift was held at a left press (the right press carries its own).
    pub shift: bool,
    /// VERA Alt+left: queue the copies ahead of the category's waiting builds.
    pub front: bool,
}

impl Default for CameoClickOptions {
    fn default() -> Self {
        Self {
            building_production_queue: false,
            shift_queue: false,
            shift_queue_count: 1,
            ares: false,
            shift: false,
            front: false,
        }
    }
}

/// A ready building a left press armed (`Select6AB2BD..6AB3FC`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildingPlacementArm {
    pub type_id: InternedId,
    pub held: u64,
    pub builder: u64,
}

/// What one press did: the native decision, the commands the windowed client
/// would have queued, and the placement it armed. The commands are the
/// client's native records (PRODUCE/SUSPEND/ABANDON/PLACE event payloads), so
/// the API and the windowed client send byte-identical commands.
#[derive(Debug, Clone)]
pub struct CameoClickOutcome {
    pub click: CameoClick,
    pub commands: Vec<Command>,
    pub place_building: Option<BuildingPlacementArm>,
    /// A ready building had no factory to place it from: the click queues
    /// ABANDON and speaks EVA_UnableToComply (`0x006AB3A9`).
    pub place_refused: bool,
}

/// Why a press could not be resolved to a cameo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CameoPressRefusal {
    NoCameo,
    UnknownType,
}

/// The client's encoded form of a semantic production or placement command:
/// PRODUCE/SUSPEND/ABANDON records for the owner, or the ready-building PLACE
/// record. `None` when the type does not resolve. This is the one builder the
/// cameo policy and the raw order table share (RFC 0002 E10).
pub fn encoded_production_command(
    sim: &Simulation,
    rules: &RuleSet,
    owner: InternedId,
    command: &Command,
) -> Option<Command> {
    let record = match command {
        Command::QueueProduction { type_id } => sim.encode_production_record(
            owner,
            ProductionEvent::Produce,
            *type_id,
            rules,
        )?,
        Command::SuspendProduction { category } => {
            // SUSPEND carries the category's type, as native Event15 does.
            let type_id = sim
                .production()
                .factories()
                .view(owner, *category)
                .and_then(|factory| factory.object)
                .map(|object| object.type_id)?;
            sim.encode_production_record(owner, ProductionEvent::Suspend, type_id, rules)?
        }
        Command::CancelProductionByType { type_id, all } => sim.encode_production_record(
            owner,
            if *all {
                ProductionEvent::AbandonAll
            } else {
                ProductionEvent::Abandon
            },
            *type_id,
            rules,
        )?,
        Command::PlaceReadyBuilding { type_id, rx, ry } => {
            sim.encode_place_building_record(owner, *type_id, (*rx, *ry), rules)?
        }
        _ => return Some(command.clone()),
    };
    Some(Command::SynchronizedRecord { record })
}

/// Rows of cameos the stock 1024 by 768 layout shows, for a headless seat's
/// scroll capacity. The windowed client passes its own frame's count.
/// Pinned against `ui::sidebar::compute_layout_with_spec` by a client test.
pub const DEFAULT_VISIBLE_ROWS: usize = 10;
/// Cameos in a stock strip row (`GetVisibleSlotCount 0x006AC430`).
pub const DEFAULT_CAMEO_COLUMNS: usize = 2;

fn push_produce(
    commands: &mut Vec<Command>,
    sim: &Simulation,
    rules: &RuleSet,
    owner: InternedId,
    type_id: InternedId,
    count: u32,
) {
    for _ in 0..count.max(1) {
        if let Some(command) =
            encoded_production_command(sim, rules, owner, &Command::QueueProduction { type_id })
        {
            commands.push(command);
        }
    }
}

fn push_cancel(
    commands: &mut Vec<Command>,
    sim: &Simulation,
    rules: &RuleSet,
    owner: InternedId,
    type_id: InternedId,
    all: bool,
) {
    if let Some(command) = encoded_production_command(
        sim,
        rules,
        owner,
        &Command::CancelProductionByType { type_id, all },
    ) {
        commands.push(command);
    }
}

/// The factory a ready cameo's click places `held` from: the product's
/// `ObjectClass::FindFactory(0, 0)` (`0x005F5C20`, called at `0x006AB31A`),
/// or with Ares `HouseExt::FindFactory(owner, type, 0, 1, 0, 1)`
/// (Ares.dll `10025170`, hook `0x006AB312`). `None` where Ares ends the click
/// because only factories without power fit (`0x006AB95A`).
pub fn ready_cameo_factory(
    sim: &Simulation,
    rules: &RuleSet,
    held: u64,
) -> Option<Option<u64>> {
    use crate::sim::production::AresObjectFactory;
    if !rules.ares_form() {
        return Some(sim.object_find_factory(rules, held, false, false));
    }
    match crate::sim::production::ares_object_factory(sim, rules, held) {
        AresObjectFactory::Unpowered => None,
        AresObjectFactory::Missing => Some(None),
        AresObjectFactory::Found(id) => Some(Some(id)),
    }
}

/// One cameo as an observation reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct ObservedCameo {
    pub id: CameoId,
    pub type_name: String,
    pub enabled: bool,
    pub at_build_limit: bool,
    pub progress: f32,
    pub queued_count: u32,
    pub building: bool,
    pub held: bool,
    pub ready: bool,
    pub armed: bool,
}

/// The sidebar's observed panel: the active tab, each strip's scroll, and
/// every cameo in the game's order.
#[derive(Debug, Clone, PartialEq)]
pub struct SidebarObservation {
    pub active_tab: SidebarTab,
    pub scroll_rows: [usize; 4],
    pub max_scroll_rows: [usize; 4],
    pub strips: [Vec<ObservedCameo>; 4],
}

impl SeatSidebar {
    /// Read the seat's sidebar as section 12's panel: the retained cameo
    /// order and every cameo's live state, with no drawing information.
    pub fn observe(
        &self,
        sim: &Simulation,
        rules: &RuleSet,
        owner: InternedId,
        visible_rows: usize,
    ) -> Option<SidebarObservation> {
        let (house, strips) = self.cameos.as_ref()?;
        if *house != owner {
            return None;
        }
        let owner_name = sim.interner().resolve(owner);
        let queue = crate::sim::production::queue_view_for_owner(sim, rules, &owner_name);
        let draw: Vec<(InternedId, ObjectCameoState)> = self.object_cameo_states(
            sim,
            rules,
            owner,
            self.armed.and_then(|id| match id {
                CameoId::Object(type_id) => Some(type_id),
                CameoId::SuperWeapon(_) => None,
            }),
            |type_id| {
                sim.interner()
                    .try_resolve(type_id)
                    .and_then(|name| rules.object(name))
                    .map_or(
                        crate::sim::production::CameoDrawState {
                            enabled: false,
                            at_build_limit: false,
                        },
                        |object| crate::sim::production::cameo_draw_state(sim, rules, owner, object),
                    )
            },
        );
        let supers = crate::sim::superweapon::superweapon_views_for_owner(
            sim,
            rules,
            &sim.interner().get(&owner_name).unwrap_or_default(),
        );
        let columns = crate::sim::seat_sidebar::DEFAULT_CAMEO_COLUMNS.max(1);
        let mut out_strips: [Vec<ObservedCameo>; 4] = std::array::from_fn(|_| Vec::new());
        let mut max_scroll_rows = [0usize; 4];
        for tab in SidebarTab::all() {
            let index = tab.tab_index();
            let entries = strips.items(tab);
            max_scroll_rows[index] = entries.len().div_ceil(columns).saturating_sub(visible_rows);
            out_strips[index] = entries
                .iter()
                .map(|entry| match entry.id {
                    CameoId::Object(type_id) => {
                        let state = draw
                            .iter()
                            .find(|(id, _)| *id == type_id)
                            .map(|(_, state)| *state);
                        let queued_count = queue
                            .iter()
                            .filter(|item| item.type_id == type_id)
                            .count() as u32;
                        ObservedCameo {
                            id: entry.id,
                            type_name: sim.interner().try_resolve(type_id).unwrap_or_default().to_owned(),
                            enabled: state.is_some_and(|state| state.enabled),
                            at_build_limit: state.is_some_and(|state| state.at_build_limit),
                            progress: state.map_or(0.0, |state| state.progress),
                            queued_count,
                            building: state.is_some_and(|state| state.is_building_this_type),
                            held: state.is_some_and(|state| state.is_held_this_type),
                            ready: state.is_some_and(|state| state.is_ready),
                            armed: state.is_some_and(|state| state.is_armed),
                        }
                    }
                    CameoId::SuperWeapon(type_id) => {
                        let sw = supers.iter().find(|sw| sw.type_id == type_id);
                        ObservedCameo {
                            id: entry.id,
                            type_name: sim.interner().try_resolve(type_id).unwrap_or_default().to_owned(),
                            enabled: sw.is_some_and(|sw| sw.sidebar_enabled()),
                            at_build_limit: false,
                            progress: sw.map_or(0.0, |sw| sw.progress),
                            queued_count: 0,
                            building: sw.is_some_and(|sw| !sw.is_ready && sw.is_online && sw.progress > 0.0),
                            held: sw.is_some_and(|sw| !sw.is_online),
                            ready: sw.is_some_and(|sw| sw.is_ready),
                            armed: self.armed == Some(entry.id),
                        }
                    }
                })
                .collect();
        }
        Some(SidebarObservation {
            active_tab: self.active_tab,
            scroll_rows: std::array::from_fn(|index| {
                strips.scroll_row(SidebarTab::all()[index])
            }),
            max_scroll_rows,
            strips: out_strips,
        })
    }
}

fn default_active_tab() -> SidebarTab {
    SidebarTab::Building
}

impl SeatSidebar {
    /// The retained strip order and its Factory links, for a view's basis.
    pub fn retained_strips(&self) -> Option<(InternedId, CameoStrips)> {
        self.cameos.clone()
    }

    pub fn retained_factory_links(&self) -> HashMap<InternedId, CameoFactoryLink> {
        self.factory_links.clone()
    }

    /// Whether a view built from `cameos` and `factory_links` still stands:
    /// the retained strip order and links have not changed.
    pub fn view_holds(
        &self,
        cameos: &Option<(InternedId, CameoStrips)>,
        factory_links: &HashMap<InternedId, CameoFactoryLink>,
    ) -> bool {
        self.cameos == *cameos && self.factory_links == *factory_links
    }

    /// Read-only and mutable retained strip access for a view's basis and
    /// the recorded client fixtures.
    pub fn cameos(&self) -> Option<&(InternedId, CameoStrips)> {
        self.cameos.as_ref()
    }

    pub fn cameo_strips_mut(&mut self) -> Option<&mut CameoStrips> {
        self.cameos.as_mut().map(|(_, strips)| strips)
    }

    pub fn prediction_categories(&self) -> &HashSet<ProductionCategory> {
        &self.prediction_categories
    }

    pub fn factory_links(&self) -> &HashMap<InternedId, CameoFactoryLink> {
        &self.factory_links
    }

    pub fn displayed_credits(&self) -> &HashMap<String, i32> {
        &self.displayed_credits
    }

    /// Strip/projection fixtures supply their admitted identities; real
    /// Building admission is exercised through production.
    #[cfg(any(test, feature = "test-support"))]
    pub fn reconcile_fixture(
        &mut self,
        owner: InternedId,
        candidates: &[Cameo],
        rows: usize,
        ares: bool,
    ) -> CameoReconcile {
        let additions: Vec<_> = candidates
            .iter()
            .filter_map(|item| match item.id {
                CameoId::Object(id) if item.available => Some(id),
                _ => None,
            })
            .collect();
        for &type_id in &additions {
            self.apply_lifecycle_output(
                &LifecycleOutput::SidebarConstructionOption { owner, type_id },
                Some(owner),
                ares,
            );
        }
        self.reconcile_cameos(owner, candidates, rows, &additions, ares)
    }

    pub fn scroll_row(&self, tab: SidebarTab) -> usize {
        self.cameos
            .as_ref()
            .map_or(0, |(_, strips)| strips.scroll_row(tab))
    }

    pub fn active_tab(&self) -> SidebarTab {
        self.active_tab
    }

    pub fn set_active_tab(&mut self, tab: SidebarTab) {
        self.active_tab = tab;
    }

    pub fn armed(&self) -> Option<CameoId> {
        self.armed
    }

    pub fn clear_armed(&mut self) {
        self.armed = None;
    }

    /// One cameo press, the game's own `SelectClass::Action @ 0x006AAD00`,
    /// against this seat's retained strip. Returns the native decision, the
    /// commands the windowed client's dispatch would have queued, and the
    /// placement the press armed. The commands are the client's encoded
    /// records, so the raw order table and the API send the same bytes.
    pub fn press_cameo(
        &mut self,
        sim: &Simulation,
        rules: &RuleSet,
        owner: InternedId,
        tab: SidebarTab,
        index: usize,
        press: CameoPress,
        options: CameoClickOptions,
    ) -> Result<CameoClickOutcome, CameoPressRefusal> {
        let id = self
            .cameos
            .as_ref()
            .filter(|(house, _)| *house == owner)
            .and_then(|(_, strips)| strips.items(tab).get(index).map(|cameo| cameo.id))
            .ok_or(CameoPressRefusal::NoCameo)?;
        self.press_cameo_id(sim, rules, owner, id, press, options)
    }

    /// [`Self::press_cameo`] by retained cameo identity; the windowed client
    /// knows the clicked type, not the strip slot.
    pub fn press_cameo_type(
        &mut self,
        sim: &Simulation,
        rules: &RuleSet,
        owner: InternedId,
        type_id: InternedId,
        press: CameoPress,
        options: CameoClickOptions,
    ) -> Result<CameoClickOutcome, CameoPressRefusal> {
        self.press_cameo_id(sim, rules, owner, CameoId::Object(type_id), press, options)
    }

    fn press_cameo_id(
        &mut self,
        sim: &Simulation,
        rules: &RuleSet,
        owner: InternedId,
        id: CameoId,
        press: CameoPress,
        options: CameoClickOptions,
    ) -> Result<CameoClickOutcome, CameoPressRefusal> {
        let CameoId::Object(type_id) = id else {
            // A superweapon cameo arms the live targeting owner; the target
            // click is the phase 6 spatial action.
            self.armed = matches!(press, CameoPress::Left).then_some(id);
            return Ok(CameoClickOutcome {
                click: CameoClick::default(),
                commands: Vec::new(),
                place_building: None,
                place_refused: false,
            });
        };
        let object = sim
            .interner()
            .try_resolve(type_id)
            .and_then(|name| rules.object(name))
            .ok_or(CameoPressRefusal::UnknownType)?;
        let category = crate::sim::production::category_for_object(object);
        let owner_name = sim.interner().resolve(owner);
        let queue = crate::sim::production::queue_view_for_owner(sim, rules, &owner_name);
        let linked = self.cameo_factory(sim, owner, type_id);
        let own = linked.as_ref().map(FactoryView::cameo_state);
        let at_build_limit =
            crate::sim::production::cameo_draw_state(sim, rules, owner, object).at_build_limit;
        let mut click = click::cameo_click_with_queue(
            &queue,
            category,
            Some(type_id),
            own,
            self.cameo_request(type_id),
            press,
            at_build_limit,
            options.building_production_queue,
        );
        if options.shift_queue {
            click = click::shift_right_cancels_running(click, press);
        }
        if click.clear_building_placement {
            self.armed = None;
        }
        self.record_cameo_click(sim, rules, owner, type_id, click);
        let mut commands = Vec::new();
        let mut place_building = None;
        let mut place_refused = false;
        match click.order {
            Some(CameoOrder::Produce) => {
                let repeat = click::produce_copies(
                    category,
                    own,
                    options.shift,
                    options.shift_queue,
                    options.shift_queue_count,
                    options.building_production_queue,
                    options.ares,
                );
                let appends = !matches!(
                    own,
                    Some(
                        crate::sim::production::BuildQueueState::Paused
                            | crate::sim::production::BuildQueueState::Done
                    )
                );
                let front = (options.front
                    && !click::is_structure_strip(category)
                    && appends)
                    .then(|| {
                        click::front_of_queue(
                            &queue,
                            category,
                            type_id,
                            repeat,
                            rules.general.maximum_queued_objects,
                        )
                    })
                    .flatten();
                match front {
                    Some((jumped, copies)) => {
                        for queued in &jumped {
                            if let Some(command) = encoded_production_command(
                                sim,
                                rules,
                                owner,
                                &Command::CancelProductionByType {
                                    type_id: *queued,
                                    all: false,
                                },
                            ) {
                                commands.push(command);
                            }
                        }
                        push_produce(&mut commands, sim, rules, owner, type_id, copies);
                        for queued in &jumped {
                            push_produce(&mut commands, sim, rules, owner, *queued, 1);
                        }
                    }
                    None => push_produce(&mut commands, sim, rules, owner, type_id, repeat),
                }
            }
            Some(CameoOrder::Suspend) => {
                if let Some(record) =
                    sim.encode_production_record(owner, ProductionEvent::Suspend, type_id, rules)
                {
                    commands.push(Command::SynchronizedRecord { record });
                }
                if let Some(all) = click.then_abandon {
                    push_cancel(&mut commands, sim, rules, owner, type_id, all);
                }
            }
            Some(CameoOrder::Abandon { all }) => {
                push_cancel(&mut commands, sim, rules, owner, type_id, all);
            }
            Some(CameoOrder::Place) => {
                // Select6AB2CC reads the linked Factory's actual product: the
                // clicked cameo may be older than the Factory's current head.
                let held = linked
                    .as_ref()
                    .and_then(FactoryView::complete_object)
                    .and_then(|object| object.entity_id.map(|id| (object.type_id, id)));
                let Some((held_type, held)) = held else {
                    return Ok(CameoClickOutcome {
                        click,
                        commands,
                        place_building: None,
                        place_refused: false,
                    });
                };
                let is_building = sim
                    .entities()
                    .get(held)
                    .is_some_and(|entity| entity.category() == EntityCategory::Structure);
                if is_building {
                    match ready_cameo_factory(sim, rules, held) {
                        None => {}
                        Some(None) => {
                            push_cancel(&mut commands, sim, rules, owner, type_id, false);
                            place_refused = true;
                        }
                        Some(Some(builder)) => {
                            self.armed = Some(CameoId::Object(held_type));
                            place_building = Some(BuildingPlacementArm {
                                type_id: held_type,
                                held,
                                builder,
                            });
                        }
                    }
                } else {
                    // Select6AB3D9..6AB459 emits PLACE11 using the clicked
                    // cameo's kind/Naval and index -1, the product's owner and
                    // (0, 0).
                    let mut selection = crate::sim::production::ProductionSelection::for_type(
                        rules, object,
                    )
                    .ok_or(CameoPressRefusal::UnknownType)?;
                    selection.type_index = -1;
                    if let Some(product_owner) =
                        sim.entities().get(held).map(|entity| entity.owner())
                        && let Some(record) =
                            sim.encode_place_record(product_owner, selection, (0, 0))
                    {
                        commands.push(Command::SynchronizedRecord { record });
                    }
                }
            }
            None => {}
        }
        Ok(CameoClickOutcome {
            click,
            commands,
            place_building,
            place_refused,
        })
    }

    /// Forget the strip entry list: the next reconciliation is a scenario's
    /// first projection again (`[0xA8E7AC] != 0`, silent). Called wherever a
    /// new scenario is installed, so a
    /// different pre-placed base never reads as freshly inserted cameos.
    pub fn reset_cameo_seed(&mut self) {
        self.clear_ready_building(None);
        self.cameos = None;
        self.pending_tab_initialization = false;
        self.pending_cameo_recheck = None;
        self.pending_cameo_additions.clear();
        self.factory_links.clear();
        self.prediction_categories.clear();
    }

    /// AddCameo 6A6406 speaks NewConstructionOptions for an accepted
    /// non-Super insertion outside initialization. The retained strip itself
    /// owns membership; there is no second set diff beside it.
    ///
    /// The same pass owns the two native tab transitions (an entry arriving
    /// into an empty sidebar, and a strip that just emptied); the caller
    /// applies them, so the tab buttons and the active tab are never
    /// re-derived from the current strip contents. `ares`: whether Ares plays
    /// in the game (`RuleSet::ares`).
    pub fn reconcile_cameos(
        &mut self,
        owner: InternedId,
        current: &[Cameo],
        visible_rows: usize,
        seed_additions: &[InternedId],
        ares: bool,
    ) -> cameo_order::CameoReconcile {
        let initialized = self
            .cameos
            .as_ref()
            .is_some_and(|(previous, _)| *previous == owner);
        if !initialized {
            self.clear_ready_building(None);
            if self.cameos.is_some() {
                self.factory_links.clear();
                self.prediction_categories.clear();
            }
            self.cameos = Some((owner, CameoStrips::default()));
        }
        if let Some((_, strips)) = self.cameos.as_mut() {
            strips.set_columns(self.cameo_columns);
        }
        let recalculate_builds = !initialized || self.pending_cameo_recheck == Some(owner);
        self.pending_cameo_recheck = None;
        let additions = if initialized {
            &self.pending_cameo_additions
        } else {
            seed_additions
        };
        let mut reconciled = self
            .cameos
            .as_mut()
            .expect("cameos initialized")
            .1
            .reconcile(current, visible_rows, recalculate_builds, additions, ares);
        self.pending_cameo_additions.clear();
        if !initialized || self.pending_tab_initialization {
            reconciled = reconciled.with_initialized_tabs(self.cameo_strips());
            self.pending_tab_initialization = false;
        }
        if initialized {
            reconciled
        } else {
            reconciled.without_build_insertion()
        }
    }

    pub fn needs_cameo_seed(&self, owner: InternedId) -> bool {
        !self
            .cameos
            .as_ref()
            .is_some_and(|(previous, _)| *previous == owner)
    }

    /// The object types the next membership pass and draw read
    /// ([`SidebarTypes`]): every object cameo the strips hold, the AddCameo
    /// attempts waiting for the pass, and a new scenario's `seed`.
    pub fn asked_types(&self, seed: &[InternedId]) -> SidebarTypes {
        let held = self.cameos.iter().flat_map(|(_, strips)| {
            SidebarTab::all()
                .into_iter()
                .flat_map(|tab| strips.items(tab))
                .filter_map(|entry| match entry.id {
                    CameoId::Object(type_id) => Some(type_id),
                    CameoId::SuperWeapon(_) => None,
                })
        });
        SidebarTypes::of(
            held.chain(self.pending_cameo_additions.iter().copied())
                .chain(seed.iter().copied()),
        )
    }

    /// The local House4F92E2 handoff is waiting for the projection's strip
    /// pass. Rendering consumes it in the frame that produced it, rather than
    /// leaving membership behind until an unrelated input rebuilds.
    pub fn cameo_recheck_pending(&self) -> bool {
        self.pending_cameo_recheck.is_some()
    }

    /// Whether a membership pass has work: a new scenario's seed, a pending
    /// House recheck, or AddCameo attempts the frame captured.
    pub fn needs_reconcile(&self, owner: InternedId) -> bool {
        self.needs_cameo_seed(owner)
            || self.pending_cameo_recheck == Some(owner)
            || !self.pending_cameo_additions.is_empty()
    }

    /// One membership pass against the live simulation, as the windowed
    /// client's projection refresh runs: the scenario seed, then the
    /// candidates the retained strip asks. A no-op when nothing is pending.
    pub fn reconcile_from_sim(
        &mut self,
        sim: &Simulation,
        rules: &RuleSet,
        csf: Option<&CsfFile>,
        owner: InternedId,
        visible_rows: usize,
    ) {
        if !self.needs_reconcile(owner) {
            return;
        }
        let seed = if self.needs_cameo_seed(owner) {
            crate::sim::production::construction_options_for_owner(sim, rules, owner)
        } else {
            Vec::new()
        };
        let asked = self.asked_types(&seed);
        let owner_name = sim.interner().resolve(owner);
        let options = crate::sim::production::build_options_for_types(
            sim,
            rules,
            &owner_name,
            asked.iter(),
        );
        let supers =
            crate::sim::superweapon::superweapon_views_for_owner(sim, rules, &sim.interner().get(&owner_name).unwrap_or_default());
        let candidates = cameo_candidates(sim, rules, csf, owner, &options, &supers);
        self.set_cameo_columns(DEFAULT_CAMEO_COLUMNS);
        self.reconcile_cameos(owner, &candidates, visible_rows, &seed, rules.ares());
    }

    /// Mouse Save 5BE6D0 writes the display object, including each strip's
    /// identities and order. Sort keys remain derived from rules/House/CSF.
    pub fn saved_order(&self) -> Option<crate::sim::snapshot::SavedSidebarOrder> {
        self.cameos.as_ref().map(|(owner, strips)| {
            let identities = strips.saved_identities();
            let (deadlines, redraw_until) = strips.saved_flash();
            let mut prediction_categories: Vec<_> =
                self.prediction_categories.iter().copied().collect();
            prediction_categories.sort_unstable();
            let factory_links = std::array::from_fn(|index| {
                identities[index]
                    .iter()
                    .map(|id| match *id {
                        CameoId::Object(type_id) => {
                            self.factory_links
                                .get(&type_id)
                                .map(|link| ProductionFactoryVisit {
                                    type_id,
                                    category: link.category,
                                    construction_order: link.construction_order,
                                })
                        }
                        CameoId::SuperWeapon(_) => None,
                    })
                    .collect()
            });
            #[cfg_attr(not(feature = "phobos"), allow(unused_mut))]
            let mut order = crate::sim::snapshot::SavedSidebarOrder::new(*owner, identities)
                .with_flash(deadlines, redraw_until)
                .with_requests(strips.saved_requests())
                .with_factory_links(factory_links)
                .with_prediction_categories(prediction_categories)
                .with_active_tab(self.active_tab.tab_index() as u8);
            #[cfg(feature = "phobos")]
            order.set_sw_sidebar_expanded(self.sw_sidebar_expanded());
            order
        })
    }

    /// Whether Phobos' superweapon column is expanded
    /// (`ScenarioExt::SWSidebar_Enable`).
    #[cfg(feature = "phobos")]
    pub fn sw_sidebar_expanded(&self) -> bool {
        !self.sw_sidebar_collapsed
    }

    /// `ToggleSWButtonClass::SwitchSidebar`: collapse or expand the column.
    #[cfg(feature = "phobos")]
    pub fn toggle_sw_sidebar(&mut self) {
        self.sw_sidebar_collapsed = !self.sw_sidebar_collapsed;
    }

    /// A new scenario's column starts expanded.
    #[cfg(feature = "phobos")]
    pub fn reset_sw_sidebar(&mut self) {
        self.sw_sidebar_collapsed = false;
    }

    pub fn restore_order(&mut self, saved: Option<PreparedSidebarOrder>) {
        // Post_Load_Game6851D9 clears both references. Saved Factory.changed
        // and links remain intact; only a new admitted publication re-arms.
        self.clear_ready_building(None);
        self.active_tab = loaded_active_tab(saved.as_ref());
        self.pending_tab_initialization = saved.is_some();
        match saved {
            Some(saved) => {
                self.cameos = Some((saved.owner, saved.strips));
                self.factory_links = saved.factory_links;
                self.prediction_categories = saved.prediction_categories;
                // `ScenarioExt::SWSidebar_Enable` survives the load like the
                // strips.
                #[cfg(feature = "phobos")]
                {
                    self.sw_sidebar_collapsed = !saved.sw_sidebar_expanded;
                }
            }
            None => {
                self.cameos = None;
                self.factory_links.clear();
                self.prediction_categories.clear();
            }
        }
        self.pending_cameo_recheck = None;
        self.pending_cameo_additions.clear();
    }

    /// House4F92E2 schedules the retained membership pass. Sidebar6A6140
    /// links the reached cameo; admitted HouseAbandon's
    /// Strip6ABBDF unlinks every entry to that Factory before successor Begin.
    /// Product expiry/rearm alone retain old associations. Both Select and
    /// Draw consume these same private handles in lifecycle emission order.
    /// Return the House building-cursor prefix once: before settlement when
    /// Strip has no matching link, or after linked product expiry/unlink.
    /// Source: tools/sidebar_oracle/cameo_order.md, executed abandon orders.
    /// `ares` is [`RuleSet::ares`](crate::rules::ruleset::RuleSet::ares).
    pub fn apply_lifecycle_output(
        &mut self,
        output: &LifecycleOutput,
        local_house: Option<InternedId>,
        ares: bool,
    ) -> Option<LifecycleOutput> {
        match *output {
            LifecycleOutput::ProductionBeginAttempted {
                owner,
                category,
                naval,
            } if local_house == Some(owner) => {
                self.set_prediction_category(category, naval, false, ares);
                None
            }
            LifecycleOutput::SidebarConstructionOption { owner, type_id }
                if local_house == Some(owner) =>
            {
                self.pending_cameo_additions.push(type_id);
                None
            }
            LifecycleOutput::SidebarRecalculated { owner } if local_house == Some(owner) => {
                self.pending_cameo_recheck = Some(owner);
                None
            }
            LifecycleOutput::ProductionFactoryLinked {
                owner,
                type_id,
                category,
                construction_order,
            } if local_house == Some(owner) => {
                // SidebarClass::LinkFactory6A6140 searches the retained entry
                // (6A61C7..6A61E4); an absent cameo returns false without a write.
                let tab = SidebarTab::for_category(category);
                if !self.cameos.as_ref().is_some_and(|(house, strips)| {
                    *house == owner
                        && strips
                            .items(tab)
                            .iter()
                            .any(|entry| entry.id == CameoId::Object(type_id))
                }) {
                    return None;
                }
                self.factory_links.insert(
                    type_id,
                    CameoFactoryLink {
                        owner,
                        category,
                        construction_order,
                    },
                );
                None
            }
            LifecycleOutput::ProductionBuildingReady {
                owner,
                category,
                stable_id,
            } if local_house == Some(owner) => {
                // StripAI6A8E48 ->734250 uses the actual Building's
                // BuildCat: Combat5 is Defense; all other Buildings use0.
                let slot = match category {
                    ProductionCategory::Building => 0,
                    ProductionCategory::Defense => 1,
                    _ => return None,
                };
                self.ready_buildings[slot] = Some(stable_id);
                None
            }
            LifecycleOutput::ProductionFactoryAbandoning {
                owner,
                category,
                construction_order,
                ..
            }
            | LifecycleOutput::ProductionFactoryUnlinked {
                owner,
                category,
                construction_order,
            } if local_house == Some(owner) => {
                if let LifecycleOutput::ProductionFactoryAbandoning {
                    held_building: Some(stable_id),
                    ..
                } = *output
                {
                    // StripAbandon6ABBB6 clears the actual held Building
                    // before settlement, independently of cursor clearing.
                    self.clear_ready_building(Some(stable_id));
                }
                let target = CameoFactoryLink {
                    owner,
                    category,
                    construction_order,
                };
                let linked = self.factory_links.values().any(|link| *link == target);
                let clear_current =
                    if matches!(output, LifecycleOutput::ProductionFactoryUnlinked { .. }) {
                        if let Some((_, strips)) = self.cameos.as_mut() {
                            for (type_id, link) in &self.factory_links {
                                if *link == target {
                                    strips.clear_request(CameoId::Object(*type_id));
                                }
                            }
                        }
                        self.factory_links.retain(|_, link| *link != target);
                        linked
                    } else {
                        !linked
                    };
                (clear_current
                    && matches!(
                        category,
                        ProductionCategory::Building | ProductionCategory::Defense
                    ))
                .then_some(LifecycleOutput::BuildingProductionAbandoned { owner })
            }
            _ => None,
        }
    }

    /// Every retained object cameo's drawn state from the live simulation:
    /// its Factory link, request word, strip lock, stage/Ready/Hold and armed
    /// placement. Native `StripClass::Draw @ 0x006A9540` re-asks
    /// `FindFactory(1, 1, 1)`, `CanBuild(type, 0, 0)` and `CheckBuildLimit` and
    /// re-reads each entry's linked Factory for every entry it draws, so a
    /// rebuilt view and every later frame both take these fields from here; a
    /// restriction that appears or clears between two House rechecks reaches
    /// the very next frame. `draw_state` is the caller's
    /// `production::cameo_draw_state` (the client caches it with its frame).
    pub fn object_cameo_states(
        &self,
        sim: &Simulation,
        rules: &RuleSet,
        owner: InternedId,
        armed_building: Option<InternedId>,
        draw_state: impl Fn(InternedId) -> crate::sim::production::CameoDrawState,
    ) -> Vec<(InternedId, ObjectCameoState)> {
        let linked: Vec<InternedId> = self
            .factory_links
            .keys()
            .copied()
            .filter(|&type_id| self.cameo_factory(sim, owner, type_id).is_some())
            .collect();
        // The retained strip owns request words, including local clicks that
        // have not reached a Factory yet. Use that same owner as input/save.
        let pending: Vec<_> = self
            .cameos
            .as_ref()
            .filter(|(house, _)| *house == owner)
            .into_iter()
            .flat_map(|(_, strips)| strips.requested_ids())
            .filter_map(|id| match id {
                CameoId::Object(type_id) => {
                    self.cameo_request(type_id).map(|state| (type_id, state))
                }
                CameoId::SuperWeapon(_) => None,
            })
            .collect();
        let statuses = self.factory_statuses(sim, rules, owner);
        // StripDraw6A95C8..6A95E9 scans the whole retained strip, including
        // offscreen entries. Draw6A978C gates only BuildingType cameos; the
        // other strips permit queueing. Derive the dispatched request from
        // its live Factory product, so expiry/cancellation releases the strip
        // even while an old cameo retains its foreign Factory link.
        // Executed controls: tools/sidebar_oracle/draw_availability.json.
        let mut busy = [false; 4];
        if let Some((house, strips)) = &self.cameos
            && *house == owner
        {
            for (tab, entries) in strips.saved_identities().iter().enumerate() {
                busy[tab] = entries.iter().any(|id| match id {
                    CameoId::Object(type_id) => {
                        pending.iter().any(|(id, _)| id == type_id)
                            || self
                                .cameo_factory(sim, owner, *type_id)
                                .is_some_and(|factory| factory.object.is_some())
                    }
                    _ => false,
                });
            }
        }
        let Some((house, strips)) = &self.cameos else {
            return Vec::new();
        };
        if *house != owner {
            return Vec::new();
        }
        let mut states = Vec::new();
        for id in strips.saved_identities().into_iter().flatten() {
            let CameoId::Object(type_id) = id else {
                continue;
            };
            let Some(object) = sim
                .interner()
                .try_resolve(type_id)
                .and_then(|name| rules.object(name))
            else {
                continue;
            };
            let tab = SidebarTab::for_category(
                crate::sim::production::category_for_object(object),
            );
            states.push((
                type_id,
                draw_object_cameo(&ObjectCameoDrawInputs {
                    linked: linked.contains(&type_id),
                    request: pending
                        .iter()
                        .find_map(|(id, state)| (*id == type_id).then_some(*state)),
                    draw: draw_state(type_id),
                    strip_blocks: object.category == ObjectCategory::Building
                        && busy[tab.tab_index()],
                    status: statuses
                        .iter()
                        .find(|status| status.type_id == type_id)
                        .copied(),
                    armed: armed_building == Some(type_id),
                    primary_holds_type: sim
                        .production()
                        .factories()
                        .view(
                            owner,
                            crate::sim::production::primary_factory_category(object),
                        )
                        .and_then(|factory| factory.object)
                        .is_some_and(|held| held.type_id == type_id),
                }),
            ));
        }
        states
    }

    /// Validate foreign handles against the one Factory registry and retained
    /// membership. Product expiry alone leaves a Factory reference intact.
    /// SidebarClass::LinkFactory6A6140 alone admits an ordinary link; rebuilding
    /// a projection does not retry a failed Begin link or infer one from a head.
    pub fn reconcile_factory_links(
        &mut self,
        sim: &crate::sim::world::Simulation,
        owner: InternedId,
    ) {
        let entries = self.cameo_strips().saved_identities();
        self.factory_links.retain(|type_id, link| {
            link.owner == owner
                && entries
                    .iter()
                    .flatten()
                    .any(|id| *id == CameoId::Object(*type_id))
                && sim
                    .production()
                    .factories()
                    .view(owner, link.category)
                    .is_some_and(|factory| factory.construction_order() == link.construction_order)
        });
    }

    /// Sidebar Action6A7780 visits all four strips in order; StripAI6A8B30
    /// then follows each retained entry's Factory link before HasChanged4C9C60.
    /// Keep repeated and old-cameo associations: the first actual visit consumes
    /// the Factory's local change flag, regardless of its current product type.
    pub fn production_factory_visits(
        &self,
        sim: &crate::sim::world::Simulation,
        viewer: Option<InternedId>,
    ) -> Vec<ProductionFactoryVisit> {
        let Some((owner, strips)) = self.cameos.as_ref() else {
            return Vec::new();
        };
        if viewer != Some(*owner) {
            return Vec::new();
        }
        SidebarTab::all()
            .into_iter()
            .flat_map(|tab| strips.items(tab))
            .filter_map(|entry| {
                let CameoId::Object(type_id) = entry.id else {
                    return None;
                };
                self.cameo_factory(sim, *owner, type_id)?;
                let link = self.factory_links.get(&type_id)?;
                Some(ProductionFactoryVisit {
                    type_id,
                    category: link.category,
                    construction_order: link.construction_order,
                })
            })
            .collect()
    }

    /// StripAI6A8F42 clears the reached mobile cameo's request even when
    /// OutList admission failed. This is the same retained owner as input/save.
    pub fn clear_production_request(&mut self, type_id: InternedId) {
        if let Some((_, strips)) = self.cameos.as_mut() {
            strips.clear_request(CameoId::Object(type_id));
        }
    }

    /// Select6AAD50 reads the retained entry's link, not its queue-head type.
    /// Dead or replaced Factory handles cannot be dereferenced by input.
    pub fn cameo_factory<'a>(
        &self,
        sim: &'a crate::sim::world::Simulation,
        owner: InternedId,
        type_id: InternedId,
    ) -> Option<FactoryView<'a>> {
        let link = self
            .factory_links
            .get(&type_id)
            .filter(|link| link.owner == owner)?;
        let factory = sim.production().factories().view(owner, link.category)?;
        (factory.construction_order() == link.construction_order).then_some(factory)
    }

    /// Building734270: NULL resets both references; a product clears the
    /// first matching slot. Factory state and the placement cursor stay owned
    /// by their respective owners.
    pub fn clear_ready_building(&mut self, building: Option<u64>) {
        let Some(building) = building else {
            self.ready_buildings = [None; 2];
            return;
        };
        if self.ready_buildings[0] == Some(building) {
            self.ready_buildings[0] = None;
        } else if self.ready_buildings[1] == Some(building) {
            self.ready_buildings[1] = None;
        }
    }

    /// Building7342A0/B0 returns the tab's published reference, not a poll of
    /// complete Factories. Resolve its foreign identity through the world.
    pub fn ready_building_for_tab(
        &self,
        sim: &crate::sim::world::Simulation,
        owner: InternedId,
        tab: SidebarTab,
    ) -> Option<(InternedId, u64)> {
        if !self
            .cameos
            .as_ref()
            .is_some_and(|(local, _)| *local == owner)
        {
            return None;
        }
        let slot = match tab {
            SidebarTab::Building => 0,
            SidebarTab::Defense => 1,
            _ => return None,
        };
        let held = self.ready_buildings[slot]?;
        Some((sim.entities().get(held)?.type_ref(), held))
    }

    /// StripAI6A8D07..6A8D7A polls every retained Building/Defense entry,
    /// including offscreen entries. A linked Factory must be complete and
    /// still hold a Building object; pending requests or orphan types do not
    /// flash a tab. Keep the same validated Factory handles input/draw use.
    pub fn ready_building_tabs(
        &self,
        sim: &Simulation,
        owner: InternedId,
    ) -> [bool; 2] {
        use crate::assets::csf_file::CsfFile;
use crate::map::entities::EntityCategory;

        let Some((local_owner, strips)) = self.cameos.as_ref() else {
            return [false; 2];
        };
        if *local_owner != owner {
            return [false; 2];
        }
        [SidebarTab::Building, SidebarTab::Defense].map(|tab| {
            strips.items(tab).iter().any(|entry| {
                let CameoId::Object(type_id) = entry.id else {
                    return false;
                };
                self.cameo_factory(sim, owner, type_id)
                    .and_then(|factory| factory.complete_object())
                    .and_then(|object| object.entity_id)
                    .and_then(|id| sim.entities().get(id))
                    .is_some_and(|object| object.category() == EntityCategory::Structure)
            })
        })
    }

    /// StripDraw6A9812/6A9822/6A985D/6A9E9C reads each entry's linked
    /// Factory and retained request for Ready, stage and Hold. Input resolves
    /// these same handles and request records. With Ares a finished building
    /// is Ready only while its own `FindFactory(1, 1)` finds a powered
    /// factory (StripClass_Draw_Power, Ares.dll `100251D0`, hook
    /// `0x006A9822`); otherwise it draws as still building.
    /// Sources: tools/sidebar_oracle/cameo_order.md (retained rearm) and
    /// pending_production.json (request/clock instructions and controls).
    pub fn factory_statuses(
        &self,
        sim: &crate::sim::world::Simulation,
        rules: &crate::rules::ruleset::RuleSet,
        owner: InternedId,
    ) -> Vec<CameoFactoryStatus> {
        let Some((local_owner, strips)) = self.cameos.as_ref() else {
            return Vec::new();
        };
        if *local_owner != owner {
            return Vec::new();
        }
        strips
            .saved_identities()
            .into_iter()
            .flatten()
            .filter_map(|id| {
                let CameoId::Object(type_id) = id else {
                    return None;
                };
                let factory = self.cameo_factory(sim, owner, type_id);
                let request = self.cameo_request(type_id);
                if factory.is_none() && request.is_none() {
                    return None;
                }
                let is_ready = factory
                    .as_ref()
                    .and_then(|factory| factory.complete_object())
                    .is_some_and(|object| {
                        let building = |id| {
                            sim.entities().get(id).is_some_and(|o| {
                                o.category() == crate::map::entities::EntityCategory::Structure
                            })
                        };
                        !rules.ares_form()
                            || object.entity_id.is_none_or(|id| {
                                !building(id)
                                    || sim.object_find_factory(rules, id, true, true).is_some()
                            })
                    });
                let predicted = self.cameo_strips().request_stage(id).unwrap_or(0);
                let progress = match factory.as_ref() {
                    Some(factory) if !is_ready && request == Some(CameoRequestState::Started) => {
                        pending_production_smoothed_stage(i32::from(factory.progress), predicted)
                    }
                    Some(factory) => i32::from(factory.progress),
                    None if request == Some(CameoRequestState::Started) => {
                        pending_production_smoothed_stage(0, predicted)
                    }
                    None => 0,
                };
                let running = factory.as_ref().is_some_and(|factory| factory.is_running());
                Some(CameoFactoryStatus {
                    type_id,
                    progress: progress as u16,
                    is_ready,
                    is_building: !is_ready
                        && if factory.is_some() {
                            running
                        } else {
                            request == Some(CameoRequestState::Started)
                        },
                    is_on_hold: !is_ready
                        && (factory.is_some() && !running
                            || request == Some(CameoRequestState::Held)),
                })
            })
            .collect()
    }

    pub fn cameo_request(&self, type_id: InternedId) -> Option<CameoRequestState> {
        self.cameos
            .as_ref()?
            .1
            .request_state(CameoId::Object(type_id))
    }

    /// Select6AB0C9/6AB573/6AB7E4..6AB94D write local strip requests after
    /// the ordinary command decision. No object, queue, payment or hold is
    /// created here: those remain with the queued event's Factory receiver.
    pub fn record_cameo_click(
        &mut self,
        sim: &crate::sim::world::Simulation,
        rules: &crate::rules::ruleset::RuleSet,
        owner: InternedId,
        type_id: InternedId,
        click: click::CameoClick,
    ) {
        use click::CameoOrder;
        let Some((local, _)) = self.cameos.as_ref() else {
            return;
        };
        if *local != owner {
            return;
        }
        let Some(object) = sim.interner().object_type(type_id, rules) else {
            return;
        };
        let category = crate::sim::production::category_for_object(object);
        let id = CameoId::Object(type_id);
        if !self
            .cameo_strips()
            .saved_identities()
            .iter()
            .flatten()
            .any(|entry| *entry == id)
        {
            return;
        }
        let frame = sim.session().binary_frame() as i32;
        // The synchronized-command owner retains negotiated ahead timing.
        // Native A8B550 producer equivalence outside this current input
        // domain remains bounded by the pending-production evidence.
        let max_ahead = sim.input_delay_ticks() as i32;
        let linked = self.cameo_factory(sim, owner, type_id);
        match click.order {
            Some(CameoOrder::Suspend) if linked.is_none() => {
                self.cameos.as_mut().unwrap().1.hold_request(id);
            }
            Some(CameoOrder::Produce) => {
                let clock = if let Some(factory) = linked
                    .as_ref()
                    .filter(|factory| !factory.is_running() && factory.complete_object().is_none())
                {
                    // Select6AB4E3 marks House5005B0 before the resumed
                    // PRODUCE, including Infantry's Vehicle/Ship fallthrough.
                    self.set_prediction_category(category, object.naval, true, rules.ares());
                    let predicted = self.cameo_strips().request_stage(id).unwrap_or(0);
                    Some((
                        pending_production_smoothed_stage(i32::from(factory.progress), predicted),
                        i32::from(factory.build_step_rate(sim, rules)) + 1,
                    ))
                } else {
                    let factory = sim.production().factories().view(owner, category);
                    let busy = factory.as_ref().is_some_and(|factory| {
                        factory.is_running()
                            || factory.object.is_some()
                            || !factory.queue.is_empty()
                    });
                    if busy || self.prediction_categories.contains(&category) {
                        return;
                    }
                    // Select6AB718..6AB73C marks House5005B0 only when the
                    // House has no Factory for the category (500510); an idle
                    // one still gets the early clock (6AB7CC..6AB94D).
                    if factory.is_none() {
                        self.set_prediction_category(category, object.naval, true, rules.ares());
                    }
                    let cost = sim.cost_of(owner, object, rules);
                    let available = crate::sim::production::credits_for_owner(
                        sim,
                        sim.interner().resolve(owner),
                    );
                    if available >= pending_production_affordability(cost, max_ahead)
                        && sim
                            .find_factory(rules, owner, object, true, false, false)
                            .is_some()
                    {
                        let mut duration = crate::sim::production::type_build_time(
                            object,
                            rules,
                            sim.production().live_rules(),
                        );
                        // Select6AB8B6..6AB8DA: Building Wall's coefficient
                        // follows the shared type vt+88 duration. The actual
                        // Time_To_Build has its own later wall arm6F4917.
                        // Ares SelectClass_ProcessInput_BuildTime (hook
                        // 6AB8BB ->10041950) skips it with BuildTime.Speed.
                        if object.wall_build_speed_applies() {
                            use crate::util::native_x87::MaskedX87Chop53 as X87;
                            duration = X87::ftol_i32_low_masked(X87::mul(
                                X87::load_i32(duration),
                                X87::load_f64(rules.production.wall_build_speed_coefficient),
                            ));
                        }
                        Some((0, pending_production_prediction_rate(duration, max_ahead)))
                    } else {
                        None
                    }
                };
                self.cameos
                    .as_mut()
                    .unwrap()
                    .1
                    .start_request(id, frame, clock);
            }
            _ => {}
        }
    }

    /// The original Infantry set/clear arm5005CC/5007BE falls through to
    /// the Naval-selected Vehicle slot; its getter reads only Infantry.
    /// Ares 3.0 sets only the Infantry flag: HouseClass_SetFactoryCreatedManually
    /// (1005CBD0, hook 0x5005CC), HouseClass_ClearFactoryCreatedManually
    /// (1005CB30, hook 0x50067C) and HouseClass_SetFactoryCreatedManually2
    /// (1005CBF0, hook 0x5007BE).
    fn set_prediction_category(
        &mut self,
        category: ProductionCategory,
        naval: bool,
        set: bool,
        ares: bool,
    ) {
        let mut update = |category| {
            if set {
                self.prediction_categories.insert(category);
            } else {
                self.prediction_categories.remove(&category);
            }
        };
        update(category);
        if category == ProductionCategory::Infantry && !ares {
            update(if naval {
                ProductionCategory::Ship
            } else {
                ProductionCategory::Vehicle
            });
        }
    }

    /// StripAI6A8F7C advances presentation once per native frame, independently
    /// of Draw. A linked stopped/cash-stalled Factory suppresses prediction.
    /// Residual: VERA steps it on every sidebar refresh, not once per Sidebar
    /// Action visit. A predicted clock runs only until its PRODUCE executes,
    /// one input delay, so the different step count is not visible.
    pub fn advance_cameo_requests(
        &mut self,
        sim: &crate::sim::world::Simulation,
        owner: InternedId,
    ) {
        let Some((local_owner, strips)) = self.cameos.as_ref() else {
            return;
        };
        if *local_owner != owner {
            return;
        }
        let states: Vec<_> = strips
            .requested_ids()
            .map(|id| {
                let stopped = match id {
                    CameoId::Object(type_id) => self
                        .cameo_factory(sim, owner, type_id)
                        .is_some_and(|factory| !factory.is_running() || factory.on_hold),
                    CameoId::SuperWeapon(_) => false,
                };
                (id, stopped)
            })
            .collect();
        let strips = &mut self.cameos.as_mut().unwrap().1;
        for (id, stopped) in states {
            strips.advance_request(id, sim.session().binary_frame() as i32, stopped);
        }
    }

    pub fn cameo_strips(&self) -> &CameoStrips {
        &self
            .cameos
            .as_ref()
            .expect("reconcile cameos before building the view")
            .1
    }

    pub fn selectable_tab(&self, index: i32) -> Option<SidebarTab> {
        self.cameos.as_ref()?.1.selectable_tab(index)
    }

    pub fn cameo_redraw_requested(&self, frame: i32) -> bool {
        self.cameos
            .as_ref()
            .is_some_and(|(_, strips)| strips.redraw_requested(frame))
    }

    /// The layout's cameo columns, taken by the strips at the next reconcile.
    pub fn set_cameo_columns(&mut self, columns: usize) {
        self.cameo_columns = cameo_order::StripColumns::new(columns);
    }

    /// The observer strip's House count for the strips' scroll rules
    /// ([`CameoStrips::set_observer_entries`]), after the reconcile.
    pub fn set_observer_entries(&mut self, houses: Option<usize>) {
        if let Some((_, strips)) = self.cameos.as_mut() {
            strips.set_observer_entries(houses);
        }
    }

    pub fn set_cameo_frame(&mut self, frame: i32) {
        if let Some((_, strips)) = self.cameos.as_mut() {
            strips.set_frame(frame);
        }
    }

    /// The rules own typed-array identity; retained strip entries alone own
    /// the flash deadline. TAction115 6E4150 / Sidebar6AC5F0.
    pub fn flash_cameo(
        &mut self,
        category: ProductionCategory,
        type_index: i32,
        duration: i32,
        frame: i32,
        interner: &crate::sim::intern::StringInterner,
        rules: &crate::rules::ruleset::RuleSet,
    ) {
        let Some((_, strips)) = self.cameos.as_mut() else {
            return;
        };
        let index_of = |id| {
            match id {
                CameoId::Object(id) => {
                    let name = interner.try_resolve(id)?;
                    let object = rules.object(name)?;
                    rules.type_array_index(object.category, name)
                }
                // The native index-only search also admits a SuperWeapon
                // entry already retained on the Defense strip.
                CameoId::SuperWeapon(id) => {
                    i32::try_from(rules.super_weapon_index(interner.try_resolve(id)?)?).ok()
                }
            }
        };
        //6AC5F0 dispatches the selected native pointer's tab/index. Do not
        //resolve its name again: broad object lookup can select another kind.
        let tab = SidebarTab::for_category(category);
        strips.flash_type_index(tab, type_index, duration, frame, index_of, rules.ares());
    }

    pub fn set_scroll_row(&mut self, tab: SidebarTab, row: usize) {
        self.cameos
            .as_mut()
            .expect("reconcile cameos before scrolling")
            .1
            .set_scroll_row(tab, row);
    }

    /// A fired scroll arrow or scroll command; see [`CameoStrips::queue_scroll`].
    pub fn queue_scroll(
        &mut self,
        tab: SidebarTab,
        down: bool,
        visible_rows: usize,
        rows: usize,
    ) -> bool {
        self.cameos
            .as_mut()
            .is_some_and(|(_, strips)| strips.queue_scroll(tab, down, visible_rows, rows))
    }

    /// Roll queued scroll rows for `visits` Sidebar Actions (one per
    /// simulation frame); see [`CameoStrips::step_pending_scroll`].
    pub fn step_pending_scroll(&mut self, visible_rows: usize, visits: u64) {
        let Some((_, strips)) = self.cameos.as_mut() else {
            return;
        };
        for _ in 0..visits {
            if !strips.has_pending_scroll() {
                break;
            }
            strips.step_pending_scroll(visible_rows);
        }
    }

    pub fn saved_credits_counter(&self, owner: &str) -> Option<i32> {
        self.displayed_credits.get(owner).copied()
    }

    /// MouseClass::Save5BE6D0 (5BE715) / Load5BDF70 (5BE092) copy CreditsClass+4, and
    /// TabClass::NoInit5BE9B0 leaves it intact. Replace outgoing caches before
    /// the first refreshed view; a load neither seeds from cash nor visits AI.
    pub fn restore_credits_counter(&mut self, owner: Option<&str>, displayed: Option<i32>) {
        self.displayed_credits.clear();
        if let Some((owner, displayed)) = owner.zip(displayed) {
            self.displayed_credits.insert(owner.to_owned(), displayed);
        }
    }

    /// A fresh scenario's counter starts at zero and counts up to the balance:
    /// InitializeScenarioFromINI reaches InitSideMixFiles, whose
    /// TabClass::LoadSHPs @ 0x006D02B0 (call 0x00535347) clears
    /// CreditsClass+4. Saved games run it before MouseClass::Load
    /// (0x0067E761, 0x0067E870), so loads keep the saved value instead.
    pub fn start_scenario_credits_counter(&mut self, owner: Option<&str>) {
        self.restore_credits_counter(owner, Some(0));
    }

    /// Return the owner's retained display value. An owner neither started
    /// nor restored (a save without the counter) is seeded from the actual
    /// balance without animating during projection build.
    pub fn displayed_credits_or_seed(&mut self, owner: &str, actual: i32) -> i32 {
        *self
            .displayed_credits
            .entry(owner.to_string())
            .or_insert(actual)
    }

    /// Advance one native CreditsClass AI step for an already observed owner.
    /// An owner neither started nor restored starts at the actual balance.
    ///
    /// Returns the step's [`CreditTick`]: `Some(CreditTick { counting_up })`
    /// when the displayed value changed (native sets `animating(+0xA) = 1` and
    /// `counting_up(+0x9) = step > 0` at `0x004A2740..0x004A2751` only on a
    /// changed step), `None` otherwise.
    pub fn advance_credits(&mut self, owner: &str, actual: i32) -> Option<CreditTick> {
        use std::collections::hash_map::Entry;

        let mut entry = match self.displayed_credits.entry(owner.to_string()) {
            Entry::Vacant(entry) => {
                entry.insert(actual);
                return None;
            }
            Entry::Occupied(entry) => entry,
        };
        let displayed = entry.get_mut();
        if *displayed == actual {
            return None;
        }

        // gamemd `CreditsClass::AI / FUN_004A2600 @ 0x004A2600`:
        // |actual-displayed| / 8, clamped to [1, 143]. The stored 1/3 value
        // does not delay this call's step (SIDEBAR_SYSTEM_GHIDRA_REPORT §30).
        let difference = (i64::from(actual) - i64::from(*displayed)).unsigned_abs();
        let step = (difference / 8).clamp(1, 143) as i32;
        let before = *displayed;
        let counting_up = actual > *displayed;
        if counting_up {
            *displayed = displayed.saturating_add(step).min(actual);
        } else {
            *displayed = displayed.saturating_sub(step).max(actual);
        }
        (*displayed != before).then_some(CreditTick { counting_up })
    }

    /// `CreditsClass::AI @ 0x004A2600` for the observer
    /// (`0x004A2614..0x004A2678`): the counter is set to the scenario's
    /// elapsed seconds, with no counting step and no `CreditTicks` cue.
    pub fn set_observer_clock(&mut self, owner: &str, seconds: i32) {
        self.displayed_credits.insert(owner.to_owned(), seconds);
    }
}

/// Project comparison fields from their existing owners. The full build
/// roster supplies live costs even for a retained cameo about to be removed.
/// Super additions follow their native type-array order, not interned-ID order.
///
/// An object stays available only while the strip keeps it. A finished
/// product is no exception: `StripClass::Recalculate @ 0x006AA600` removes
/// the entry whose FindFactory or CanBuild fails (`0x006AA74D..0x006AA7B6`)
/// whatever its Factory holds. The same House pass's ABANDON has already
/// released that product when the projection prunes.
/// Project comparison fields from their existing owners. The full build
/// roster supplies live costs even for a retained cameo about to be removed.
/// Super additions follow their native type-array order, not interned-ID order.
///
/// An object stays available only while the strip keeps it. A finished
/// product is no exception: `StripClass::Recalculate @ 0x006AA600` removes
/// the entry whose FindFactory or CanBuild fails (`0x006AA74D..0x006AA7B6`)
/// whatever its Factory holds. The same House pass's ABANDON has already
/// released that product when the projection prunes.
pub fn cameo_candidates(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    csf: Option<&crate::assets::csf_file::CsfFile>,
    owner: InternedId,
    options: &[crate::sim::production::BuildOption],
    supers: &[crate::sim::superweapon::SuperWeaponView],
) -> Vec<Cameo> {
    let mut candidates: Vec<_> = options
        .iter()
        .filter_map(|item| {
            object_cameo(
                sim,
                rules,
                csf,
                owner,
                item.type_id,
                item.visible_in_sidebar(),
                item.cost,
            )
        })
        .collect();
    let mut supers: Vec<_> = supers.iter().collect();
    supers.retain(|item| item.ares_show_cameo);
    supers.sort_by_key(|item| rules.super_weapon_index(sim.interner().resolve(item.type_id)));
    candidates.extend(
        supers
            .into_iter()
            .filter_map(|item| super_cameo(sim, rules, csf, item.type_id)),
    );
    candidates
}

/// Hydrate comparison inputs without taking ownership of production admission.
pub fn object_cameo(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    csf: Option<&crate::assets::csf_file::CsfFile>,
    owner: InternedId,
    id: InternedId,
    available: bool,
    cost: i32,
) -> Option<Cameo> {
    use crate::rules::object_type::ObjectCategory;
    let object = rules.object(sim.interner().try_resolve(id)?)?;
    let side = sim
        .houses()
        .get(&owner)
        .and_then(|house| rules.country_side_index(sim.interner().resolve(house.house_type_id())))
        .map(|side| i32::from(side.0));
    let vehicle = matches!(
        object.category,
        ObjectCategory::Vehicle | ObjectCategory::Aircraft
    );
    Some(Cameo {
        id: CameoId::Object(id),
        tab: SidebarTab::for_category(crate::sim::production::category_for_object(object)),
        available,
        key: CameoKey::Techno {
            own_side: side == Some(object.ai_base_planning_side),
            considered_aircraft: vehicle && object.considered_aircraft,
            naval: vehicle && object.naval,
            tech_level: sim.object_tech_level(object),
            cost,
            name: crate::assets::csf_file::type_ui_name(object.ui_name.as_deref(), csf),
        },
    })
}

pub fn super_cameo(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    csf: Option<&crate::assets::csf_file::CsfFile>,
    id: InternedId,
) -> Option<Cameo> {
    let kind = rules.super_weapon(sim.interner().try_resolve(id)?)?;
    Some(Cameo {
        id: CameoId::SuperWeapon(id),
        tab: SidebarTab::Defense,
        available: true,
        key: super_weapon_cameo_key(kind, csf),
    })
}

/// A superweapon's `BuildType::SortsBefore` (0x006A8420) inputs: RechargeTime,
/// then its UI name.
pub fn super_weapon_cameo_key(
    kind: &crate::rules::superweapon_type::SuperWeaponType,
    csf: Option<&crate::assets::csf_file::CsfFile>,
) -> CameoKey {
    CameoKey::SuperWeapon {
        recharge_frames: kind.recharge_time_frames,
        name: crate::assets::csf_file::type_ui_name(kind.ui_name.as_deref(), csf),
    }
}

/// Validate the saved presentation against the loaded interner and rules before
/// committing either world. Mouse Load 5BDF70 restores counts/identities/order;
/// Sidebar NoInit 6A4F20 resets progress only. It never sorts retained entries.
/// CSF is reapplied by the first normal projection refresh after commit.
pub fn prepare_saved_order(
    saved: Option<crate::sim::snapshot::SavedSidebarOrder>,
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
) -> Result<Option<PreparedSidebarOrder>, String> {
    let Some(saved) = saved else {
        return Ok(None);
    };
    let crate::sim::snapshot::SavedSidebarOrderParts {
        owner,
        strips: saved_strips,
        flash_deadlines,
        redraw_until,
        request_states,
        factory_links: saved_factory_links,
        prediction_categories: saved_categories,
        active_tab,
        #[cfg(feature = "phobos")]
        sw_sidebar_expanded,
    } = saved.into_parts();
    let active_tab = *SidebarTab::all()
        .get(usize::from(active_tab))
        .ok_or("saved sidebar has an invalid active tab")?;
    let prediction_categories: HashSet<_> = saved_categories.iter().copied().collect();
    if prediction_categories.len() != saved_categories.len() {
        return Err("saved sidebar has duplicate prediction categories".into());
    }
    if sim.session().current_house() != Some(owner) || !sim.houses().contains_key(&owner) {
        return Err("saved sidebar owner differs from the loaded current house".into());
    }
    let ares = rules.ares();
    let mut seen = std::collections::HashSet::new();
    let mut strips: [Vec<Cameo>; 4] = std::array::from_fn(|_| Vec::new());
    let mut factory_links = HashMap::new();
    for (index, identities) in saved_strips.into_iter().enumerate() {
        // One deadline per entry, then at most the native strip's empty
        // records ([`CameoStrips::saved_flash`]).
        let deadlines = flash_deadlines[index].len();
        if deadlines < identities.len()
            || deadlines
                > identities
                    .len()
                    .max(cameo_order::STRIP_RECORDS)
        {
            return Err(format!(
                "saved sidebar strip {index} has mismatched flash deadlines"
            ));
        }
        if request_states[index].len() != identities.len() {
            return Err(format!(
                "saved sidebar strip {index} has mismatched request states"
            ));
        }
        if saved_factory_links[index].len() != identities.len() {
            return Err(format!(
                "saved sidebar strip {index} has mismatched Factory links"
            ));
        }
        if request_states[index].iter().any(|state| *state > 2) {
            return Err(format!(
                "saved sidebar strip {index} has an invalid request state"
            ));
        }
        // AddCameo admits one entry past 75 (cameo_order.rs); an Ares strip is
        // unbounded (Ares.dll 1002C160, hook 0x6A63B7).
        if strip_rejects_entry(identities.len().saturating_sub(1), ares) {
            return Err(format!(
                "saved sidebar strip {index} exceeds native admission capacity"
            ));
        }
        for (slot, id) in identities.into_iter().enumerate() {
            if matches!(id, CameoId::SuperWeapon(_)) && request_states[index][slot] != 0 {
                return Err("saved SuperWeapon cameo has a production request".into());
            }
            if !seen.insert(id) {
                return Err(format!("duplicate saved sidebar identity {id:?}"));
            }
            let item = match id {
                CameoId::Object(type_id) => sim
                    .interner()
                    .try_resolve(type_id)
                    .and_then(|name| rules.object(name))
                    .and_then(|kind| {
                        object_cameo(
                            sim,
                            rules,
                            None,
                            owner,
                            type_id,
                            false,
                            sim.cost_of(owner, kind, rules),
                        )
                    }),
                CameoId::SuperWeapon(type_id) => super_cameo(sim, rules, None, type_id),
            }
            .ok_or_else(|| format!("unknown saved sidebar identity {id:?}"))?;
            if item.tab.tab_index() != index {
                return Err(format!(
                    "saved sidebar identity {id:?} belongs on another strip"
                ));
            }
            if let Some(visit) = saved_factory_links[index][slot] {
                let CameoId::Object(type_id) = id else {
                    return Err("saved SuperWeapon cameo has a Factory link".into());
                };
                let kind = rules
                    .object(sim.interner().resolve(type_id))
                    .expect("saved object identity validated above");
                if visit.type_id != type_id
                    || visit.category != crate::sim::production::category_for_object(kind)
                    || SidebarTab::for_category(visit.category).tab_index()
                        != index
                    || !sim
                        .production()
                        .factories()
                        .view(owner, visit.category)
                        .is_some_and(|factory| {
                            factory.construction_order() == visit.construction_order
                        })
                {
                    return Err(format!(
                        "saved sidebar identity {id:?} has an invalid Factory link"
                    ));
                }
                factory_links.insert(
                    type_id,
                    CameoFactoryLink {
                        owner,
                        category: visit.category,
                        construction_order: visit.construction_order,
                    },
                );
            }
            strips[index].push(item);
        }
    }
    // Load_Game_From_File 67E68F -> TabClass Init 6D03A0 -> SidebarClass Init
    // 6A5310 -> ToggleSidebar 6A7D70 (0, then 1): every strip shows its top row.
    let mut strips = CameoStrips::from_retained(strips, [0; 4]);
    strips.restore_flash(flash_deadlines, redraw_until);
    strips.restore_requests(request_states, sim.session().binary_frame() as i32);
    Ok(Some(PreparedSidebarOrder {
        owner,
        strips,
        factory_links,
        prediction_categories,
        active_tab,
        #[cfg(feature = "phobos")]
        sw_sidebar_expanded,
    }))
}


#[cfg(all(test, tests_sim_p_s))]
mod cameo_order_tests;

/// The sidebar part of the phase 5 `seat_interface_parity` suite.
#[cfg(all(test, tests_sim_p_s))]
pub(crate) fn parity_corpus() {
    cameo_order_tests::parity_corpus();
}

#[cfg(all(test, tests_sim_p_s))]
mod seat_sidebar_tests;
