"""Motor Tesseract (opção A): chama o binário `tesseract` com saída TSV.

Não usa `pytesseract`: não existe no Debian 13 e importa o Pillow. A saída
TSV tem as mesmas colunas que `image_to_data`. Em Rust, o equivalente é
`std::process::Command` com os mesmos argumentos, ou os crates `tesseract`/`leptess`.
"""

import functools
import os
import shutil
import subprocess
import threading

from .engine import MIN_CONFIDENCE, OcrCancelled, OcrEngine, OcrError, TextBox
from .image import PreparedImage, prepare

WORD_LEVEL = 5


@functools.cache
def installed_languages() -> frozenset[str]:
    try:
        out = subprocess.run(
            ['tesseract', '--list-langs'], capture_output=True, text=True, timeout=10, check=True
        ).stdout
    except (OSError, subprocess.SubprocessError):
        return frozenset()
    return frozenset(line.strip() for line in out.splitlines()[1:] if line.strip())


def usable_languages(requested: str) -> str:
    """Mantém só os idiomas instalados; recorre a 'eng' (ou ao primeiro) se nenhum estiver."""
    available = installed_languages()
    langs = [lang for lang in requested.split('+') if lang in available]
    if not langs:
        fallback = 'eng' if 'eng' in available else next(iter(sorted(available - {'osd'})), None)
        if fallback is None:
            raise OcrError('o Tesseract não tem nenhum idioma instalado')
        langs = [fallback]
    return '+'.join(langs)


def parse_tsv(tsv: str, scale: float = 1.0) -> list[TextBox]:
    """Converte a saída TSV do Tesseract em TextBox, em ordem de leitura.

    `scale` é a escala da imagem dada ao OCR em relação à imagem orientada;
    as caixas são devolvidas na escala da imagem orientada.
    """
    lines = tsv.splitlines()
    if not lines:
        return []
    header = lines[0].split('\t')
    col = {name: i for i, name in enumerate(header)}
    needed = ('level', 'block_num', 'par_num', 'line_num', 'word_num',
              'left', 'top', 'width', 'height', 'conf', 'text')
    if any(name not in col for name in needed):
        raise OcrError('saída TSV do Tesseract inesperada')

    boxes: list[TextBox] = []
    # O line_num do Tesseract recomeça em cada parágrafo; o contrato quer
    # linhas únicas dentro do bloco, por isso renumeramos por (bloco, par, linha).
    line_ids: dict[tuple[int, int, int], int] = {}
    lines_in_block: dict[int, int] = {}
    inv = 1.0 / scale
    for row in lines[1:]:
        cells = row.split('\t')
        if len(cells) < len(header) or int(cells[col['level']]) != WORD_LEVEL:
            continue
        text = cells[col['text']].strip()
        confidence = float(cells[col['conf']]) / 100
        if not text or confidence < MIN_CONFIDENCE:
            continue
        block = int(cells[col['block_num']])
        key = (block, int(cells[col['par_num']]), int(cells[col['line_num']]))
        if key not in line_ids:
            line_ids[key] = lines_in_block.get(block, 0)
            lines_in_block[block] = line_ids[key] + 1
        x = float(cells[col['left']]) * inv
        y = float(cells[col['top']]) * inv
        w = float(cells[col['width']]) * inv
        h = float(cells[col['height']]) * inv
        boxes.append(TextBox(
            text=text,
            x=x, y=y, w=w, h=h,
            quad=((x, y), (x + w, y), (x + w, y + h), (x, y + h)),
            block=block,
            line=line_ids[key],
            word=int(cells[col['word_num']]),
            confidence=min(confidence, 1.0),
        ))
    return boxes


class TesseractEngine(OcrEngine):
    def __init__(self, languages: str = 'por+eng', threads: int | None = None):
        if shutil.which('tesseract') is None:
            raise OcrError('o programa tesseract não está instalado (apt install tesseract-ocr)')
        self.languages = usable_languages(languages)
        # Deixa pelo menos um núcleo livre para a interface.
        self.threads = threads or max(1, min(4, (os.cpu_count() or 2) - 1))
        self._lock = threading.Lock()
        self._proc: subprocess.Popen | None = None
        self._cancelled = False

    def recognize(self, path: str) -> list[TextBox]:
        image = prepare(path)
        return self.recognize_prepared(image)

    def recognize_prepared(self, image: PreparedImage) -> list[TextBox]:
        source = image.path if image.path is not None else 'stdin'
        cmd = ['tesseract', source, 'stdout', '-l', self.languages, '--psm', '3', 'tsv']
        nice = shutil.which('nice')
        if nice:
            cmd = [nice, '-n', '10', *cmd]
        env = {**os.environ, 'OMP_THREAD_LIMIT': str(self.threads)}
        with self._lock:
            self._proc = subprocess.Popen(
                cmd, stdin=subprocess.PIPE if image.data else subprocess.DEVNULL,
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env,
            )
            proc = self._proc
        try:
            out, err = proc.communicate(image.data)
        finally:
            with self._lock:
                self._proc = None
                cancelled, self._cancelled = self._cancelled, False
        if cancelled:
            raise OcrCancelled()
        if proc.returncode != 0:
            message = err.decode('utf-8', 'replace').strip().splitlines()
            raise OcrError(message[-1] if message else f'tesseract terminou com {proc.returncode}')
        return parse_tsv(out.decode('utf-8', 'replace'), image.scale)

    def cancel(self) -> None:
        """Interrompe o reconhecimento em curso (chamável de qualquer thread)."""
        with self._lock:
            if self._proc is not None and self._proc.poll() is None:
                self._cancelled = True
                self._proc.terminate()
