"""The feature-layer functions, their lowering, `available_actions`,
`feature_screen` and `feature_minimap` (RFC 0002 sections 11, 12 and 22),
without a server."""
from __future__ import annotations

import numpy as np
import pytest

from pyvera.lib import actions, features
from vera20k_api import api_pb2 as pb, raw_pb2

# The general block, by id. A change here renumbers every agent's actions:
# extend the table at its end, never in between.
GENERAL = [
    'no_op', 'move_camera', 'move_camera_screen', 'select_point', 'select_rect',
    'select_control_group', 'select_type', 'select_combatants', 'select_next',
    'select_previous', 'select_health', 'select_veterancy', 'Smart_screen', 'formation_line',
    'sidebar_tab', 'sidebar_scroll', 'cameo_click', 'cameo_cancel', 'toggle_mode',
    'camera_center_base', 'camera_center_view', 'camera_bookmark_set',
    'camera_bookmark_recall', 'camera_radar_event', 'camera_follow', 'camera_scroll',
    'ui_formation_line', 'ui_formation_lock', 'ui_ferry', 'ui_ferry_waypoint', 'ui_guard_zone',
    'ui_guard_support', 'right_click', 'delete_marked', 'auto_load', 'cheer', 'diplomacy',
    'Smart_minimap',
]

ABILITIES = [
    raw_pb2.Ability(ability_id=0, name='Move', command=0,
                    target=raw_pb2.ABILITY_TARGET_CELL, takes_units=True),
    raw_pb2.Ability(ability_id=1, name='Stop', command=2,
                    target=raw_pb2.ABILITY_TARGET_NONE, takes_units=True),
    raw_pb2.Ability(ability_id=2, name='Guard', command=5,
                    target=raw_pb2.ABILITY_TARGET_ANY, takes_units=True),
    raw_pb2.Ability(ability_id=3, name='Produce_E1', command=9, type='E1',
                    target=raw_pb2.ABILITY_TARGET_NONE),
    raw_pb2.Ability(ability_id=4, name='Hold_E1', command=10, type='E1',
                    target=raw_pb2.ABILITY_TARGET_NONE),
    raw_pb2.Ability(ability_id=5, name='Place_GAPOWR', command=12, type='GAPOWR',
                    target=raw_pb2.ABILITY_TARGET_CELL),
    raw_pb2.Ability(ability_id=6, name='Launch_NukeSpecial', command=19, type='NukeSpecial',
                    target=raw_pb2.ABILITY_TARGET_CELL),
    raw_pb2.Ability(ability_id=10, name='Launch_ShieldSpecial', command=19,
                    type='ShieldSpecial', target=raw_pb2.ABILITY_TARGET_CELL),
    raw_pb2.Ability(ability_id=7, name='SellWallAtCell', command=22,
                    target=raw_pb2.ABILITY_TARGET_CELL),
    raw_pb2.Ability(ability_id=8, name='TakeProduct', command=27, factory_kind=3,
                    target=raw_pb2.ABILITY_TARGET_NONE),
    raw_pb2.Ability(ability_id=9, name='SetOffline', command=28, factory_kind=0,
                    target=raw_pb2.ABILITY_TARGET_NONE, takes_units=True),
    # A row that takes only an object: no minimap form.
    raw_pb2.Ability(ability_id=11, name='Attack', command=3,
                    target=raw_pb2.ABILITY_TARGET_UNIT, takes_units=True),
]


def functions() -> actions.Functions:
    # ShieldSpecial has no target action: its cameo's press fires it. The
    # radar launches NukeSpecial.
    return actions.feature_functions(ABILITIES, rules_hash=0xABC,
                                     fires_on_press=['ShieldSpecial'],
                                     radar_launch=['NukeSpecial'])


