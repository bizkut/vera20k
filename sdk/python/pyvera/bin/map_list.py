"""List the map registry's maps and their settings (`pysc2.bin.map_list`).

    python -m pyvera.bin.map_list

The mini-games ship with pyvera; any installed map is named by its file name
(`installed_maps` lists them).
"""
from __future__ import annotations

import argparse

from pyvera import maps


def main(argv: list[str] | None = None) -> int:
    argparse.ArgumentParser(description=__doc__.splitlines()[0]).parse_args(argv)
    for spec in maps.MINI_GAMES.values():
        area = spec.area()
        print(f'{spec.name}: {spec.players} players, step_mul {spec.step_mul}, '
              f'{spec.game_steps_per_episode} frames, score index {spec.score_index}, '
              f'play area {area}, file {spec.path.name if spec.path else "-"}')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
