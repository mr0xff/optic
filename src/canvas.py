"""OpticCanvas: desenha a textura com zoom e deslocamento (regras 2 e 3).

Todas as coordenadas de imagem expostas por este widget são da imagem já
orientada (EXIF aplicado). A textura é guardada tal como vem do ficheiro e a
orientação é aplicada só no desenho, em `do_snapshot()`.
"""

import math
from collections.abc import Callable

from gi.repository import Gdk, GObject, Graphene, Gsk, Gtk

from .exif import oriented_size

# Operações de snapshot (exteriores → interiores) que levam a textura crua de
# tamanho w×h para a imagem orientada. Partilhadas com os testes, que as
# aplicam a pontos e comparam com exif.orient_point().
def orientation_ops(orientation: int, w: float, h: float) -> list[tuple]:
    return {
        1: [],
        2: [('translate', w, 0), ('scale', -1, 1)],
        3: [('translate', w, h), ('rotate', 180)],
        4: [('translate', 0, h), ('scale', 1, -1)],
        5: [('rotate', 270), ('scale', -1, 1)],
        6: [('translate', h, 0), ('rotate', 90)],
        7: [('translate', h, w), ('rotate', 90), ('scale', -1, 1)],
        8: [('translate', 0, w), ('rotate', 270)],
    }.get(orientation, [])


