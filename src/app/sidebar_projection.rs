//! Retained, app-owned sidebar view for the in-game sidebar.
//!
//! The per-player sidebar state and its decisions live in
//! `sim::seat_sidebar` (tab, scroll, cameo order, requests, Factory links,
//! prediction gates, ready buildings and clicks). This module keeps only the
//! presentation wrapper: the retained `SidebarView`, its revisions, the
//! per-frame hit regions and the drawn-state write. Membership, order and
//! layout change at the explicit simulation, input, resize and
//! match-replacement transitions that rebuild the view.
use crate::sim::seat_sidebar::SidebarTab;

use std::collections::HashMap;
use std::sync::Arc;

use crate::rules::ruleset::RuleSet;
use crate::sim::intern::InternedId;
use crate::sim::production::{BuildOption, QueueItemView, ReadyBuildingView};
use crate::sim::seat_sidebar::{
    Cameo, CameoFactoryLink, CameoStrips, CreditTick, SeatSidebar, SidebarTypes, cameo_candidates,
};
use crate::sim::superweapon::SuperWeaponView;
use crate::sim::world::Simulation;
use crate::ui::sidebar::gadget_flash::SidebarGadgetState;
use crate::ui::sidebar::{ArmedSidebarEntry, SidebarChromeLayoutSpec, SidebarView};

#[derive(Debug, Default)]
pub(crate) struct SidebarProjectionState {
    pub(crate) model: SeatSidebar,
    current_view: Option<SidebarView>,
    /// Counts changes of `current_view`, so a standing picture can tell its
    /// sidebar is unchanged without keeping a copy (`redraw_gate`).
    view_revision: u64,
    /// Changes when a projected control moves, appears or changes which
    /// pointer events it accepts.
    placement_revision: u64,
    /// The minimap gets its aperture from the layout spec. The command bar
    /// gets its button sizes from the side's art.
    placement_surface: Option<(crate::ui::sidebar::Rect, crate::ui::sidebar::SidebarTheme)>,
    /// The cameo candidates of one frame's inputs, for the owner and the
    /// right strip's superweapons they were derived with.
    kept_cameos: Option<KeptCameos>,
    /// What `current_view` was built from, while it stands for those inputs.
    view_basis: Option<ViewBasis>,
}

/// What a refresh builds the view from besides the projection's own strips
/// and Factory links: the layout, the gadgets, the credits shown and the
/// [`SidebarSimInputs`] of one world revision. The cameo atlas is installed
/// with a new world and its rules (`loading::transitions`), so it never
/// changes under one [`SidebarSimInputs`].
#[derive(Debug)]
pub(crate) struct SidebarViewInputs {
    pub(crate) spec: SidebarChromeLayoutSpec,
    /// The frame the sidebar lays out on.
    pub(crate) frame: crate::ui::sidebar::SidebarFrame,
    pub(crate) tab: SidebarTab,
    pub(crate) credits: i32,
    /// Compared by identity: each frame (`presentation::frame`) derives its
    /// own.
    pub(crate) sim: Arc<SidebarSimInputs>,
    /// Tab, Repair, Sell, scroll down, scroll up and the two top buttons.
    pub(crate) button_sizes: [Option<[f32; 2]>; 7],
    pub(crate) armed: Option<ArmedSidebarEntry>,
    /// The right strip's superweapons.
    pub(crate) supers: Vec<SuperWeaponView>,
    pub(crate) gadgets: SidebarGadgetState,
    /// The grids of build pictures the side's layout adds, each with the
    /// row it is scrolled to.
    pub(crate) grids: Vec<crate::ui::sidebar::AddedGrid>,
}

impl PartialEq for SidebarViewInputs {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.sim, &other.sim)
            && self.spec == other.spec
            && self.frame == other.frame
            && self.tab == other.tab
            && self.credits == other.credits
            && self.button_sizes == other.button_sizes
            && self.armed == other.armed
            && self.supers == other.supers
            && self.gadgets == other.gadgets
            && self.grids == other.grids
    }
}

/// The inputs of a built view, with the strips and Factory links it was
/// built and drawn from.
#[derive(Debug)]
struct ViewBasis {
    inputs: SidebarViewInputs,
    cameos: Option<(InternedId, CameoStrips)>,
    factory_links: HashMap<InternedId, CameoFactoryLink>,
}

