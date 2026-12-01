"""The maps an environment can name (`pysc2.maps`): the mini-games shipped
with pyvera (RFC 0002 section 23), and any map the game has installed.

    from pyvera import maps
    spec = maps.get('MoveToBeacon')

A mini-game map carries its module and `[VeraMiniGame]` section
(`tools.minigame_maps` writes them; `sdk/examples/minigames` is the module).
Its score is the game's own tally (`SCORE_TYPE_CURRICULUM`), and its episode
is the time limit below: the match itself never ends in a victory.
"""
from __future__ import annotations

import dataclasses
from pathlib import Path

from vera20k_api import api_pb2 as pb

_MINI_GAMES = Path(__file__).resolve().parent / 'mini_games'

# Game seconds are 15 frames.
_SECOND = 15


@dataclasses.dataclass(frozen=True)
class Map:
    """A map and how an environment plays it by default."""
    name: str
    # A map file shipped with pyvera, sent to the server; None for a map the
    # game finds by `name` among its installed maps.
    path: Path | None = None
    players: int = 2
    step_mul: int = 8
    game_steps_per_episode: int = 0
    # -1: the outcome; otherwise a `features.ScoreCumulative` column.
    score_index: int = -1
    score_multiplier: float = 1.0
    # The agent's country (0: America, so Allied buildings and GIs), or
    # None for the game's choice.
    country: int | None = None
    # A mini-game's units-only houses must not lose for having no buildings.
    short_game: bool | None = None
    # Frames run before the first observation: a mini-game's module replaces
    # the starting objects in its first frame, and they are gone by its
    # second.
    warmup_frames: int = 0

    def data(self) -> bytes:
        """The map file's bytes."""
        if self.path is None:
            raise ValueError(f'{self.name} is an installed map: the game reads it')
        return self.path.read_bytes()

    def area(self) -> tuple[int, int, int, int] | None:
        """A mini-game's play area from its `[VeraMiniGame]` section: left,
        top, width and height in cells; None without one."""
        if self.path is None:
            return None
        values: dict[str, int] = {}
        section = False
        for line in self.data().decode('latin-1').splitlines():
            line = line.split(';', 1)[0].strip()
            if line.startswith('['):
                section = line == '[VeraMiniGame]'
            elif section and '=' in line:
                key, _, value = line.partition('=')
                if value.strip().isdigit():
                    values[key.strip()] = int(value)
        try:
            return (values['Left'], values['Top'], values['Width'], values['Height'])
        except KeyError:
            return None

    def options(self) -> pb.GameOptions | None:
        if self.short_game is None:
            return None
        return pb.GameOptions(short_game=self.short_game)


def _mini_game(name: str, seconds: int) -> Map:
    return Map(
        name=name, path=_MINI_GAMES / f'{name}.map', step_mul=8,
        game_steps_per_episode=seconds * _SECOND, score_index=0, country=0,
        short_game=False, warmup_frames=2)


# pysc2's limits, in game seconds.
MINI_GAMES = {
    spec.name: spec
    for spec in (
        _mini_game('MoveToBeacon', 120),
        _mini_game('CollectCrates', 120),
        _mini_game('FindAndDefeatDogs', 180),
        _mini_game('DefeatRhinos', 120),
        _mini_game('DefeatConscriptsAndTerrorists', 120),
        _mini_game('CollectOre', 300),
        _mini_game('BuildGIs', 900),
    )
}


def get(name: str) -> Map:
    """The mini-game `name`, or an installed map of that file name."""
    return MINI_GAMES.get(name) or Map(name=name)
