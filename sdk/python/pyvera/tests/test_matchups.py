"""Target choice the way the game makes it (`pyvera.lib.matchups`)."""
from __future__ import annotations

import pytest

from pyvera.lib import matchups, remote_controller
from vera20k_api import api_pb2 as pb


@pytest.fixture()
def skirmish(retail_server):
    """A joined Skirmish against Easy AI: the controller and the seat."""
    controller = retail_server.controller
    request = remote_controller.create_request(
        'XMP29U2.MAP',
        [remote_controller.player_setup(pb.PLAYER_TYPE_PARTICIPANT),
         remote_controller.player_setup(pb.PLAYER_TYPE_COMPUTER,
                                        difficulty=pb.DIFFICULTY_EASY)],
        random_seed=3, allow_debug=True)
    created = controller.create_game(request)
    seat = controller.join_game(created.seat_tokens[0]).player_id
    yield controller, seat


def test_the_rules_verses_say_a_dog_hurts_infantry_and_not_vehicles(skirmish):
    controller, _ = skirmish
    table = matchups.Matchups(controller.data(
        unit_types=True, weapons=True, warheads=True, names=True))
    # BadTeeth's ParasiteDog warhead: 100% against `none`, 0% against
    # `heavy`; a GI's weapon hurts a Rhino, though not fully.
    assert table.damage('DOG', 'E1') == 1.0
    assert table.damage('DOG', 'HTNK') == 0.0
    assert 0.0 < table.damage('E1', 'HTNK') < 1.0
    assert table.dps('DOG', 'HTNK') == 0.0 and table.dps('DOG', 'E1') > 0.0
    # Per credit, against Rhinos a Grizzly beats an IFV and a GI: a GI's
    # rifle does a fraction of its damage to `heavy` armor.
    assert table.best_counter(['E1', 'FV', 'MTNK'], {'HTNK': 4}) == 'MTNK'


def test_a_mixed_force_splits_its_fire_and_no_dog_is_sent_at_a_tank(skirmish):
    controller, seat = skirmish
    enemy = 1 - seat
    controller.step(2)
    units = controller.observe().observation.raw_data.units
    mcv = next(unit for unit in units if unit.owner == seat and unit.unit_type.endswith('MCV'))

    def create(kind: str, player: int, dx: int, count: int = 1) -> pb.DebugCommand:
        return pb.DebugCommand(create_unit=pb.DebugCreateUnit(
            type=kind, player_id=player, count=count,
            cell={'x': mcv.cell.x + dx, 'y': mcv.cell.y}))

    controller.debug([create('DOG', seat, 3, 2), create('E1', enemy, 5),
                      create('HTNK', enemy, 6)])
    controller.step(2)
    units = controller.observe().observation.raw_data.units
    dogs = [unit.tag for unit in units if unit.owner == seat and unit.unit_type == 'DOG']
    gis = [unit.tag for unit in units if unit.owner == seat and unit.unit_type == 'E1']
    enemies = {unit.tag: unit.unit_type for unit in units
               if unit.owner == enemy and unit.unit_type in ('E1', 'HTNK')}
    assert len(dogs) == 2 and gis and sorted(enemies.values()) == ['E1', 'HTNK']

    groups = matchups.focus_fire(controller.query, dogs + gis, list(enemies))
    by_shooter = {shooter: target for target, shooters in groups.items()
                  for shooter in shooters}
    # Each dog is sent at the infantryman, never at the Rhino; every group's
    # target is one of the enemies asked about.
    assert all(enemies[by_shooter[dog]] == 'E1' for dog in dogs)
    assert set(groups) <= set(enemies)


def test_a_never_use_weapon_counts_in_neither_secondary_slot():
    from vera20k_api import raw_pb2
    data = raw_pb2.ResponseData(
        names=[raw_pb2.NameTable(table='armors', names=['none'])],
        unit_types=[raw_pb2.UnitTypeData(
            name='SPY', primary_weapon='Gun', secondary_weapon='Scan',
            elite_primary_weapon='Gun', elite_secondary_weapon='EliteScan')],
        weapons=[raw_pb2.WeaponData(name='Gun'),
                 raw_pb2.WeaponData(name='Scan', never_use=True),
                 raw_pb2.WeaponData(name='EliteScan', never_use=True)])
    # What_Weapon_Should_I_Use @ 0x006F33BF reads the slot's own weapon,
    # the elite one for a veteran: neither scanner is ever fired.
    assert [weapon.name for weapon in matchups.Matchups(data).weapons('SPY')] == ['Gun', 'Gun']