/// What one projection refresh reads from the simulation for the local owner,
/// captured with each frame (`presentation::frame`), which a pass that only
/// republishes the view reuses. The build options are those of the object
/// types the sidebar asks ([`SidebarTypes`]), not of every rules type.
#[derive(Debug, PartialEq)]
pub(crate) struct SidebarSimInputs {
    pub(crate) build_options: Vec<BuildOption>,
    pub(crate) queue_items: Vec<QueueItemView>,
    pub(crate) ready_buildings: Vec<ReadyBuildingView>,
    pub(crate) credits: i32,
    pub(crate) power_produced: i32,
    pub(crate) power_drained: i32,
    pub(crate) sw_views: Vec<SuperWeaponView>,
    /// The observer strip's Houses while the local player is an observer
    /// ([`crate::app::presentation::observer_strip::observer_houses`]).
    pub(crate) observers: Option<Vec<crate::app::presentation::observer_strip::ObserverHouse>>,
}

impl SidebarSimInputs {
    pub(crate) fn derive(
        sim: &Simulation,
        rules: &RuleSet,
        owner: &str,
        types: &SidebarTypes,
    ) -> Self {
        use crate::sim::production;
        let (power_produced, power_drained) =
            production::power_balance_for_owner(sim, rules, owner);
        Self {
            build_options: production::build_options_for_types(sim, rules, owner, types.iter()),
            queue_items: production::queue_view_for_owner(sim, rules, owner),
            ready_buildings: production::ready_buildings_for_owner(
                sim.interner(),
                sim.production(),
                rules,
                owner,
            ),
            credits: crate::app::presentation::sidebar_render::counter_credits(sim, owner),
            power_produced,
            power_drained,
            sw_views: crate::sim::superweapon::superweapon_views_for_owner(
                sim,
                rules,
                &sim.interner().get(owner).unwrap_or_default(),
            ),
            observers: sim.interner().get(owner).and_then(|owner| {
                crate::app::presentation::observer_strip::observer_houses(sim, owner)
            }),
        }
    }
}

/// [`SidebarProjectionState::cameo_candidates`] kept for the frame inputs,
/// owner and superweapons they were derived from. Holding the inputs keeps
/// their identity from passing to a later frame's.
#[derive(Debug)]
struct KeptCameos {
    inputs: Arc<SidebarSimInputs>,
    owner: InternedId,
    supers: Vec<SuperWeaponView>,
    cameos: Arc<Vec<Cameo>>,
}

impl SidebarProjectionState {
    /// [`cameo_candidates`] of `inputs` and the right strip's `supers`, kept
    /// while the frame `inputs` came from and the owner hold.
    pub(crate) fn cameo_candidates(
        &mut self,
        sim: &Simulation,
        rules: &RuleSet,
        csf: Option<&crate::assets::csf_file::CsfFile>,
        owner: InternedId,
        inputs: &Arc<SidebarSimInputs>,
        supers: &[SuperWeaponView],
        reuse: bool,
    ) -> Arc<Vec<Cameo>> {
        let derive = || cameo_candidates(sim, rules, csf, owner, &inputs.build_options, supers);
        if reuse
            && let Some(kept) = &self.kept_cameos
            && Arc::ptr_eq(&kept.inputs, inputs)
            && kept.owner == owner
            && kept.supers.as_slice() == supers
        {
            if crate::sim::live_read_check_enabled() {
                assert_eq!(
                    *kept.cameos,
                    derive(),
                    "sidebar cameos changed within world revision {}",
                    sim.revision()
                );
            }
            return Arc::clone(&kept.cameos);
        }
        let cameos = Arc::new(derive());
        self.kept_cameos = Some(KeptCameos {
            inputs: Arc::clone(inputs),
            owner,
            supers: supers.to_vec(),
            cameos: Arc::clone(&cameos),
        });
        cameos
    }

    /// Read the retained view without changing credit cadence, targeting, or
    /// scroll state.
    pub(crate) fn view(&self) -> Option<&SidebarView> {
        self.current_view.as_ref()
    }

    /// Changes whenever the retained view does.
    pub(crate) fn view_revision(&self) -> u64 {
        self.view_revision
    }

    pub(crate) fn placement_revision(&self) -> u64 {
        self.placement_revision
    }

    /// The retained view while it is still the one at `revision`, so a reader
    /// that noted the revision can find that view again without a copy.
    pub(crate) fn view_at(&self, revision: u64) -> Option<&SidebarView> {
        self.view().filter(|_| self.view_revision == revision)
    }

    /// Whether the retained view was built from `inputs` and the strips and
    /// Factory links as they stand now, so that building it again would give
    /// an equal view. The per-pass gadget refresh then keeps it.
    pub(crate) fn view_holds_for(&self, inputs: &SidebarViewInputs) -> bool {
        self.view_basis.as_ref().is_some_and(|basis| {
            basis.inputs == *inputs && self.model.view_holds(&basis.cameos, &basis.factory_links)
        })
    }