def test_the_general_block_keeps_its_ids_and_the_rows_follow_in_ability_order():
    table = functions()
    assert [f.name for f in actions.GENERAL_FUNCTIONS] == GENERAL
    assert [f.name for f in table][len(GENERAL):] == [
        'Move_screen', 'Move_minimap', 'Stop_quick', 'Guard_quick', 'Guard_screen',
        'Guard_minimap', 'Build_E1_quick', 'Hold_E1_quick', 'Place_GAPOWR_screen',
        'Launch_NukeSpecial_screen', 'Launch_NukeSpecial_minimap', 'Launch_ShieldSpecial_quick',
        'TakeProduct_3_quick', 'SetOffline_quick', 'Attack_screen']
    # The match's data names the superweapons the radar launches.
    data = raw_pb2.ResponseData(abilities=ABILITIES, superweapons=[
        raw_pb2.SuperWeaponData(name='NukeSpecial', radar_launch=True),
        raw_pb2.SuperWeaponData(name='ShieldSpecial', fires_on_press=True)])
    assert [f.name for f in actions.match_feature_functions(data, pb.ResponseGameInfo())] == [
        f.name for f in table]
    assert table.rules_hash == 0xABC
    assert all(f.id == index for index, f in enumerate(table))
    assert table.select_rect.args == (actions.SELECT_ADD, actions.SCREEN, actions.SCREEN2)
    sizes = actions.argument_sizes((64, 48), (32, 32))
    assert sizes[actions.SCREEN] == (64, 48) and sizes[actions.CONTROL_GROUP_ID] == (10,)


def _context(**fields) -> actions.LoweringContext:
    return actions.LoweringContext(camera_revision=7, **fields)


def test_each_family_lowers_to_its_wire_action():
    table = functions()
    context = _context(selection=(11, 12))

    def lower(call):
        return actions.to_actions(table, call, context)

    assert lower(table.no_op()) == []
    [point] = lower(table.select_point(1, (3, 4)))
    assert point.camera_revision == 7
    assert point.select_point.mode == raw_pb2.ActionSelectPoint.MODE_TOGGLE
    assert (point.select_point.point.x, point.select_point.point.y) == (3, 4)
    [rect] = lower(table.select_rect(1, (1, 2), (5, 6)))
    assert rect.select_rect.add and rect.select_rect.rects[0].p1.y == 6
    [group] = lower(table.select_control_group(1, 4))
    assert (group.selection.kind, group.selection.group) == (
        raw_pb2.ActionSelection.KIND_GROUP_ASSIGN, 4)
    [camera] = lower(table.move_camera((9, 10)))
    assert camera.camera_move.minimap_point.x == 9 and camera.camera_revision == 0
    [move] = lower(table.Move_screen((20, 21)))
    assert (move.unit_command.command, move.unit_command.point.x) == (0, 20)
    assert not move.unit_command.on_minimap and move.camera_revision == 7
    # The minimap forms are the radar's: a minimap point, no camera revision.
    [move] = lower(table.Move_minimap((2, 3)))
    assert (move.unit_command.command, move.unit_command.point.y) == (0, 3)
    assert move.unit_command.on_minimap and move.camera_revision == 0
    [smart] = lower(table.Smart_minimap((4, 5)))
    assert smart.spatial_order.on_minimap and smart.spatial_order.point.x == 4
    assert smart.camera_revision == 0
    [stop] = lower(table.Stop_quick())
    assert (stop.order.command, list(stop.order.unit_tags)) == (2, [11, 12])
    [offline] = lower(table.SetOffline_quick())
    assert offline.order.WhichOneof('value') == 'factory_kind'
    [build] = lower(table.Build_E1_quick())
    assert (build.order.command, build.order.type, list(build.order.unit_tags)) == (9, 'E1', [])
    [mode] = lower(table.toggle_mode(3))
    assert mode.mode.mode == raw_pb2.ActionToggleMode.MODE_PLANNING
    [key] = lower(table.ui_guard_support(1))
    assert key.ui_mode.mode == raw_pb2.ActionUiMode.MODE_GUARD_SUPPORT and key.ui_mode.on
    [scroll] = lower(table.camera_scroll(3))
    assert (scroll.camera.dx, scroll.camera.dy) == (actions.CAMERA_SCROLL_PIXELS, 0)
    [line] = lower(table.formation_line(1, (1, 1), (9, 1)))
    assert line.formation_line.block and len(line.formation_line.path) == 2
    with pytest.raises(ValueError):
        lower(table.select_control_group(5, 0))  # no sixth act
    with pytest.raises(ValueError):
        lower(table.Move_screen())


def _cameo(type_name, **state):
    return pb.SidebarCameo(type=type_name, **state)


