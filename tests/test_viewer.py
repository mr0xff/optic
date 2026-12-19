"""Testes da Fase 1: orientação EXIF, transformações do canvas e ordenação da pasta."""

import struct
import tempfile
import unittest
from pathlib import Path

from src.exif import orient_point, orientation_from_bytes, oriented_size, read_orientation
from src.folder import list_images, natural_key


def tiff_with_orientation(value: int, endian: str = '<') -> bytes:
    mark = b'II*\x00' if endian == '<' else b'MM\x00*'
    entry = struct.pack(endian + 'HHI', 0x0112, 3, 1) + struct.pack(endian + 'HH', value, 0)
    return mark + struct.pack(endian + 'I', 8) + struct.pack(endian + 'H', 1) + entry + b'\0\0\0\0'


def jpeg_with_orientation(value: int, endian: str = '<') -> bytes:
    payload = b'Exif\x00\x00' + tiff_with_orientation(value, endian)
    app0 = b'\xff\xe0' + struct.pack('>H', 16) + b'JFIF\x00' + b'\x01\x01\x00\x00\x01\x00\x01\x00\x00'
    app1 = b'\xff\xe1' + struct.pack('>H', len(payload) + 2) + payload
    return b'\xff\xd8' + app0 + app1 + b'\xff\xda\x00\x02' + b'\x00' * 32 + b'\xff\xd9'


def png_with_orientation(value: int) -> bytes:
    tiff = tiff_with_orientation(value, '>')
    ihdr = struct.pack('>I4s', 13, b'IHDR') + b'\0' * 13 + b'\0\0\0\0'
    exif = struct.pack('>I4s', len(tiff), b'eXIf') + tiff + b'\0\0\0\0'
    return b'\x89PNG\r\n\x1a\n' + ihdr + exif + struct.pack('>I4s', 0, b'IEND') + b'\0\0\0\0'


def webp_with_orientation(value: int) -> bytes:
    tiff = tiff_with_orientation(value)
    vp8 = struct.pack('<4sI', b'VP8 ', 4) + b'\0' * 4
    exif = struct.pack('<4sI', b'EXIF', len(tiff)) + tiff + (b'\0' if len(tiff) & 1 else b'')
    body = b'WEBP' + vp8 + exif
    return b'RIFF' + struct.pack('<I', len(body)) + body


class ExifOrientationTest(unittest.TestCase):
    def test_jpeg_all_orientations_both_endians(self):
        for endian in '<>':
            for value in range(1, 9):
                with self.subTest(endian=endian, value=value):
                    self.assertEqual(orientation_from_bytes(jpeg_with_orientation(value, endian)), value)

    def test_png_webp_tiff(self):
        self.assertEqual(orientation_from_bytes(png_with_orientation(6)), 6)
        self.assertEqual(orientation_from_bytes(webp_with_orientation(8)), 8)
        self.assertEqual(orientation_from_bytes(tiff_with_orientation(3, '>')), 3)

    def test_missing_or_invalid_defaults_to_1(self):
        self.assertEqual(orientation_from_bytes(b''), 1)
        self.assertEqual(orientation_from_bytes(b'\xff\xd8\xff\xd9'), 1)
        self.assertEqual(orientation_from_bytes(jpeg_with_orientation(9)), 1)
        self.assertEqual(orientation_from_bytes(jpeg_with_orientation(3)[:30]), 1)  # truncado
        self.assertEqual(orientation_from_bytes(b'GIF89a' + b'\0' * 20), 1)

    def test_read_orientation_from_file(self):
        with tempfile.NamedTemporaryFile(suffix='.jpg') as f:
            f.write(jpeg_with_orientation(6))
            f.flush()
            self.assertEqual(read_orientation(f.name), 6)
        self.assertEqual(read_orientation('/caminho/que/nao/existe.jpg'), 1)

    def test_oriented_size(self):
        self.assertEqual(oriented_size(400, 300, 1), (400, 300))
        self.assertEqual(oriented_size(400, 300, 3), (400, 300))
        for o in (5, 6, 7, 8):
            self.assertEqual(oriented_size(400, 300, o), (300, 400))


class OrientationOpsTest(unittest.TestCase):
    """As operações que o canvas aplica ao snapshot coincidem com exif.orient_point()."""

    @staticmethod
    def apply_ops(ops, x, y):
        # As operações de snapshot compõem-se de fora para dentro: a última
        # aplica-se primeiro ao ponto.
        for op, *args in reversed(ops):
            if op == 'translate':
                x, y = x + args[0], y + args[1]
            elif op == 'scale':
                x, y = x * args[0], y * args[1]
            elif op == 'rotate':
                # GSK roda no sentido horário (eixo y para baixo).
                turns = {0: (1, 0), 90: (0, 1), 180: (-1, 0), 270: (0, -1)}[args[0] % 360]
                c, s = turns
                x, y = x * c - y * s, x * s + y * c
        return x, y

    def test_ops_match_reference(self):
        # Importado aqui: canvas.py precisa do GTK 4 (gi), exif.py não.
        import gi
        gi.require_version('Gtk', '4.0')
        gi.require_version('Gdk', '4.0')
        gi.require_version('Gsk', '4.0')
        gi.require_version('Graphene', '1.0')
        from src.canvas import orientation_ops

        w, h = 40.0, 30.0
        corners = [(0, 0), (w, 0), (w, h), (0, h), (10, 5)]
        for o in range(1, 9):
            ow, oh = oriented_size(w, h, o)
            for x, y in corners:
                with self.subTest(orientation=o, point=(x, y)):
                    got = self.apply_ops(orientation_ops(o, w, h), x, y)
                    want = orient_point(o, w, h, x, y)
                    self.assertAlmostEqual(got[0], want[0])
                    self.assertAlmostEqual(got[1], want[1])
                    self.assertTrue(0 <= got[0] <= ow and 0 <= got[1] <= oh)


class FolderTest(unittest.TestCase):
    def test_natural_order(self):
        names = ['img10.jpg', 'IMG2.jpg', 'img1.jpg', 'foto.png', 'img2a.jpg', '20.jpg', '3.jpg']
        self.assertEqual(
            sorted(names, key=natural_key),
            ['3.jpg', '20.jpg', 'foto.png', 'img1.jpg', 'IMG2.jpg', 'img2a.jpg', 'img10.jpg'],
        )

    def test_list_images_filters_and_sorts(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            for name in ['b10.JPG', 'b2.png', 'notas.txt', '.oculta.jpg', 'a.webp']:
                (folder / name).write_bytes(b'')
            (folder / 'pasta.jpg').mkdir()
            self.assertEqual([p.name for p in list_images(folder)], ['a.webp', 'b2.png', 'b10.JPG'])


if __name__ == '__main__':
    unittest.main()