    /// Retain a view just built from `inputs` and the current strips and
    /// Factory links.
    pub(crate) fn replace_built_view(&mut self, view: SidebarView, inputs: SidebarViewInputs) {
        let surface = (view.layout.minimap_rect(&inputs.spec), inputs.spec.theme);
        if self.placement_surface != Some(surface) {
            self.placement_surface = Some(surface);
            self.placement_revision = self.placement_revision.wrapping_add(1);
        }
        self.replace_view(Some(view));
        self.view_basis = Some(ViewBasis {
            inputs,
            cameos: self.model.retained_strips(),
            factory_links: self.model.retained_factory_links(),
        });
    }

    /// Retain `view`, or none. The model stands as it is: a view never
    /// changes it.
    pub(crate) fn replace_view(&mut self, view: Option<SidebarView>) {
        self.view_basis = None;
        if self.current_view != view {
            self.view_revision = self.view_revision.wrapping_add(1);
            if self
                .current_view
                .as_ref()
                .zip(view.as_ref())
                .is_none_or(|(old, new)| !same_hit_regions(old, new))
            {
                self.placement_revision = self.placement_revision.wrapping_add(1);
            }
        }
        self.current_view = view;
    }

    /// Write the core owner's drawn state into a built view.
    pub(crate) fn apply_cameo_states(
        &self,
        view: &mut SidebarView,
        sim: &Simulation,
        frame: &crate::app::presentation::frame::PresentationFrame,
        rules: &RuleSet,
        owner: InternedId,
        armed_building: Option<InternedId>,
    ) {
        let states = self
            .model
            .object_cameo_states(sim, rules, owner, armed_building, |type_id| {
                frame.scene.ui.cameo_draw_state(type_id)
            });
        // StripDraw6A99AC asks the retained Super every draw, even when no
        // Ready event or House recheck rebuilt the view.
        let supers = view
            .items
            .iter()
            .any(|item| item.is_superweapon)
            .then(|| crate::sim::superweapon::superweapon_views_for_owner(sim, rules, &owner));
        for item in &mut view.items {
            if item.is_superweapon {
                if let Some(sw) = supers.as_ref().and_then(|views| {
                    views.iter().find(|sw| {
                        item.super_weapon_section.as_deref().is_some_and(|section| {
                            sim.interner()
                                .resolve(sw.type_id)
                                .eq_ignore_ascii_case(section)
                        })
                    })
                }) {
                    item.enabled = sw.sidebar_enabled();
                    item.progress = sw.progress;
                    item.is_ready = sw.is_ready;
                    item.is_on_hold = !sw.is_online;
                    item.is_building_this_type = !sw.is_ready && sw.is_online && sw.progress > 0.0;
                    item.super_weapon_display = Some(sw.display);
                }
                continue;
            }
            let Some(type_id) = sim.interner().get(&item.type_id) else {
                continue;
            };
            let Some(state) = states
                .iter()
                .find(|(id, _)| *id == type_id)
                .map(|(_, s)| *s)
            else {
                continue;
            };
            item.enabled = state.enabled;
            item.at_build_limit = state.at_build_limit;
            item.progress = state.progress;
            item.is_ready = state.is_ready;
            item.is_building_this_type = state.is_building_this_type;
            item.is_held_this_type = state.is_held_this_type;
            item.is_on_hold = state.is_on_hold;
            item.is_armed = state.is_armed;
        }
    }

    /// The per-frame write: the core owner's drawn state into the retained
    /// view, without recomputing membership.
    pub(crate) fn refresh_cameo_draw_state(
        &mut self,
        sim: &Simulation,
        frame: &crate::app::presentation::frame::PresentationFrame,
        rules: &RuleSet,
        owner: InternedId,
        armed_building: Option<InternedId>,
    ) {
        let Some(mut view) = self.current_view.take() else {
            return;
        };
        self.view_basis = None;
        self.apply_cameo_states(&mut view, sim, frame, rules, owner, armed_building);
        self.current_view = Some(view);
        // Committed frames only; the world revision moves with them anyway.
        self.view_revision = self.view_revision.wrapping_add(1);
    }

    /// No local player's sidebar at all (no owner, world or frame to show):
    /// no view, and the model starts over as at a scenario's first
    /// projection.
    pub(crate) fn clear(&mut self) {
        self.replace_view(None);
        self.model.reset_cameo_seed();
    }
}

