"""Where a Blu-ray is: in its menus, playing the movie (and how far in), or paused.

The payload reports which stream files (BDMV/STREAM/<clip>.m2ts) the player is
reading and how far into each. The main feature's playlist says which clips
make up the movie and how long each part is, so the clip and the read offset
give the position. Within a clip the position is in proportion to the bytes
read, which is close but not exact for variable-bitrate video, and the player
reads a little ahead.
"""
from dataclasses import dataclass

TICKS = 45000  # play item times are in 45 kHz units
PAUSED_AFTER = 3  # polls without the read position moving


@dataclass
class Status:
    mode: str                 # "unknown", "menu", "playing" or "paused"
    position: float | None = None  # seconds into the movie


class Playback:
    def __init__(self, items: list[tuple[str, int, int]]):
        self.items = items
        self.clips = {clip for clip, _, _ in items}
        self.last: dict[tuple[str, int], int] = {}
        self.still = 0
        self.status = Status("unknown")

    def position_of(self, clip: str, offset: int, size: int) -> float | None:
        before = 0
        for name, start, end in self.items:
            length = max(0, end - start)
            if name == clip:
                share = min(max(offset / size, 0.0), 1.0) if size > 0 else 0.0
                return (before + share * length) / TICKS
            before += length
        return None

    def update(self, reads) -> Status:
        if reads is None or not self.items:
            self.status = Status("unknown")
            return self.status
        main = [r for r in reads if r.clip in self.clips and r.size > 0]
        if not main:
            self.last = {}
            self.still = 0
            self.status = Status("menu")
            return self.status
        moved = [r for r in main if self.last.get((r.clip, r.pid)) not in (None, r.offset)]
        known = [r for r in main if (r.clip, r.pid) in self.last]
        chosen = (moved or main)[0]
        self.still = 0 if moved or not known else self.still + 1
        self.last = {(r.clip, r.pid): r.offset for r in main}
        position = self.position_of(chosen.clip, chosen.offset, chosen.size)
        mode = "paused" if self.still >= PAUSED_AFTER else "playing"
        self.status = Status(mode, position)
        return self.status
