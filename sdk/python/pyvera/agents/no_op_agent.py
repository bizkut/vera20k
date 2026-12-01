"""An agent that does nothing (`pysc2.agents.no_op_agent`)."""
from __future__ import annotations

from pyvera.agents import base_agent


class NoOpAgent(base_agent.BaseAgent):
    """Acts with `no_op` every step."""
