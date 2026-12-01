"""Target choice the way the game makes it (RFC 0002 section 22,
"Target choice").

The game decides for every unit which targets it may attack, with which
weapon, and which it prefers: `What_Weapon_Should_I_Use`, `GetFireError`
and `Greatest_Threat` with `Calculate_Threat_Score`. Two things here use
that:

- `focus_fire` asks the game, through the `threat` query, what each of the
  seat's units' Hunt scan (the scan a unit on Hunt runs, whatever its
  mission now) makes of the enemies in sight, and groups the
  units by the target each prefers. A unit whose scan admits none of them
  is left out: a dog is never sent at a tank.
- `Matchups` holds the rules' damage per second both ways (Verses with each
  weapon's damage, burst and rate of fire) for decisions the scan does not
  make, such as what to build against the enemy types seen, per credit. It
  is derived from the static data, not the game's decision.

    matchups = Matchups(controller.data(unit_types=True, weapons=True,
                                        warheads=True, names=True))
    for target, shooters in focus_fire(controller.query, own, enemies).items():
        ...
"""
from __future__ import annotations

from typing import Callable, Iterable, Mapping, Sequence

from vera20k_api import raw_pb2

# A `threat` query names at most this many candidates, and one request at
# most MAX_PAIRS over all its `threat` queries.
MAX_CANDIDATES = 256
MAX_PAIRS = 4096

Query = Callable[[Sequence[raw_pb2.Query]], raw_pb2.ResponseQuery]


