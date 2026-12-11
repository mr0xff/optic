"""Motor Tesseract via pytesseract.image_to_data (opção A)."""

import pytesseract

from .engine import MIN_CONFIDENCE, OcrEngine, TextBox


class TesseractEngine(OcrEngine):
    def __init__(self, languages: str = 'por+eng'):
        self.languages = languages

    def recognize(self, path: str) -> list[TextBox]:
        # TODO(Fase 2): receber a imagem já orientada (EXIF), não o ficheiro original.
        data = pytesseract.image_to_data(
            path, lang=self.languages, output_type=pytesseract.Output.DICT
        )
        boxes: list[TextBox] = []
        # O line_num do Tesseract recomeça em cada parágrafo; o contrato quer
        # linhas únicas dentro do bloco, por isso renumeramos por (par, line).
        line_ids: dict[tuple[int, int, int], int] = {}
        lines_in_block: dict[int, int] = {}

        for i, raw_text in enumerate(data['text']):
            text = raw_text.strip()
            confidence = float(data['conf'][i]) / 100
            if not text or confidence < MIN_CONFIDENCE:
                continue
            block = int(data['block_num'][i])
            key = (block, int(data['par_num'][i]), int(data['line_num'][i]))
            if key not in line_ids:
                line_ids[key] = lines_in_block.get(block, 0)
                lines_in_block[block] = line_ids[key] + 1
            x, y = float(data['left'][i]), float(data['top'][i])
            w, h = float(data['width'][i]), float(data['height'][i])
            boxes.append(
                TextBox(
                    text=text,
                    x=x, y=y, w=w, h=h,
                    quad=((x, y), (x + w, y), (x + w, y + h), (x, y + h)),
                    block=block,
                    line=line_ids[key],
                    word=int(data['word_num'][i]),
                    confidence=confidence,
                )
            )
        return boxes
