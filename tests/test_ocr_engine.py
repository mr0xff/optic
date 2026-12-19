"""Valida o motor de OCR contra tests/fixtures (partilhado com a Fase 4).

Cada fixture é um `nome.json` (gerado por fixtures/generate.py):

    {"image": "nome.png", "languages": "por+eng", "words": ["Olá", "mundo"],
     "min_ratio": 0.9, "max_seconds": 3.0, "oriented_size": [w, h]}

`words` é a sequência esperada em ordem de leitura; `min_ratio` é a fração
mínima de palavras que têm de coincidir. `max_seconds` e `oriented_size` são
opcionais.
"""

import difflib
import json
import shutil
import time
import unittest
from pathlib import Path

from src.ocr.engine import MIN_CONFIDENCE, TextBox

FIXTURES = Path(__file__).parent / 'fixtures'
HAS_TESSERACT = shutil.which('tesseract') is not None

TSV_HEADER = 'level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext'


def tsv_row(level, block, par, line, word, left, top, width, height, conf, text):
    return '\t'.join(map(str, (level, 1, block, par, line, word, left, top, width, height, conf, text)))


def fixture_cases():
    for spec_path in sorted(FIXTURES.glob('*.json')):
        spec = json.loads(spec_path.read_text(encoding='utf-8'))
        yield FIXTURES / spec['image'], spec


class TextBoxContractTest(unittest.TestCase):
    def test_textbox_is_immutable(self):
        box = TextBox('a', 0, 0, 1, 1, ((0, 0), (1, 0), (1, 1), (0, 1)), 1, 0, 1, 0.9)
        with self.assertRaises(AttributeError):
            box.text = 'b'  # type: ignore[misc]


class ParseTsvTest(unittest.TestCase):
    def setUp(self):
        from src.ocr.tesseract import parse_tsv
        self.parse = parse_tsv

    def test_words_filtered_and_lines_renumbered_per_block(self):
        tsv = '\n'.join([
            TSV_HEADER,
            tsv_row(1, 0, 0, 0, 0, 0, 0, 500, 500, -1, ''),
            tsv_row(5, 1, 1, 1, 1, 10, 20, 30, 10, 96.5, 'Olá'),
            tsv_row(5, 1, 1, 1, 2, 50, 20, 40, 10, 91, 'mundo'),
            tsv_row(5, 1, 1, 1, 3, 95, 20, 5, 10, 12, '~'),       # confiança baixa
            tsv_row(5, 1, 1, 1, 4, 99, 20, 5, 10, 95, '   '),     # vazio
            tsv_row(5, 1, 2, 1, 1, 10, 40, 30, 10, 90, 'segundo'),  # novo parágrafo
            tsv_row(5, 2, 1, 1, 1, 10, 80, 30, 10, 90, 'bloco'),
        ])
        boxes = self.parse(tsv)
        self.assertEqual([b.text for b in boxes], ['Olá', 'mundo', 'segundo', 'bloco'])
        self.assertEqual([(b.block, b.line, b.word) for b in boxes],
                         [(1, 0, 1), (1, 0, 2), (1, 1, 1), (2, 0, 1)])
        self.assertAlmostEqual(boxes[0].confidence, 0.965)
        self.assertEqual(boxes[0].quad, ((10, 20), (40, 20), (40, 30), (10, 30)))

    def test_scale_maps_back_to_oriented_image(self):
        tsv = '\n'.join([TSV_HEADER, tsv_row(5, 1, 1, 1, 1, 10, 20, 30, 40, 90, 'x')])
        (box,) = self.parse(tsv, scale=0.5)
        self.assertEqual((box.x, box.y, box.w, box.h), (20, 40, 60, 80))

    def test_empty_output(self):
        self.assertEqual(self.parse(''), [])
        self.assertEqual(self.parse(TSV_HEADER), [])


