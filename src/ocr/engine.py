"""Interface OcrEngine e contrato de dados TextBox (ver CLAUDE.md)."""

from abc import ABC, abstractmethod
from dataclasses import dataclass

# Palavras abaixo deste limiar são descartadas pelo motor, não pela interface.
MIN_CONFIDENCE = 0.4

Point = tuple[float, float]


@dataclass(frozen=True)
class TextBox:
    text: str                 # uma palavra
    x: float                  # retângulo envolvente, pixels da imagem orientada
    y: float
    w: float
    h: float
    quad: tuple[Point, Point, Point, Point]  # 4 cantos, para texto inclinado
    block: int                # ordem de leitura: bloco → linha → palavra
    line: int
    word: int
    confidence: float         # 0.0–1.0


@dataclass(frozen=True)
class OcrResult:
    image_id: int             # repetido do pedido, para descartar resultados obsoletos
    boxes: tuple[TextBox, ...]


class OcrEngine(ABC):
    @abstractmethod
    def recognize(self, path: str) -> list[TextBox]:
        """Devolve as palavras em ordem de leitura, já filtradas por confiança."""


def create_engine(name: str = 'tesseract', **options) -> OcrEngine:
    """Importa o módulo do motor só quando é pedido."""
    if name == 'tesseract':
        from .tesseract import TesseractEngine
        return TesseractEngine(**options)
    if name == 'rapidocr':
        from .rapid import RapidOcrEngine
        return RapidOcrEngine(**options)
    raise ValueError(f'motor de OCR desconhecido: {name}')