def test_a_placement_presses_its_cameo_and_releases_in_one_batch():
    table = functions()
    strips = ((raw_pb2.SIDEBAR_TAB_BUILDING, (_cameo('GAPILE'), _cameo('GAPOWR', ready=True))),)
    batch = actions.to_actions(table, table.Place_GAPOWR_screen((30, 31)),
                               _context(strips=strips))
    assert [action.WhichOneof('action') for action in batch] == ['cameo_click', 'place_building']
    assert (batch[0].cameo_click.tab, batch[0].cameo_click.index) == (
        raw_pb2.SIDEBAR_TAB_BUILDING, 1)
    assert batch[1].camera_revision == 7
    # Armed already: the release alone. Another pointer armed: dropped first.
    armed = actions.to_actions(table, table.Place_GAPOWR_screen((30, 31)),
                               _context(strips=strips, placement_type='GAPOWR'))
    assert [action.WhichOneof('action') for action in armed] == ['place_building']
    other = actions.to_actions(table, table.Place_GAPOWR_screen((30, 31)),
                               _context(strips=strips, super_weapon_type='NukeSpecial'))
    assert [action.WhichOneof('action') for action in other] == [
        'right_click', 'cameo_click', 'place_building']
    with pytest.raises(ValueError):
        actions.to_actions(table, table.Launch_NukeSpecial_screen((1, 1)), _context())
    # The radar's launch: the press, then the minimap release.
    strips = ((raw_pb2.SIDEBAR_TAB_DEFENSE, (_cameo('NukeSpecial', superweapon=True),)),)
    batch = actions.to_actions(table, table.Launch_NukeSpecial_minimap((6, 7)),
                               _context(strips=strips))
    assert [action.WhichOneof('action') for action in batch] == [
        'cameo_click', 'super_weapon_target']
    target = batch[1]
    assert target.super_weapon_target.on_minimap and target.camera_revision == 0
    assert (target.super_weapon_target.point.x, target.super_weapon_target.point.y) == (6, 7)
    # No placement from the minimap: arming a building clears the selection.
    assert not any(f.name.startswith('Place_') and f.name.endswith('_minimap') for f in table)


def test_a_superweapon_its_press_fires_is_the_press_alone():
    table = functions()
    strips = ((raw_pb2.SIDEBAR_TAB_BUILDING,
               (_cameo('ShieldSpecial', superweapon=True, ready=True),)),)
    [press] = actions.to_actions(table, table.Launch_ShieldSpecial_quick(),
                                 _context(strips=strips))
    assert press.WhichOneof('action') == 'cameo_click' and press.cameo_click.index == 0
    observation = _observation(cameos=[_cameo('ShieldSpecial', superweapon=True, ready=True)])
    assert table.Launch_ShieldSpecial_quick.id in features.available_actions(observation, table)


def _observation(abilities=(), cameos=(), radar_online=False) -> pb.Observation:
    observation = pb.Observation()
    observation.abilities.extend(abilities)
    observation.player_common.radar_online = radar_online
    strip = observation.ui.sidebar.strips.add(tab=raw_pb2.SIDEBAR_TAB_INFANTRY)
    strip.cameos.extend(cameos)
    return observation


def test_available_actions_project_the_servers_answers():
    table = functions()
    general = set(range(len(GENERAL))) - {table.Smart_minimap.id}
    always = general | {table.TakeProduct_3_quick.id}
    assert set(features.available_actions(_observation(), table)) == always
    abilities = [raw_pb2.UnitAbility(command=0, needs_point=True),
                 raw_pb2.UnitAbility(command=2, needs_point=False),
                 raw_pb2.UnitAbility(command=5, needs_point=True)]
    cameos = [_cameo('E1', enabled=True, building=True),
              _cameo('NukeSpecial', superweapon=True, ready=True)]
    observation = _observation(abilities=abilities, cameos=cameos)
    offered = set(features.available_actions(observation, table)) - always
    # Guard's target is any: its answer names one form, both are offered.
    assert {table[i].name for i in offered} == {
        'Move_screen', 'Stop_quick', 'Guard_quick', 'Guard_screen', 'Build_E1_quick',
        'Hold_E1_quick', 'Launch_NukeSpecial_screen'}
    # With the radar online the minimap forms join them.
    online = _observation(abilities=abilities, cameos=cameos, radar_online=True)
    assert {table[i].name for i in set(features.available_actions(online, table)) - always} == \
        {table[i].name for i in offered} | {
            'Smart_minimap', 'Move_minimap', 'Guard_minimap', 'Launch_NukeSpecial_minimap'}
    # At its limit, held: no Build, no Hold.
    limited = _observation(cameos=[_cameo('E1', enabled=True, at_build_limit=True, held=True)])
    assert set(features.available_actions(limited, table)) == always


