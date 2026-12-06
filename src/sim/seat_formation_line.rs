//! VERA formation line: hold the Formation Line key and drag with the left
//! button to draw a line; on release every selected unit moves to its own
//! point on it. With Shift held as well the drag pulls out a block, rows of
//! units behind the dragged front row. gamemd has no such order
//! ([docs](../../docs/formation-line.md)).
//!
//! The seat interface's owner for the windowed client's drag and a headless
//! seat's `ActionFormationLine`: the drawn trail ([`FormationPath`], world
//! pixels), the matching of units to points ([`assign`]) and the orders
//! ([`formation_line_orders`]). The client keeps the held key and the drag.
//!
//! Which unit takes which point: [`assign`] cuts a large group and the line
//! into matching pieces and solves each for the least total travel.

use crate::rules::ruleset::RuleSet;
use crate::sim::combat::TargetKind;
use crate::sim::command::CommandEnvelope;
use crate::sim::intern::InternedId;
use crate::sim::seat_cursor::OrderMode;
use crate::sim::seat_order_modes::SeatOrderModes;
use crate::sim::world::{ControlProjection, Simulation};

/// A new node joins the path once the cursor is this far from the last one,
/// in world pixels. It bounds the path's size, not its shape.
const MIN_NODE_SPACING: f32 = 4.0;

/// A drag shorter than this, in world pixels, is an ordinary click: half a
/// cell's width.
const MIN_LINE_LENGTH: f32 = 30.0;

/// One solve costs about the cube of its size, so a group is cut into
/// pieces, each solved alone. Pieces are as large as this many steps allow
/// over the whole group and no larger than [`MAX_PIECE`]: up to 128 units are
/// one solve, 2,000 are pieces of about 89 and 20,000 are pieces of 28.
const SOLVE_STEP_BUDGET: usize = 16_000_000;
const MAX_PIECE: usize = 128;
const MIN_PIECE: usize = 16;

/// A block fills every cell. Cells are diamonds this wide and this tall in
/// world pixels, so a front row can run eight ways and stay on cells: along
/// either side of the diamonds, or straight across or straight down the
/// screen, where the next cell is a whole width or height away.
const CELL_WIDTH: f32 = crate::map::terrain::TILE_WIDTH;
const CELL_HEIGHT: f32 = crate::map::terrain::TILE_HEIGHT;

/// A map cell as the matching sees it.
pub type Cell = (i32, i32);

/// The line being drawn: the cursor's trail in world pixels.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FormationPath {
    nodes: Vec<(f32, f32)>,
    /// How many units were selected at the press: the dots drawn.
    units: usize,
    /// Shift was held at the press: the drag is a block's front row, from the
    /// first node to the last, and not a line.
    block: bool,
}

/// How far apart two world points are.
fn gap(from: (f32, f32), to: (f32, f32)) -> f32 {
    (to.0 - from.0).hypot(to.1 - from.1)
}

impl FormationPath {
    pub fn new(start: (f32, f32), units: usize, block: bool) -> Self {
        Self {
            nodes: vec![start],
            units,
            block,
        }
    }

    /// The cursor moved: it joins the trail once it is far enough from the
    /// trail's end.
    pub fn push(&mut self, point: (f32, f32)) {
        let far_enough = self.nodes.last().is_some_and(|&end| {
            let moved = gap(end, point);
            moved.is_finite() && moved >= MIN_NODE_SPACING
        });
        if far_enough {
            self.nodes.push(point);
        }
    }

    fn length(&self) -> f32 {
        self.nodes
            .windows(2)
            .map(|pair| gap(pair[0], pair[1]))
            .sum()
    }

    /// Long enough to be a formation and not a click.
    fn is_line(&self) -> bool {
        self.length() >= MIN_LINE_LENGTH
    }

    /// The release orders the group: a line long enough, or any block, as a
    /// block's bare click is its tightest shape.
    pub fn is_order(&self) -> bool {
        self.block || self.is_line()
    }

