#!/usr/bin/env python3
"""Write the RFC 0002 mini-game maps (section 23) with their module embedded.

    python -m tools.minigame_maps --module rules.wasm --asset path/to/asset

Each map is a flat TEMPERATE map from `tools.scale_map` with a
`[VeraMiniGame]` section naming its game and play area, and the mini-games
module (`sdk/examples/minigames`, built with `cargo build --release` there)
written in by `asset wasm-embed`. The maps go to
`sdk/python/pyvera/maps/mini_games/`, where `pyvera.maps` finds them. The same
arguments always write the same maps.
"""
from __future__ import annotations

import argparse
import subprocess
import tempfile
from pathlib import Path

from tools.scale_map import build_map

# size 32: a 64x64-cell diamond around (32, 32).
SIZE = 32
# The play area: 22x22 cells around the centre, every cell inside the
# playfield (`in_playfield`), where units can go.
LEFT = TOP = 21
WIDTH = HEIGHT = 22
# CollectOre's field: on the area's far side (TIB01.., density 11).
ORE = {
    (x, y): (102 + (x + y) % 20, 11)
    for x in range(LEFT + 15, LEFT + 19)
    for y in range(TOP + 7, TOP + 15)
}


def in_playfield(size: int, x: int, y: int) -> bool:
    """Whether cell (x, y) is in the playfield of a `tools.scale_map` map of
    `size`: `MapClass::IsCellInPlayfield @ 0x00578460` at height 0 over the
    `LocalSize` it writes, normalized as `MapClass::Set_Clipped_LocalSize
    @ 0x00567230` does (`src/map/playfield.rs`, `PlayfieldBounds`)."""
    margin = 4
    left, top, width, height = margin // 2, margin, size - margin, size - 2 * margin
    left, top = max(left, 2), max(top, 2)
    width, height = min(width, size - left - 2), min(height, size - top - 6)
    low = size + 2 * top
    high = size + 2 + 2 * (height + top)
    right = 2 * (width + left) - size
    near = size - 2 * left
    return low < x + y <= high and x - y < right and y - x < near


GAMES = (
    'MoveToBeacon',
    'CollectCrates',
    'FindAndDefeatDogs',
    'DefeatRhinos',
    'DefeatConscriptsAndTerrorists',
    'CollectOre',
    'BuildGIs',
)

OUT = Path(__file__).resolve().parents[1] / 'sdk' / 'python' / 'pyvera' / 'maps' / 'mini_games'


def map_text(game: str) -> str:
    section = (
        f'\n[VeraMiniGame]\nGame={game}\nLeft={LEFT}\nTop={TOP}\nWidth={WIDTH}\n'
        f'Height={HEIGHT}\n'
    )
    return build_map(
        SIZE,
        extra_name=f'Mini-game: {game}',
        extra_ore=ORE if game == 'CollectOre' else None,
        extra_ini=section,
    )


def main() -> None:
    outside = [(x, y) for x in range(LEFT, LEFT + WIDTH) for y in range(TOP, TOP + HEIGHT)
               if not in_playfield(SIZE, x, y)]
    if outside:
        raise SystemExit(f'the play area leaves the playfield at {outside[:4]}')
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--module', type=Path, required=True, help='the built minigames rules.wasm')
    parser.add_argument('--asset', type=Path, required=True, help='the asset tool')
    parser.add_argument('--out', type=Path, default=OUT)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as scratch:
        for game in GAMES:
            plain = Path(scratch) / f'{game}.map'
            plain.write_text(map_text(game), encoding='ascii', newline='\n')
            subprocess.run(
                [str(args.asset), 'wasm-embed', str(plain), str(args.module),
                 str(args.out / f'{game}.map')],
                check=True)
            print(args.out / f'{game}.map')


if __name__ == '__main__':
    main()
