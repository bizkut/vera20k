"""A scripted raw-mode bot: a base and an army from what the seat observes.

The bot reads only a seat's `Observation`: its own units, the sidebar's
production and build options, and the objects the read gate shows it. It
deploys its construction vehicle, builds power, a refinery, a barracks and a
war factory, places each finished building after asking the game's own
placement query, trains tanks and infantry, and attacks the far start
location with an `AttackMove`, re-targeting enemy buildings it can see.

Nothing here reads wall-clock time or the whole map, so the same observations
give the same orders. Buildings are chosen by the seat's side and country,
then by what its sidebar offers, which is also how a mod's rules are
followed.
"""
from __future__ import annotations

import dataclasses
from typing import Iterable

from pyvera.lib import matchups as matchups_lib
from pyvera.lib import remote_controller
from vera20k_api import api_pb2 as pb
from vera20k_api import raw_pb2

# The ally and the Soviet building sets of stock Yuri's Revenge. The orders
# name a type by its rules ID, which is stable for a rules set.
@dataclasses.dataclass(frozen=True)
class Faction:
    """One side's construction vehicle, buildings and combat units."""

    name: str
    mcv: str
    construction_yard: str
    power: str
    refinery: str
    barracks: str
    factory: str
    tank: str
    infantry: str

    @property
    def buildings(self) -> tuple[str, str, str, str]:
        """The four buildings in the order the bot builds them."""
        return (self.power, self.refinery, self.barracks, self.factory)


ALLIED = Faction(
    name='Allied', mcv='AMCV', construction_yard='GACNST', power='GAPOWR',
    refinery='GAREFN', barracks='GAPILE', factory='GAWEAP', tank='MTNK',
    infantry='E1')
SOVIET = Faction(
    name='Soviet', mcv='SMCV', construction_yard='NACNST', power='NAPOWR',
    refinery='NAREFN', barracks='NAHAND', factory='NAWEAP', tank='HTNK',
    infantry='E2')

_ALLIED_COUNTRIES = frozenset(
    {'americans', 'british', 'french', 'germans', 'alliance'})
_SOVIET_COUNTRIES = frozenset(
    {'russians', 'confederation', 'africans', 'arabs'})
# Ore miners the match may have made; they do not join the attack.
_HARVESTERS = frozenset({'CMIN', 'HARV', 'CMON', 'SMON', 'HORV'})

_PLACEMENT_RADIUS = 16
_PLACEMENT_BATCH = 64
# Frames to wait for a placement order to execute before asking again.
_PLACEMENT_RETRY_FRAMES = 45
_DEPLOY_RETRY_FRAMES = 30
_COMBAT_REFRESH_FRAMES = 30
_ATTACK_REFRESH_FRAMES = 60
_DEFENSE_REFRESH_FRAMES = 30
_DEFENSE_RADIUS_CELLS = 20
# How far from the army's middle it looks for something to attack.
_ENGAGE_RADIUS_CELLS = 12
# How near its attack point the army counts as arrived.
_ARRIVED_RADIUS_CELLS = 5
# Spare power a finished base keeps before it builds another plant.
_POWER_MARGIN = 50
# Credits kept for tanks and buildings before infantry is trained.
_INFANTRY_RESERVE = 2500


def choose_faction(common: raw_pb2.PlayerCommon,
                   options: Iterable[raw_pb2.BuildOption] = ()) -> Faction:
    """The stock building set this house builds, from what it may read.

    Country and side are the seat's own facts. When neither names a stock
    side, the sidebar's offered power plant decides; a rules set that offers
    neither stock set is played as the Allies, whose names then find no
    option and the bot waits.
    """
    country = common.country.lower()
    if country in _ALLIED_COUNTRIES:
        return ALLIED
    if country in _SOVIET_COUNTRIES:
        return SOVIET
    side = common.side.lower()
    if side == 'gdi':
        return ALLIED
    if side == 'nod':
        return SOVIET
    offered = {option.type for option in options}
    if ALLIED.power in offered:
        return ALLIED
    if SOVIET.power in offered:
        return SOVIET
    return ALLIED


def _distance2(a: tuple[int, int], b: tuple[int, int]) -> int:
    return (a[0] - b[0]) ** 2 + (a[1] - b[1]) ** 2