    /// One point per unit, in world pixels: along the line, or the block's
    /// rows.
    pub fn points(&self, count: usize) -> Vec<(f32, f32)> {
        if self.block {
            self.block_points(count)
        } else {
            self.spread(count)
        }
    }

    /// `count` points in a block whose front row is the drag, from the
    /// first node to the last: the drag's length is how many stand side by
    /// side, and the rest fill rows behind it, one in every cell. The front
    /// runs the nearest of the eight ways that stay on cells
    /// ([`CELL_WIDTH`]). Behind is to the right of the drag, so a drag from
    /// left to right fills towards the bottom of the screen. A drag shorter
    /// than a cell runs across the screen, about as wide as it is deep on
    /// the ground. A short last row sits in the middle.
    fn block_points(&self, count: usize) -> Vec<(f32, f32)> {
        let (Some(&corner), Some(&cursor)) = (self.nodes.first(), self.nodes.last()) else {
            return Vec::new();
        };
        if count == 0 {
            return Vec::new();
        }
        let (across, down) = (cursor.0 - corner.0, cursor.1 - corner.1);
        let length = across.hypot(down);
        let (half_width, half_height) = (CELL_WIDTH / 2.0, CELL_HEIGHT / 2.0);
        // One step along the front, each way it can run.
        let ways = [
            (CELL_WIDTH, 0.0),
            (-CELL_WIDTH, 0.0),
            (0.0, CELL_HEIGHT),
            (0.0, -CELL_HEIGHT),
            (half_width, half_height),
            (half_width, -half_height),
            (-half_width, half_height),
            (-half_width, -half_height),
        ];
        let mut along = ways[0];
        let mut columns = (((count as f32) / 2.0).sqrt().round() as usize).max(1);
        if length >= half_width {
            let lean = |way: (f32, f32)| (way.0 * across + way.1 * down) / way.0.hypot(way.1);
            for way in ways {
                if lean(way) > lean(along) {
                    along = way;
                }
            }
            columns = (length / along.0.hypot(along.1)) as usize + 1;
        }
        let columns = columns.clamp(1, count);
        let rows = count.div_ceil(columns);
        // The next cell behind: a quarter turn of the step on the ground.
        // Straight across or down the screen that is two rows away, and the
        // row between stands half a step along.
        let behind = (-2.0 * along.1, along.0 / 2.0);
        let brick = along.0 == 0.0 || along.1 == 0.0;
        (0..count)
            .map(|index| {
                let (row, column) = (index / columns, index % columns);
                let in_row = if row + 1 == rows {
                    count - row * columns
                } else {
                    columns
                };
                let mut steps = (column + (columns - in_row) / 2) as f32;
                let mut back = row as f32;
                if brick {
                    back /= 2.0;
                    if row % 2 == 1 {
                        steps += 0.5;
                    }
                }
                (
                    corner.0 + steps * along.0 + back * behind.0,
                    corner.1 + steps * along.1 + back * behind.1,
                )
            })
            .collect()
    }

    /// `count` points the same distance apart along the trail, the first on
    /// its start and the last on its end. One unit takes the end.
    ///
    /// Walks the trail once, piece by piece, dropping a point each time the
    /// distance owed since the last one has been covered.
    fn spread(&self, count: usize) -> Vec<(f32, f32)> {
        let (Some(&first), Some(&last)) = (self.nodes.first(), self.nodes.last()) else {
            return Vec::new();
        };
        match count {
            0 => return Vec::new(),
            1 => return vec![last],
            _ => {}
        }
        let apart = self.length() / (count - 1) as f32;
        let mut points = Vec::with_capacity(count);
        points.push(first);
        let mut owed = apart;
        for pair in self.nodes.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            let piece = gap(from, to);
            let mut walked = 0.0;
            while points.len() + 1 < count && piece - walked >= owed {
                walked += owed;
                let along = walked / piece;
                points.push((
                    from.0 + (to.0 - from.0) * along,
                    from.1 + (to.1 - from.1) * along,
                ));
                owed = apart;
            }
            owed -= piece - walked;
        }
        // Rounding can leave the walk a hair short of the last inner points.
        points.resize(count - 1, last);
        points.push(last);
        points
    }

    /// The dots to draw: one per selected unit. A block shows from the
    /// press, a line once it has a second node.
    pub fn dots(&self) -> Vec<(f32, f32)> {
        if self.units < 2 || (!self.block && self.nodes.len() < 2) {
            return Vec::new();
        }
        self.points(self.units)
    }
}

