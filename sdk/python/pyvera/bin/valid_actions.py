"""Print the action spec for a map and window, with the flattened action
count (`pysc2.bin.valid_actions`).

    python -m pyvera.bin.valid_actions --map MoveToBeacon [--window 22x22]
    python -m pyvera.bin.valid_actions --map MoveToBeacon --action-space features \
        [--feature-screen 64 --feature-minimap 64]

Raw: a function is counted as `VeraGymEnv` calls it: its unit list is every
unit of the seat (one choice), and a cell or a target unit is one of the
window's cells. The window defaults to a mini-game's play area, else the
whole cell frame.

Features: a function is counted over its arguments' sizes (`Functions.sizes`):
a point is one of its layer's pixels, the others one of their values, the
house and cameo arguments sized by the match.
"""
from __future__ import annotations

import argparse

from pyvera import maps
from pyvera.env.vera_env import VeraEnv
from pyvera.lib import actions, features


def feature_counts(functions: actions.Functions) -> list[int]:
    """Each function's flattened action count: the product of its arguments'
    sizes, a point's width times height."""
    sizes = functions.sizes()
    counts = []
    for function in functions:
        count = 1
        for kind in function.args:
            for size in sizes[kind]:
                count *= size
        counts.append(count)
    return counts


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--map', default='MoveToBeacon')
    parser.add_argument('--window', default=None, help='WIDTHxHEIGHT in cells (raw)')
    parser.add_argument('--action-space', choices=('raw', 'features'), default='raw')
    parser.add_argument('--feature-screen', type=int, default=64)
    parser.add_argument('--feature-minimap', type=int, default=64)
    parser.add_argument('--hide', action='store_true', help='only the totals')
    args = parser.parse_args(argv)
    spec = maps.get(args.map)
    if args.action_space == 'features':
        interface = features.AgentInterfaceFormat(
            action_space=features.FEATURES, screen=(args.feature_screen,) * 2,
            minimap=(args.feature_minimap,) * 2)
        with VeraEnv(map_name=spec, agent_interface_format=interface) as env:
            functions = env.action_spec()[0]
        counts = feature_counts(functions)
        sizes = functions.sizes()
        if not args.hide:
            for function, count in zip(functions, counts):
                shown = ', '.join(f'{kind} {"x".join(str(size) for size in sizes[kind])}'
                                  for kind in function.args) or '-'
                print(f'{function.id:5d} {function.name}: {shown} ({count})')
        print(f'{len(functions)} functions, screen {args.feature_screen}, minimap '
              f'{args.feature_minimap}, {sum(counts)} flattened actions')
        return 0
    with VeraEnv(map_name=spec) as env:
        functions = env.action_spec()[0]
        frame = env.reset()[0].observation['cell_frame']
    if args.window:
        width, height = (int(value) for value in args.window.lower().split('x'))
    elif spec.area():
        _, _, width, height = spec.area()
    else:
        width, height = int(frame[2]), int(frame[3])
    raw_sizes = {actions.UNIT_TAGS: 1, actions.WORLD: width * height,
                 actions.TARGET_UNIT_TAG: width * height}
    total = 0
    for function in functions:
        count = 1
        for kind in function.args:
            count *= raw_sizes[kind]
        total += count
        if not args.hide:
            print(f'{function.id:5d} {function.name}: {", ".join(function.args) or "-"} '
                  f'({count})')
    print(f'{len(functions)} functions, window {width}x{height}, {total} flattened actions')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