def test_feature_screen_stacks_the_layers_in_spec_order():
    screen = (4, 3)
    observation = pb.Observation()
    layers = observation.spatial.screen
    layers.height_map.bits_per_pixel = 8
    layers.height_map.data = bytes(range(12))
    ground = layers.ground_objects
    ground.unit_type.bits_per_pixel = 32
    ground.unit_type.data = np.arange(12, dtype='<u4').tobytes()
    planes = features.feature_screen(observation, screen)
    spec = features.feature_observation_spec(screen, (2, 2))['feature_screen']
    assert planes.shape == spec == (46, 3, 4) and planes.dtype == np.int32
    names = [feature.name for feature in features.SCREEN_FEATURES]
    assert names[:2] == ['height_map', 'visibility_map']
    assert names[10] == 'ground_unit_type' and names[-1] == 'air_unit_density'
    assert planes[0, 2, 3] == 11 and planes[names.index('ground_unit_type'), 1, 0] == 4
    assert not planes[names.index('air_unit_type')].any()
    by_name = {feature.name: feature for feature in features.SCREEN_FEATURES}
    assert by_name['effects'].scale == len(raw_pb2.EffectKind.values()) == 9


def test_feature_minimap_stacks_the_radar_layers_in_spec_order():
    minimap = (4, 3)
    observation = pb.Observation()
    layers = observation.spatial.minimap
    layers.player_id.bits_per_pixel = 8
    layers.player_id.data = bytes(range(12))
    layers.resources.bits_per_pixel = 32
    layers.resources.data = np.arange(12, dtype='<u4').tobytes()
    planes = features.feature_minimap(observation, minimap)
    spec = features.feature_observation_spec((8, 8), minimap)['feature_minimap']
    assert planes.shape == spec == (10, 3, 4) and planes.dtype == np.int32
    names = [feature.name for feature in features.MINIMAP_FEATURES]
    assert names == ['height_map', 'visibility_map', 'camera', 'player_id', 'player_relative',
                     'selected', 'resources', 'alerts', 'buildable', 'pathable']
    assert planes[names.index('player_id'), 2, 3] == 11
    assert planes[names.index('resources'), 1, 0] == 4
    assert not planes[names.index('height_map')].any()
    # The match scales the owner plane.
    scaled = {feature.name: feature.scale for feature in features.minimap_features(houses=5)}
    assert scaled['player_id'] == 6 and scaled['alerts'] == 5


def test_the_match_scales_the_type_owner_and_health_planes():
    data = raw_pb2.ResponseData(unit_types=[
        raw_pb2.UnitTypeData(type_id=0, name='E1', strength=125),
        raw_pb2.UnitTypeData(type_id=1, name='MTNK', strength=300)])
    scaled = {feature.name: feature.scale
              for feature in features.match_screen_features(data, houses=11)}
    assert scaled['ground_unit_type'] == 3 and scaled['air_unit_type'] == 3
    assert scaled['ground_player_id'] == 12
    assert scaled['bridge_unit_hit_points'] == 301


def test_a_step_refuses_a_call_reading_state_an_earlier_call_changes():
    table = functions()
    # The server gives a screen order to its current selection.
    assert actions.check_step(table, [table.select_point(0, (3, 3)), table.Move_screen((5, 5))]) \
        == [False, True]
    for calls in ([table.select_point(0, (3, 3)), table.Stop_quick()],
                  [table.right_click(), table.Place_GAPOWR_screen((5, 5))],
                  [table.camera_center_view(), table.Move_screen((5, 5))]):
        with pytest.raises(ValueError):
            actions.check_step(table, calls)
    # Setting a group changes no selection.
    assert actions.check_step(table, [table.select_control_group(1, 4), table.Stop_quick()]) \
        == [False, False]
    # A press that fires at once keeps the selection and arms no pointer.
    assert actions.check_step(table, [table.Launch_ShieldSpecial_quick(), table.Stop_quick()]) \
        == [False, False]
    # The minimap forms read no camera, and a radar click may recentre it.
    assert actions.check_step(table, [table.camera_center_view(), table.Smart_minimap((1, 1)),
                                      table.Move_minimap((2, 2))]) == [False, True, True]
    for calls in ([table.Smart_minimap((1, 1)), table.Move_screen((5, 5))],
                  [table.cameo_click(0, 0), table.Launch_NukeSpecial_minimap((1, 1))]):
        with pytest.raises(ValueError):
            actions.check_step(table, calls)