def threats(query: Query, shooters: Iterable[int], candidates: Sequence[int]
            ) -> dict[int, list[tuple[int, int, int]]]:
    """Each shooter's admitted candidates as (score, target tag, weapon
    slot), best first, from `threat` queries batched so that no request
    passes `MAX_PAIRS`. Candidates past `MAX_CANDIDATES` are not asked
    about."""
    shooters = list(shooters)
    candidates = list(candidates)[:MAX_CANDIDATES]
    if not shooters or not candidates:
        return {shooter: [] for shooter in shooters}
    per_request = max(1, MAX_PAIRS // len(candidates))
    results = []
    for start in range(0, len(shooters), per_request):
        reply = query([
            raw_pb2.Query(threat=raw_pb2.QueryThreat(shooter_tag=shooter,
                                                     candidate_tags=candidates))
            for shooter in shooters[start:start + per_request]])
        results.extend(reply.results)
    ranked: dict[int, list[tuple[int, int, int]]] = {}
    for shooter, result in zip(shooters, results):
        admitted = []
        if result.HasField('threat'):
            admitted = [
                (candidate.score, candidate.tag, candidate.weapon_slot)
                for candidate in result.threat.candidates
                if candidate.verdict == raw_pb2.THREAT_VERDICT_ADMITTED]
        # Highest score first; a tie goes to the candidate listed first,
        # which need not be the one the scan's own walk order would keep.
        order = {tag: index for index, tag in enumerate(candidates)}
        admitted.sort(key=lambda entry: (-entry[0], order[entry[1]]))
        ranked[shooter] = admitted
    return ranked


def focus_fire(query: Query, shooters: Iterable[int], candidates: Sequence[int]
               ) -> dict[int, list[int]]:
    """The seat's units grouped by the target their Hunt scan prefers among
    `candidates`: {target tag: [shooter tags]}, in the order the targets
    were first chosen. A unit whose scan admits none is not in any group."""
    groups: dict[int, list[int]] = {}
    for shooter, ranked in threats(query, shooters, candidates).items():
        if ranked:
            groups.setdefault(ranked[0][1], []).append(shooter)
    return groups


class Matchups:
    """The rules' Verses between unit types, both ways, from `RequestData`
    with `unit_types`, `weapons`, `warheads` and `names`.

    `damage(attacker, target)` is the best fraction (0 to 1+, 1 = 100%) of
    an attacker type's base and elite weapons against a target type's
    armor, counting only weapons whose projectile can reach the target
    (air or ground) and whose warhead the target's armor lets it fire;
    `dps` the best damage per game second.
    """

    def __init__(self, data: raw_pb2.ResponseData) -> None:
        armors = next((list(table.names) for table in data.names if table.table == 'armors'), [])
        if not armors:
            raise ValueError('Matchups needs RequestData with names')
        self._armor = {name.lower(): index for index, name in enumerate(armors)}
        self.types: dict[str, raw_pb2.UnitTypeData] = {
            unit.name: unit for unit in data.unit_types}
        self._weapons = {weapon.name: weapon for weapon in data.weapons}
        self._warheads = {warhead.name: warhead for warhead in data.warheads}
        # `features.FeatureUnit.unit_type` is the type id + 1.
        self.names_by_feature_id = {unit.type_id + 1: unit.name for unit in data.unit_types}

    def weapons(self, type_name: str) -> list[raw_pb2.WeaponData]:
        unit = self.types.get(type_name)
        if unit is None:
            return []
        # (name, slot): the elite weapons replace the same slots.
        slots = ((unit.primary_weapon, 0), (unit.secondary_weapon, 1),
                 (unit.elite_primary_weapon, 0), (unit.elite_secondary_weapon, 1))
        found = []
        for name, slot in slots:
            weapon = self._weapons.get(name)
            # A `NeverUse=yes` weapon in the slot it resolves to leaves the
            # unit on its primary (What_Weapon_Should_I_Use @ 0x006F33BF).
            if weapon is not None and not (slot == 1 and weapon.never_use):
                found.append(weapon)
        return found

    def damage(self, attacker: str, target: str, *, target_airborne: bool = False) -> float:
        """The best Verses fraction of `attacker`'s weapons against `target`."""
        return max((verses for verses, _ in self._usable(attacker, target, target_airborne)),
                   default=0.0)

    def dps(self, attacker: str, target: str, *, target_airborne: bool = False) -> float:
        """The best damage per game second of `attacker`'s weapons against
        `target`: damage × burst × Verses ÷ rate of fire (frames) × 15."""
        return max((verses * weapon.damage * max(weapon.burst, 1) * 15.0
                    / max(weapon.rate_of_fire, 1)
                    for verses, weapon in self._usable(attacker, target, target_airborne)),
                   default=0.0)

    def _usable(self, attacker: str, target: str, target_airborne: bool
                ) -> list[tuple[float, raw_pb2.WeaponData]]:
        """`attacker`'s weapons that reach `target`'s layer and that its
        armor lets them fire at, with their Verses fraction."""
        unit = self.types.get(target)
        if unit is None:
            return []
        armor = self._armor.get(unit.armor.lower(), 0)
        airborne = target_airborne or unit.category == raw_pb2.UNIT_CATEGORY_AIRCRAFT
        usable = []
        for weapon in self.weapons(attacker):
            if not (weapon.targets_air if airborne else weapon.targets_ground):
                continue
            warhead = self._warheads.get(weapon.warhead)
            if warhead is None or armor >= len(warhead.verses_percent):
                continue
            if armor < len(warhead.can_fire) and not warhead.can_fire[armor]:
                continue
            usable.append((warhead.verses_percent[armor] / 100.0, weapon))
        return usable

    def counter_value(self, candidate: str, enemies: Mapping[str, int]) -> float:
        """How well `candidate` fares against an enemy force of {type:
        count}, per credit it costs: the share of the enemies' strength it
        destroys a second, less the share of its own the enemies destroy a
        second, divided by its cost. Range, speed and armor upgrades are
        left out."""
        unit = self.types.get(candidate)
        if unit is None:
            return float('-inf')
        dealt = sum(count * self.dps(candidate, enemy) / max(self.types[enemy].strength, 1)
                    for enemy, count in enemies.items() if enemy in self.types)
        taken = sum(count * self.dps(enemy, candidate)
                    for enemy, count in enemies.items()) / max(unit.strength, 1)
        return (dealt - taken) / max(unit.cost, 1)

    def best_counter(self, candidates: Iterable[str], enemies: Mapping[str, int]
                     ) -> str | None:
        """The candidate with the highest `counter_value`; the first on ties,
        None without candidates or without enemies seen."""
        candidates = list(candidates)
        if not candidates or not enemies:
            return None
        return max(candidates, key=lambda name: (self.counter_value(name, enemies),
                                                 -candidates.index(name)))
