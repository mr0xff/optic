"""Carregador de imagem: decodifica numa thread de trabalho (regras 1 e 6).

Uma única thread de trabalho atende dois "lugares": o pedido da imagem atual
e um pedido de pré-carregamento. Um pedido novo substitui o anterior do mesmo
lugar, por isso carregar dez vezes em → seguidas não decodifica dez imagens:
só a última. A imagem atual tem sempre prioridade sobre o pré-carregamento.

Em Rust: uma `std::thread` com um `Mutex<Slots>` + `Condvar`, a entregar com
`glib::idle_add_once` (ou um `async_channel` lido na thread principal).
"""

import os
import threading
from collections import OrderedDict
from collections.abc import Callable
from dataclasses import dataclass

from gi.repository import Gdk, GLib

from .exif import read_orientation


@dataclass(frozen=True)
class LoadResult:
    image_id: int
    path: str
    texture: Gdk.Texture | None
    orientation: int = 1
    error: str | None = None
    decode_ms: float = 0.0


@dataclass(frozen=True)
class _Request:
    image_id: int
    path: str
    callback: Callable[[LoadResult], None] | None


def decode(image_id: int, path: str) -> LoadResult:
    """Decodifica `path`. Corre fora da thread da UI."""
    start = GLib.get_monotonic_time()
    try:
        texture = Gdk.Texture.new_from_filename(path)
    except GLib.Error as err:
        return LoadResult(image_id, path, None, error=err.message)
    orientation = read_orientation(path)
    elapsed = (GLib.get_monotonic_time() - start) / 1000
    return LoadResult(image_id, path, texture, orientation, decode_ms=elapsed)


def _file_key(path: str) -> tuple[str, int] | None:
    try:
        return path, os.stat(path).st_mtime_ns
    except OSError:
        return None


class ImageLoader:
    """Thread de trabalho com pedido atual, pré-carregamento e uma cache pequena."""

    def __init__(self, cache_size: int = 2):
        self._cond = threading.Condition()
        self._current: _Request | None = None
        self._preload: _Request | None = None
        self._cache: OrderedDict[tuple[str, int], LoadResult] = OrderedDict()
        self._cache_size = cache_size
        self._thread = threading.Thread(target=self._run, name='optic-loader', daemon=True)
        self._thread.start()

    def load(self, image_id: int, path: str, callback: Callable[[LoadResult], None]) -> None:
        """Pede `path`; `callback` corre na thread principal com o resultado.

        Quem recebe compara `image_id` com a imagem atual e descarta resultados
        obsoletos.
        """
        with self._cond:
            self._current = _Request(image_id, path, callback)
            self._cond.notify()

    def preload(self, path: str) -> None:
        """Decodifica `path` em segundo plano para a próxima navegação ser imediata."""
        with self._cond:
            self._preload = _Request(-1, path, None)
            self._cond.notify()

    def _run(self) -> None:
        while True:
            with self._cond:
                while self._current is None and self._preload is None:
                    self._cond.wait()
                if self._current is not None:
                    request, self._current = self._current, None
                else:
                    request, self._preload = self._preload, None
            self._serve(request)

    def _serve(self, request: _Request) -> None:
        key = _file_key(request.path)
        with self._cond:
            cached = self._cache.get(key) if key else None
            if cached is not None:
                self._cache.move_to_end(key)
        if cached is None:
            cached = decode(request.image_id, request.path)
            if key and cached.texture is not None:
                with self._cond:
                    self._cache[key] = cached
                    while len(self._cache) > self._cache_size:
                        self._cache.popitem(last=False)
        if request.callback is not None:
            result = LoadResult(
                request.image_id, request.path, cached.texture,
                cached.orientation, cached.error, cached.decode_ms,
            )
            # HIGH_IDLE (100) corre antes do redesenho (120): a textura entra já
            # no próximo frame em vez de esperar que um frame vazio seja pintado.
            GLib.idle_add(_deliver, request.callback, result, priority=GLib.PRIORITY_HIGH_IDLE)


def _deliver(callback, result):
    callback(result)
    return GLib.SOURCE_REMOVE
