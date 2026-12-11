"""Ponto de entrada: Adw.Application."""

import sys

import gi

gi.require_version('Gtk', '4.0')
gi.require_version('Gdk', '4.0')
gi.require_version('Gsk', '4.0')
gi.require_version('Graphene', '1.0')
gi.require_version('Adw', '1')

from gi.repository import Adw, Gio  # noqa: E402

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
            window = OpticWindow(application=self, t0_us=self.t0_us)
        return window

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


def main(application_id: str, version: str, t0_us: int) -> int:
    app = OpticApplication(application_id, version, t0_us)
    return app.run(sys.argv)
