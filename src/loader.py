"""Carregador de imagem: decodifica numa thread de trabalho (regras 1 e 6)."""

import threading
from collections.abc import Callable
from dataclasses import dataclass

from gi.repository import Gdk, GLib


@dataclass(frozen=True)
class LoadResult:
    image_id: int
    path: str
    texture: Gdk.Texture | None
    error: str | None = None


def load_async(image_id: int, path: str, callback: Callable[[LoadResult], None]) -> None:
    """Decodifica `path` fora da thread da UI e entrega o resultado com idle_add.

    O `callback` corre na thread principal; quem o recebe compara `image_id`
    com a imagem atual e descarta resultados obsoletos.
    """

    def work():
        try:
            texture = Gdk.Texture.new_from_filename(path)
            result = LoadResult(image_id, path, texture)
        except GLib.Error as err:
            result = LoadResult(image_id, path, None, err.message)
        # TODO(Fase 1): ler a orientação EXIF (GdkPixbuf get_option('orientation')
        # ou glycin) e devolvê-la para o canvas a aplicar como transformação.
        GLib.idle_add(_deliver, callback, result)

    threading.Thread(target=work, name=f'optic-load-{image_id}', daemon=True).start()


def _deliver(callback, result):
    callback(result)
    return GLib.SOURCE_REMOVE
