//! The RFC 0002 mini-games (section 23): one simulation module for every
//! mini-game map. The map names its game and its play area in
//! `[VeraMiniGame]`:
//!
//! ```ini
//! [VeraMiniGame]
//! Game=MoveToBeacon   ; which game
//! Left=21             ; the play area: the cells the module uses, all in
//! Top=21              ; the map's playfield (`tools.minigame_maps`)
//! Width=22
//! Height=22
//! ```
//!
//! The match is a Skirmish of the agent's house against one computer. At the
//! start the module sets up the game and removes both houses' starting
//! objects. A `Defeat` decision vetoes the computer's defeat, so the match
//! runs until the environment's episode length or the agent's own defeat (its
//! last unit gone). From then on the module keeps the agent's house score
//! (`Action::set_score`) to the game's own tally every frame.
#![no_std]

use core::sync::atomic::{AtomicI64, Ordering::Relaxed};

use vera20k_sdk::prelude::*;

/// The key of the `Defeat` decision trigger.
const ON_DEFEAT: i32 = 1;

/// The games, in the order `Game=` names them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Game {
    MoveToBeacon = 1,
    CollectCrates = 2,
    FindAndDefeatDogs = 3,
    DefeatRhinos = 4,
    DefeatConscriptsAndTerrorists = 5,
    CollectOre = 6,
    BuildGIs = 7,
}

const GAMES: [(&str, Game); 7] = [
    ("MoveToBeacon", Game::MoveToBeacon),
    ("CollectCrates", Game::CollectCrates),
    ("FindAndDefeatDogs", Game::FindAndDefeatDogs),
    ("DefeatRhinos", Game::DefeatRhinos),
    (
        "DefeatConscriptsAndTerrorists",
        Game::DefeatConscriptsAndTerrorists,
    ),
    ("CollectOre", Game::CollectOre),
    ("BuildGIs", Game::BuildGIs),
];

// The module's state lives in its memory, which saves and checkpoints keep.
static GAME: AtomicI64 = AtomicI64::new(0);
static SEAT: AtomicI64 = AtomicI64::new(0);
static ENEMY: AtomicI64 = AtomicI64::new(0);
static NEUTRAL: AtomicI64 = AtomicI64::new(0);
static AREA: [AtomicI64; 4] = [const { AtomicI64::new(0) }; 4];
static SCORE: AtomicI64 = AtomicI64::new(0);
/// The agent's units, and the enemies, alive at the previous frame.
static OWN: AtomicI64 = AtomicI64::new(0);
static FOES: AtomicI64 = AtomicI64::new(0);
/// CollectOre: the bales the miners carried at the previous frame, and the
/// credits a bale of the field's ore is worth.
/// Each agent miner's cargo on the last frame, as (handle, bales) pairs,
/// for up to `MINERS` miners.
const MINERS: usize = 16;
static MINER_CARGO: [AtomicI64; 2 * MINERS] = [const { AtomicI64::new(0) }; 2 * MINERS];
static BALE_VALUE: AtomicI64 = AtomicI64::new(0);
/// The last frame the counters are set rather than scored: the start frame
/// and the next.
static PRIMED: AtomicI64 = AtomicI64::new(i64::MAX);

fn ld(a: &AtomicI64) -> i64 {
    a.load(Relaxed)
}

fn st(a: &AtomicI64, value: i64) {
    a.store(value, Relaxed);
}

/// A cell reaches its marker within this many leptons (a cell and a half:
/// a marker's own cell cannot be entered).
const REACH: i64 = 384;
/// Markers in `CollectCrates`.
const MARKERS: usize = 20;
/// The marker object: a parked civilian car of the neutral house.
const MARKER: &str = "CAR";
const GI: &str = "E1";

fn game() -> Option<Game> {
    let value = ld(&GAME);
    GAMES
        .iter()
        .map(|&(_, game)| game)
        .find(|&game| game as i64 == value)
}