def test_the_match_sizes_the_house_and_cameo_arguments():
    # Thirty players and a modded strip past the native 75 records.
    table = actions.feature_functions(ABILITIES, rules_hash=0xABC, houses=34, cameos=120)
    [ally] = actions.to_actions(table, table.diplomacy(29), _context())
    assert ally.diplomacy.player_id == 29
    [press] = actions.to_actions(table, table.cameo_click(0, 100), _context())
    assert press.cameo_click.index == 100
    with pytest.raises(ValueError):
        actions.to_actions(table, table.diplomacy(34), _context())
    # Without a match: the engine's bounds, a one-byte house index.
    default = functions()
    [ally] = actions.to_actions(default, default.diplomacy(200), _context())
    assert ally.diplomacy.player_id == 200
    # The native strip accepts one entry past 75, and no more.
    [press] = actions.to_actions(default, default.cameo_click(0, 75), _context())
    assert press.cameo_click.index == 75
    with pytest.raises(ValueError):
        actions.to_actions(default, default.cameo_click(0, 76), _context())
    assert actions.argument_sizes((8, 8), (8, 8), table.argument_sizes)[actions.PLAYER_ID] == (34,)


def test_a_raw_order_label_names_its_feature_function_or_why_not():
    table = functions()

    def order(command: int, **fields) -> raw_pb2.Action:
        return raw_pb2.Action(order=raw_pb2.ActionRawOrder(command=command, **fields))

    def name(action: raw_pb2.Action) -> str:
        [read] = actions.label_functions(table, [action])
        assert (read.call is None) == bool(read.reason)
        return table[read.call.function].name if read.call else read.reason

    assert name(order(2, unit_tags=[5])) == 'Stop_quick'
    # Guard without a target is its quick form.
    assert name(order(5, unit_tags=[5])) == 'Guard_quick'
    assert name(order(9, type='E1')) == 'Build_E1_quick'
    assert name(order(27, factory_kind=3)) == 'TakeProduct_3_quick'
    assert name(order(19, type='ShieldSpecial', cell=raw_pb2.CellPoint(x=3, y=4))) == \
        'Launch_ShieldSpecial_quick'
    assert name(raw_pb2.Action(cheer=raw_pb2.ActionCheer())) == 'cheer'
    [read] = actions.label_functions(
        table, [raw_pb2.Action(diplomacy=raw_pb2.ActionDiplomacy(player_id=3))])
    assert read.call.arguments == [3]
    # A target needs a screen point; a replay records no camera.
    assert 'camera' in name(order(0, unit_tags=[5], cell=raw_pb2.CellPoint(x=3, y=4)))
    assert 'camera' in name(order(12, type='GAPOWR', cell=raw_pb2.CellPoint(x=3, y=4)))
    assert 'no feature function' in name(order(22, cell=raw_pb2.CellPoint(x=3, y=4)))
    assert 'no feature function' in name(raw_pb2.Action(resign=raw_pb2.ActionResign()))


def test_an_interface_table_sizes_every_argument_and_counts_its_actions():
    from pyvera.bin import valid_actions
    table = actions.feature_functions(ABILITIES, rules_hash=0xABC, houses=5, cameos=9,
                                      screen=(8, 6), minimap=(4, 3))
    sizes = table.sizes()
    assert sizes[actions.SCREEN] == (8, 6) and sizes[actions.MINIMAP] == (4, 3)
    assert sizes[actions.PLAYER_ID] == (5,) and sizes[actions.CAMEO_ID] == (9,)
    counts = dict(zip((f.name for f in table), valid_actions.feature_counts(table)))
    assert counts['no_op'] == 1 and counts['move_camera'] == 12
    assert counts['select_point'] == 4 * 8 * 6
    assert counts['select_rect'] == 2 * (8 * 6) ** 2
    assert counts['cameo_click'] == 4 * 9 and counts['diplomacy'] == 5
    assert counts['Move_screen'] == 48 and counts['Stop_quick'] == 1
    assert counts['Smart_minimap'] == 12 and counts['Move_minimap'] == 12
    with pytest.raises(ValueError):
        functions().sizes()