class PrepareImageTest(unittest.TestCase):
    def test_upright_image_is_passed_through(self):
        from src.ocr.image import prepare
        image = prepare(str(FIXTURES / 'pagina-a4.png'))
        self.assertIsNotNone(image.path)
        self.assertIsNone(image.data)
        self.assertEqual((image.width, image.height, image.scale), (2480, 3508, 1.0))

    def test_exif_image_is_rotated(self):
        from src.ocr.image import prepare
        image = prepare(str(FIXTURES / 'aviso-exif6.jpg'))
        self.assertEqual(image.orientation, 6)
        self.assertIsNone(image.path)
        self.assertEqual((image.width, image.height), (1600, 1200))
        self.assertEqual(image.data[:2], b'BM')
        (bmp_w, bmp_h) = __import__('struct').unpack_from('<ii', image.data, 18)
        self.assertEqual((bmp_w, abs(bmp_h)), (1600, 1200))

    def test_large_image_is_reduced(self):
        from src.ocr.image import prepare
        image = prepare(str(FIXTURES / 'pagina-a4.png'), max_pixels=2480 * 3508 // 4)
        self.assertAlmostEqual(image.scale, 0.5, places=3)
        self.assertEqual((image.width, image.height), (2480, 3508))


class CacheTest(unittest.TestCase):
    def test_json_round_trip(self):
        from src.ocr.service import boxes_from_json, boxes_to_json
        boxes = (TextBox('Olá', 1.5, 2, 3, 4, ((1.5, 2), (4.5, 2), (4.5, 6), (1.5, 6)), 1, 0, 1, 0.9),)
        self.assertEqual(boxes_from_json(boxes_to_json(boxes)), boxes)
        self.assertIsNone(boxes_from_json('{"format": 999, "boxes": []}'))
        self.assertIsNone(boxes_from_json('lixo'))

    def test_key_depends_on_mtime_and_languages(self):
        import os
        import tempfile
        from src.ocr.service import cache_key
        with tempfile.NamedTemporaryFile(suffix='.png') as f:
            k1 = cache_key(f.name, 'tesseract', 'por+eng')
            self.assertNotEqual(k1, cache_key(f.name, 'tesseract', 'eng'))
            st = os.stat(f.name)
            os.utime(f.name, ns=(st.st_atime_ns, st.st_mtime_ns + 1_000_000_000))
            self.assertNotEqual(k1, cache_key(f.name, 'tesseract', 'por+eng'))
        self.assertIsNone(cache_key('/nao/existe.png', 'tesseract', 'eng'))


@unittest.skipUnless(HAS_TESSERACT, 'tesseract não instalado')
class TesseractFixturesTest(unittest.TestCase):
    def test_fixtures(self):
        from src.ocr.tesseract import TesseractEngine

        cases = list(fixture_cases())
        self.assertTrue(cases, 'sem fixtures em tests/fixtures')
        for image, expected in cases:
            with self.subTest(image=image.name):
                engine = TesseractEngine(expected.get('languages', 'por+eng'))
                start = time.monotonic()
                boxes = engine.recognize(str(image))
                elapsed = time.monotonic() - start
                self.assertTrue(all(b.confidence >= MIN_CONFIDENCE for b in boxes))
                got = [b.text for b in boxes]
                ratio = difflib.SequenceMatcher(None, got, expected['words']).ratio()
                self.assertGreaterEqual(ratio, expected.get('min_ratio', 0.9), got)
                if 'max_seconds' in expected:
                    self.assertLessEqual(elapsed, expected['max_seconds'])
                if 'oriented_size' in expected:
                    w, h = expected['oriented_size']
                    for b in boxes:
                        self.assertTrue(0 <= b.x and b.x + b.w <= w and 0 <= b.y and b.y + b.h <= h, b)
                # Ordem de leitura: (bloco, linha, palavra) nunca recua.
                order = [(b.block, b.line, b.word) for b in boxes]
                self.assertEqual(order, sorted(order))

    def test_exif_boxes_are_in_oriented_coordinates(self):
        """A primeira palavra do aviso foi desenhada em (170, 250) na imagem direita."""
        from src.ocr.tesseract import TesseractEngine

        boxes = TesseractEngine('por+eng').recognize(str(FIXTURES / 'aviso-exif6.jpg'))
        first = boxes[0]
        self.assertEqual(first.text, 'SAÍDA')
        self.assertLess(abs(first.x - 170), 30)
        self.assertLess(abs(first.y - 250), 40)


if __name__ == '__main__':
    unittest.main()
