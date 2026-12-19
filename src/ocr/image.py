"""Prepara a imagem para o OCR: orientação EXIF aplicada e tamanho limitado.

O motor tem de devolver caixas em coordenadas da imagem *orientada* (o mesmo
espaço do canvas). Se a imagem já está direita e não é enorme, o motor lê o
ficheiro original; caso contrário, gera-se em memória uma cópia orientada
(e reduzida), em BMP porque é o formato que o GdkPixbuf grava mais depressa.

Corre sempre numa thread de trabalho, nunca na da UI.
"""

from dataclasses import dataclass

import gi

gi.require_version('GdkPixbuf', '2.0')
from gi.repository import GdkPixbuf  # noqa: E402

from ..exif import oriented_size, read_orientation  # noqa: E402

# Acima disto (> 40 MP) o OCR corre numa versão reduzida (ver Riscos em CLAUDE.md).
MAX_OCR_PIXELS = 40_000_000

_R = GdkPixbuf.PixbufRotation
# Como obter a imagem orientada a partir da imagem gravada (ver exif.orient_point).
_APPLY = {
    1: lambda p: p,
    2: lambda p: p.flip(True),
    3: lambda p: p.rotate_simple(_R.UPSIDEDOWN),
    4: lambda p: p.flip(False),
    5: lambda p: p.rotate_simple(_R.CLOCKWISE).flip(True),
    6: lambda p: p.rotate_simple(_R.CLOCKWISE),
    7: lambda p: p.rotate_simple(_R.CLOCKWISE).flip(False),
    8: lambda p: p.rotate_simple(_R.COUNTERCLOCKWISE),
}


@dataclass(frozen=True)
class PreparedImage:
    path: str | None          # ficheiro original, se puder ser usado tal como está
    data: bytes | None        # ou a imagem orientada/reduzida, codificada em BMP
    width: int                # tamanho da imagem orientada (antes de reduzir)
    height: int
    scale: float              # pixels do OCR por pixel da imagem orientada (≤ 1)
    orientation: int


def prepare(path: str, max_pixels: int = MAX_OCR_PIXELS) -> PreparedImage:
    orientation = read_orientation(path)
    info = GdkPixbuf.Pixbuf.get_file_info(path)
    if info is None or info[0] is None:
        raise ValueError(f'formato de imagem não reconhecido: {path}')
    _fmt, raw_w, raw_h = info
    width, height = oriented_size(raw_w, raw_h, orientation)
    scale = min(1.0, (max_pixels / (width * height)) ** 0.5) if width * height else 1.0

    if orientation == 1 and scale == 1.0:
        return PreparedImage(path, None, width, height, 1.0, orientation)

    pixbuf = GdkPixbuf.Pixbuf.new_from_file(path)
    if scale < 1.0:
        # Reduzir antes de rodar: menos pixels para mover.
        pixbuf = pixbuf.scale_simple(
            max(1, round(raw_w * scale)), max(1, round(raw_h * scale)),
            GdkPixbuf.InterpType.BILINEAR,
        )
    pixbuf = _APPLY.get(orientation, _APPLY[1])(pixbuf)
    ok, data = pixbuf.save_to_bufferv('bmp', [], [])
    if not ok:
        raise ValueError(f'não foi possível preparar a imagem: {path}')
    return PreparedImage(None, bytes(data), width, height, scale, orientation)