def test_a_label_reads_back_as_the_call_that_lowered_it():
    # Every lowering, its actions labelled in batch order, reads back as the
    # call: the inverse of `to_actions` against the same observation.
    table = functions()
    strips = ((raw_pb2.SIDEBAR_TAB_BUILDING, (_cameo('GAPILE'), _cameo('GAPOWR', ready=True),
                                              _cameo('NukeSpecial', superweapon=True),
                                              _cameo('ShieldSpecial', superweapon=True))),)
    context = _context(selection=(11, 12), strips=strips)
    calls = [
        table.move_camera((9, 10)), table.move_camera_screen((3, 4)),
        table.select_point(2, (3, 4)), table.select_rect(1, (1, 2), (5, 6)),
        table.select_control_group(4, 3), table.select_combatants(), table.Smart_screen((7, 8)),
        table.formation_line(1, (1, 1), (9, 1)), table.sidebar_tab(2), table.sidebar_scroll(1),
        table.cameo_click(0, 0), table.cameo_cancel(1, 3), table.toggle_mode(4),
        table.camera_center_view(), table.camera_bookmark_recall(2), table.camera_scroll(2),
        table.ui_ferry(1), table.right_click(), table.delete_marked(), table.auto_load(),
        table.cheer(), table.diplomacy(5), table.Move_screen((20, 21)), table.Guard_screen((2, 2)),
        table.Stop_quick(), table.Guard_quick(), table.Build_E1_quick(), table.Hold_E1_quick(),
        table.TakeProduct_3_quick(), table.SetOffline_quick(), table.Place_GAPOWR_screen((30, 31)),
        table.Launch_NukeSpecial_screen((5, 6)), table.Launch_ShieldSpecial_quick(),
        table.Smart_minimap((7, 8)), table.Move_minimap((3, 3)), table.Guard_minimap((2, 2)),
        table.Launch_NukeSpecial_minimap((5, 6)),
    ]
    for call in calls:
        batch = actions.to_actions(table, call, context)
        for action_id, action in enumerate(batch, start=40):
            action.action_id = action_id
        read = actions.label_functions(table, batch, context)
        assert [entry.call for entry in read if not entry.merged] == [call], table[call.function].name
    # Another pointer armed: its right click, the press and the release are
    # one placement.
    armed = context._replace(super_weapon_type='NukeSpecial')
    batch = actions.to_actions(table, table.Place_GAPOWR_screen((30, 31)), armed)
    for action_id, action in enumerate(batch, start=7):
        action.action_id = action_id
    read = actions.label_functions(table, batch, armed)
    assert [entry.merged for entry in read] == [True, True, False]
    assert read[2].call == table.Place_GAPOWR_screen((30, 31))
    # Already armed: the release alone is the placement of the armed type.
    [release] = actions.to_actions(table, table.Place_GAPOWR_screen((4, 5)),
                                   context._replace(placement_type='GAPOWR'))
    [read] = actions.label_functions(table, [release], context._replace(placement_type='GAPOWR'))
    assert read.call == table.Place_GAPOWR_screen((4, 5))
    # Without the press's type (no strip) the parts stay their own.
    batch = actions.to_actions(table, table.Place_GAPOWR_screen((30, 31)), context)
    for action_id, action in enumerate(batch, start=1):
        action.action_id = action_id
    press, place = actions.label_functions(table, batch, _context())
    assert press.call == table.cameo_click(0, 1) and place.call is None
    assert 'no armed type' in place.reason
    # A kind no function sends says so.
    [chat] = actions.label_functions(table, [raw_pb2.Action(chat=raw_pb2.ActionChat())])
    assert chat.call is None and chat.reason.startswith('chat:')
    # The additive selection keys have no function; an unnamed kind says so.
    additive, unnamed = actions.label_functions(table, [
        raw_pb2.Action(selection=raw_pb2.ActionSelection(
            kind=raw_pb2.ActionSelection.KIND_COMBATANTS, additive=True)),
        raw_pb2.Action(selection=raw_pb2.ActionSelection())])
    assert additive.call is None and 'additive select_combatants' in additive.reason
    assert unnamed.call is None and 'names no selection' in unnamed.reason
    # The radar's placement release has no function.
    [place] = actions.label_functions(table, [raw_pb2.Action(
        action_id=3, place_building=raw_pb2.ActionPlaceBuilding(
            point=raw_pb2.SpatialPoint(x=1, y=1), on_minimap=True))],
        context._replace(placement_type='GAPOWR'))
    assert place.call is None and 'minimap form' in place.reason
