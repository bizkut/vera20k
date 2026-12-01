"""Enums the environment's arguments use (`pysc2.env.enums`)."""
from __future__ import annotations

import enum

from vera20k_api import api_pb2 as pb


class Country(enum.IntEnum):
    """A country's index in stock Yuri's Revenge's country list
    (`PlayerSetup.country`). A mod's list may differ: pass its index."""
    AMERICA = 0
    KOREA = 1
    FRANCE = 2
    GERMANY = 3
    GREAT_BRITAIN = 4
    LIBYA = 5
    IRAQ = 6
    CUBA = 7
    RUSSIA = 8
    YURI = 9


class Difficulty(enum.IntEnum):
    """A computer player's difficulty (`PlayerSetup.difficulty`)."""
    EASY = pb.DIFFICULTY_EASY
    NORMAL = pb.DIFFICULTY_NORMAL
    HARD = pb.DIFFICULTY_HARD


class PlayerType(enum.IntEnum):
    PARTICIPANT = pb.PLAYER_TYPE_PARTICIPANT
    COMPUTER = pb.PLAYER_TYPE_COMPUTER
