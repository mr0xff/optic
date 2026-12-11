"""Janela principal: HeaderBar, navegação na pasta e atalhos."""

import re
from pathlib import Path

from gi.repository import Adw, Gio, GLib, Gtk

from . import loader
from .canvas import OpticCanvas
from .ocr_overlay import OcrOverlay

IMAGE_SUFFIXES = {'.jpg', '.jpeg', '.png', '.webp', '.gif', '.tif', '.tiff', '.bmp'}


def natural_key(name: str) -> list:
    """Chave de ordenação natural: 'img2' < 'img10'."""
    return [int(part) if part.isdigit() else part.casefold() for part in re.split(r'(\d+)', name)]


@Gtk.Template(resource_path='/io/github/USER/Optic/ui/window.ui')
class OpticWindow(Adw.ApplicationWindow):
    __gtype_name__ = 'OpticWindow'

    canvas: OpticCanvas = Gtk.Template.Child()
    ocr_overlay: OcrOverlay = Gtk.Template.Child()

    def __init__(self, t0_us: int = 0, **kwargs):
        super().__init__(**kwargs)
        self._t0_us = t0_us
        self._first_frame_logged = False
        self._image_id = 0
        self._folder: list[Path] = []
        self._index = -1

        self.ocr_overlay.attach(self.canvas)

        self._add_action('open', self._on_open, ['<primary>o'])
        self._add_action('previous', lambda *_: self._step(-1), ['Left'])
        self._add_action('next', lambda *_: self._step(+1), ['Right'])
        self._add_action('zoom-in', lambda *_: self.canvas.zoom_in(), ['plus', 'equal', 'KP_Add'])
        self._add_action('zoom-out', lambda *_: self.canvas.zoom_out(), ['minus', 'KP_Subtract'])
        self._add_action('zoom-reset', lambda *_: self.canvas.reset_zoom(), ['0', 'KP_0'])

        text_mode = Gio.SimpleAction.new_stateful('text-mode', None, GLib.Variant.new_boolean(False))
        text_mode.connect('change-state', self._on_text_mode)
        self.add_action(text_mode)
        self.get_application().set_accels_for_action('win.text-mode', ['<primary>t'])

        self._update_navigation()

    # --- abrir e navegar ---------------------------------------------------

    def open_file(self, file: Gio.File) -> None:
        path = Path(file.get_path())
        folder = path.parent
        try:
            entries = [p for p in folder.iterdir() if p.suffix.lower() in IMAGE_SUFFIXES]
        except OSError:
            entries = [path]
        self._folder = sorted(entries, key=lambda p: natural_key(p.name))
        self._index = self._folder.index(path) if path in self._folder else 0
        self._load_current()

    def _step(self, delta: int) -> None:
        if not self._folder:
            return
        new_index = self._index + delta
        if 0 <= new_index < len(self._folder):
            self._index = new_index
            self._load_current()

    def _load_current(self) -> None:
        self._image_id += 1
        path = self._folder[self._index]
        self.set_title(path.name)
        self._update_navigation()
        loader.load_async(self._image_id, str(path), self._on_loaded)

    def _on_loaded(self, result: loader.LoadResult) -> None:
        if result.image_id != self._image_id:
            return  # imagem obsoleta
        if result.texture is None:
            # TODO: mostrar Adw.Toast / Adw.StatusPage com o erro
            print(f'optic: não foi possível abrir {result.path}: {result.error}')
            return
        self.canvas.set_texture(result.texture)
        self.ocr_overlay.set_boxes(())
        if not self._first_frame_logged:
            self._first_frame_logged = True
            self._log_first_frame()

    def _log_first_frame(self) -> None:
        """Regista o tempo até ao primeiro frame com textura (meta da Fase 1)."""
        clock = self.get_frame_clock()
        if clock is None:
            return
        handler = None

        def after_paint(clock):
            clock.disconnect(handler)
            if self._t0_us and GLib.getenv('OPTIC_DEBUG_TIMING'):
                elapsed_ms = (GLib.get_monotonic_time() - self._t0_us) / 1000
                print(f'optic: primeiro frame com imagem em {elapsed_ms:.1f} ms')

        handler = clock.connect('after-paint', after_paint)

    def _update_navigation(self) -> None:
        self.lookup_action('previous').set_enabled(self._index > 0)
        self.lookup_action('next').set_enabled(0 <= self._index < len(self._folder) - 1)

    def _on_open(self, *_):
        dialog = Gtk.FileDialog(title='Abrir imagem')
        image_filter = Gtk.FileFilter(name='Imagens')
        image_filter.add_mime_type('image/*')
        filters = Gio.ListStore.new(Gtk.FileFilter)
        filters.append(image_filter)
        dialog.set_filters(filters)
        dialog.open(self, None, self._on_open_finish)

    def _on_open_finish(self, dialog, result):
        try:
            file = dialog.open_finish(result)
        except GLib.Error:
            return  # cancelado
        if file is not None:
            self.open_file(file)

    # --- modo texto (Fase 2) -----------------------------------------------

    def _on_text_mode(self, action: Gio.SimpleAction, value: GLib.Variant) -> None:
        action.set_state(value)
        enabled = value.get_boolean()
        self.ocr_overlay.set_visible(enabled)
        # TODO(Fase 2): importar ocr.engine só aqui (regra 5), correr o motor
        # numa thread com (image_id, caminho) e entregar TextBox[] ao overlay.

    # --- utilitários -------------------------------------------------------

    def _add_action(self, name, callback, shortcuts=None):
        action = Gio.SimpleAction.new(name, None)
        action.connect('activate', callback)
        self.add_action(action)
        if shortcuts:
            self.get_application().set_accels_for_action(f'win.{name}', shortcuts)