/// The part of the sidebar view used by `app::input::chrome_input::places`.
/// A cameo keeps its hit region even when its drawn availability changes.
fn same_hit_regions(a: &SidebarView, b: &SidebarView) -> bool {
    let scroll = |button: &crate::ui::sidebar::SidebarScrollButton| (button.rect, button.disabled);
    let tab = |button: &crate::ui::sidebar::SidebarTabButton| (button.rect, button.disabled);
    let cameo = |item: &crate::ui::sidebar::SidebarItem| item.rect;
    a.repair_button.rect == b.repair_button.rect
        && a.sell_button.rect == b.sell_button.rect
        && scroll(&a.scroll_up_button) == scroll(&b.scroll_up_button)
        && scroll(&a.scroll_down_button) == scroll(&b.scroll_down_button)
        && a.top_buttons
            .iter()
            .map(scroll)
            .eq(b.top_buttons.iter().map(scroll))
        && a.tabs.iter().map(tab).eq(b.tabs.iter().map(tab))
        && a.items.iter().map(cameo).eq(b.items.iter().map(cameo))
}

/// The `[AudioVisual] CreditTicks` cue for one changed step, or `None` when
/// the list holds fewer than two names (`CreditsClass::Draw @ 0x004A2505`:
/// `CMP [Rules+0x6dc],2 / JL skip`). Index 0 while counting up, 1 while
/// counting down (`0x004A2520`/`0x004A252A`).
pub(crate) fn credit_tick_sound(credit_ticks: &[String], tick: CreditTick) -> Option<&str> {
    if credit_ticks.len() < 2 {
        return None;
    }
    Some(credit_ticks[usize::from(!tick.counting_up)].as_str())
}

#[cfg(all(test, tests_app))]
mod tests {
    use super::*;
    use crate::sim::production::ProductionCategory;
    use crate::sim::seat_sidebar::cameo_order::{CameoId, CameoKey, CameoRequestState};
    use crate::sim::seat_sidebar::{SidebarTab, object_cameo, prepare_saved_order};
    use crate::sim::world::LifecycleOutput;