fn seat() -> House {
    House(ld(&SEAT))
}

fn enemy() -> House {
    House(ld(&ENEMY))
}

fn neutral() -> House {
    House(ld(&NEUTRAL))
}

fn techno(name: &str) -> TypeRef {
    match TypeRef::techno_type(name) {
        Ok(kind) => kind,
        Err(_) => fail("mini-game: a type it needs is not in these rules"),
    }
}

/// An `[VeraMiniGame]` number.
fn key(name: &str) -> i64 {
    let mut buf = [0u8; 32];
    match Rules::get("VeraMiniGame", name, &mut buf) {
        Ok(text) => {
            parse(text).unwrap_or_else(|| fail("mini-game: a [VeraMiniGame] number is malformed"))
        }
        Err(_) => fail("mini-game: the map's [VeraMiniGame] lacks a key"),
    }
}

fn parse(text: &str) -> Option<i64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut value: i64 = 0;
    for byte in text.bytes() {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(i64::from(byte - b'0'))?;
    }
    Some(value)
}

/// A random cell of the play area's columns `from..to` (fractions of its
/// width in sixths), anywhere in its height.
fn random_cell(from: i64, to: i64) -> Cell {
    let (left, top, width, height) = (ld(&AREA[0]), ld(&AREA[1]), ld(&AREA[2]), ld(&AREA[3]));
    let lo = left + width * from / 6;
    let hi = left + (width * to / 6 - 1).max(width * from / 6);
    let x = random(lo as i32, hi as i32);
    let y = random(top as i32, (top + height - 1) as i32);
    Cell::at(x as u16, y as u16)
}

/// One object of `kind` for `house` at `cell`, or the nearest free cell of
/// the play area.
fn spawn(kind: TypeRef, house: House, cell: Cell) -> Techno {
    let (left, top, width, height) = (ld(&AREA[0]), ld(&AREA[1]), ld(&AREA[2]), ld(&AREA[3]));
    for radius in 0i32..6 {
        for dx in -radius..=radius {
            for dy in -radius..=radius {
                if dx.abs() != radius && dy.abs() != radius {
                    continue;
                }
                let x = i64::from(cell.x()) + i64::from(dx);
                let y = i64::from(cell.y()) + i64::from(dy);
                if x < left || y < top || x >= left + width || y >= top + height {
                    continue;
                }
                if let Ok(made) = Action::create_object(Cell::at(x as u16, y as u16), kind, house) {
                    return made;
                }
            }
        }
    }
    Techno(NO_HANDLE)
}

/// Each object of `house` (of `kind`, when given), page by page.
fn each(house: House, kind: Option<TypeRef>, mut visit: impl FnMut(Techno)) {
    let mut find = Find::objects().owned_by(house);
    if let Some(kind) = kind {
        find = find.of_type(kind);
    }
    let mut page = [0i64; 64];
    let mut after = 0;
    loop {
        let Ok((count, next)) = find.page(&mut page, after) else {
            return;
        };
        for &object in &page[..count] {
            visit(Techno(object));
        }
        if next == 0 {
            return;
        }
        after = next;
    }
}

fn count(house: House, kind: Option<TypeRef>) -> i64 {
    let mut total = 0;
    each(house, kind, |_| total += 1);
    total
}

fn position(object: Techno) -> Option<(i64, i64)> {
    Some((
        vera20k_sdk::get(object, Prop::X).ok()?,
        vera20k_sdk::get(object, Prop::Y).ok()?,
    ))
}

fn near(a: (i64, i64), b: (i64, i64), within: i64) -> bool {
    let (dx, dy) = (a.0 - b.0, a.1 - b.1);
    dx * dx + dy * dy <= within * within
}

