"""Valida o motor de OCR contra tests/fixtures (partilhado com a Fase 4).

Cada fixture é um par `nome.<ext>` + `nome.json`:

    {"languages": "por+eng", "words": ["Olá", "mundo"], "min_ratio": 0.9}

`words` é a sequência esperada em ordem de leitura; `min_ratio` é a fração
mínima de palavras que têm de coincidir (por omissão 0.9).
"""

import difflib
import importlib.util
import json
import unittest
from pathlib import Path

from src.ocr.engine import MIN_CONFIDENCE, TextBox

FIXTURES = Path(__file__).parent / 'fixtures'
IMAGE_SUFFIXES = {'.png', '.jpg', '.jpeg', '.webp', '.tif', '.tiff', '.bmp'}
HAS_TESSERACT = importlib.util.find_spec('pytesseract') is not None


def fixture_cases():
    for spec in sorted(FIXTURES.glob('*.json')):
        images = [p for p in FIXTURES.glob(spec.stem + '.*') if p.suffix.lower() in IMAGE_SUFFIXES]
        if images:
            yield images[0], json.loads(spec.read_text(encoding='utf-8'))


class TextBoxContractTest(unittest.TestCase):
    def test_textbox_is_immutable(self):
        box = TextBox('a', 0, 0, 1, 1, ((0, 0), (1, 0), (1, 1), (0, 1)), 1, 0, 1, 0.9)
        with self.assertRaises(AttributeError):
            box.text = 'b'  # type: ignore[misc]


@unittest.skipUnless(HAS_TESSERACT, 'pytesseract não instalado')
class TesseractFixturesTest(unittest.TestCase):
    def test_fixtures(self):
        from src.ocr.tesseract import TesseractEngine

        cases = list(fixture_cases())
        if not cases:
            self.skipTest('sem fixtures em tests/fixtures')
        for image, expected in cases:
            with self.subTest(image=image.name):
                engine = TesseractEngine(expected.get('languages', 'por+eng'))
                boxes = engine.recognize(str(image))
                self.assertTrue(all(b.confidence >= MIN_CONFIDENCE for b in boxes))
                got = [b.text for b in boxes]
                ratio = difflib.SequenceMatcher(None, got, expected['words']).ratio()
                self.assertGreaterEqual(ratio, expected.get('min_ratio', 0.9), got)


if __name__ == '__main__':
    unittest.main()
