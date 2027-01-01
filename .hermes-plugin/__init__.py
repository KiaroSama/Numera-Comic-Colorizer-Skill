"""Expose Numera's local colorization and editorial skills to Hermes Agent."""

from pathlib import Path
from typing import Protocol


class Registry(Protocol):
    def register_skill(self, name: str, path: Path, *, description: str) -> object: ...


def _entry(root: Path, name: str) -> tuple[str, Path, str]:
    path = root / "skills" / name / "SKILL.md"
    if path.resolve(strict=True) != path:
        raise ValueError(f"Unexpected skill path for {name}")
    header, separator, body = path.read_text(encoding="utf-8").partition("\n---\n")
    lines = header.splitlines()
    if not separator or not body.strip() or lines[:2] != ["---", f"name: {name}"]:
        raise ValueError(f"Invalid skill header for {name}")
    description = next((line[13:].strip() for line in lines if line.startswith("description: ")), "")
    if not description:
        raise ValueError(f"Missing skill description for {name}")
    return name, path, description


def register(ctx: Registry) -> None:
    """Validate the whole bundle before registering any skill."""
    folder = Path(__file__).resolve().parent
    root = folder.parent if folder.name == ".hermes-plugin" else folder
    names = (
        "numera-comic-colorizer", "numera-comic-colorizer-character-sheets",
        "persian", "persian-writing", "avoid-ai-writing", "ux-writing",
    )
    entries = [_entry(root, name) for name in names]
    for name, path, description in entries:
        ctx.register_skill(name, path, description=description)
