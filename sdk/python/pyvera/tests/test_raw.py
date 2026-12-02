"""The raw interface against a real match: observations, actions and data."""
from __future__ import annotations

import os

import pytest

from pyvera.agents import scripted_raw
from pyvera.bin import raw_bot_match
from pyvera.lib import remote_controller
from vera20k_api import api_pb2 as pb
from vera20k_api import raw_pb2

MAP = 'XMP29U2.MAP'  # "The Alamo", two players


def test_cursor_and_smart_helpers_preserve_target_and_modifiers():
    query = remote_controller.cursor_query(
        iter([3, 4]), unit_tag=8, fallback_cell=(12, 13), ctrl=True, alt=True)
    click = remote_controller.smart_action(
        [3, 4], unit_tag=8, fallback_cell=raw_pb2.CellPoint(x=12, y=13),
        ctrl=True, alt=True)
    assert query.WhichOneof('query') == 'cursor_action'
    assert query.cursor_action.SerializeToString() == click.SerializeToString()
    assert click.WhichOneof('target') == 'unit_tag'
    assert click.unit_tags == [3, 4]
    assert click.fallback_cell == raw_pb2.CellPoint(x=12, y=13)
    assert click.modifiers.ctrl and click.modifiers.alt and not click.modifiers.shift
    point = remote_controller.cursor_query([3], cell=(0, 0))
    assert point.cursor_action.WhichOneof('target') == 'cell'
    assert not point.cursor_action.HasField('fallback_cell')


def test_selection_helper_preserves_kind_tags_and_shift():
    tags = remote_controller.selection_action(
        raw_pb2.ActionSelection.KIND_TAGS, unit_tags=[4, 5], additive=True)
    assert tags.kind == raw_pb2.ActionSelection.KIND_TAGS
    assert tags.unit_tags == [4, 5] and tags.additive
    next_object = remote_controller.selection_action(
        raw_pb2.ActionSelection.KIND_NEXT)
    assert next_object.kind == raw_pb2.ActionSelection.KIND_NEXT
    assert not next_object.unit_tags and not next_object.additive
    assigned = remote_controller.control_group_action(
        raw_pb2.ActionSelection.KIND_GROUP_ASSIGN, 4)
    assert assigned.group == 4
    assert assigned.kind == raw_pb2.ActionSelection.KIND_GROUP_ASSIGN
    recalled = remote_controller.selection_action(
        raw_pb2.ActionSelection.KIND_GROUP_RECALL, group=7)
    assert recalled.group == 7
    interface = pb.InterfaceOptions(raw_affects_selection=True)
    join = pb.RequestJoinGame(seat_token='t')
    join.interface.CopyFrom(interface)
    assert join.interface.raw_affects_selection


def test_click_helpers_reject_ambiguous_targets():
    for build in (remote_controller.cursor_query, remote_controller.smart_action):
        with pytest.raises(ValueError):
            build([1])
        with pytest.raises(ValueError):
            build([1], cell=(1, 2), unit_tag=3)
        with pytest.raises(ValueError):
            build([1], cell=(1, 2), fallback_cell=(3, 4))


def test_smart_sends_the_original_click_and_action_id():
    click = remote_controller.smart_action([5], cell=(7, 9), shift=True)
    class Sink:
        def actions(self, actions):
            return actions

    actions = remote_controller.RemoteController.smart(Sink(), click, action_id=42)
    assert len(actions) == 1
    assert actions[0].action_id == 42
    assert actions[0].WhichOneof('action') == 'smart'
    assert actions[0].smart == click


def _request(*, allow_whole_map_view: bool = False,
             action_delay_frames: int = 0,
             max_game_loops: int = 0) -> pb.RequestCreateGame:
    players = [
        remote_controller.player_setup(
            pb.PLAYER_TYPE_PARTICIPANT, name='Raw', country=0),
        remote_controller.player_setup(
            pb.PLAYER_TYPE_COMPUTER, difficulty=pb.DIFFICULTY_EASY),
    ]
    return remote_controller.create_request(
        MAP, players, random_seed=1, allow_debug=True,
        max_game_loops=max_game_loops,
        allow_whole_map_view=allow_whole_map_view,
        action_delay_frames=action_delay_frames)


