"""Print the action spec for a map and window, with the flattened action
count (`pysc2.bin.valid_actions`).

    python -m pyvera.bin.valid_actions --map MoveToBeacon [--window 22x22]

A function is counted as `VeraGymEnv` calls it: its unit list is every unit
of the seat (one choice), and a cell or a target unit is one of the
window's cells. The window defaults to a mini-game's play area, else the
whole cell frame.
"""
from __future__ import annotations

import argparse

from pyvera import maps
from pyvera.env.vera_env import VeraEnv
from pyvera.lib import actions


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--map', default='MoveToBeacon')
    parser.add_argument('--window', default=None, help='WIDTHxHEIGHT in cells')
    parser.add_argument('--hide', action='store_true', help='only the totals')
    args = parser.parse_args(argv)
    spec = maps.get(args.map)
    with VeraEnv(map_name=spec) as env:
        functions = env.action_spec()[0]
        frame = env.reset()[0].observation['cell_frame']
    if args.window:
        width, height = (int(value) for value in args.window.lower().split('x'))
    elif spec.area():
        _, _, width, height = spec.area()
    else:
        width, height = int(frame[2]), int(frame[3])
    sizes = {actions.UNIT_TAGS: 1, actions.WORLD: width * height,
             actions.TARGET_UNIT_TAG: width * height}
    total = 0
    for function in functions:
        count = 1
        for kind in function.args:
            count *= sizes[kind]
        total += count
        if not args.hide:
            print(f'{function.id:5d} {function.name}: {", ".join(function.args) or "-"} '
                  f'({count})')
    print(f'{len(functions)} functions, window {width}x{height}, {total} flattened actions')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