/// The houses the game plays: the agent's (the human one), the computer's
/// (the first other house that starts with objects) and the neutral one.
fn find_houses() {
    let mut houses = Find::houses();
    let mut page = [0i64; 32];
    let Ok((count, _)) = houses.page(&mut page, 0) else {
        fail("mini-game: the houses cannot be listed");
    };
    for &house in &page[..count] {
        let house = House(house);
        let human = vera20k_sdk::get(house, Prop::IsHuman).unwrap_or(0) != 0;
        if human && ld(&SEAT) == 0 {
            st(&SEAT, house.0);
            continue;
        }
        let mut buf = [0u8; 32];
        let country = vera20k_sdk::get(house, Prop::Country)
            .ok()
            .and_then(|reference| {
                vera20k_sdk::name_of(NameKind::Country, TypeRef(reference).id(), &mut buf).ok()
            });
        if country == Some("Neutral") && ld(&NEUTRAL) == 0 {
            st(&NEUTRAL, house.0);
        } else if !human && ld(&ENEMY) == 0 && count_all(house) > 0 {
            st(&ENEMY, house.0);
        }
    }
    if ld(&SEAT) == 0 || ld(&ENEMY) == 0 {
        fail("mini-game: needs a human house and a computer house");
    }
    if ld(&NEUTRAL) == 0 {
        st(&NEUTRAL, ld(&ENEMY));
    }
}

fn count_all(house: House) -> i64 {
    count(house, None)
}

fn start() {
    let mut buf = [0u8; 48];
    let name = Rules::get("VeraMiniGame", "Game", &mut buf).unwrap_or("");
    let Some(&(_, game)) = GAMES.iter().find(|(known, _)| *known == name.trim()) else {
        fail("mini-game: [VeraMiniGame] Game= names no mini-game");
    };
    st(&GAME, game as i64);
    for (slot, name) in AREA.iter().zip(["Left", "Top", "Width", "Height"]) {
        st(slot, key(name));
    }
    find_houses();
    // The starting objects, listed before the game's own are made and
    // removed after: a house that loses its last object is defeated on the
    // spot.
    let mut starting = [NO_HANDLE; 128];
    let mut listed = 0;
    for house in [seat(), enemy()] {
        each(house, None, |object| {
            if let Some(slot) = starting.get_mut(listed) {
                *slot = object.0;
                listed += 1;
            }
        });
    }
    if Trigger::on(Event::DEFEAT).decide_sync(ON_DEFEAT).is_err() {
        fail("mini-game: the defeat decision was refused");
    }
    if game != Game::FindAndDefeatDogs {
        let _ = Action::reveal_all();
    }
    match game {
        Game::MoveToBeacon => {
            spawn(techno(GI), seat(), random_cell(0, 6));
            place_beacon();
        }
        Game::CollectCrates => {
            for _ in 0..2 {
                spawn(techno(GI), seat(), random_cell(2, 4));
            }
            place_markers();
        }
        Game::FindAndDefeatDogs => {
            for _ in 0..3 {
                spawn(techno(GI), seat(), random_cell(0, 1));
            }
            // The dogs lie low until found: asleep, they neither hunt nor
            // answer fire (a guarding pack runs the GIs down in seconds).
            for _ in 0..25 {
                let cell = random_cell(2, 6);
                let dog = spawn(techno("DOG"), enemy(), cell);
                let _ = Action::set_mission(dog, Mission::Sleep, cell);
            }
        }
        Game::DefeatRhinos | Game::DefeatConscriptsAndTerrorists => {
            for _ in 0..9 {
                spawn(techno(GI), seat(), random_cell(0, 1));
            }
            spawn_wave(game);
        }
        Game::CollectOre => {
            let center = random_cell(2, 4);
            spawn(techno("GACNST"), seat(), center);
            spawn(
                techno("GAREFN"),
                seat(),
                Cell::at(center.x() + 4, center.y()),
            );
            spawn(techno("CMIN"), seat(), Cell::at(center.x(), center.y() + 4));
            // The tally starts once the starting objects are gone (`tick`).
        }
        Game::BuildGIs => {
            let center = random_cell(2, 4);
            spawn(techno("GACNST"), seat(), center);
            spawn(
                techno("GAPOWR"),
                seat(),
                Cell::at(center.x() + 4, center.y()),
            );
            spawn(
                techno("GAPILE"),
                seat(),
                Cell::at(center.x(), center.y() + 4),
            );
        }
    }
    for &object in &starting[..listed] {
        let _ = Action::remove(Techno(object));
    }
    st(&PRIMED, i64::from(frame()) + 1);
}