/// Give each unit one of `points`, which are in line order: `units[i]` is
/// `(id, cell)` and the result pairs every id with its point. Both lists
/// must be the same length; the shorter one bounds the result otherwise.
///
/// Split and solve: a group too large for one solve is cut in two with the
/// line ([`split_and_solve`]), again and again, and each piece gets the
/// assignment with the least total travel ([`assign_least_travel`]). Within
/// a piece no two straight routes cross, as a crossed pair always travels
/// further than the same pair uncrossed. Units beside a cut can get a
/// slightly longer trip than one solve over the whole group would give them.
pub fn assign(units: &[(u64, Cell)], points: &[Cell]) -> Vec<(u64, Cell)> {
    let count = units.len().min(points.len());
    let mut units = units[..count].to_vec();
    let mut orders = Vec::with_capacity(count);
    split_and_solve(&mut units, &points[..count], piece_size(count), &mut orders);
    orders
}

/// The largest piece the step budget allows for a group of `count`.
fn piece_size(count: usize) -> usize {
    let piece = ((SOLVE_STEP_BUDGET / count.max(1)) as f64).sqrt() as usize;
    piece.clamp(MIN_PIECE, MAX_PIECE)
}

/// Solve `units` against `points` when they fit one piece. Otherwise cut the
/// points in two halves in line order, give the first half the units that
/// lie furthest back along the direction from the first half's middle to the
/// second's, and do the same to each half. The cut is a straight line across
/// that direction, placed so each side has as many units as points.
fn split_and_solve(
    units: &mut [(u64, Cell)],
    points: &[Cell],
    piece: usize,
    orders: &mut Vec<(u64, Cell)>,
) {
    let count = units.len();
    if count <= piece.max(1) {
        orders.extend(assign_least_travel(units, points));
        return;
    }
    let half = count / 2;
    let (first_points, second_points) = points.split_at(half);
    let sum = |cells: &[Cell]| {
        cells.iter().fold((0i128, 0i128), |total, cell| {
            (total.0 + i128::from(cell.0), total.1 + i128::from(cell.1))
        })
    };
    let (first, second) = (sum(first_points), sum(second_points));
    let (first_count, second_count) = (first_points.len() as i128, second_points.len() as i128);
    // From the first half's middle to the second's, times both counts so the
    // two averages need no division.
    let axis = (
        second.0 * first_count - first.0 * second_count,
        second.1 * first_count - first.1 * second_count,
    );
    units.select_nth_unstable_by_key(half, |&(id, cell)| {
        (
            i128::from(cell.0) * axis.0 + i128::from(cell.1) * axis.1,
            id,
        )
    });
    let (first_units, second_units) = units.split_at_mut(half);
    split_and_solve(first_units, first_points, piece, orders);
    split_and_solve(second_units, second_points, piece, orders);
}

/// Travel cost of one pairing: the distance in 1/1024 cells.
fn travel(from: Cell, to: Cell) -> i64 {
    let dx = f64::from(to.0) - f64::from(from.0);
    let dy = f64::from(to.1) - f64::from(from.1);
    ((dx * dx + dy * dy).sqrt() * 1024.0).round() as i64
}

