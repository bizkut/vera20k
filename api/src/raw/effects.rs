//! The area effects and projectiles the seat's screen shows (RFC 0002
//! section 7, `ObservationRaw.effects` and `projectiles`).
//!
//! A kind is listed only when the simulation holds a queryable producer for
//! it (RFC 0002 open question 12): the lightning storm and the Psychic
//! Dominator states, radiation sites, the per-object Iron Curtain timer, the
//! Chronosphere's held placement anim, a nuclear missile in flight, and the
//! per-viewer gap cover plane. Psychic Reveal, the Genetic Mutator and the
//! EMP pulse are operations with an anim, not fields with a lifetime, so they
//! stay unlisted. Effect cells come from the seat's own read gate: a cell is
//! visible when `client_reads::cell_in_sight` says so, except the storm and
//! the Dominator, which the game announces to every player (their EVA lines
//! play on every client).

use vera20k_core::headless_scenario::HeadlessScenario;
use vera20k_core::map::resolved_terrain::ResolvedTerrainGrid;
use vera20k_core::sim::combat::area_damage_cells;
use vera20k_core::sim::ext_modules::client_reads::{self, ClientView};
use vera20k_core::sim::ext_modules::house_ref;
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::superweapon::invulnerability::{InvulnKind, is_invulnerable};
use vera20k_core::sim::world::Simulation;
use vera20k_core::util::lepton::lepton_to_cell;

use super::observe::{cell_point, owner_alliance};
use super::{Reader, seat_view};
use crate::proto;

/// The area effects the screen shows this reader can see, or that the game
/// announces to everyone.
pub(crate) fn effects(scenario: &HeadlessScenario, reader: Reader) -> Vec<proto::Effect> {
    let sim = scenario.sim();
    let view = seat_view(scenario, reader);
    let frame = sim.session().binary_frame() as i32;
    let mut effects = Vec::new();

    // `LightningStorm::IsActive @ 0x0053A100`; `EVA_LightningStormCreated` is
    // raised for every client (`0x006CCD81`).
    let storm = sim.lightning_storm();
    if let Some((rx, ry)) = storm.active_cell() {
        effects.push(area_effect(
            proto::EffectKind::LightningStorm,
            &view,
            sim,
            Some((rx, ry)),
            storm.owner(),
            storm.frames_left(frame),
        ));
    }

    // `PsyDom::Active @ 0x0053B400`: a status but Idle, the fade back
    // included; the launch plays its EVA line on every client.
    let dominator = sim.psychic_dominator();
    if dominator.status_number() != 0 {
        let (rx, ry) = dominator.cell();
        if let (Ok(rx), Ok(ry)) = (u16::try_from(rx), u16::try_from(ry)) {
            effects.push(area_effect(
                proto::EffectKind::PsychicDominator,
                &view,
                sim,
                Some((rx, ry)),
                dominator.owner(),
                None,
            ));
        }
    }

    // The Chronosphere's held ChronoPlacement anim (`SuperClass::Launch @
    // 0x006CC390` case 3), drawn over the clicked source cell.
    for (owner, cell) in sim.super_placement_cells() {
        if visible(&view, cell.0, cell.1) {
            effects.push(area_effect(
                proto::EffectKind::Chronosphere,
                &view,
                sim,
                Some(cell),
                Some(owner),
                None,
            ));
        }
    }

    // Per-object Iron Curtain timers (`TechnoClass+0x18C`); a curtained
    // object's cells are the cells the tint covers.
    for entity in sim.entities().values() {
        let state = entity.invulnerability.as_ref();
        if !is_invulnerable(state, sim.session().binary_frame()) {
            continue;
        }
        if state.is_some_and(|state| state.kind() != InvulnKind::IronCurtain) {
            continue;
        }
        let cell = (entity.position.rx(), entity.position.ry());
        if !visible(&view, cell.0, cell.1) {
            continue;
        }
        let frames_left = state.map(|state| state.timer().remaining(frame));
        effects.push(area_effect(
            proto::EffectKind::IronCurtain,
            &view,
            sim,
            Some(cell),
            Some(entity.owner()),
            frames_left,
        ));
    }

    // Radiation sites (`RadSiteClass`, `sim::radiation`): center, whole-cell
    // spread and frames left. Native keeps no owner on a site.
    for site in sim.radiation().sites() {
        let (rx, ry) = site.center();
        if !visible(&view, rx, ry) {
            continue;
        }
        let mut effect = area_effect(
            proto::EffectKind::RadiationSite,
            &view,
            sim,
            Some((rx, ry)),
            None,
            Some(site.remaining()),
        );
        effect.radius_cells = site.spread();
        effects.push(effect);
    }

    // A nuclear missile in flight: its nuke-maker warhead announces the
    // descending half, and its cell is the target the screen shows.
    effects.extend(nuclear_strike(
        &view,
        sim,
        &scenario.runtime.resources.rules,
    ));

    // Hostile gap cover: the per-viewer plane `FogState` publishes
    // (`FLAG_GAP_COVERED`).
    if let Reader::Seat(player_id) = reader
        && let Some(&house) = sim.houses().order().get(player_id as usize)
    {
        let mut cells = Vec::new();
        if let Some(terrain) = sim.resolved_terrain() {
            for (rx, ry) in terrain_cells(terrain) {
                if sim.fog().is_cell_gap_covered(house, rx, ry) {
                    cells.push(cell_point(rx, ry));
                }
            }
        }
        if !cells.is_empty() {
            effects.push(proto::Effect {
                kind: proto::EffectKind::GapGenerator as i32,
                cells,
                center: None,
                radius_cells: 0,
                owner: None,
                alliance: proto::Alliance::Enemy as i32,
                frames_left: None,
            });
        }
    }

    effects.sort_by(|a, b| {
        let cell = |effect: &proto::Effect| {
            effect
                .center
                .map_or((u32::MAX, u32::MAX), |cell| (cell.x, cell.y))
        };
        (a.kind, cell(a), a.owner).cmp(&(b.kind, cell(b), b.owner))
    });
    effects
}