/// The computer is never defeated: it may have nothing on the map between
/// waves, or at all.
fn defeat(mut decision: DefeatDecision) {
    if decision.house() == enemy() {
        decision.set_result(0);
    }
}

/// A bale's credits: `[Riparius] Value=`, the ore the map's field holds
/// (overlays TIB01 to TIB20), before the house's income multiplier.
fn bale_value() -> i64 {
    let mut buf = [0u8; 16];
    match Rules::get("Riparius", "Value", &mut buf) {
        Ok(text) => {
            parse(text).unwrap_or_else(|| fail("mini-game: [Riparius] Value= is malformed"))
        }
        Err(_) => fail("mini-game: the rules hold no [Riparius] Value="),
    }
}

/// The bales the agent's miners unloaded since the last call: what each
/// miner's own cargo (`Storage`) lost, so one miner digging cannot hide
/// another's unloading. Records each miner's cargo for the next call.
fn unloaded() -> i64 {
    let mut seen = [(NO_HANDLE, 0i64); MINERS];
    let mut tracked = 0;
    let mut unloaded = 0;
    each(seat(), Some(techno("CMIN")), |miner| {
        if tracked == MINERS {
            return;
        }
        let bales = vera20k_sdk::get(miner, Prop::Storage).unwrap_or(0);
        if let Some(slot) = (0..MINERS).find(|&slot| ld(&MINER_CARGO[2 * slot]) == miner.0) {
            unloaded += (ld(&MINER_CARGO[2 * slot + 1]) - bales).max(0);
        }
        seen[tracked] = (miner.0, bales);
        tracked += 1;
    });
    for (slot, (handle, bales)) in seen.into_iter().enumerate() {
        st(&MINER_CARGO[2 * slot], handle);
        st(&MINER_CARGO[2 * slot + 1], bales);
    }
    unloaded
}

/// The agent's combat units: its GIs.
fn own_units() -> i64 {
    count(seat(), Some(techno(GI)))
}

/// The computer's units.
fn foes() -> i64 {
    count(enemy(), None)
}

/// The beacon: 3 to 8 cells from the GI (the larger of the two axes), in
/// the play area. A GI walks about 0.4 cells a second, so a beacon anywhere
/// in the area would take most of a minute to reach.
fn place_beacon() {
    let mut from = None;
    each(seat(), Some(techno(GI)), |gi| {
        from = position(gi).map(|(x, y)| (x / 256, y / 256));
    });
    let Some((x, y)) = from else {
        return;
    };
    let (left, top, width, height) = (ld(&AREA[0]), ld(&AREA[1]), ld(&AREA[2]), ld(&AREA[3]));
    for _ in 0..32 {
        let dx = i64::from(random(-8, 8));
        let dy = i64::from(random(-8, 8));
        let (cx, cy) = (x + dx, y + dy);
        if dx.abs().max(dy.abs()) < 3
            || cx < left
            || cy < top
            || cx >= left + width
            || cy >= top + height
        {
            continue;
        }
        let cell = Cell::at(cx as u16, cy as u16);
        let marker = spawn(techno(MARKER), neutral(), cell);
        let _ = Action::set_mission(marker, Mission::Sleep, cell);
        return;
    }
}

fn place_markers() {
    for _ in 0..MARKERS {
        let cell = random_cell(0, 6);
        let marker = spawn(techno(MARKER), neutral(), cell);
        let _ = Action::set_mission(marker, Mission::Sleep, cell);
    }
}

