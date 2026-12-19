"""Ponto de entrada: Adw.Application."""

import sys
from pathlib import Path

import gi

gi.require_version('Gtk', '4.0')
gi.require_version('Gdk', '4.0')
gi.require_version('Gsk', '4.0')
gi.require_version('Graphene', '1.0')
gi.require_version('Adw', '1')

from gi.repository import Adw, Gio, GLib  # noqa: E402

from .window import OpticWindow  # noqa: E402


class OpticApplication(Adw.Application):
    def __init__(self, application_id: str, version: str, t0_us: int):
        super().__init__(
            application_id=application_id,
            flags=Gio.ApplicationFlags.HANDLES_OPEN,
        )
        self.version = version
        self.t0_us = t0_us

        self._add_action('quit', lambda *_: self.quit(), ['<primary>q'])
        self._add_action('about', self._on_about)

    def do_activate(self):
        self._get_window().present()

    def do_open(self, files, n_files, hint):
        window = self._get_window()
        window.open_file(files[0])
        window.present()

    def _get_window(self) -> OpticWindow:
        window = self.get_active_window()
        if window is None:
            window = OpticWindow(application=self, t0_us=self.t0_us, ocr_options=self._ocr_options())
        return window

    def _ocr_options(self) -> dict:
        settings = load_settings(self.get_application_id())
        if settings is None:
            return {}
        return {
            'engine': settings.get_string('ocr-engine'),
            'languages': settings.get_string('ocr-languages'),
        }

    def _on_about(self, *_):
        about = Adw.AboutDialog(
            application_name='Optic',
            application_icon=self.get_application_id(),
            version=self.version,
            comments='Ver imagens e copiar o texto que contêm',
        )
        about.present(self.get_active_window())

    def _add_action(self, name, callback, shortcuts=None):
        action = Gio.SimpleAction.new(name, None)
        action.connect('activate', callback)
        self.add_action(action)
        if shortcuts:
            self.set_accels_for_action(f'app.{name}', shortcuts)


def load_settings(schema_id: str) -> Gio.Settings | None:
    """GSettings da aplicação, ou None se o esquema não estiver instalado.

    Procura também em <prefixo>/share/glib-2.0/schemas, para funcionar quando
    instalado num prefixo de desenvolvimento (ex.: _install/).
    """
    default = Gio.SettingsSchemaSource.get_default()
    source = default
    local = Path(__file__).resolve().parents[2] / 'glib-2.0' / 'schemas'
    if (local / 'gschemas.compiled').exists():
        try:
            source = Gio.SettingsSchemaSource.new_from_directory(str(local), default, False)
        except GLib.Error:  # esquema local inválido: usar o do sistema
            source = default
    schema = source.lookup(schema_id, True) if source is not None else None
    return Gio.Settings.new_full(schema, None, None) if schema is not None else None


def main(application_id: str, version: str, t0_us: int) -> int:
    app = OpticApplication(application_id, version, t0_us)
    return app.run(sys.argv)