/// The assignment with the least total travel: the Hungarian algorithm with
/// row and column potentials, O(n^3).
fn assign_least_travel(units: &[(u64, Cell)], points: &[Cell]) -> Vec<(u64, Cell)> {
    let n = units.len().min(points.len());
    let costs: Vec<i64> = units[..n]
        .iter()
        .flat_map(|unit| points[..n].iter().map(move |&point| travel(unit.1, point)))
        .collect();
    // 1-based, with row and column 0 as the algorithm's sentinel.
    let mut row_potential = vec![0i64; n + 1];
    let mut column_potential = vec![0i64; n + 1];
    let mut column_row = vec![0usize; n + 1];
    let mut way = vec![0usize; n + 1];
    for row in 1..=n {
        column_row[0] = row;
        let mut column = 0;
        let mut least = vec![i64::MAX; n + 1];
        let mut used = vec![false; n + 1];
        loop {
            used[column] = true;
            let current_row = column_row[column];
            let mut delta = i64::MAX;
            let mut next = 0;
            for candidate in 1..=n {
                if used[candidate] {
                    continue;
                }
                let cost = costs[(current_row - 1) * n + candidate - 1]
                    - row_potential[current_row]
                    - column_potential[candidate];
                if cost < least[candidate] {
                    least[candidate] = cost;
                    way[candidate] = column;
                }
                if least[candidate] < delta {
                    delta = least[candidate];
                    next = candidate;
                }
            }
            for candidate in 0..=n {
                if used[candidate] {
                    row_potential[column_row[candidate]] += delta;
                    column_potential[candidate] -= delta;
                } else {
                    least[candidate] -= delta;
                }
            }
            column = next;
            if column_row[column] == 0 {
                break;
            }
        }
        while column != 0 {
            let previous = way[column];
            column_row[column] = column_row[previous];
            column = previous;
        }
    }
    let mut orders = vec![(0u64, (0, 0)); n];
    for column in 1..=n {
        let row = column_row[column];
        orders[row - 1] = (units[row - 1].0, points[column - 1]);
    }
    orders
}

/// What a tactical left press arms: ScrollClass's press (`0x00693187`) runs
/// PlanMgr's press first, then takes the capture and `DisplayClass::LeftDown
/// @ 0x004AC310` decides the drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftPress {
    /// PlanMgr's press refused it (`0x0063A5A0`): the press arms nothing and
    /// its release finds no capture (`0x00693232`), so nothing happens.
    Refused,
    /// No drag: an armed mode or a press on the Planning hover node keeps the
    /// release a click at the release point.
    Click,
    /// VERA's formation line: its key held over two or more units that take
    /// a point.
    FormationLine,
    /// The band box (`0x004AC310` arms it; its key is absent or too few
    /// units are selected).
    BandBox,
}

/// The state a left press reads.
#[derive(Debug, Clone, Copy)]
pub struct LeftPressState {
    /// PlanMgr's press refusal at the press point (`0x0063A5A0`).
    pub planning_refused: bool,
    /// The press lands on the Planning hover node (`AC4CCC`), which PlanMgr
    /// takes (`0x0063A736`).
    pub on_planning_node: bool,
    /// An armed placement or Super (the placement TYPE `+0x11A8`, the
    /// selected Super).
    pub pointer_armed: bool,
    /// The Display mode bytes: Repair, Sell, Power (`0x004AC31A`) and Beacon
    /// (the held drag `0x004AC380` never bands in it, `0x004AC3A3`).
    pub modes: SeatOrderModes,
    /// VERA's armed ferry or guard-zone click.
    pub ferry_or_guard_armed: bool,
    /// VERA's Formation Line key is held.
    pub formation_key: bool,
}

/// The press decision both the windowed client and a headless seat's
/// `ActionFormationLine` take. `formation_units` counts the selection's units
/// that take a point ([`crate::sim::seat_formation::formation_units`]); it is
/// asked only with the key held.
pub fn left_press(state: LeftPressState, formation_units: impl FnOnce() -> usize) -> LeftPress {
    if state.planning_refused {
        return LeftPress::Refused;
    }
    let modes = state.modes;
    if state.on_planning_node
        || state.pointer_armed
        || modes.repair()
        || modes.sell()
        || modes.power()
        || modes.beacon()
        || state.ferry_or_guard_armed
    {
        return LeftPress::Click;
    }
    if state.formation_key && formation_units() >= 2 {
        return LeftPress::FormationLine;
    }
    LeftPress::BandBox
}

