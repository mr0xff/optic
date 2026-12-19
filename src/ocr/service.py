"""Serviço de OCR: corre o motor numa thread de trabalho, com cache (regras 4–6).

- Pedido `(image_id, caminho)`; a resposta (`OcrResult`) repete o `image_id`
  e é entregue na thread principal, que descarta resultados obsoletos.
- Só há um pedido pendente: um pedido novo substitui o anterior e interrompe
  o reconhecimento em curso, se for de outra imagem.
- Cache por (caminho, mtime, tamanho, motor, idiomas): em memória (LRU) e em
  disco, em `$XDG_CACHE_HOME/optic/ocr/`, para reabrir uma imagem sem repetir o OCR.

Em Rust: uma thread com `Mutex<Option<Request>>` + `Condvar`, entrega com
`glib::idle_add_once`, e a mesma chave e formato JSON da cache.
"""

import hashlib
import json
import os
import threading
import time
from collections import OrderedDict
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path

from gi.repository import GLib

from .engine import OcrCancelled, OcrEngine, OcrError, OcrResult, TextBox, create_engine

CACHE_FORMAT = 1
MEMORY_CACHE_SIZE = 32


@dataclass(frozen=True)
class _Request:
    image_id: int
    path: str
    key: str | None
    callback: Callable[[OcrResult], None]


def cache_key(path: str, engine: str, languages: str) -> str | None:
    try:
        st = os.stat(path)
    except OSError:
        return None
    raw = f'{CACHE_FORMAT}\0{os.path.abspath(path)}\0{st.st_mtime_ns}\0{st.st_size}\0{engine}\0{languages}'
    return hashlib.sha256(raw.encode()).hexdigest()


def boxes_to_json(boxes: tuple[TextBox, ...]) -> str:
    return json.dumps({
        'format': CACHE_FORMAT,
        'boxes': [[b.text, b.x, b.y, b.w, b.h, [list(p) for p in b.quad],
                   b.block, b.line, b.word, b.confidence] for b in boxes],
    }, ensure_ascii=False)


def boxes_from_json(text: str) -> tuple[TextBox, ...] | None:
    try:
        data = json.loads(text)
        if data.get('format') != CACHE_FORMAT:
            return None
        return tuple(
            TextBox(t, x, y, w, h, tuple(tuple(p) for p in quad), block, line, word, conf)
            for t, x, y, w, h, quad, block, line, word, conf in data['boxes']
        )
    except (ValueError, TypeError, KeyError):
        return None


def default_cache_dir() -> Path:
    return Path(GLib.get_user_cache_dir()) / 'optic' / 'ocr'


class OcrService:
    def __init__(self, engine: str = 'tesseract', languages: str = 'por+eng',
                 cache_dir: Path | None = None):
        self.engine_name = engine
        self.languages = languages
        self._cache_dir = cache_dir if cache_dir is not None else default_cache_dir()
        self._memory: OrderedDict[str, tuple[TextBox, ...]] = OrderedDict()
        self._cond = threading.Condition()
        self._pending: _Request | None = None
        self._running: _Request | None = None
        self._engine: OcrEngine | None = None
        self._engine_error: str | None = None
        self._thread = threading.Thread(target=self._run, name='optic-ocr', daemon=True)
        self._thread.start()

    # --- thread principal ----------------------------------------------------

    def request(self, image_id: int, path: str, callback: Callable[[OcrResult], None]) -> None:
        key = cache_key(path, self.engine_name, self.languages)
        with self._cond:
            cached = self._memory.get(key) if key else None
            if cached is not None:
                self._memory.move_to_end(key)
        if cached is not None:
            _deliver_later(callback, OcrResult(image_id, cached, cached=True))
            return
        with self._cond:
            self._pending = _Request(image_id, path, key, callback)
            # Cancelar com o lock na mão: a thread de trabalho não pode passar ao
            # pedido novo (e ser ela a cancelada) enquanto não o largarmos.
            running = self._running
            if running is not None and running.path != path and self._engine is not None:
                self._engine.cancel()  # a imagem em curso já não interessa
            self._cond.notify()

    def cancel(self) -> None:
        """Esquece o pedido pendente e interrompe o que está a correr."""
        with self._cond:
            self._pending = None
            if self._running is not None and self._engine is not None:
                self._engine.cancel()

    # --- thread de trabalho ----------------------------------------------------

    def _run(self) -> None:
        while True:
            with self._cond:
                while self._pending is None:
                    self._cond.wait()
                request, self._pending = self._pending, None
                self._running = request
            try:
                result = self._serve(request)
            finally:
                with self._cond:
                    self._running = None
            if result is not None:
                _deliver_later(request.callback, result)

    def _serve(self, request: _Request) -> OcrResult | None:
        if request.key is not None:
            boxes = self._read_disk(request.key)
            if boxes is not None:
                self._remember(request.key, boxes)
                return OcrResult(request.image_id, boxes, cached=True)

        engine = self._get_engine()
        if engine is None:
            return OcrResult(request.image_id, (), error=self._engine_error)
        start = time.monotonic()
        try:
            boxes = tuple(engine.recognize(request.path))
        except OcrCancelled:
            return None
        except (OcrError, ValueError, OSError, GLib.Error) as err:
            return OcrResult(request.image_id, (), error=str(getattr(err, 'message', err)))
        elapsed_ms = (time.monotonic() - start) * 1000
        if request.key is not None:
            self._remember(request.key, boxes)
            self._write_disk(request.key, boxes)
        return OcrResult(request.image_id, boxes, elapsed_ms=elapsed_ms)

    def _get_engine(self) -> OcrEngine | None:
        if self._engine is None and self._engine_error is None:
            try:
                self._engine = create_engine(self.engine_name, languages=self.languages)
            except (OcrError, ValueError, NotImplementedError, ImportError) as err:
                self._engine_error = str(err)
        return self._engine

    def _remember(self, key: str, boxes: tuple[TextBox, ...]) -> None:
        with self._cond:
            self._memory[key] = boxes
            self._memory.move_to_end(key)
            while len(self._memory) > MEMORY_CACHE_SIZE:
                self._memory.popitem(last=False)

    def _read_disk(self, key: str) -> tuple[TextBox, ...] | None:
        try:
            return boxes_from_json((self._cache_dir / f'{key}.json').read_text(encoding='utf-8'))
        except OSError:
            return None

    def _write_disk(self, key: str, boxes: tuple[TextBox, ...]) -> None:
        try:
            self._cache_dir.mkdir(parents=True, exist_ok=True)
            target = self._cache_dir / f'{key}.json'
            tmp = target.with_suffix('.tmp')
            tmp.write_text(boxes_to_json(boxes), encoding='utf-8')
            tmp.replace(target)
        except OSError:
            pass  # a cache em disco é opcional


def _deliver_later(callback: Callable[[OcrResult], None], result: OcrResult) -> None:
    def deliver():
        callback(result)
        return GLib.SOURCE_REMOVE

    GLib.idle_add(deliver)