@pytest.fixture()
def seat_match(retail_server):
    """A fresh match whose seat is the administrator's connection."""
    controller = retail_server.controller
    created = controller.create_game(_request())
    seat = controller.join_game(created.seat_tokens[0]).player_id
    return controller, seat


def _own(observation: pb.Observation, seat: int) -> list[raw_pb2.Unit]:
    return [unit for unit in observation.raw_data.units if unit.owner == seat]


def _own_type(observation: pb.Observation, seat: int,
              type_name: str) -> raw_pb2.Unit | None:
    return next((unit for unit in _own(observation, seat)
                 if unit.unit_type == type_name), None)


def _option_enabled(observation: pb.Observation, type_name: str) -> bool:
    for option in observation.raw_data.player.build_options:
        if option.type == type_name:
            return option.enabled and not option.at_build_limit
    return False


def _step_until(controller: remote_controller.RemoteController,
                predicate, *, limit: int = 4000,
                chunk: int = 64) -> pb.Observation:
    """Step until `predicate(observation)` holds or `limit` frames have run."""
    while controller.status == pb.STATUS_IN_GAME:
        observation = controller.observe().observation
        if predicate(observation):
            return observation
        if observation.game_loop >= limit:
            break
        controller.step(chunk)
    return controller.observe().observation


def test_data_contains_the_stock_types(seat_match):
    controller, _seat = seat_match
    data = controller.data()
    assert data.rules_hash
    names = {unit.name for unit in data.unit_types}
    assert 'AMCV' in names
    assert 'GACNST' in names


def test_observation_lists_the_seats_mcv_and_hides_the_enemy(retail_server):
    controller = retail_server.controller
    created = controller.create_game(_request(allow_whole_map_view=True))
    seat = controller.join_game(created.seat_tokens[0]).player_id

    response = controller.observe()
    common = response.observation.player_common
    assert common.player_id == seat
    assert common.country == 'Americans'
    raw = response.observation.raw_data
    mcv = next(unit for unit in raw.units
               if unit.owner == seat and unit.unit_type == 'AMCV')
    assert mcv.category == raw_pb2.UNIT_CATEGORY_VEHICLE
    assert mcv.alliance == raw_pb2.ALLIANCE_SELF
    assert mcv.HasField('health') and mcv.health > 0
    assert mcv.HasField('health_max') and mcv.health_max >= mcv.health
    assert mcv.HasField('facing')
    assert mcv.HasField('mission')

    # Under the shroud no enemy of the seat is readable at frame 0.
    assert not any(unit.alliance == raw_pb2.ALLIANCE_ENEMY
                   for unit in raw.units)
    # The spectator's whole-map view of the same frame reads the opponent.
    whole = controller.observe(disable_fog=True).observation.raw_data
    assert any(unit.owner != seat for unit in whole.units)


def test_an_invalid_action_rejects_the_whole_batch(seat_match):
    controller, seat = seat_match
    observation = controller.observe().observation
    mcv = _own_type(observation, seat, 'AMCV')
    assert mcv is not None
    cell = (mcv.cell.x, mcv.cell.y)
    batch = [
        raw_pb2.Action(action_id=1, order=remote_controller.raw_order(
            'Move', cell=cell, unit_tags=[mcv.tag])),
        raw_pb2.Action(action_id=2, order=remote_controller.raw_order(
            'Move', cell=cell, unit_tags=[2 ** 64 - 1])),
    ]
    result = controller.actions(batch)
    assert len(result.result) == len(batch)
    codes = {entry.action_id: entry.code for entry in result.result}
    assert codes[2] in (raw_pb2.ACTION_RESULT_INVALID_ARGUMENT,
                        raw_pb2.ACTION_RESULT_INVALID_TARGET)
    assert codes[1] == raw_pb2.ACTION_RESULT_BATCH_REJECTED
    assert controller.status == pb.STATUS_IN_GAME


