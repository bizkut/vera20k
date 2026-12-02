//! Seat sidebar facts and the shared simulation's strip pass.

use super::sidebar_fact_house;
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::production::ProductionCategory;
use crate::sim::scenario_session::ScenarioGameMode;
use crate::sim::world::{FrameEffects, Simulation};

fn rules() -> RuleSet {
    RuleSet::from_ini(&IniFile::from_str(
        "[InfantryTypes]\n0=E1\n[E1]\nCost=100\nStrength=100\n",
    ))
    .unwrap()
}

/// A lockstep match's strip recalculation belongs to the owner's own client:
/// the shared pass generates its ABANDONs only for the local command house,
/// while the non-mutating sidebar facts reach every human seat.
#[test]
fn only_the_local_command_house_generates_strip_abandons() {
    let rules = rules();
    let mut sim = Simulation::new();
    sim.intern_rule_type_ids(&rules);
    sim.resolve_type_handles(&rules);
    let host = sim.intern("Americans");
    let guest = sim.intern("Russians");
    for (house, index) in [(host, 0), (guest, 1)] {
        sim.houses_mut_for_test()
            .register(crate::sim::house_state::HouseState::new(
                house, index, None, true, 50_000, 10,
            ));
    }
    sim.session_mut_for_test()
        .set_current_house_for_test(Some(host));
    sim.session_mut_for_test()
        .set_game_mode(ScenarioGameMode::Lan);
    assert!(sidebar_fact_house(sim.session(), sim.houses(), guest));
    let e1 = sim.interner().get("E1").unwrap();
    assert!(
        sim.production_mut_for_test()
            .factories_mut_for_test()
            .test_enqueue_kernel(guest, ProductionCategory::Infantry, e1, 0, 100)
    );
    let recheck = |sim: &mut Simulation| {
        sim.houses_mut_for_test()
            .get_mut(&guest)
            .expect("the guest house")
            .request_tech_recheck();
        let mut effects = FrameEffects::default();
        sim.recheck_house_tech_tree(guest, &rules, &mut effects)
    };
    // The host's process runs the guest's facts but never its commands.
    assert!(recheck(&mut sim).is_empty());
    // The guest's own client generates its ABANDONs.
    sim.session_mut_for_test()
        .set_current_house_for_test(Some(guest));
    assert!(!recheck(&mut sim).is_empty());
}
