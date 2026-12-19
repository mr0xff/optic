"""Leitura da orientação EXIF sem decodificar a imagem.

O `Gdk.Texture` não aplica a orientação EXIF (ver Riscos em CLAUDE.md). Este
módulo lê só o cabeçalho do ficheiro (JPEG, PNG, WebP ou TIFF) e devolve a
tag 0x0112; o canvas aplica-a depois como transformação. Lê no máximo
`MAX_HEADER` bytes, por isso custa microssegundos mesmo em fotos grandes.

Em Rust, o equivalente é um parser igual a este ou o crate `kamadak-exif`.
"""

import struct

ORIENTATION_TAG = 0x0112
MAX_HEADER = 256 * 1024


def read_orientation(path: str) -> int:
    """Devolve a orientação EXIF (1–8) de `path`; 1 se não houver ou for inválida."""
    try:
        with open(path, 'rb') as f:
            head = f.read(MAX_HEADER)
    except OSError:
        return 1
    return orientation_from_bytes(head)


def orientation_from_bytes(data: bytes) -> int:
    tiff = _find_tiff_block(data)
    if tiff is None:
        return 1
    value = _orientation_from_tiff(tiff)
    return value if 1 <= value <= 8 else 1


def _find_tiff_block(data: bytes) -> bytes | None:
    """Localiza o bloco TIFF (cabeçalho 'II*\\0' ou 'MM\\0*') com os dados EXIF."""
    if data[:2] == b'\xff\xd8':
        return _jpeg_exif(data)
    if data[:8] == b'\x89PNG\r\n\x1a\n':
        return _png_exif(data)
    if data[:4] == b'RIFF' and data[8:12] == b'WEBP':
        return _webp_exif(data)
    if data[:4] in (b'II*\x00', b'MM\x00*'):
        return data
    return None


def _jpeg_exif(data: bytes) -> bytes | None:
    pos = 2
    while pos + 4 <= len(data):
        if data[pos] != 0xFF:
            return None
        marker = data[pos + 1]
        if marker == 0xFF:  # bytes de preenchimento
            pos += 1
            continue
        if marker in (0xD9, 0xDA):  # fim da imagem ou início dos dados comprimidos
            return None
        if 0xD0 <= marker <= 0xD7 or marker == 0x01:  # marcadores sem comprimento
            pos += 2
            continue
        (length,) = struct.unpack_from('>H', data, pos + 2)
        segment = data[pos + 4:pos + 2 + length]
        if marker == 0xE1 and segment[:6] == b'Exif\x00\x00':
            return segment[6:]
        pos += 2 + length
    return None


def _png_exif(data: bytes) -> bytes | None:
    pos = 8
    while pos + 8 <= len(data):
        length, kind = struct.unpack_from('>I4s', data, pos)
        if kind == b'eXIf':
            return data[pos + 8:pos + 8 + length]
        if kind in (b'IDAT', b'IEND'):  # eXIf tem de vir antes de IDAT
            return None
        pos += 12 + length
    return None


def _webp_exif(data: bytes) -> bytes | None:
    pos = 12
    while pos + 8 <= len(data):
        kind, length = struct.unpack_from('<4sI', data, pos)
        if kind == b'EXIF':
            block = data[pos + 8:pos + 8 + length]
            # Alguns codificadores mantêm o prefixo 'Exif\0\0' do JPEG.
            return block[6:] if block[:6] == b'Exif\x00\x00' else block
        pos += 8 + length + (length & 1)
    return None


def _orientation_from_tiff(tiff: bytes) -> int:
    if len(tiff) < 8:
        return 1
    if tiff[:2] == b'II':
        endian = '<'
    elif tiff[:2] == b'MM':
        endian = '>'
    else:
        return 1
    try:
        (ifd_offset,) = struct.unpack_from(endian + 'I', tiff, 4)
        (count,) = struct.unpack_from(endian + 'H', tiff, ifd_offset)
        for i in range(count):
            entry = ifd_offset + 2 + i * 12
            tag, kind = struct.unpack_from(endian + 'HH', tiff, entry)
            if tag == ORIENTATION_TAG and kind == 3:  # SHORT
                (value,) = struct.unpack_from(endian + 'H', tiff, entry + 8)
                return value
    except struct.error:
        pass
    return 1


def oriented_size(width: int, height: int, orientation: int) -> tuple[int, int]:
    """Tamanho da imagem depois de aplicada a orientação (5–8 trocam os eixos)."""
    return (height, width) if orientation >= 5 else (width, height)


def orient_point(orientation: int, width: float, height: float,
                 x: float, y: float) -> tuple[float, float]:
    """Converte um ponto do ficheiro (w×h, sem orientação) para a imagem orientada.

    Referência pura para os testes; o canvas aplica a mesma transformação com
    Gsk em `orientation_transform()`.
    """
    w, h = width, height
    return {
        1: (x, y),
        2: (w - x, y),          # espelho horizontal
        3: (w - x, h - y),      # rodar 180°
        4: (x, h - y),          # espelho vertical
        5: (y, x),              # transpor
        6: (h - y, x),          # rodar 90° no sentido horário
        7: (h - y, w - x),      # transpor ao contrário
        8: (y, w - x),          # rodar 90° no sentido anti-horário
    }.get(orientation, (x, y))