def _spiral(origin: tuple[int, int], radius: int,
            bounds: tuple[int, int, int, int] | None) -> list[tuple[int, int]]:
    """Anchor cells around `origin`, nearest ring first, deterministically."""
    x0, y0 = origin
    keys: list[tuple[int, int, int, int, int, int]] = []
    for dy in range(-radius, radius + 1):
        for dx in range(-radius, radius + 1):
            if dx == 0 and dy == 0:
                continue
            x, y = x0 + dx, y0 + dy
            if x < 0 or y < 0:
                continue
            if bounds is not None:
                left, top, right, bottom = bounds
                if not (left <= x < right and top <= y < bottom):
                    continue
            keys.append((max(abs(dx), abs(dy)), dx * dx + dy * dy, dy, dx, x, y))
    keys.sort()
    return [(x, y) for *_key, x, y in keys]


def _production(player: raw_pb2.PlayerRaw, kind: str) -> raw_pb2.Production | None:
    for production in player.production:
        if production.factory_kind == kind:
            return production
    return None


def _option(player: raw_pb2.PlayerRaw,
            type_name: str) -> raw_pb2.BuildOption | None:
    for option in player.build_options:
        if option.type == type_name:
            return option
    return None


def _building_count(units: Iterable[raw_pb2.Unit], type_name: str) -> int:
    return sum(1 for unit in units if unit.unit_type == type_name)


def _is_combat(unit: raw_pb2.Unit, faction: Faction) -> bool:
    if unit.unit_type == faction.mcv or unit.unit_type in _HARVESTERS:
        return False
    # An own object off the map (in its factory, or a transport) has no
    # position and takes no orders.
    if unit.under_construction or not unit.HasField('pos'):
        return False
    return unit.category in (raw_pb2.UNIT_CATEGORY_INFANTRY,
                             raw_pb2.UNIT_CATEGORY_VEHICLE)


