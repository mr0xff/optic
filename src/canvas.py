"""OpticCanvas: desenha a textura com zoom e deslocamento (regras 2 e 3)."""

from gi.repository import Gdk, GObject, Graphene, Gsk, Gtk


class OpticCanvas(Gtk.Widget):
    __gtype_name__ = 'OpticCanvas'

    __gsignals__ = {
        # Emitido sempre que a escala ou o deslocamento mudam; o overlay redesenha.
        'transform-changed': (GObject.SignalFlags.RUN_FIRST, None, ()),
    }

    MIN_SCALE = 0.02
    MAX_SCALE = 32.0
    ZOOM_STEP = 1.25

    def __init__(self, **kwargs):
        super().__init__(**kwargs)
        self.set_overflow(Gtk.Overflow.HIDDEN)
        self._texture: Gdk.Texture | None = None
        self._scale = 1.0
        self._offset_x = 0.0
        self._offset_y = 0.0
        self._fit = True
        # TODO(Fase 1): gestos — Gtk.EventControllerScroll (Ctrl+roda),
        # Gtk.GestureZoom (pinça) e Gtk.GestureDrag (arrasto).

    # --- textura -----------------------------------------------------------

    def set_texture(self, texture: Gdk.Texture | None) -> None:
        self._texture = texture
        self.reset_zoom()

    def get_texture(self) -> Gdk.Texture | None:
        return self._texture

    # --- transformações: única fonte de verdade ----------------------------

    def image_to_widget(self, x: float, y: float) -> tuple[float, float]:
        return x * self._scale + self._offset_x, y * self._scale + self._offset_y

    def widget_to_image(self, x: float, y: float) -> tuple[float, float]:
        return (x - self._offset_x) / self._scale, (y - self._offset_y) / self._scale

    @property
    def scale(self) -> float:
        return self._scale

    # --- zoom --------------------------------------------------------------

    def zoom_in(self) -> None:
        self.zoom_by(self.ZOOM_STEP)

    def zoom_out(self) -> None:
        self.zoom_by(1 / self.ZOOM_STEP)

    def zoom_by(self, factor: float, anchor: tuple[float, float] | None = None) -> None:
        """Multiplica a escala mantendo fixo o ponto `anchor` (coordenadas do widget)."""
        if self._texture is None:
            return
        if anchor is None:
            anchor = (self.get_width() / 2, self.get_height() / 2)
        ax, ay = anchor
        ix, iy = self.widget_to_image(ax, ay)
        self._scale = min(max(self._scale * factor, self.MIN_SCALE), self.MAX_SCALE)
        self._offset_x = ax - ix * self._scale
        self._offset_y = ay - iy * self._scale
        self._fit = False
        self._changed()

    def reset_zoom(self) -> None:
        """Volta ao modo 'ajustar à janela'."""
        self._fit = True
        self._apply_fit(self.get_width(), self.get_height())
        self._changed()

    def _apply_fit(self, width: int, height: int) -> None:
        if self._texture is None or width <= 0 or height <= 0:
            return
        tw, th = self._texture.get_width(), self._texture.get_height()
        self._scale = min(width / tw, height / th, 1.0)
        self._offset_x = (width - tw * self._scale) / 2
        self._offset_y = (height - th * self._scale) / 2

    def _changed(self) -> None:
        self.queue_draw()
        self.emit('transform-changed')

    # --- Gtk.Widget --------------------------------------------------------

    def do_size_allocate(self, width: int, height: int, baseline: int) -> None:
        if self._fit:
            self._apply_fit(width, height)
            self.emit('transform-changed')

    def do_snapshot(self, snapshot: Gtk.Snapshot) -> None:
        if self._texture is None:
            return
        rect = Graphene.Rect().init(
            self._offset_x,
            self._offset_y,
            self._texture.get_width() * self._scale,
            self._texture.get_height() * self._scale,
        )
        snapshot.append_scaled_texture(self._texture, Gsk.ScalingFilter.TRILINEAR, rect)