/// The projectiles in the seat's sight, with type, position and owner.
pub(crate) fn projectiles(scenario: &HeadlessScenario, reader: Reader) -> Vec<proto::Projectile> {
    let sim = scenario.sim();
    let view = seat_view(scenario, reader);
    let mut projectiles = Vec::new();
    for projectile in sim.projectiles().iter().map(|(_, projectile)| projectile) {
        let position = projectile.position();
        let (Ok(rx), Ok(ry)) = (
            u16::try_from(lepton_to_cell(position.x)),
            u16::try_from(lepton_to_cell(position.y)),
        ) else {
            continue;
        };
        if !visible(&view, rx, ry) {
            continue;
        }
        let r#type = projectile
            .payload()
            .projectile_type()
            .and_then(|id| sim.interner().try_resolve(id))
            .unwrap_or_default()
            .to_owned();
        let owner = projectile
            .firer_house()
            .and_then(|house| sim.houses().index_of(house))
            .and_then(|index| u32::try_from(index).ok());
        projectiles.push(proto::Projectile {
            r#type,
            pos: Some(proto::Point {
                x: position.x,
                y: position.y,
                z: position.z,
            }),
            owner,
        });
    }
    projectiles.sort_by(|a, b| {
        let position = |projectile: &proto::Projectile| {
            projectile
                .pos
                .map_or((0, 0, 0), |pos| (pos.x, pos.y, pos.z))
        };
        (position(a), a.r#type.as_str()).cmp(&(position(b), b.r#type.as_str()))
    });
    projectiles
}

/// The nuclear strike a nuke-maker projectile is: its warhead announces the
/// descending half (`[Warheads] NukeMaker=yes`), and the missile's cell is
/// the target the screen shows.
fn nuclear_strike(
    view: &ClientView<'_>,
    sim: &Simulation,
    rules: &vera20k_core::rules::ruleset::RuleSet,
) -> Vec<proto::Effect> {
    let mut strikes = Vec::new();
    for projectile in sim.projectiles().iter().map(|(_, projectile)| projectile) {
        let Some(warhead) = sim
            .interner()
            .warhead_type(projectile.payload().warhead, rules)
        else {
            continue;
        };
        if !warhead.nuke_maker {
            continue;
        }
        let position = projectile.position();
        let (Ok(rx), Ok(ry)) = (
            u16::try_from(lepton_to_cell(position.x)),
            u16::try_from(lepton_to_cell(position.y)),
        ) else {
            continue;
        };
        if !visible(view, rx, ry) {
            continue;
        }
        let mut effect = area_effect(
            proto::EffectKind::NuclearStrike,
            view,
            sim,
            Some((rx, ry)),
            projectile.firer_house(),
            None,
        );
        effect.radius_cells = warhead.cell_spread_f64.max(0.0) as i32;
        strikes.push(effect);
    }
    strikes
}

/// One effect with a center, owner and relation; the cells a finite area
/// covers are left to the reader of `radius_cells`.
fn area_effect(
    kind: proto::EffectKind,
    view: &ClientView<'_>,
    sim: &Simulation,
    center: Option<(u16, u16)>,
    owner: Option<InternedId>,
    frames_left: Option<i32>,
) -> proto::Effect {
    let (owner, alliance) = match owner.and_then(|owner| sim.houses().index_of(owner)) {
        Some(index) => (
            u32::try_from(index).ok(),
            owner_alliance(view, house_ref(index)),
        ),
        None => (None, proto::Alliance::Unspecified as i32),
    };
    proto::Effect {
        kind: kind as i32,
        cells: Vec::new(),
        center: center.map(|(rx, ry)| cell_point(rx, ry)),
        radius_cells: 0,
        owner,
        alliance,
        frames_left,
    }
}

/// The cells a nuclear strike covers from `center`: the damage owner's own
/// `area_damage_cells` walk for the warhead's `CellSpread`, so a stock game
/// and an Ares game paint what `Apply_area_damage` damages (band 11 and wider
/// bands differ under Ares). Off-map cells are dropped.
fn nuclear_area_cells(
    center: (u16, u16),
    cell_spread: f64,
    ares: bool,
    on_map: &impl Fn(u16, u16) -> bool,
) -> Vec<(u16, u16)> {
    let offset = |value: u16, delta: i16| -> Option<u16> {
        i32::from(value)
            .checked_add(i32::from(delta))?
            .try_into()
            .ok()
    };
    area_damage_cells(cell_spread, ares)
        .filter_map(|(dx, dy)| {
            let (Some(rx), Some(ry)) = (offset(center.0, dx), offset(center.1, dy)) else {
                return None;
            };
            on_map(rx, ry).then_some((rx, ry))
        })
        .collect()
}

/// The cells an effect covers for the spatial `effects` layer, using the
/// same sim owner that decides its area: gap cover carries its cells, a
/// radiation site the square its own field level is positive in
/// (`RadiationState::cell_level` over the site's spread), a nuclear strike
/// the warhead's damage area (`area_damage_cells`, the same owner
/// `Apply_area_damage` walks, Ares band 11 and wider bands included), and
/// every other effect only its centre cell (no owner area shape). Off-map
/// cells are dropped.
pub(crate) fn effect_area_cells(
    scenario: &HeadlessScenario,
    effect: &proto::Effect,
) -> Vec<(u16, u16)> {
    if !effect.cells.is_empty() {
        return explicit_cells(effect);
    }
    let Some(center) = effect
        .center
        .as_ref()
        .and_then(|cell| Some((u16::try_from(cell.x).ok()?, u16::try_from(cell.y).ok()?)))
    else {
        return Vec::new();
    };
    let sim = &scenario.sim();
    let terrain = sim.resolved_terrain();
    let on_map = |rx: u16, ry: u16| terrain.is_none_or(|terrain| terrain.cell(rx, ry).is_some());
    let offset = |value: u16, delta: i16| -> Option<u16> {
        i32::from(value)
            .checked_add(i32::from(delta))?
            .try_into()
            .ok()
    };
    match proto::EffectKind::try_from(effect.kind).unwrap_or(proto::EffectKind::Unspecified) {
        proto::EffectKind::RadiationSite => {
            let Some(site) = sim.radiation().site_at(center) else {
                return vec![center];
            };
            let spread = site.spread().clamp(0, i32::from(i16::MAX));
            let mut cells = Vec::new();
            for dy in -spread..=spread {
                for dx in -spread..=spread {
                    let (Some(rx), Some(ry)) =
                        (offset(center.0, dy as i16), offset(center.1, dx as i16))
                    else {
                        continue;
                    };
                    if on_map(rx, ry) && sim.radiation().cell_level((rx, ry)) > 0.0 {
                        cells.push((rx, ry));
                    }
                }
            }
            if cells.is_empty() {
                vec![center]
            } else {
                cells
            }
        }
        proto::EffectKind::NuclearStrike => {
            let rules = &scenario.runtime.resources.rules;
            let mut cells = Vec::new();
            for projectile in sim.projectiles().iter().map(|(_, projectile)| projectile) {
                let position = projectile.position();
                let target = (
                    u16::try_from(lepton_to_cell(position.x)).ok(),
                    u16::try_from(lepton_to_cell(position.y)).ok(),
                );
                if target != (Some(center.0), Some(center.1)) {
                    continue;
                }
                let Some(warhead) = sim
                    .interner()
                    .warhead_type(projectile.payload().warhead, rules)
                else {
                    continue;
                };
                if !warhead.nuke_maker {
                    continue;
                }
                cells = nuclear_area_cells(center, warhead.cell_spread_f64, rules.ares(), &on_map);
                break;
            }
            if cells.is_empty() {
                vec![center]
            } else {
                cells
            }
        }
        _ => vec![center],
    }
}

/// The cells an effect already names (gap cover), as coordinates; a cell
/// past `u16` is dropped.
fn explicit_cells(effect: &proto::Effect) -> Vec<(u16, u16)> {
    effect
        .cells
        .iter()
        .filter_map(|cell| Some((u16::try_from(cell.x).ok()?, u16::try_from(cell.y).ok()?)))
        .collect()
}

/// Whether this reader can see cell (`rx`, `ry`): the gate's own cell-sight
/// decision (a spectator with the whole map sees every cell).
fn visible(view: &ClientView<'_>, rx: u16, ry: u16) -> bool {
    client_reads::cell_in_sight(view, rx, ry)
}

/// The map's cells, row by row.
fn terrain_cells(terrain: &ResolvedTerrainGrid) -> impl Iterator<Item = (u16, u16)> + '_ {
    (0..terrain.height()).flat_map(move |ry| (0..terrain.width()).map(move |rx| (rx, ry)))
}