def test_queue_production_executes(seat_match):
    controller, seat = seat_match
    observation = controller.observe().observation
    mcv = _own_type(observation, seat, 'AMCV')
    assert mcv is not None
    deployed = controller.act([remote_controller.raw_order(
        'DeployMcv', unit_tags=[mcv.tag])])
    assert deployed.result[0].code == raw_pb2.ACTION_RESULT_SUCCESS
    observation = _step_until(
        controller, lambda seen: _option_enabled(seen, 'GAPOWR'), limit=6000)
    assert _option_enabled(observation, 'GAPOWR')

    response = controller.act([
        remote_controller.raw_order('QueueProduction', type='GAPOWR')])
    entry = response.result[0]
    assert entry.code == raw_pb2.ACTION_RESULT_SUCCESS, entry

    executed = None
    for _ in range(12):
        controller.step(8)
        reply = controller.observe()
        executed = next(
            (action for action in reply.actions
             if action.action_id == entry.action_id
             and action.action.HasField('order')
             and action.action.order.type == 'GAPOWR'), None)
        if executed is not None:
            break
        refused = next((error for error in reply.action_errors
                        if error.action_id == entry.action_id), None)
        if refused is None:
            continue
        assert refused.result == raw_pb2.ACTION_RESULT_PREREQUISITE, refused
        # The construction yard was still building up; the next order is
        # accepted once it is online.
        entry = controller.act([
            remote_controller.raw_order('QueueProduction', type='GAPOWR')]).result[0]
        assert entry.code == raw_pb2.ACTION_RESULT_SUCCESS, entry
    assert executed is not None
    assert executed.action.order.command == (
        remote_controller.RAW_COMMANDS['QueueProduction'])
    assert executed.game_loop > 0


def test_a_refused_placement_is_reported_at_execution(seat_match):
    controller, seat = seat_match
    observation = controller.observe().observation
    mcv = _own_type(observation, seat, 'AMCV')
    assert mcv is not None
    cell = (mcv.cell.x, mcv.cell.y)
    response = controller.act([remote_controller.raw_order(
        'PlaceReadyBuilding', type='GAPOWR', cell=cell)])
    entry = response.result[0]
    # Nothing is ready, so the order is admitted and the receiver refuses it.
    assert entry.code == raw_pb2.ACTION_RESULT_SUCCESS, entry

    refused = None
    for _ in range(4):
        controller.step(2)
        reply = controller.observe()
        refused = next((error for error in reply.action_errors
                        if error.action_id == entry.action_id), None)
        if refused is not None:
            break
    assert refused is not None
    assert refused.command == (
        remote_controller.RAW_COMMANDS['PlaceReadyBuilding'])
    assert refused.result in (raw_pb2.ACTION_RESULT_NOT_READY,
                              raw_pb2.ACTION_RESULT_CANNOT_PLACE,
                              raw_pb2.ACTION_RESULT_GONE,
                              raw_pb2.ACTION_RESULT_OTHER)


def _slow_enabled() -> bool:
    required = os.environ.get('VERA20K_REQUIRE_RETAIL_ASSETS', '0') not in ('', '0')
    asked = os.environ.get('VERA20K_RAW_BOT_MATCH', '0') not in ('', '0')
    return required or asked


@pytest.mark.slow
@pytest.mark.skipif(
    not _slow_enabled(),
    reason='a full match; set VERA20K_RAW_BOT_MATCH=1 '
           '(or VERA20K_REQUIRE_RETAIL_ASSETS=1) to run it')
def test_scripted_bot_wins(retail_server):
    controller = retail_server.controller
    created = controller.create_game(_request(max_game_loops=90_000))
    seat = controller.join_game(created.seat_tokens[0]).player_id
    info = controller.game_info()
    bot = scripted_raw.ScriptedRawBot(info.start_raw)
    final, state_hash = raw_bot_match.play(controller, seat, bot, step_frames=8)
    results = {result.player_id: result.result for result in final.player_result}
    assert results.get(seat) == pb.RESULT_VICTORY, (
        f'frame {final.observation.game_loop}, '
        f'{pb.EndReason.Name(final.end_reason)}, results {results}, '
        f'hash {state_hash:#018x}')