class OpticCanvas(Gtk.Widget):
    __gtype_name__ = 'OpticCanvas'

    __gsignals__ = {
        # Emitido sempre que a escala ou o deslocamento mudam; o overlay redesenha.
        'transform-changed': (GObject.SignalFlags.RUN_FIRST, None, ()),
        # Pedido de navegação (-1 anterior, +1 seguinte) por gesto ou botão do rato.
        'navigate': (GObject.SignalFlags.RUN_FIRST, None, (int,)),
    }

    MAX_SCALE = 32.0
    ZOOM_STEP = 1.25
    WHEEL_PAN_PX = 64.0         # deslocamento por "clique" de roda sem Ctrl
    SWIPE_THRESHOLD_PX = 80.0   # deslize horizontal no touchpad para mudar de imagem
    SWIPE_VELOCITY = 600.0      # px/s, deslize no ecrã tátil

    def __init__(self, **kwargs):
        super().__init__(**kwargs)
        self.set_overflow(Gtk.Overflow.HIDDEN)
        self.set_focusable(False)
        self._texture: Gdk.Texture | None = None
        self._orientation = 1
        self._img_w = 0
        self._img_h = 0
        self._scale = 1.0
        self._offset_x = 0.0
        self._offset_y = 0.0
        self._fit = True
        self._pointer: tuple[float, float] | None = None
        self._drag_start = (0.0, 0.0)
        self._pinch_start_scale = 1.0
        self._pinch_anchor = (0.0, 0.0)
        self._swipe_dx = 0.0
        self._swipe_done = False
        # Fase 3: o overlay diz se um ponto está sobre texto; aí o arrasto e o
        # duplo clique selecionam texto em vez de mover/ampliar a imagem.
        self._text_hit_test: Callable[[float, float], bool] | None = None
        self._cursor_override: str | None = None
        self._setup_controllers()

    # --- textura -----------------------------------------------------------

    def set_texture(self, texture: Gdk.Texture | None, orientation: int = 1) -> None:
        self._texture = texture
        self._orientation = orientation if 1 <= orientation <= 8 else 1
        if texture is None:
            self._img_w = self._img_h = 0
        else:
            self._img_w, self._img_h = oriented_size(
                texture.get_width(), texture.get_height(), self._orientation
            )
        self.reset_zoom()

    def get_texture(self) -> Gdk.Texture | None:
        return self._texture

    @property
    def image_size(self) -> tuple[int, int]:
        """Tamanho da imagem orientada, em pixels."""
        return self._img_w, self._img_h

    @property
    def orientation(self) -> int:
        return self._orientation

    # --- transformações: única fonte de verdade ----------------------------

    def image_to_widget(self, x: float, y: float) -> tuple[float, float]:
        return x * self._scale + self._offset_x, y * self._scale + self._offset_y

    def widget_to_image(self, x: float, y: float) -> tuple[float, float]:
        return (x - self._offset_x) / self._scale, (y - self._offset_y) / self._scale

    @property
    def scale(self) -> float:
        return self._scale

    @property
    def is_fit(self) -> bool:
        return self._fit

    # --- zoom --------------------------------------------------------------

    def fit_scale(self, width: int | None = None, height: int | None = None) -> float:
        width = self.get_width() if width is None else width
        height = self.get_height() if height is None else height
        if not self._img_w or width <= 0 or height <= 0:
            return 1.0
        return min(width / self._img_w, height / self._img_h, 1.0)

    def zoom_in(self) -> None:
        self.zoom_by(self.ZOOM_STEP)

    def zoom_out(self) -> None:
        self.zoom_by(1 / self.ZOOM_STEP)

    def zoom_by(self, factor: float, anchor: tuple[float, float] | None = None) -> None:
        """Multiplica a escala mantendo fixo o ponto `anchor` (coordenadas do widget)."""
        self.zoom_to(self._scale * factor, anchor)

    def zoom_to(self, scale: float, anchor: tuple[float, float] | None = None) -> None:
        if self._texture is None:
            return
        fit = self.fit_scale()
        if scale <= fit * 1.0001:
            # Não se afasta além de "ajustar à janela": volta ao modo ajustado.
            self.reset_zoom()
            return
        if anchor is None:
            anchor = (self.get_width() / 2, self.get_height() / 2)
        ax, ay = anchor
        ix, iy = self.widget_to_image(ax, ay)
        self._scale = min(scale, self.MAX_SCALE)
        self._offset_x = ax - ix * self._scale
        self._offset_y = ay - iy * self._scale
        self._fit = False
        self._clamp()
        self._changed()

    def zoom_original(self, anchor: tuple[float, float] | None = None) -> None:
        """Tamanho real: um pixel da imagem por pixel lógico do ecrã."""
        if self._texture is None:
            return
        if self.fit_scale() >= 1.0:
            self.reset_zoom()
        else:
            self.zoom_to(1.0, anchor)

    def reset_zoom(self) -> None:
        """Volta ao modo 'ajustar à janela'."""
        self._fit = True
        self._apply_fit(self.get_width(), self.get_height())
        self._update_cursor()
        self._changed()

    def _apply_fit(self, width: int, height: int) -> None:
        if self._texture is None or width <= 0 or height <= 0:
            return
        self._scale = self.fit_scale(width, height)
        self._offset_x = (width - self._img_w * self._scale) / 2
        self._offset_y = (height - self._img_h * self._scale) / 2

    def _clamp(self) -> None:
        """Centra o eixo que cabe na janela; no que não cabe, impede margens vazias."""
        self._offset_x = self._clamp_axis(self._offset_x, self._img_w * self._scale, self.get_width())
        self._offset_y = self._clamp_axis(self._offset_y, self._img_h * self._scale, self.get_height())
        self._update_cursor()

    @staticmethod
    def _clamp_axis(offset: float, content: float, view: float) -> float:
        if content <= view:
            return (view - content) / 2
        return min(0.0, max(view - content, offset))

    def _can_pan(self) -> bool:
        return self._texture is not None and (
            self._img_w * self._scale > self.get_width() + 0.5
            or self._img_h * self._scale > self.get_height() + 0.5
        )

    def pan_by(self, dx: float, dy: float) -> None:
        if not self._can_pan():
            return
        self._offset_x += dx
        self._offset_y += dy
        self._clamp()
        self._changed()

    def _changed(self) -> None:
        self.queue_draw()
        self.emit('transform-changed')

    def _update_cursor(self) -> None:
        if self._cursor_override is not None:
            self.set_cursor_from_name(self._cursor_override)
        else:
            self.set_cursor_from_name('grab' if self._can_pan() else None)

    def set_cursor_override(self, name: str | None) -> None:
        """Cursor imposto por outra camada (ex.: 'text' sobre palavras); None repõe."""
        if name != self._cursor_override:
            self._cursor_override = name
            self._update_cursor()

    def set_text_hit_test(self, func: Callable[[float, float], bool] | None) -> None:
        self._text_hit_test = func

    def _on_text(self, x: float, y: float) -> bool:
        return self._text_hit_test is not None and self._text_hit_test(x, y)

    # --- controladores de entrada ------------------------------------------

    def _setup_controllers(self) -> None:
        motion = Gtk.EventControllerMotion()
        motion.connect('motion', self._on_motion)
        motion.connect('leave', lambda *_: setattr(self, '_pointer', None))
        self.add_controller(motion)

        scroll = Gtk.EventControllerScroll(flags=Gtk.EventControllerScrollFlags.BOTH_AXES)
        scroll.connect('scroll-begin', self._on_scroll_begin)
        scroll.connect('scroll', self._on_scroll)
        scroll.connect('scroll-end', self._on_scroll_end)
        self.add_controller(scroll)

        zoom = Gtk.GestureZoom()
        zoom.connect('begin', self._on_pinch_begin)
        zoom.connect('scale-changed', self._on_pinch_scale)
        self.add_controller(zoom)

        drag = Gtk.GestureDrag(button=Gdk.BUTTON_PRIMARY)
        drag.connect('drag-begin', self._on_drag_begin)
        drag.connect('drag-update', self._on_drag_update)
        drag.connect('drag-end', lambda *_: self._update_cursor())
        self.add_controller(drag)

        swipe = Gtk.GestureSwipe(touch_only=True)
        swipe.connect('swipe', self._on_touch_swipe)
        self.add_controller(swipe)

        click = Gtk.GestureClick(button=0)
        click.connect('pressed', self._on_click)
        self.add_controller(click)

    def _on_motion(self, _controller, x, y):
        self._pointer = (x, y)

    def _on_scroll_begin(self, _controller):
        self._swipe_dx = 0.0
        self._swipe_done = False

    def _on_scroll(self, controller, dx, dy):
        if self._texture is None:
            return False
        wheel = controller.get_unit() == Gdk.ScrollUnit.WHEEL
        state = controller.get_current_event_state()
        if state & Gdk.ModifierType.CONTROL_MASK:
            if dy:
                factor = self.ZOOM_STEP ** -dy if wheel else math.exp(-dy / 100)
                self.zoom_by(factor, self._pointer)
            return True
        if self._can_pan():
            step = self.WHEEL_PAN_PX if wheel else 1.0
            if state & Gdk.ModifierType.SHIFT_MASK and not dx:
                dx, dy = dy, 0.0
            self.pan_by(-dx * step, -dy * step)
            return True
        if dx and abs(dx) >= abs(dy):
            if wheel:  # roda inclinada ou rato com eixo horizontal
                self.emit('navigate', 1 if dx > 0 else -1)
            elif not self._swipe_done:  # deslize de dois dedos no touchpad
                self._swipe_dx += dx
                if abs(self._swipe_dx) >= self.SWIPE_THRESHOLD_PX:
                    self._swipe_done = True
                    self.emit('navigate', 1 if self._swipe_dx > 0 else -1)
            return True
        return False

    def _on_scroll_end(self, _controller):
        self._swipe_dx = 0.0
        self._swipe_done = False

    def _on_pinch_begin(self, gesture, _sequence):
        self._pinch_start_scale = self._scale
        ok, cx, cy = gesture.get_bounding_box_center()
        if not ok:
            cx, cy = self.get_width() / 2, self.get_height() / 2
        self._pinch_anchor = self.widget_to_image(cx, cy)

    def _on_pinch_scale(self, gesture, delta):
        if self._texture is None:
            return
        ok, cx, cy = gesture.get_bounding_box_center()
        if not ok:
            return
        target = self._pinch_start_scale * delta
        if target <= self.fit_scale() * 1.0001:
            if not self._fit:
                self.reset_zoom()
            return
        ix, iy = self._pinch_anchor
        self._scale = min(target, self.MAX_SCALE)
        # O ponto da imagem que estava entre os dedos segue os dedos (pinça + arrasto).
        self._offset_x = cx - ix * self._scale
        self._offset_y = cy - iy * self._scale
        self._fit = False
        self._clamp()
        self._changed()

    def _on_drag_begin(self, gesture, x, y):
        if not self._can_pan() or self._on_text(x, y):
            gesture.set_state(Gtk.EventSequenceState.DENIED)
            return
        self._drag_start = (self._offset_x, self._offset_y)
        self.set_cursor_from_name('grabbing')

    def _on_drag_update(self, _gesture, dx, dy):
        sx, sy = self._drag_start
        self._offset_x = sx + dx
        self._offset_y = sy + dy
        self._clamp()
        self.set_cursor_from_name('grabbing')
        self._changed()

    def _on_touch_swipe(self, _gesture, vx, vy):
        if self._can_pan() or abs(vx) < self.SWIPE_VELOCITY or abs(vx) < abs(vy):
            return
        # Dedo para a esquerda (vx < 0) mostra a imagem seguinte.
        self.emit('navigate', 1 if vx < 0 else -1)

    def _on_click(self, gesture, n_press, x, y):
        button = gesture.get_current_button()
        if button == 8:  # botão "anterior" do rato
            self.emit('navigate', -1)
        elif button == 9:  # botão "seguinte" do rato
            self.emit('navigate', 1)
        elif button == Gdk.BUTTON_PRIMARY and n_press == 2 and not self._on_text(x, y):
            if self._fit:
                self.zoom_original((x, y))
            else:
                self.reset_zoom()

    # --- Gtk.Widget --------------------------------------------------------

    def do_size_allocate(self, width: int, height: int, baseline: int) -> None:
        # Popovers ancorados ao canvas (menu de contexto) têm de ser apresentados aqui.
        child = self.get_first_child()
        while child is not None:
            if isinstance(child, Gtk.Popover):
                child.present()
            child = child.get_next_sibling()
        if self._fit:
            self._apply_fit(width, height)
        else:
            self._clamp()
        self.emit('transform-changed')

    def do_dispose(self) -> None:
        child = self.get_first_child()
        while child is not None:
            nxt = child.get_next_sibling()
            child.unparent()
            child = nxt
        super().do_dispose()

    def do_snapshot(self, snapshot: Gtk.Snapshot) -> None:
        if self._texture is None:
            return
        s = self._scale
        raw_w = self._texture.get_width() * s
        raw_h = self._texture.get_height() * s
        snapshot.save()
        snapshot.translate(Graphene.Point().init(self._offset_x, self._offset_y))
        for op, *args in orientation_ops(self._orientation, raw_w, raw_h):
            if op == 'translate':
                snapshot.translate(Graphene.Point().init(*args))
            elif op == 'rotate':
                snapshot.rotate(args[0])
            else:
                snapshot.scale(*args)
        # Trilinear (mipmaps) ao reduzir; ao ampliar muito, pixels nítidos.
        if s < 1.0:
            filter_ = Gsk.ScalingFilter.TRILINEAR
        elif s >= 4.0:
            filter_ = Gsk.ScalingFilter.NEAREST
        else:
            filter_ = Gsk.ScalingFilter.LINEAR
        snapshot.append_scaled_texture(self._texture, filter_, Graphene.Rect().init(0, 0, raw_w, raw_h))
        snapshot.restore()