#[cfg(test)]
mod effect_area_tests {
    use super::*;

    /// An effect that already carries its cells (the gap plane) keeps exactly
    /// those cells; off-`u16` coordinates are dropped.
    #[test]
    fn an_explicit_effect_area_keeps_its_cells() {
        let effect = proto::Effect {
            kind: proto::EffectKind::GapGenerator as i32,
            cells: vec![
                proto::CellPoint { x: 3, y: 4 },
                proto::CellPoint { x: 5, y: 6 },
                proto::CellPoint {
                    x: u32::from(u16::MAX) + 1,
                    y: 1,
                },
            ],
            center: None,
            radius_cells: 0,
            owner: None,
            alliance: 0,
            frames_left: None,
        };
        assert_eq!(explicit_cells(&effect), vec![(3, 4), (5, 6)]);
    }

    /// A nuclear area is the damage owner's own cell walk, so an Ares game at
    /// spread band 11 paints the fixed ring set, not the stock sweep's
    /// duplicate/missing cells.
    #[test]
    fn a_nuclear_area_uses_the_damage_owners_cells_under_ares_band_11() {
        use std::collections::BTreeSet;

        use vera20k_core::sim::combat::area_damage_cells;

        let center = (20u16, 20u16);
        let spread = 11.0_f64;
        let center_cell = |dx: i16, dy: i16| -> Option<(u16, u16)> {
            Some((
                u16::try_from(i32::from(center.0) + i32::from(dx)).ok()?,
                u16::try_from(i32::from(center.1) + i32::from(dy)).ok()?,
            ))
        };
        let painted: BTreeSet<(u16, u16)> = nuclear_area_cells(center, spread, true, &|_, _| true)
            .into_iter()
            .collect();
        let expected: BTreeSet<(u16, u16)> = area_damage_cells(spread, true)
            .filter_map(|(dx, dy)| center_cell(dx, dy))
            .collect();
        assert_eq!(
            painted, expected,
            "the layer paints the damage owner's cells"
        );

        let stock: BTreeSet<(u16, u16)> = area_damage_cells(spread, false)
            .filter_map(|(dx, dy)| center_cell(dx, dy))
            .collect();
        assert_ne!(
            expected, stock,
            "Ares band 11 differs from the stock sweep, so a stock implementation fails"
        );
        let stock_painted: BTreeSet<(u16, u16)> =
            nuclear_area_cells(center, spread, false, &|_, _| true)
                .into_iter()
                .collect();
        assert_eq!(
            stock_painted, stock,
            "without Ares the stock sweep is the area"
        );
    }
}