/// A fresh wave of enemies on the area's far side.
fn spawn_wave(game: Game) {
    match game {
        Game::DefeatRhinos => {
            for _ in 0..4 {
                spawn(techno("HTNK"), enemy(), random_cell(5, 6));
            }
        }
        _ => {
            for _ in 0..6 {
                spawn(techno("E2"), enemy(), random_cell(5, 6));
            }
            for _ in 0..4 {
                spawn(techno("TERROR"), enemy(), random_cell(5, 6));
            }
        }
    }
}

/// GIs that reached a marker collect it.
fn collect(respawn: impl FnOnce()) -> i64 {
    let mut gis = [(0i64, 0i64); 16];
    let mut count_gis = 0;
    each(seat(), Some(techno(GI)), |gi| {
        if let Some(at) = position(gi)
            && count_gis < gis.len()
        {
            gis[count_gis] = at;
            count_gis += 1;
        }
    });
    let mut reached = 0;
    let mut left = 0;
    each(neutral(), Some(techno(MARKER)), |marker| {
        let Some(at) = position(marker) else {
            return;
        };
        if gis[..count_gis].iter().any(|&gi| near(gi, at, REACH)) {
            let _ = Action::remove(marker);
            reached += 1;
        } else {
            left += 1;
        }
    });
    if left == 0 {
        respawn();
    }
    reached
}

fn tick() {
    let Some(game) = game() else {
        return;
    };
    // Removals take effect at the end of the start frame: the counters
    // start on the frame after it, and nothing scores before.
    if i64::from(frame()) <= ld(&PRIMED) {
        st(&OWN, own_units());
        st(&FOES, foes());
        st(&BALE_VALUE, bale_value());
        unloaded();
        let _ = Action::set_score(seat(), 0);
        return;
    }
    let mut score = ld(&SCORE);
    match game {
        Game::MoveToBeacon => score += collect(place_beacon),
        Game::CollectCrates => score += collect(place_markers),
        Game::FindAndDefeatDogs | Game::DefeatRhinos | Game::DefeatConscriptsAndTerrorists => {
            let own = own_units();
            let foes = foes();
            let lost = (ld(&OWN) - own).max(0);
            let killed = (ld(&FOES) - foes).max(0);
            let per_kill = match game {
                Game::DefeatRhinos => 10,
                Game::DefeatConscriptsAndTerrorists => 5,
                _ => 1,
            };
            score += killed * per_kill - lost;
            let mut own_now = own;
            let mut foes_now = foes;
            if foes == 0 && game != Game::FindAndDefeatDogs && own > 0 {
                // The next wave: reinforcements, the survivors back to the
                // near side, unhealed, and new enemies.
                for _ in 0..if game == Game::DefeatRhinos { 5 } else { 4 } {
                    spawn(techno(GI), seat(), random_cell(0, 1));
                }
                each(seat(), Some(techno(GI)), |gi| {
                    let _ = Action::teleport(gi, random_cell(0, 1), Blocked::Nearby);
                });
                spawn_wave(game);
                own_now = own_units();
                foes_now = self::foes();
            }
            st(&OWN, own_now);
            st(&FOES, foes_now);
        }
        Game::CollectOre => {
            // The ore's value as the miners unload it: each bale their cargo
            // loses is worth the ore's `Value=`. Selling, refunds and what
            // production spends move the money but unload nothing, so the
            // money itself is not the tally. No miner dies in this game, so
            // a miner's cargo falls only by unloading.
            score += unloaded() * ld(&BALE_VALUE);
        }
        Game::BuildGIs => {
            score = own_units();
        }
    }
    st(&SCORE, score);
    let _ = Action::set_score(seat(), i32::try_from(score).unwrap_or(i32::MAX));
}

vera20k_sdk::on_scenario_start!(start);
vera20k_sdk::on_frame!(tick);
vera20k_sdk::on_decide!(ON_DEFEAT => defeat);