    fn linked_strip_fixture() -> (
        crate::sim::world::Simulation,
        crate::rules::ruleset::RuleSet,
        InternedId,
        SidebarProjectionState,
    ) {
        let rules =
            crate::rules::ruleset::RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
                "[InfantryTypes]\n0=E1\n1=E2\n[VehicleTypes]\n0=MTNK\n\
                 [AircraftTypes]\n0=ORCA\n[E1]\nCost=100\nStrength=100\n\
                 [E2]\nCost=200\nStrength=100\n[MTNK]\nCost=200\nStrength=100\n\
                 [ORCA]\nCost=100\nStrength=100\nConsideredAircraft=no\n",
            ))
            .unwrap();
        let mut sim = crate::sim::world::Simulation::new();
        sim.intern_rule_type_ids(&rules);
        sim.resolve_type_handles(&rules);
        let owner = sim.intern("Americans");
        sim.houses_mut_for_test()
            .register(crate::sim::house_state::HouseState::new(
                owner, 0, None, true, 50_000, 10,
            ));
        sim.session_mut_for_test()
            .set_current_house_for_test(Some(owner));
        for (order, name) in ["E2", "MTNK", "ORCA"].into_iter().enumerate() {
            let id = sim.interner().get(name).unwrap();
            let kind = rules.object(name).unwrap();
            assert!(
                sim.production_mut_for_test()
                    .factories_mut_for_test()
                    .test_enqueue_kernel(
                        owner,
                        crate::sim::production::category_for_object(kind),
                        id,
                        order as u64,
                        kind.cost,
                    )
            );
        }
        let candidates: Vec<_> = ["E1", "E2", "ORCA", "MTNK"]
            .into_iter()
            .map(|name| {
                object_cameo(
                    &sim,
                    &rules,
                    None,
                    owner,
                    sim.interner().get(name).unwrap(),
                    true,
                    rules.object(name).unwrap().cost,
                )
                .unwrap()
            })
            .collect();
        let mut projection = SidebarProjectionState::default();
        projection
            .model
            .reconcile_fixture(owner, &candidates, 1, false);
        (sim, rules, owner, projection)
    }

    #[test]
    fn saved_links_preserve_retained_visit_order_and_old_cameo_associations() {
        for ares_way in [false, true] {
            let _ares = crate::rules::ares_switch::read_ares_way(ares_way);
            let (mut sim, rules, owner, mut projection) = linked_strip_fixture();
            for name in ["E1", "E2", "MTNK", "ORCA"] {
                let type_id = sim.interner().get(name).unwrap();
                let category =
                    crate::sim::production::category_for_object(rules.object(name).unwrap());
                let construction_order = sim
                    .production()
                    .factories()
                    .view(owner, category)
                    .unwrap()
                    .construction_order();
                projection.model.apply_lifecycle_output(
                    &LifecycleOutput::ProductionFactoryLinked {
                        owner,
                        type_id,
                        category,
                        construction_order,
                    },
                    Some(owner),
                    ares_way,
                );
            }
            let visits = projection
                .model
                .production_factory_visits(&sim, Some(owner));
            assert_eq!(
                visits
                    .iter()
                    .map(|visit| sim.interner().resolve(visit.type_id))
                    .collect::<Vec<_>>(),
                ["E1", "E2", "ORCA", "MTNK"]
            );
            assert_eq!(
                visits[0].construction_order, visits[1].construction_order,
                "an old E1 cameo still reaches the Infantry Factory now holding E2"
            );
            let e1 = visits[0].type_id;
            projection.model.cameo_strips_mut().unwrap().start_request(
                CameoId::Object(e1),
                0,
                None,
            );
            projection.model.clear_production_request(e1);
            assert!(projection.model.cameo_request(e1).is_none());
            let saved = projection.model.saved_order().unwrap();
            let bytes = crate::util::save_codec::serialize(&saved).unwrap();
            let roundtrip = crate::util::save_codec::deserialize(&bytes).unwrap();
            let prepared = prepare_saved_order(Some(roundtrip), &sim, &rules).unwrap();
            let mut restored = SidebarProjectionState::default();
            restored.model.restore_order(prepared);
            assert_eq!(
                restored.model.production_factory_visits(&sim, Some(owner)),
                visits
            );
            assert_eq!(restored.model.saved_order(), Some(saved.clone()));
            let mut invalid = saved.factory_links().clone();
            invalid[2][0].as_mut().unwrap().construction_order += 1;
            assert!(
                prepare_saved_order(Some(saved.with_factory_links(invalid)), &sim, &rules).is_err(),
                "load cannot install a stale or replacement Factory association"
            );
            let foreign = sim.intern("Russians");
            sim.session_mut_for_test()
                .set_current_house_for_test(Some(foreign));
            assert!(
                restored
                    .model
                    .production_factory_visits(&sim, sim.session().current_house())
                    .is_empty()
            );
        }
    }

    // The Infantry request mark falls through to the Vehicle one only without
    // Ares (FactoryClass flag fixes 1005CBD0/1005CB30/1005CBF0, hooks
    // 0x5005CC/0x50067C/0x5007BE).
    #[test]
    fn begin_attempt_clears_the_first_request_gate_without_discarding_failed_request() {
        use crate::sim::seat_sidebar::click::{CameoClick, CameoOrder};
        let rules =
            crate::rules::ruleset::RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
                "[InfantryTypes]\n0=E2\n[E2]\nCost=100\nStrength=100\n",
            ))
            .unwrap();
        let mut sim = crate::sim::world::Simulation::new();
        sim.intern_rule_type_ids(&rules);
        sim.resolve_type_handles(&rules);
        let owner = sim.intern("Russians");
        let other_owner = sim.intern("Americans");
        sim.houses_mut_for_test()
            .register(crate::sim::house_state::HouseState::new(
                owner, 1, None, true, 50_000, 10,
            ));
        sim.session_mut_for_test()
            .set_current_house_for_test(Some(owner));
        let e2 = sim.interner().get("E2").unwrap();
        let mut projection = SidebarProjectionState::default();
        let cameo = Cameo {
            id: CameoId::Object(e2),
            tab: SidebarTab::Infantry,
            available: true,
            key: CameoKey::Techno {
                own_side: true,
                considered_aircraft: false,
                naval: false,
                tech_level: 1,
                cost: 100,
                name: "E2".into(),
            },
        };
        projection
            .model
            .reconcile_cameos(owner, &[cameo.clone()], 3, &[e2], false);
        let produce = CameoClick {
            order: Some(CameoOrder::Produce),
            ..CameoClick::default()
        };
        projection
            .model
            .record_cameo_click(&sim, &rules, owner, e2, produce);
        assert_eq!(
            projection.model.cameo_request(e2),
            Some(CameoRequestState::Started)
        );
        assert!(
            projection
                .model
                .prediction_categories()
                .contains(&ProductionCategory::Infantry)
        );
        assert!(
            projection
                .model
                .prediction_categories()
                .contains(&ProductionCategory::Vehicle),
            "original Infantry mark falls through to its nonnaval Vehicle slot"
        );
        let saved = projection.model.saved_order().unwrap();
        let prepared = prepare_saved_order(Some(saved), &sim, &rules).unwrap();
        let mut loaded = SidebarProjectionState::default();
        loaded.model.restore_order(prepared);
        assert_eq!(
            loaded.model.prediction_categories(),
            projection.model.prediction_categories(),
            "HouseSave504080/Load503040 preserve the independent prediction gates"
        );
        projection.model.record_cameo_click(
            &sim,
            &rules,
            owner,
            e2,
            CameoClick {
                order: Some(CameoOrder::Suspend),
                ..CameoClick::default()
            },
        );
        projection
            .model
            .record_cameo_click(&sim, &rules, owner, e2, produce);
        assert_eq!(
            projection.model.cameo_request(e2),
            Some(CameoRequestState::Held),
            "another pending Left queues PRODUCE without reinitializing this first request"
        );
        projection.model.apply_lifecycle_output(
            &LifecycleOutput::ProductionBeginAttempted {
                owner: other_owner,
                category: ProductionCategory::Infantry,
                naval: false,
            },
            Some(owner),
            false,
        );
        assert!(
            projection
                .model
                .prediction_categories()
                .contains(&ProductionCategory::Infantry)
        );
        projection.model.apply_lifecycle_output(
            &LifecycleOutput::ProductionBeginAttempted {
                owner,
                category: ProductionCategory::Infantry,
                naval: false,
            },
            Some(owner),
            false,
        );
        assert!(projection.model.prediction_categories().is_empty());
        assert_eq!(
            projection.model.cameo_request(e2),
            Some(CameoRequestState::Held),
            "Begin clears its category gate before even a refused builder lookup"
        );
        projection
            .model
            .record_cameo_click(&sim, &rules, owner, e2, produce);
        assert_eq!(
            projection.model.cameo_request(e2),
            Some(CameoRequestState::Started),
            "a retained failed request must not stand in for the cleared first-request gate"
        );
        let clock = projection
            .model
            .cameo_strips()
            .request_clock(cameo.id)
            .unwrap();
        let mut repriced = cameo.clone();
        repriced.key = CameoKey::Techno {
            own_side: true,
            considered_aircraft: false,
            naval: false,
            tech_level: 1,
            cost: 300,
            name: "changed comparison key".into(),
        };
        projection
            .model
            .reconcile_cameos(owner, &[repriced], 3, &[], false);
        assert_eq!(
            projection.model.cameo_strips().request_clock(cameo.id),
            Some(clock),
            "ordinary key refresh preserves the retained request and clock"
        );
        let mut unavailable = cameo.clone();
        unavailable.available = false;
        projection.model.apply_lifecycle_output(
            &LifecycleOutput::SidebarRecalculated { owner },
            Some(owner),
            false,
        );
        projection
            .model
            .reconcile_cameos(owner, &[unavailable], 3, &[], false);
        assert!(
            projection.model.cameo_request(e2).is_none(),
            "actual membership removal discards the request"
        );
        for reset in 0..3 {
            projection.model.reset_cameo_seed();
            projection
                .model
                .reconcile_cameos(owner, &[cameo.clone()], 3, &[e2], false);
            projection
                .model
                .record_cameo_click(&sim, &rules, owner, e2, produce);
            match reset {
                0 => projection.model.reset_cameo_seed(),
                1 => projection.clear(),
                _ => {
                    projection.model.reconcile_cameos(
                        other_owner,
                        &[cameo.clone()],
                        3,
                        &[e2],
                        false,
                    );
                }
            }
            assert!(projection.model.cameo_request(e2).is_none());
            assert!(projection.model.prediction_categories().is_empty());
        }
    }

    /// Select6AB718..6AB73C sets House5005B0 only when Fetch_Factory 500510
    /// finds none; an idle Factory still starts the early clock.
    #[test]
    fn an_idle_factory_starts_the_clock_without_the_first_request_mark() {
        use crate::sim::seat_sidebar::click::{CameoClick, CameoOrder};
        let rules =
            crate::rules::ruleset::RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
                "[InfantryTypes]\n0=E2\n[E2]\nCost=100\nStrength=100\n",
            ))
            .unwrap();
        let mut sim = crate::sim::world::Simulation::new();
        sim.intern_rule_type_ids(&rules);
        sim.resolve_type_handles(&rules);
        let owner = sim.intern("Russians");
        sim.houses_mut_for_test()
            .register(crate::sim::house_state::HouseState::new(
                owner, 1, None, true, 50_000, 10,
            ));
        sim.session_mut_for_test()
            .set_current_house_for_test(Some(owner));
        let e2 = sim.interner().get("E2").unwrap();
        let factories = sim.production_mut_for_test().factories_mut_for_test();
        assert!(factories.test_enqueue_kernel(owner, ProductionCategory::Infantry, e2, 0, 100));
        let factory = factories
            .test_factory_mut(owner, ProductionCategory::Infantry)
            .unwrap();
        factory.set_object_for_test(None);
        factory.set_suspended_for_test(true);
        let mut projection = SidebarProjectionState::default();
        let cameo = Cameo {
            id: CameoId::Object(e2),
            tab: SidebarTab::Infantry,
            available: true,
            key: CameoKey::Techno {
                own_side: true,
                considered_aircraft: false,
                naval: false,
                tech_level: 1,
                cost: 100,
                name: "E2".into(),
            },
        };
        projection
            .model
            .reconcile_cameos(owner, &[cameo], 3, &[e2], false);
        let produce = CameoClick {
            order: Some(CameoOrder::Produce),
            ..CameoClick::default()
        };
        projection
            .model
            .record_cameo_click(&sim, &rules, owner, e2, produce);
        assert_eq!(
            projection.model.cameo_request(e2),
            Some(CameoRequestState::Started)
        );
        assert!(projection.model.prediction_categories().is_empty());
    }

    /// Original whole Sidebar6ABAD0→Strip6ABB60 clears both retained
    /// associations while preserving the Factory and the independent strip.
    /// This tests the private cache owner against executed native links;
    /// actual same-Factory promotion is covered by paid input integration.
    #[test]
    fn admitted_abandon_consumes_native_all_matching_factory_unlinks() {
        for ares_way in [false, true] {
            let _ares = crate::rules::ares_switch::read_ares_way(ares_way);
            let corpus: serde_json::Value = serde_json::from_str(crate::test_fixture::text(
                "tools/sidebar_oracle/cameo_order.json",
            ))
            .unwrap();
            let history = corpus["ready_building_histories"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| {
                    row["id"] == "rearmed_factory_sidebar_abandon_unlinks_all_retains_factory"
                })
                .unwrap();
            let step = history["steps"].as_array().unwrap().last().unwrap();
            assert_eq!(
                step["before"]["factory_registry"],
                step["after"]["factory_registry"]
            );
            let registry = step["before"]["factory_registry"].as_array().unwrap();
            let owner = crate::sim::intern::test_intern("Americans");
            let mut projection = SidebarProjectionState::default();
            let cameos: Vec<_> = step["before"]["sidebar_entries"]
                .as_object()
                .unwrap()
                .iter()
                .flat_map(|(tab, entries)| {
                    let tab = if tab == "0" {
                        SidebarTab::Building
                    } else {
                        SidebarTab::Defense
                    };
                    entries.as_array().unwrap().iter().map(move |entry| Cameo {
                        id: CameoId::Object(crate::sim::intern::test_intern(
                            entry["type"].as_str().unwrap(),
                        )),
                        tab,
                        available: true,
                        key: CameoKey::Techno {
                            own_side: true,
                            considered_aircraft: false,
                            naval: false,
                            tech_level: 0,
                            cost: 0,
                            name: String::new(),
                        },
                    })
                })
                .collect();
            projection.model.reconcile_fixture(owner, &cameos, 3, false);
            for (tab, entries) in step["before"]["sidebar_entries"].as_object().unwrap() {
                let category = match tab.as_str() {
                    "0" => ProductionCategory::Building,
                    "1" => ProductionCategory::Defense,
                    _ => {
                        assert!(entries.as_array().unwrap().is_empty());
                        continue;
                    }
                };
                for entry in entries.as_array().unwrap() {
                    let factory = registry
                        .iter()
                        .position(|factory| factory["id"] == entry["factory"])
                        .unwrap();
                    let _ = projection.model.apply_lifecycle_output(
                        &LifecycleOutput::ProductionFactoryLinked {
                            owner,
                            type_id: crate::sim::intern::test_intern(
                                entry["type"].as_str().unwrap(),
                            ),
                            category,
                            construction_order: factory as u64,
                        },
                        Some(owner),
                        ares_way,
                    );
                }
            }
            let target = registry
                .iter()
                .position(|factory| factory["id"] == step["inputs"]["factory"])
                .unwrap();
            let _ = projection.model.apply_lifecycle_output(
                &LifecycleOutput::ProductionFactoryUnlinked {
                    owner,
                    category: ProductionCategory::Building,
                    construction_order: target as u64,
                },
                Some(owner),
                ares_way,
            );
            for entries in step["after"]["sidebar_entries"]
                .as_object()
                .unwrap()
                .values()
            {
                for entry in entries.as_array().unwrap() {
                    let type_id = crate::sim::intern::test_intern(entry["type"].as_str().unwrap());
                    let actual = projection
                        .model
                        .factory_links()
                        .get(&type_id)
                        .map(|link| &registry[link.construction_order as usize]["id"]);
                    assert_eq!(
                        actual,
                        (!entry["factory"].is_null()).then_some(&entry["factory"]),
                        "{}",
                        entry["type"]
                    );
                }
            }
            assert_eq!(
                projection.model.retained_factory_links().len(),
                1,
                "the independent GAPILL association survives"
            );
        }
    }

    /// TabClass::LoadSHPs 0x006D02B0 zeroes the counter on every fresh
    /// scenario, even over the previous match's value for the same House, so
    /// a 10000 start rolls up from 0 by the 0x8F step cap with up ticks.
    #[test]
    fn fresh_scenario_counter_rolls_up_from_zero() {
        let mut projection = SidebarProjectionState::default();
        projection
            .model
            .displayed_credits_or_seed("Americans", 10_000);
        projection
            .model
            .start_scenario_credits_counter(Some("Americans"));
        assert_eq!(
            projection
                .model
                .displayed_credits_or_seed("Americans", 10_000),
            0
        );
        assert_eq!(
            projection.model.advance_credits("Americans", 10_000),
            Some(CreditTick { counting_up: true })
        );
        assert_eq!(
            projection
                .model
                .displayed_credits()
                .get("Americans")
                .copied(),
            Some(0x8F)
        );
    }

    /// GSI-09.01 §2.22: `CreditsClass::AI` raises `animating`/`counting_up`
    /// only on a step that changed the displayed value; `Draw` then plays
    /// `CreditTicks[0]` (up) / `[1]` (down) once per such step, and nothing on
    /// a settled counter, on the first observation, or with a short list.
    #[test]
    fn credit_tick_up_down_and_no_change() {
        let ticks = vec!["CreditUp".to_string(), "CreditDown".to_string()];
        let mut projection = SidebarProjectionState::default();
        // First observation seeds silently.
        assert_eq!(projection.model.advance_credits("Americans", 100), None);
        // Counting up.
        let up = projection.model.advance_credits("Americans", 900);
        assert_eq!(up, Some(CreditTick { counting_up: true }));
        assert_eq!(credit_tick_sound(&ticks, up.unwrap()), Some("CreditUp"));
        // Counting down.
        let down = projection.model.advance_credits("Americans", 0);
        assert_eq!(down, Some(CreditTick { counting_up: false }));
        assert_eq!(credit_tick_sound(&ticks, down.unwrap()), Some("CreditDown"));
        // Settle, then no change → no tick.
        while projection.model.advance_credits("Americans", 0).is_some() {}
        assert_eq!(
            projection
                .model
                .displayed_credits()
                .get("Americans")
                .copied(),
            Some(0)
        );
        assert_eq!(projection.model.advance_credits("Americans", 0), None);
        // A list shorter than two names never plays.
        let short = vec!["CreditUp".to_string()];
        assert_eq!(
            credit_tick_sound(&short, CreditTick { counting_up: true }),
            None
        );
        assert_eq!(
            credit_tick_sound(&[], CreditTick { counting_up: false }),
            None
        );
    }

    #[test]
    fn saved_credits_replace_warm_and_cold_counters_without_an_ai_step() {
        let mut saved = SeatSidebar::default();
        saved.displayed_credits_or_seed("Americans", 1000);
        saved.advance_credits("Americans", 0);
        let display = saved.saved_credits_counter("Americans");
        assert_ne!(display, Some(1000), "save during the counter's animation");

        let mut warm = SeatSidebar::default();
        warm.displayed_credits_or_seed("Americans", 50_000);
        warm.displayed_credits_or_seed("Russians", 2000);
        warm.restore_credits_counter(Some("Americans"), display);
        assert_eq!(warm.saved_credits_counter("Americans"), display);
        assert_eq!(warm.saved_credits_counter("Russians"), None);

        let mut cold = SeatSidebar::default();
        cold.restore_credits_counter(Some("Americans"), display);
        assert_eq!(
            cold.displayed_credits_or_seed("Americans", 1000),
            display.unwrap()
        );
        let next_tick = saved.advance_credits("Americans", 1000);
        assert_eq!(warm.advance_credits("Americans", 1000), next_tick);
        assert_eq!(cold.advance_credits("Americans", 1000), next_tick);
        assert_eq!(
            warm.saved_credits_counter("Americans"),
            saved.saved_credits_counter("Americans")
        );
        assert_eq!(
            cold.saved_credits_counter("Americans"),
            saved.saved_credits_counter("Americans")
        );

        // A save before the first observation must discard an outgoing cache.
        warm.restore_credits_counter(Some("Americans"), None);
        assert_eq!(warm.saved_credits_counter("Americans"), None);
        assert_eq!(warm.displayed_credits_or_seed("Americans", 1000), 1000);
    }
}
