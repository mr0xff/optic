"""Motor RapidOCR via rapidocr + onnxruntime (opção B, não está no Debian)."""

from .engine import OcrEngine, TextBox


class RapidOcrEngine(OcrEngine):
    def __init__(self, **options):
        self.options = options

    def recognize(self, path: str) -> list[TextBox]:
        # TODO: o RapidOCR devolve caixas por linha; dividir cada linha em
        # palavras proporcionalmente à largura dos caracteres (ver Riscos).
        raise NotImplementedError('motor RapidOCR ainda não implementado')
