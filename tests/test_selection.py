"""Testes do modelo de seleção (Fase 3): ordem de leitura, posição e texto copiado."""

import unittest

from src.ocr.engine import TextBox
from src.selection import Selection, TextLayout


def box(text, x, y, w, h, block, line, word):
    return TextBox(text, x, y, w, h, ((x, y), (x + w, y), (x + w, y + h), (x, y + h)),
                   block, line, word, 0.9)


#   bloco 1:  "Olá mundo"         y=10..30
#             "segunda linha"     y=40..60
#   bloco 2:  "Fim"               y=120..140
WORDS = [
    box('Olá', 10, 10, 40, 20, 1, 0, 1),
    box('mundo', 60, 10, 60, 20, 1, 0, 2),
    box('segunda', 10, 40, 80, 20, 1, 1, 1),
    box('linha', 100, 40, 50, 20, 1, 1, 2),
    box('Fim', 10, 120, 40, 20, 2, 0, 1),
]


class LayoutTest(unittest.TestCase):
    def setUp(self):
        self.layout = TextLayout(WORDS)

    def test_lines(self):
        self.assertEqual([(l.first, l.last) for l in self.layout.lines], [(0, 1), (2, 3), (4, 4)])
        self.assertEqual(self.layout.line_of(3).first, 2)

    def test_word_at(self):
        self.assertEqual(self.layout.word_at(20, 20), 0)
        self.assertEqual(self.layout.word_at(149, 59), 3)
        self.assertIsNone(self.layout.word_at(55, 20))        # espaço entre palavras
        self.assertEqual(self.layout.word_at(53, 20, slop=4), 0)
        self.assertIsNone(self.layout.word_at(500, 500, slop=4))

    def test_word_at_tilted_quad(self):
        tilted = TextBox('x', 0, 0, 20, 20, ((10, 0), (20, 10), (10, 20), (0, 10)), 1, 0, 1, 0.9)
        layout = TextLayout([tilted])
        self.assertEqual(layout.word_at(10, 10), 0)
        self.assertIsNone(layout.word_at(1, 1))  # dentro do retângulo, fora do losango

    def test_nearest_word(self):
        L = self.layout
        self.assertEqual(L.nearest_word(500, 20), 1)     # à direita da 1.ª linha → última palavra
        self.assertEqual(L.nearest_word(0, 50), 2)       # à esquerda da 2.ª linha
        self.assertEqual(L.nearest_word(55, 20), 0)      # entre palavras → a mais próxima
        self.assertEqual(L.nearest_word(30, 1000), 4)    # abaixo de tudo → última linha
        self.assertEqual(L.nearest_word(30, -50), 0)     # acima de tudo → primeira linha
        self.assertIsNone(TextLayout([]).nearest_word(0, 0))

    def test_selection_is_reading_order_range(self):
        sel = Selection(anchor=3, focus=1)               # arrasto para trás
        self.assertEqual((sel.start, sel.end), (1, 3))
        self.assertIn(2, sel)
        self.assertNotIn(4, sel)

    def test_word_line_all(self):
        L = self.layout
        self.assertEqual(L.word_selection(2), Selection(2, 2))
        self.assertEqual(L.line_selection(3), Selection(2, 3))
        self.assertEqual(L.all_selection(), Selection(0, 4))
        self.assertIsNone(TextLayout([]).all_selection())

    def test_text_keeps_lines_and_paragraphs(self):
        L = self.layout
        self.assertEqual(L.text(), 'Olá mundo\nsegunda linha\n\nFim')
        self.assertEqual(L.text(Selection(1, 2)), 'mundo\nsegunda')
        self.assertEqual(L.text(Selection(3, 3)), 'linha')
        self.assertEqual(TextLayout([]).text(), '')

    def test_paragraph_gap_inside_block(self):
        words = [box('a', 0, 0, 10, 20, 1, 0, 1), box('b', 0, 25, 10, 20, 1, 1, 1),
                 box('c', 0, 100, 10, 20, 1, 2, 1)]
        self.assertEqual(TextLayout(words).text(), 'a\nb\n\nc')

    def test_highlight_one_band_per_line(self):
        quads = self.layout.highlight_quads(Selection(1, 2))
        # "mundo" (linha 0) e "segunda" (linha 1): uma faixa por linha
        self.assertEqual(quads, [((60, 10), (120, 10), (120, 30), (60, 30)),
                                 ((10, 40), (90, 40), (90, 60), (10, 60))])
        self.assertEqual(self.layout.highlight_quads(Selection(0, 1)),
                         [((10, 10), (120, 10), (120, 30), (10, 30))])

    def test_line_bands_join_lines_of_a_paragraph(self):
        bands = self.layout.line_bands()
        # linhas 0 e 1 do bloco 1 juntas (intervalo de 10 px); "Fim" é outro bloco
        self.assertEqual([(above, below) for _, above, below in bands],
                         [(None, 10.0), (10.0, None), (None, None)])
        gap = TextLayout([box('a', 0, 0, 10, 20, 1, 0, 1), box('b', 0, 100, 10, 20, 1, 1, 1)])
        self.assertEqual([(a, b) for _, a, b in gap.line_bands()], [(None, None), (None, None)])

    def test_line_quad_covers_the_whole_line_height(self):
        # "em" (sem ascendentes) é mais baixa: o retângulo continua com a altura da linha
        layout = TextLayout([box('Este', 0, 0, 40, 20, 1, 0, 1), box('em', 50, 6, 20, 14, 1, 0, 2)])
        self.assertEqual(layout.line_quads(), [((0, 0), (70, 0), (70, 20), (0, 20))])

    def test_line_quads(self):
        quads = self.layout.line_quads()
        self.assertEqual(len(quads), 3)
        self.assertEqual(quads[1], ((10, 40), (150, 40), (150, 60), (10, 60)))

if __name__ == '__main__':
    unittest.main()
