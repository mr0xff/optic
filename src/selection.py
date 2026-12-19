"""Modelo de seleção de texto (Fase 3), sem GTK, para testar e portar direto para Rust.

As palavras são as `TextBox` do OCR, na ordem da lista (= ordem de leitura:
bloco → linha → palavra). Uma seleção é um intervalo contíguo de índices,
como num editor de texto: arrastar de uma palavra para outra seleciona
tudo o que está entre as duas *pela ordem de leitura*, não por retângulo.

Todas as coordenadas são da imagem orientada (as mesmas das caixas).
"""

from collections.abc import Sequence
from dataclasses import dataclass
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from .ocr.engine import TextBox

# Entre duas linhas do mesmo bloco, um intervalo vertical maior do que esta
# fração da altura da linha conta como mudança de parágrafo.
PARAGRAPH_GAP = 0.9


@dataclass(frozen=True)
class Line:
    first: int      # índice da primeira palavra
    last: int       # índice da última palavra (inclusive)
    top: float
    bottom: float
    left: float
    right: float


@dataclass(frozen=True)
class Selection:
    anchor: int     # palavra onde a seleção começou
    focus: int      # palavra onde está agora (pode ser anterior à âncora)

    @property
    def start(self) -> int:
        return min(self.anchor, self.focus)

    @property
    def end(self) -> int:
        return max(self.anchor, self.focus)

    def __contains__(self, index: int) -> bool:
        return self.start <= index <= self.end


def _point_in_quad(quad, x: float, y: float) -> bool:
    """Ponto dentro de um quadrilátero convexo (qualquer sentido de rotação)."""
    sign = 0
    for i in range(4):
        x1, y1 = quad[i]
        x2, y2 = quad[(i + 1) % 4]
        cross = (x2 - x1) * (y - y1) - (y2 - y1) * (x - x1)
        if cross != 0:
            s = 1 if cross > 0 else -1
            if sign == 0:
                sign = s
            elif s != sign:
                return False
    return True


class TextLayout:
    """Palavras agrupadas em linhas, com testes de posição e extração de texto."""

    def __init__(self, boxes: Sequence['TextBox']):
        self.boxes = tuple(boxes)
        self.lines: tuple[Line, ...] = self._build_lines()
        self._line_of = [0] * len(self.boxes)
        for li, line in enumerate(self.lines):
            for i in range(line.first, line.last + 1):
                self._line_of[i] = li

    def __len__(self) -> int:
        return len(self.boxes)

    def _build_lines(self) -> tuple[Line, ...]:
        lines = []
        start = 0
        for i in range(1, len(self.boxes) + 1):
            if i == len(self.boxes) or (self.boxes[i].block, self.boxes[i].line) != (
                self.boxes[start].block, self.boxes[start].line
            ):
                words = self.boxes[start:i]
                lines.append(Line(
                    first=start, last=i - 1,
                    top=min(b.y for b in words), bottom=max(b.y + b.h for b in words),
                    left=min(b.x for b in words), right=max(b.x + b.w for b in words),
                ))
                start = i
        return tuple(lines)

    def line_of(self, index: int) -> Line:
        return self.lines[self._line_of[index]]

    # --- posição → palavra ----------------------------------------------------

    def word_at(self, x: float, y: float, slop: float = 0.0) -> int | None:
        """Índice da palavra sob o ponto (com `slop` pixels de tolerância), ou None."""
        best, best_dist = None, None
        for i, b in enumerate(self.boxes):
            if _point_in_quad(b.quad, x, y):
                return i
            if slop > 0:
                dx = max(b.x - x, 0.0, x - (b.x + b.w))
                dy = max(b.y - y, 0.0, y - (b.y + b.h))
                dist = max(dx, dy)
                if dist <= slop and (best_dist is None or dist < best_dist):
                    best, best_dist = i, dist
        return best

    def nearest_word(self, x: float, y: float) -> int | None:
        """Palavra a usar como extremo da seleção quando o ponteiro não está numa palavra.

        Escolhe a linha que contém `y` (ou a mais próxima na vertical, e entre
        linhas com a mesma distância a que está mais perto na horizontal) e,
        dentro dela, a palavra mais próxima de `x`.
        """
        if not self.boxes:
            return None
        hit = self.word_at(x, y)
        if hit is not None:
            return hit

        def line_distance(line: Line) -> tuple[float, float]:
            dy = max(line.top - y, 0.0, y - line.bottom)
            dx = max(line.left - x, 0.0, x - line.right)
            return dy, dx

        line = min(self.lines, key=line_distance)
        return min(
            range(line.first, line.last + 1),
            key=lambda i: max(self.boxes[i].x - x, 0.0, x - (self.boxes[i].x + self.boxes[i].w)),
        )

    # --- seleções -------------------------------------------------------------

    def word_selection(self, index: int) -> Selection:
        return Selection(index, index)

    def line_selection(self, index: int) -> Selection:
        line = self.line_of(index)
        return Selection(line.first, line.last)

    def all_selection(self) -> Selection | None:
        return Selection(0, len(self.boxes) - 1) if self.boxes else None

    # --- texto ------------------------------------------------------------------

    def text(self, selection: Selection | None = None) -> str:
        """Texto das palavras selecionadas, com quebras de linha e parágrafos.

        Mesma linha → espaço; linha seguinte → '\\n'; novo bloco ou intervalo
        vertical grande → linha em branco ('\\n\\n').
        """
        if not self.boxes:
            return ''
        if selection is None:
            selection = self.all_selection()
        parts: list[str] = []
        prev = None
        for i in range(selection.start, selection.end + 1):
            box = self.boxes[i]
            if prev is not None:
                parts.append(self._separator(prev, i))
            parts.append(box.text)
            prev = i
        return ''.join(parts)

    def _separator(self, prev: int, cur: int) -> str:
        a, b = self.boxes[prev], self.boxes[cur]
        if a.block != b.block:
            return '\n\n'
        if a.line == b.line:
            return ' '
        la, lb = self.line_of(prev), self.line_of(cur)
        height = max(la.bottom - la.top, 1.0)
        if lb.top - la.bottom > PARAGRAPH_GAP * height:
            return '\n\n'
        return '\n'

    # --- destaque ---------------------------------------------------------------

    def highlight_quads(self, selection: Selection) -> list[tuple]:
        """Polígonos a pintar: cada palavra e o espaço até à seguinte na mesma linha.

        Assim a seleção aparece como uma faixa contínua por linha, como num
        editor, e acompanha texto inclinado (usa os 4 cantos de cada caixa).
        """
        quads = []
        for i in range(selection.start, selection.end + 1):
            box = self.boxes[i]
            quads.append(box.quad)
            nxt = i + 1
            if nxt <= selection.end and self._line_of[nxt] == self._line_of[i]:
                q1, q2 = box.quad, self.boxes[nxt].quad
                # canto superior direito → superior esquerdo da seguinte → inferiores
                quads.append((q1[1], q2[0], q2[3], q1[2]))
        return quads