/// The orders a formation line or block gives: who ordered (the selection's
/// receivers, the first of which flashes and speaks) and the commands.
#[derive(Debug, Clone, PartialEq)]
pub struct FormationLineOrders {
    pub receivers: Vec<u64>,
    pub commands: Vec<CommandEnvelope>,
}

/// The selection's units each take their own point on the drawn line or in
/// the dragged block; [`assign`] decides who takes which. Every order is the
/// plain Cell click's own, as if that unit had been clicked there alone: its
/// destination from [`crate::sim::seat_interface::ordinary_cell_move_goal_with`]
/// and its Move, or attack-move in that mode, from
/// [`crate::sim::seat_interface::move_click_command`], after its move flash.
/// Each point is the clicked Cell under it, clamped as a click's
/// (`ScreenPixelToCell 0x006D6590`, `clamped_click_cell`). Buildings take no
/// point. `None`, having ordered nothing, in Planning Mode and when fewer
/// than two units can take a point: the release is then an ordinary click.
#[allow(clippy::too_many_arguments)]
pub fn formation_line_orders(
    sim: &Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    owner: InternedId,
    execute_tick: u64,
    selected: &[u64],
    path: &FormationPath,
    order_mode: OrderMode,
    planning_active: bool,
) -> Option<FormationLineOrders> {
    if planning_active {
        return None;
    }
    let mut receivers = selected.to_vec();
    receivers
        .retain(|&actor| crate::sim::seat_interface::context_order_receiver(sim, control, actor));
    let units = crate::sim::seat_formation::formation_units(
        sim,
        control,
        &receivers,
        crate::sim::seat_formation::standing_cell,
        rules.ares(),
    );
    if units.len() < 2 {
        return None;
    }
    let cells = sim
        .resolved_terrain()
        .map(|terrain| terrain as &dyn crate::map::terrain::TacticalCellLookup);
    let points: Vec<Cell> = path
        .points(units.len())
        .into_iter()
        .map(|(x, y)| {
            let cell =
                sim.clamped_click_cell(crate::sim::seat_pick::world_point_to_cell(x, y, cells));
            (i32::from(cell.0), i32::from(cell.1))
        })
        .collect();
    let mut commands: Vec<CommandEnvelope> = Vec::new();
    for (stable_id, cell) in assign(&units, &points) {
        let (Ok(rx), Ok(ry)) = (u16::try_from(cell.0), u16::try_from(cell.1)) else {
            continue;
        };
        crate::sim::seat_interface::push_move_flash(
            &mut commands,
            sim,
            control,
            rules,
            owner,
            execute_tick,
            &receivers,
            stable_id,
            (rx, ry),
            false,
        );
        let Some(goal) = crate::sim::seat_interface::ordinary_cell_move_goal_with(
            sim,
            control,
            rules,
            owner,
            stable_id,
            (rx, ry),
            false,
        ) else {
            continue;
        };
        commands.push(CommandEnvelope::new(
            owner,
            execute_tick,
            crate::sim::seat_interface::move_click_command(
                sim,
                rules,
                order_mode,
                stable_id,
                TargetKind::Cell(goal.0, goal.1),
            ),
        ));
    }
    (!commands.is_empty()).then_some(FormationLineOrders {
        receivers,
        commands,
    })
}

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    use super::*;

    fn total_travel(units: &[(u64, Cell)], orders: &[(u64, Cell)]) -> i64 {
        orders
            .iter()
            .map(|&(id, point)| {
                let from = units.iter().find(|unit| unit.0 == id).unwrap().1;
                travel(from, point)
            })
            .sum()
    }

    #[test]
    fn a_block_fills_every_cell_behind_the_dragged_front_row() {
        // A bare click: two across the screen, rows half a cell's height
        // apart and every other one half a cell along, which is every cell.
        let click = FormationPath::new((0.0, 0.0), 6, true);
        assert!(click.is_order());
        assert_eq!(
            click.dots(),
            vec![
                (0.0, 0.0),
                (60.0, 0.0),
                (30.0, 15.0),
                (90.0, 15.0),
                (0.0, 30.0),
                (60.0, 30.0)
            ]
        );
        // A drag down a diamond's side, a little over four cells long: five
        // side by side on that side's cells, the sixth behind the middle.
        let mut dragged = FormationPath::new((0.0, 0.0), 6, true);
        dragged.push((130.0, 60.0));
        assert_eq!(
            dragged.points(6),
            vec![
                (0.0, 0.0),
                (30.0, 15.0),
                (60.0, 30.0),
                (90.0, 45.0),
                (120.0, 60.0),
                (30.0, 45.0)
            ]
        );
    }

    #[test]
    fn spread_puts_one_point_per_unit_evenly_along_a_bent_path() {
        let mut path = FormationPath::new((0.0, 0.0), 5, false);
        path.push((100.0, 0.0));
        path.push((100.0, 100.0));
        assert!(path.is_line());
        assert_eq!(
            path.spread(5),
            vec![
                (0.0, 0.0),
                (50.0, 0.0),
                (100.0, 0.0),
                (100.0, 50.0),
                (100.0, 100.0)
            ]
        );
        assert_eq!(path.spread(1), vec![(100.0, 100.0)]);

        let mut click = FormationPath::new((0.0, 0.0), 5, false);
        click.push((10.0, 0.0));
        assert!(!click.is_line(), "a short drag stays a click");
    }

    /// A row of units facing a line whose points are listed the other way
    /// round: each unit goes straight ahead, not to the point of its index.
    #[test]
    fn a_small_group_takes_the_points_with_the_least_total_travel() {
        let units: Vec<(u64, Cell)> = (0..6).map(|i| (100 + i as u64, (i * 3, 0))).collect();
        let points: Vec<Cell> = (0..6).rev().map(|i| (i * 3, 10)).collect();
        let straight: Vec<(u64, Cell)> = units.iter().map(|&(id, (x, _))| (id, (x, 10))).collect();

        let mut orders = assign(&units, &points);
        orders.sort();
        assert_eq!(orders, straight);
    }

    /// Two clusters, listed interleaved, before a line: cut into pieces of
    /// two, the western cluster still takes the line's western half, every
    /// point is taken once and the group travels no further than one solve
    /// over all of it.
    #[test]
    fn a_group_cut_into_pieces_splits_with_the_line_and_keeps_the_least_travel() {
        let units: Vec<(u64, Cell)> = (0..8)
            .map(|i| (i as u64, if i % 2 == 0 { (i, 0) } else { (40 + i, 0) }))
            .collect();
        let points: Vec<Cell> = (0..8).map(|i| (i * 6, 10)).collect();

        let mut orders = Vec::new();
        split_and_solve(&mut units.clone(), &points, 2, &mut orders);

        for &(id, point) in &orders {
            assert_eq!(id % 2 == 0, point.0 < 24, "unit {id} went to {point:?}");
        }
        let mut taken: Vec<Cell> = orders.iter().map(|order| order.1).collect();
        taken.sort();
        assert_eq!(taken, points);
        assert_eq!(
            total_travel(&units, &orders),
            total_travel(&units, &assign_least_travel(&units, &points))
        );
    }

    #[test]
    fn pieces_shrink_as_the_group_grows() {
        assert_eq!(piece_size(128), 128);
        assert_eq!(piece_size(20_000), 28);
        assert_eq!(piece_size(1_000_000), MIN_PIECE);
    }
}
