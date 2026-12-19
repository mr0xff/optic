"""Listagem das imagens de uma pasta, por ordem de nome natural."""

import os
import re
from pathlib import Path

IMAGE_SUFFIXES = {'.jpg', '.jpeg', '.png', '.webp', '.gif', '.tif', '.tiff', '.bmp'}


def natural_key(name: str) -> list[tuple[int, int, str]]:
    """Chave de ordenação natural: 'img2' < 'img10', sem distinguir maiúsculas."""
    return [
        (0, int(part), '') if part.isdigit() else (1, 0, part.casefold())
        for part in re.split(r'(\d+)', name)
        if part
    ]


def is_image_name(name: str) -> bool:
    return os.path.splitext(name)[1].lower() in IMAGE_SUFFIXES


def list_images(folder: Path) -> list[Path]:
    """Imagens de `folder` ordenadas por nome natural (sem ficheiros ocultos)."""
    entries = []
    with os.scandir(folder) as it:
        for entry in it:
            if not entry.name.startswith('.') and is_image_name(entry.name) and entry.is_file():
                entries.append(Path(entry.path))
    return sorted(entries, key=lambda p: natural_key(p.name))