class ScriptedRawBot:
    """The orders one seat gives each turn, from its last observation.

    `start_raw` is `ResponseGameInfo.start_raw`: its start locations become
    the enemy's attack point, the far one from the bot's own base.
    """

    def __init__(self, start_raw: raw_pb2.StartRaw | None = None, *,
                 attack_group: int = 12,
                 matchups: matchups_lib.Matchups | None = None) -> None:
        self._starts: list[tuple[int, int]] = []
        self._bounds: tuple[int, int, int, int] | None = None
        if start_raw is not None:
            self._starts = [(cell.x, cell.y)
                            for cell in start_raw.start_locations]
            origin, size = start_raw.origin, start_raw.grid_size
            if size.x and size.y:
                self._bounds = (origin.x, origin.y,
                                origin.x + size.x, origin.y + size.y)
        self._attack_group = attack_group
        # The rules' Verses both ways, for what to build against the enemy
        # types seen; None builds the faction's fixed tank and infantry.
        # Opt-in: Verses alone ignore cost, damage, rate of fire and range,
        # and the bot it steers lost seeds its fixed choice wins.
        self._matchups = matchups
        # Enemy units seen so far, by type: the most of each seen at once.
        self._enemy_types: dict[str, int] = {}
        # The game's read-only queries, for target choice
        # (`matchups_lib.focus_fire`); set by `take_turn`.
        self._query: matchups_lib.Query | None = None
        self._faction: Faction | None = None
        self._attack_cell: tuple[int, int] | None = None
        self._last_combat_frame = -_ATTACK_REFRESH_FRAMES * 4
        self._last_attack_frame = -_ATTACK_REFRESH_FRAMES * 4
        self._last_deploy_frame = -_DEPLOY_RETRY_FRAMES * 4
        self._placement_type: str | None = None
        self._placement_offset = 0
        self._awaiting: str | None = None
        self._awaiting_frame = 0
        self._attacking = False

    @property
    def faction(self) -> Faction | None:
        return self._faction

    def take_turn(self, controller: remote_controller.RemoteController,
                  observation: pb.Observation) -> list[raw_pb2.ActionRawOrder]:
        """The orders for this frame, after asking one placement question.

        A building waiting to be placed is placed first; a query asks the
        game which anchors around the construction yard it accepts. Otherwise
        the turn is production and combat.
        """
        self._update_faction(observation)
        self._query = controller.query
        raw = observation.raw_data
        ready = raw.player.ready_buildings[0] if raw.player.ready_buildings else None
        if ready is None:
            self._placement_type = None
            self._placement_offset = 0
            self._awaiting = None
            return self.orders(observation)
        frame = observation.game_loop
        if (self._awaiting == ready
                and frame - self._awaiting_frame < _PLACEMENT_RETRY_FRAMES):
            return []
        self._awaiting = None
        if ready != self._placement_type:
            self._placement_type = ready
            self._placement_offset = 0
        cells = self._placement_cells(observation)
        if not cells:
            return []
        query = raw_pb2.Query(placement=raw_pb2.QueryPlacement(
            type=ready,
            cells=[raw_pb2.CellPoint(x=x, y=y) for x, y in cells]))
        reply = controller.query([query])
        if not reply.results or not reply.results[0].HasField('placement'):
            self._placement_offset += len(cells)
            return []
        anchor = None
        for cell in reply.results[0].placement.cells:
            if cell.valid and cell.in_build_area and all(
                    part.valid for part in cell.foundation):
                anchor = (cell.anchor.x, cell.anchor.y)
                break
        if anchor is None:
            self._placement_offset += len(cells)
            return []
        self._awaiting = ready
        self._awaiting_frame = frame
        return [remote_controller.raw_order(
            'PlaceReadyBuilding', type=ready, cell=anchor)]

    def orders(self, observation: pb.Observation) -> list[raw_pb2.ActionRawOrder]:
        """The production and combat orders for one observation."""
        faction = self._update_faction(observation)
        if not observation.HasField('player_common'):
            return []
        common = observation.player_common
        raw = observation.raw_data
        own = [unit for unit in raw.units if unit.owner == common.player_id]
        mcv = next((unit for unit in own
                    if unit.unit_type == faction.mcv and not unit.deployed), None)
        if mcv is not None:
            if observation.game_loop - self._last_deploy_frame < _DEPLOY_RETRY_FRAMES:
                return []
            self._last_deploy_frame = observation.game_loop
            return [remote_controller.raw_order(
                'DeployMcv', unit_tags=[mcv.tag])]
        self._note_enemies(raw)
        building = self._building_order(faction, own, raw, common)
        orders = [building] if building is not None else []
        orders.extend(self._unit_orders(faction, own, raw, common))
        orders.extend(self._combat_orders(observation, own))
        return orders

    def _update_faction(self, observation: pb.Observation) -> Faction:
        if self._faction is None:
            self._faction = choose_faction(
                observation.player_common,
                observation.raw_data.player.build_options)
        return self._faction

    def _base_cell(self, own: Iterable[raw_pb2.Unit]) -> tuple[int, int] | None:
        faction = self._faction
        if faction is not None:
            yard = next((unit for unit in own
                         if unit.unit_type == faction.construction_yard), None)
            if yard is not None:
                return (yard.cell.x, yard.cell.y)
            mcv = next((unit for unit in own
                        if unit.unit_type == faction.mcv), None)
            if mcv is not None:
                return (mcv.cell.x, mcv.cell.y)
        for unit in own:
            return (unit.cell.x, unit.cell.y)
        return None

    def _placement_cells(self, observation: pb.Observation) -> list[tuple[int, int]]:
        common = observation.player_common
        own = [unit for unit in observation.raw_data.units
               if unit.owner == common.player_id]
        origin = self._base_cell(own)
        if origin is None:
            return []
        cells = _spiral(origin, _PLACEMENT_RADIUS, self._bounds)
        start = self._placement_offset
        if start >= len(cells):
            start = self._placement_offset = 0
        return cells[start:start + _PLACEMENT_BATCH]

    def _building_order(self, faction: Faction, own: list[raw_pb2.Unit],
                        raw: raw_pb2.ObservationRaw,
                        common: raw_pb2.PlayerCommon
                        ) -> raw_pb2.ActionRawOrder | None:
        """The next building the base lacks, power first when it runs short.

        The base is a power plant, a refinery, a barracks and a war factory,
        then a second war factory and more refineries for their miners.
        """
        if raw.player.ready_buildings:
            return None
        production = _production(raw.player, 'Building')
        if production is not None and (
                production.type or production.queued or production.ready):
            return None
        wanted = [
            (faction.power, 1), (faction.refinery, 1), (faction.barracks, 1),
            (faction.factory, 1), (faction.factory, 2), (faction.refinery, 2),
            (faction.refinery, 3),
        ]
        base_done = all(_building_count(own, name) for name in faction.buildings)
        if base_done and common.power_output < common.power_drain + _POWER_MARGIN:
            wanted.insert(0, (faction.power, _building_count(own, faction.power) + 1))
        for type_name, count in wanted:
            if _building_count(own, type_name) >= count:
                continue
            option = _option(raw.player, type_name)
            if option is None or not option.enabled or option.at_build_limit:
                return None
            return remote_controller.raw_order('QueueProduction', type=type_name)
        return None

    def _unit_orders(self, faction: Faction, own: list[raw_pb2.Unit],
                     raw: raw_pb2.ObservationRaw,
                     common: raw_pb2.PlayerCommon) -> list[raw_pb2.ActionRawOrder]:
        """Vehicles always; infantry only with money to spare for them.
        Each is the best counter to the enemy types seen
        ([`_counter`]), the faction's own tank and infantry before any."""
        orders = []
        for producer, kind, type_name, reserve in (
                (faction.factory, 'Vehicle', self._counter(raw.player, 'Vehicle', faction.tank), 0),
                (faction.barracks, 'Infantry',
                 self._counter(raw.player, 'Infantry', faction.infantry),
                 _INFANTRY_RESERVE)):
            if not _building_count(own, producer):
                continue
            production = _production(raw.player, kind)
            # A finished unit leaves its factory by itself, as the seat's
            # sidebar strip sends it out.
            busy = (production is not None
                    and (production.type or production.queued or production.ready))
            if busy or common.credits < reserve:
                continue
            option = _option(raw.player, type_name)
            if option is None or not option.enabled or option.at_build_limit:
                continue
            orders.append(
                remote_controller.raw_order('QueueProduction', type=type_name))
        return orders

    def _note_enemies(self, raw: raw_pb2.ObservationRaw) -> None:
        """Remember the most enemy units of each type seen at once."""
        seen: dict[str, int] = {}
        for unit in raw.units:
            if (unit.alliance == raw_pb2.ALLIANCE_ENEMY
                    and unit.category != raw_pb2.UNIT_CATEGORY_BUILDING):
                seen[unit.unit_type] = seen.get(unit.unit_type, 0) + 1
        for type_name, count in seen.items():
            self._enemy_types[type_name] = max(count, self._enemy_types.get(type_name, 0))

    def _counter(self, player: raw_pb2.PlayerRaw, kind: str, default: str) -> str:
        """What `kind`'s factory builds next: of the armed types its sidebar
        offers now, the one whose Verses fare best against the enemy types
        seen (`Matchups.best_counter`); `default` without matchups or before
        any enemy is seen."""
        if self._matchups is None or not self._enemy_types:
            return default
        matchups = self._matchups
        candidates = []
        for option in player.build_options:
            unit = matchups.types.get(option.type)
            if (option.factory_kind != kind or not option.enabled or option.at_build_limit
                    or unit is None or unit.harvester or unit.engineer
                    or not matchups.weapons(option.type)):
                continue
            candidates.append(option.type)
        if default in candidates:
            # The faction's own pick wins ties.
            candidates.remove(default)
            candidates.insert(0, default)
        return matchups.best_counter(candidates, self._enemy_types) or default

    def _attack_orders(self, tags: list[int], targets: list[raw_pb2.Unit]
                       ) -> list[raw_pb2.ActionRawOrder]:
        """Each unit at the target its Hunt scan prefers among `targets`
        (`matchups_lib.focus_fire`): a unit that can hurt none of them is
        not ordered and keeps the game's own target choice. Without the
        queries, every unit attack-moves to the first target's cell and the
        game picks."""
        if self._query is None:
            cell = (targets[0].cell.x, targets[0].cell.y)
            return [remote_controller.raw_order('AttackMove', cell=cell, unit_tags=tags)]
        groups = matchups_lib.focus_fire(self._query, tags, [unit.tag for unit in targets])
        return [remote_controller.raw_order('Attack', unit_tag=target, unit_tags=shooters)
                for target, shooters in groups.items()]

    def _combat_orders(self, observation: pb.Observation,
                       own: list[raw_pb2.Unit]) -> list[raw_pb2.ActionRawOrder]:
        """Defend the base; attack the far start once the army is large.

        The army waits at home until it has `attack_group` units, then
        attacks together and keeps attacking until it is down to half of
        that, when the survivors come home to rebuild.
        """
        faction = self._faction
        frame = observation.game_loop
        if self._attack_cell is None:
            self._attack_cell = self._choose_attack_cell(own)
        combat = [unit for unit in own if _is_combat(unit, faction)]
        if not combat:
            self._attacking = False
            return []
        if len(combat) >= self._attack_group:
            self._attacking = True
        elif len(combat) < max(1, self._attack_group // 2):
            self._attacking = False
        tags = [unit.tag for unit in combat]
        visible = observation.raw_data.units
        base = self._base_cell(own)
        if base is not None:
            near = sorted(
                (unit for unit in visible
                 if unit.alliance == raw_pb2.ALLIANCE_ENEMY
                 and unit.category != raw_pb2.UNIT_CATEGORY_AIRCRAFT
                 and _distance2((unit.cell.x, unit.cell.y), base)
                 <= _DEFENSE_RADIUS_CELLS ** 2),
                key=lambda unit: (_distance2((unit.cell.x, unit.cell.y), base),
                                  unit.tag))
            if near:
                if frame - self._last_combat_frame < _DEFENSE_REFRESH_FRAMES:
                    return []
                self._last_combat_frame = frame
                return self._attack_orders(tags, near)
        if not self._attacking or self._attack_cell is None:
            return []
        front = self._front(combat)
        enemy = sorted(
            (unit for unit in visible
             if unit.alliance == raw_pb2.ALLIANCE_ENEMY
             and unit.category != raw_pb2.UNIT_CATEGORY_AIRCRAFT),
            key=lambda unit: (
                # Fight what fights back nearby first, then the nearest
                # building: the match ends when nothing of the enemy stands.
                not (unit.category != raw_pb2.UNIT_CATEGORY_BUILDING
                     and _distance2((unit.cell.x, unit.cell.y), front)
                     <= _ENGAGE_RADIUS_CELLS ** 2),
                _distance2((unit.cell.x, unit.cell.y), front),
                unit.tag))
        if enemy:
            if frame - self._last_combat_frame < _COMBAT_REFRESH_FRAMES:
                return []
            self._last_combat_frame = frame
            return self._attack_orders(tags, enemy)
        target = self._attack_cell
        if _distance2(front, target) <= _ARRIVED_RADIUS_CELLS ** 2:
            # Nothing in sight where the enemy started: look for what the
            # seat remembers under fog, else the other start locations.
            remembered = sorted(
                ((snap.cell.x, snap.cell.y)
                 for snap in observation.raw_data.snapshots
                 if snap.owner != observation.player_common.player_id),
                key=lambda cell: (_distance2(cell, front), cell))
            others = [cell for cell in self._starts if cell != target]
            if remembered:
                self._attack_cell = remembered[0]
            elif others:
                self._attack_cell = others[(frame // _ATTACK_REFRESH_FRAMES) % len(others)]
            target = self._attack_cell
        if frame - self._last_attack_frame >= _ATTACK_REFRESH_FRAMES:
            self._last_attack_frame = frame
            return [remote_controller.raw_order(
                'AttackMove', cell=target, unit_tags=tags)]
        return []

    @staticmethod
    def _front(combat: list[raw_pb2.Unit]) -> tuple[int, int]:
        """The army's middle cell: where it looks for something to attack."""
        xs = sorted(unit.cell.x for unit in combat)
        ys = sorted(unit.cell.y for unit in combat)
        return (xs[len(xs) // 2], ys[len(ys) // 2])

    def _choose_attack_cell(self,
                            own: list[raw_pb2.Unit]) -> tuple[int, int] | None:
        if len(self._starts) < 2:
            return None
        base = self._base_cell(own)
        if base is None:
            return self._starts[-1]
        return max(self._starts,
                   key=lambda cell: (_distance2(cell, base), cell[1], cell[0]))
