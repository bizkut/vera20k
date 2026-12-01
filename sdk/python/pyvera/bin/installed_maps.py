"""List the maps the game installation offers (`available_maps`).

    python -m pyvera.bin.installed_maps [--mode standard]

Each is named by the file name `VeraEnv(map_name=...)` takes. Nothing is
downloaded: these are the game's own maps and the files added to it.
"""
from __future__ import annotations

import argparse

from pyvera import run_configs


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--mode', default=None, help='only maps listed under this game mode')
    args = parser.parse_args(argv)
    with run_configs.get().start() as server:
        entries = server.controller.available_maps().maps
    for entry in entries:
        if args.mode and args.mode not in entry.game_modes:
            continue
        players = ''
        if entry.HasField('min_players') or entry.HasField('max_players'):
            players = f', players {entry.min_players or "?"}-{entry.max_players or "?"}'
        print(f'{entry.file_name}: {entry.display_name}, {entry.start_positions} starts'
              f'{players}, modes {",".join(entry.game_modes) or "-"}'
              f'{"" if entry.official else ", added"}')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
