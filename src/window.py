"""Janela principal: HeaderBar, navegação na pasta e atalhos."""

import threading
from pathlib import Path

from gi.repository import Adw, Gdk, Gio, GLib, Gtk

from .canvas import OpticCanvas
from .folder import IMAGE_SUFFIXES, list_images, natural_key
from .loader import ImageLoader, LoadResult
from .ocr_overlay import OcrOverlay

SPINNER_DELAY_MS = 300


def timing_enabled() -> bool:
    return bool(GLib.getenv('OPTIC_DEBUG_TIMING'))


@Gtk.Template(resource_path='/io/github/USER/Optic/ui/window.ui')
class OpticWindow(Adw.ApplicationWindow):
    __gtype_name__ = 'OpticWindow'

    window_title: Adw.WindowTitle = Gtk.Template.Child()
    zoom_button: Gtk.Button = Gtk.Template.Child()
    toast_overlay: Adw.ToastOverlay = Gtk.Template.Child()
    stack: Gtk.Stack = Gtk.Template.Child()
    canvas: OpticCanvas = Gtk.Template.Child()
    ocr_overlay: OcrOverlay = Gtk.Template.Child()
    spinner: Gtk.Widget = Gtk.Template.Child()
    error_page: Adw.StatusPage = Gtk.Template.Child()

    def __init__(self, t0_us: int = 0, **kwargs):
        super().__init__(**kwargs)
        self._t0_us = t0_us
        self._first_frame_logged = False
        self._nav_start_us = 0
        self._image_id = 0
        self._current: Path | None = None
        self._folder: list[Path] = []
        self._index = -1
        self._direction = 1
        self._spinner_source = 0
        self._loader = ImageLoader()

        self.ocr_overlay.attach(self.canvas)
        self.canvas.connect('transform-changed', self._on_transform_changed)
        self.canvas.connect('navigate', lambda _c, delta: self._step(delta))

        self._add_action('open', self._on_open, ['<primary>o'])
        self._add_action('close', lambda *_: self.close(), ['<primary>w'])
        self._add_action('previous', lambda *_: self._step(-1), ['Left', 'Page_Up'])
        self._add_action('next', lambda *_: self._step(+1), ['Right', 'Page_Down'])
        self._add_action('first', lambda *_: self._go_to(0), ['Home'])
        self._add_action('last', lambda *_: self._go_to(len(self._folder) - 1), ['End'])
        self._add_action('zoom-in', lambda *_: self.canvas.zoom_in(),
                         ['plus', 'equal', 'KP_Add', '<primary>plus', '<primary>equal'])
        self._add_action('zoom-out', lambda *_: self.canvas.zoom_out(),
                         ['minus', 'KP_Subtract', '<primary>minus'])
        self._add_action('zoom-reset', lambda *_: self.canvas.reset_zoom(), ['0', 'KP_0', '<primary>0'])
        self._add_action('zoom-original', lambda *_: self.canvas.zoom_original(), ['1', 'KP_1'])
        self._add_action('zoom-toggle', self._on_zoom_toggle)

        text_mode = Gio.SimpleAction.new_stateful('text-mode', None, GLib.Variant.new_boolean(False))
        text_mode.connect('change-state', self._on_text_mode)
        self.add_action(text_mode)
        self.get_application().set_accels_for_action('win.text-mode', ['<primary>t'])

        drop = Gtk.DropTarget.new(Gdk.FileList, Gdk.DragAction.COPY)
        drop.connect('drop', self._on_drop)
        self.add_controller(drop)

        self._update_navigation()
        self._update_zoom_label()

    # --- abrir e navegar ---------------------------------------------------

    def open_file(self, file: Gio.File) -> None:
        path_str = file.get_path()
        if path_str is None:
            self._toast('Só são suportados ficheiros locais')
            return
        path = Path(path_str)
        self._folder = [path]
        self._index = 0
        self._load(path)
        # A pasta é lida depois de pedir a imagem, numa thread: numa pasta com
        # milhares de ficheiros isto não pode atrasar o primeiro frame.
        image_id = self._image_id
        threading.Thread(
            target=self._scan_folder, args=(image_id, path), name='optic-scan', daemon=True
        ).start()

    def _scan_folder(self, image_id: int, path: Path) -> None:
        try:
            entries = list_images(path.parent)
        except OSError:
            entries = []
        if path not in entries:
            entries.append(path)
            entries.sort(key=lambda p: natural_key(p.name))
        GLib.idle_add(self._on_folder_scanned, image_id, path, entries)

    def _on_folder_scanned(self, image_id: int, path: Path, entries: list[Path]):
        if self._current is None or self._current.parent != path.parent:
            return GLib.SOURCE_REMOVE  # entretanto abriu-se outra pasta
        self._folder = entries
        self._index = entries.index(self._current) if self._current in entries else 0
        self._update_navigation()
        self._preload_neighbour()
        return GLib.SOURCE_REMOVE

    def _step(self, delta: int) -> None:
        self._go_to(self._index + delta)

    def _go_to(self, index: int) -> None:
        if not self._folder or not 0 <= index < len(self._folder) or index == self._index:
            return
        self._direction = 1 if index > self._index else -1
        self._index = index
        self._nav_start_us = GLib.get_monotonic_time()
        self._load(self._folder[index])

    def _load(self, path: Path) -> None:
        self._image_id += 1
        self._current = path
        self.window_title.set_title(path.name)
        self.set_title(path.name)
        self._update_navigation()
        self._cancel_spinner()
        self._spinner_source = GLib.timeout_add(SPINNER_DELAY_MS, self._show_spinner)
        self._loader.load(self._image_id, str(path), self._on_loaded)

    def _on_loaded(self, result: LoadResult) -> None:
        if result.image_id != self._image_id:
            return  # imagem obsoleta
        self._cancel_spinner()
        if result.texture is None:
            self.canvas.set_texture(None)
            self.error_page.set_description(GLib.markup_escape_text(result.error or ''))
            self.stack.set_visible_child_name('error')
            return
        self.canvas.set_texture(result.texture, result.orientation)
        self.ocr_overlay.set_boxes(())
        self.stack.set_visible_child_name('image')
        self._preload_neighbour()

        if not self._first_frame_logged:
            self._first_frame_logged = True
            if self._t0_us:
                self._after_next_paint(self._t0_us, 'primeiro frame com imagem', result)
        elif self._nav_start_us:
            self._after_next_paint(self._nav_start_us, 'imagem seguinte', result)
            self._nav_start_us = 0

    def _preload_neighbour(self) -> None:
        nxt = self._index + self._direction
        if 0 <= nxt < len(self._folder):
            self._loader.preload(str(self._folder[nxt]))

    def _show_spinner(self):
        self._spinner_source = 0
        self.spinner.set_visible(True)
        return GLib.SOURCE_REMOVE

    def _cancel_spinner(self) -> None:
        if self._spinner_source:
            GLib.source_remove(self._spinner_source)
            self._spinner_source = 0
        self.spinner.set_visible(False)

    def _update_navigation(self) -> None:
        last = len(self._folder) - 1
        self.lookup_action('previous').set_enabled(self._index > 0)
        self.lookup_action('next').set_enabled(0 <= self._index < last)
        self.lookup_action('first').set_enabled(self._index > 0)
        self.lookup_action('last').set_enabled(0 <= self._index < last)
        if len(self._folder) > 1:
            self.window_title.set_subtitle(f'{self._index + 1} / {len(self._folder)}')
        else:
            self.window_title.set_subtitle('')

    # --- medições (meta da Fase 1) -----------------------------------------

    def _after_next_paint(self, start_us: int, label: str, result: LoadResult) -> None:
        """Regista o tempo desde `start_us` até ao frame que mostra a textura."""
        if not timing_enabled():
            return
        clock = self.get_frame_clock()
        if clock is None:
            # A imagem chegou antes de a janela ser mapeada: esperar pelo map.
            map_handler = None

            def on_map(_window):
                self.disconnect(map_handler)
                self._after_next_paint(start_us, label, result)

            map_handler = self.connect('map', on_map)
            return
        handler = None

        def after_paint(clock):
            clock.disconnect(handler)
            elapsed_ms = (GLib.get_monotonic_time() - start_us) / 1000
            tex = result.texture
            print(
                f'optic: {label} em {elapsed_ms:.1f} ms '
                f'(decodificação {result.decode_ms:.1f} ms, '
                f'{tex.get_width()}×{tex.get_height()}, {Path(result.path).name})',
                flush=True,
            )

        handler = clock.connect('after-paint', after_paint)

    # --- zoom --------------------------------------------------------------

    def _on_transform_changed(self, _canvas) -> None:
        self._update_zoom_label()

    def _update_zoom_label(self) -> None:
        has_image = self.canvas.get_texture() is not None
        self.zoom_button.set_visible(has_image)
        if has_image:
            self.zoom_button.set_label(f'{round(self.canvas.scale * 100)}%')

    def _on_zoom_toggle(self, *_):
        if self.canvas.is_fit:
            self.canvas.zoom_original()
        else:
            self.canvas.reset_zoom()

    # --- abrir ficheiros ---------------------------------------------------

    def _on_open(self, *_):
        dialog = Gtk.FileDialog(title='Abrir imagem')
        image_filter = Gtk.FileFilter(name='Imagens')
        for suffix in sorted(IMAGE_SUFFIXES):
            image_filter.add_suffix(suffix[1:])
        image_filter.add_mime_type('image/*')
        filters = Gio.ListStore.new(Gtk.FileFilter)
        filters.append(image_filter)
        dialog.set_filters(filters)
        if self._current is not None:
            dialog.set_initial_folder(Gio.File.new_for_path(str(self._current.parent)))
        dialog.open(self, None, self._on_open_finish)

    def _on_open_finish(self, dialog, result):
        try:
            file = dialog.open_finish(result)
        except GLib.Error:
            return  # cancelado
        if file is not None:
            self.open_file(file)

    def _on_drop(self, _target, value, _x, _y) -> bool:
        files = value.get_files()
        if not files:
            return False
        self.open_file(files[0])
        return True

    # --- modo texto (Fase 2) -----------------------------------------------

    def _on_text_mode(self, action: Gio.SimpleAction, value: GLib.Variant) -> None:
        action.set_state(value)
        enabled = value.get_boolean()
        self.ocr_overlay.set_visible(enabled)
        # TODO(Fase 2): importar ocr.engine só aqui (regra 5), correr o motor
        # numa thread com (image_id, caminho) e entregar TextBox[] ao overlay.

    # --- utilitários -------------------------------------------------------

    def _toast(self, message: str) -> None:
        self.toast_overlay.add_toast(Adw.Toast(title=message))

    def _add_action(self, name, callback, shortcuts=None):
        action = Gio.SimpleAction.new(name, None)
        action.connect('activate', callback)
        self.add_action(action)
        if shortcuts:
            self.get_application().set_accels_for_action(f'win.{name}', shortcuts)
