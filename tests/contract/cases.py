from dataclasses import dataclass
from pathlib import Path
from typing import Callable

from webdav_server import WebDAVServer

OutcomeCheck = Callable[[WebDAVServer, Path], None]

@dataclass(frozen=True)
class Case:
    id: str
    arguments: tuple[str, ...]
    input_bytes: bytes
    use_pty: bool
    timeout_seconds: float
    expected_status: int
    fixture_dir: Path
    outcome_checks: tuple[OutcomeCheck, ...] = ()

CASES: tuple[Case, ...] = ()
