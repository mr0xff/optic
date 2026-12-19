"""OcrOverlay: caixas de texto por cima do canvas, seleção e cópia (Fases 2–3).

Converte coordenadas só através de OpticCanvas.image_to_widget() e
widget_to_image() (regra 3): caixas e seleção acompanham o zoom, o arrasto
e o redimensionamento porque são transformadas de novo em cada frame.

Aspeto (inspirado no Fotos do Windows): a imagem fica escurecida fora das
palavras, cada palavra tem um contorno na cor de acento do sistema e o texto
selecionado é pintado com essa cor.

O overlay não recebe eventos (can-target = false, para o zoom e o arrasto
continuarem a chegar ao canvas): os controladores de seleção são instalados
no próprio canvas, que lhes cede o arrasto e o duplo clique sobre texto.
A lógica de seleção vive em selection.py, sem GTK.
"""

import math
from collections.abc import Sequence
from typing import TYPE_CHECKING

from gi.repository import Adw, Gdk, Gio, GObject, Graphene, Gsk, Gtk

from .canvas import OpticCanvas
from .selection import Selection, TextLayout

if TYPE_CHECKING:  # regra 5: o pacote ocr não é importado no arranque
    from .ocr.engine import TextBox


def rgba(red: float, green: float, blue: float, alpha: float) -> Gdk.RGBA:
    """Gdk.RGBA(red=…) ignora os argumentos no PyGObject atual: preencher campo a campo."""
    color = Gdk.RGBA()
    color.red, color.green, color.blue, color.alpha = red, green, blue, alpha
    return color


VEIL_COLOR = rgba(0.0, 0.0, 0.0, 0.55)
MASK_COLOR = rgba(0.0, 0.0, 0.0, 1.0)
EDGE_COLOR = rgba(1.0, 1.0, 1.0, 0.35)
SELECTION_ALPHA = 0.40
CORNER_WEIGHT = math.sqrt(0.5)  # cónica com este peso = arco de circunferência a 90°


def _clamp(value: float, low: float, high: float) -> float:
    return max(low, min(high, value))


def _unit(dx: float, dy: float, fallback: tuple[float, float]) -> tuple[float, float]:
    length = math.hypot(dx, dy)
    return (dx / length, dy / length) if length > 1e-6 else fallback


def add_rounded_quad(builder: Gsk.PathBuilder, quad, pad_x: float, pad_top: float,
                     pad_bottom: float, r_top: float, r_bottom: float) -> None:
    """Acrescenta ao caminho o quadrilátero (no ecrã) alargado `pad_x` ao longo da
    linha e `pad_top`/`pad_bottom` na perpendicular, com cantos arredondados."""
    (x0, y0), (x1, y1), (x2, y2), (x3, y3) = quad
    ux, uy = _unit(x1 - x0, y1 - y0, (1.0, 0.0))
    vx, vy = _unit(x3 - x0, y3 - y0, (-uy, ux))
    corners = [
        (x0 - ux * pad_x - vx * pad_top, y0 - uy * pad_x - vy * pad_top),
        (x1 + ux * pad_x - vx * pad_top, y1 + uy * pad_x - vy * pad_top),
        (x2 + ux * pad_x + vx * pad_bottom, y2 + uy * pad_x + vy * pad_bottom),
        (x3 - ux * pad_x + vx * pad_bottom, y3 - uy * pad_x + vy * pad_bottom),
    ]
    radii = (r_top, r_top, r_bottom, r_bottom)
    points = []  # (entrada no canto, canto, saída do canto)
    for i, (cx, cy) in enumerate(corners):
        px, py = corners[i - 1]
        nx, ny = corners[(i + 1) % 4]
        r = min(radii[i], math.hypot(px - cx, py - cy) / 2, math.hypot(nx - cx, ny - cy) / 2)
        ax, ay = _unit(px - cx, py - cy, (0.0, 0.0))
        bx, by = _unit(nx - cx, ny - cy, (0.0, 0.0))
        points.append(((cx + ax * r, cy + ay * r), (cx, cy), (cx + bx * r, cy + by * r)))
    builder.move_to(*points[0][2])
    for entry, corner, exit_ in points[1:] + points[:1]:
        builder.line_to(*entry)
        builder.conic_to(*corner, *exit_, CORNER_WEIGHT)
    builder.close()


def quad_height(quad) -> float:
    (x0, y0), (x1, y1), (x2, y2), (x3, y3) = quad
    return (math.hypot(x3 - x0, y3 - y0) + math.hypot(x2 - x1, y2 - y1)) / 2
HIT_SLOP_PX = 4.0           # tolerância, em pixels do ecrã, para acertar numa palavra
DRAG_THRESHOLD_PX = 3.0     # movimento mínimo para um clique passar a arrasto


class OcrOverlay(Gtk.Widget):
    __gtype_name__ = 'OpticOcrOverlay'

    __gsignals__ = {
        'selection-changed': (GObject.SignalFlags.RUN_FIRST, None, ()),
    }

    def __init__(self, **kwargs):
        super().__init__(**kwargs)
        self._canvas: OpticCanvas | None = None
        self._layout = TextLayout(())
        self._selection: Selection | None = None
        self._press_anchor: int | None = None
        self._dragging = False
        self._menu: Gtk.PopoverMenu | None = None
        self.set_can_target(False)
        style = Adw.StyleManager.get_default()
        style.connect('notify::accent-color-rgba', lambda *_: self.queue_draw())
        self.connect('notify::visible', self._on_visible_changed)

    def attach(self, canvas: OpticCanvas) -> None:
        self._canvas = canvas
        canvas.connect('transform-changed', lambda *_: self.queue_draw())
        canvas.set_text_hit_test(self._hit_test)
        self._setup_controllers(canvas)

    # --- caixas e seleção ----------------------------------------------------

    def set_boxes(self, boxes: Sequence['TextBox']) -> None:
        self._layout = TextLayout(boxes)
        self._selection = None
        self._press_anchor = None
        self.queue_draw()
        self.emit('selection-changed')

    def get_boxes(self) -> Sequence['TextBox']:
        return self._layout.boxes

    @property
    def active(self) -> bool:
        return self.get_visible() and len(self._layout) > 0

    @property
    def selection(self) -> Selection | None:
        return self._selection

    def has_selection(self) -> bool:
        return self._selection is not None

    def set_selection(self, selection: Selection | None) -> None:
        if selection != self._selection:
            self._selection = selection
            self.queue_draw()
            self.emit('selection-changed')

    def select_all(self) -> None:
        self.set_selection(self._layout.all_selection())

    def clear_selection(self) -> None:
        self.set_selection(None)

    def selected_text(self) -> str:
        return self._layout.text(self._selection) if self._selection else ''

    def all_text(self) -> str:
        return self._layout.text()

    def _on_visible_changed(self, *_):
        if not self.get_visible():
            self.clear_selection()
            if self._canvas is not None:
                self._canvas.set_cursor_override(None)

    # --- coordenadas -----------------------------------------------------------

    def _image_point(self, x: float, y: float) -> tuple[float, float]:
        return self._canvas.widget_to_image(x, y)

    def _word_at(self, x: float, y: float) -> int | None:
        if not self.active:
            return None
        ix, iy = self._image_point(x, y)
        return self._layout.word_at(ix, iy, slop=HIT_SLOP_PX / self._canvas.scale)

    def _hit_test(self, x: float, y: float) -> bool:
        return self._word_at(x, y) is not None

    # --- interação (controladores instalados no canvas) -----------------------

    def _setup_controllers(self, canvas: OpticCanvas) -> None:
        motion = Gtk.EventControllerMotion()
        motion.connect('motion', self._on_motion)
        motion.connect('leave', lambda *_: canvas.set_cursor_override(None))
        canvas.add_controller(motion)

        click = Gtk.GestureClick(button=Gdk.BUTTON_PRIMARY)
        click.connect('pressed', self._on_pressed)
        canvas.add_controller(click)

        drag = Gtk.GestureDrag(button=Gdk.BUTTON_PRIMARY)
        drag.connect('drag-begin', self._on_drag_begin)
        drag.connect('drag-update', self._on_drag_update)
        drag.connect('drag-end', self._on_drag_end)
        canvas.add_controller(drag)

        context = Gtk.GestureClick(button=Gdk.BUTTON_SECONDARY)
        context.connect('pressed', self._on_context_click)
        canvas.add_controller(context)

        long_press = Gtk.GestureLongPress(touch_only=True)
        long_press.connect('pressed', lambda _g, x, y: self._show_menu(x, y))
        canvas.add_controller(long_press)

    def _on_motion(self, _controller, x, y):
        if self._dragging:
            return
        self._canvas.set_cursor_override('text' if self._hit_test(x, y) else None)

    def _on_pressed(self, gesture, n_press, x, y):
        if not self.active:
            return
        index = self._word_at(x, y)
        state = gesture.get_current_event_state()
        if index is None:
            self._press_anchor = None
            if n_press == 1:
                self.clear_selection()
            return
        if n_press == 1:
            if state & Gdk.ModifierType.SHIFT_MASK and self._selection is not None:
                # Shift+clique estende a seleção a partir da âncora atual.
                self._press_anchor = self._selection.anchor
                self.set_selection(Selection(self._press_anchor, index))
            else:
                # Como num editor: o clique só coloca a âncora; selecionar é arrastar.
                self._press_anchor = index
                self.clear_selection()
        elif n_press == 2:
            self._press_anchor = index
            self.set_selection(self._layout.word_selection(index))
        else:
            sel = self._layout.line_selection(index)
            self._press_anchor = sel.anchor
            self.set_selection(sel)

    def _on_drag_begin(self, gesture, x, y):
        if not self.active or self._word_at(x, y) is None:
            gesture.set_state(Gtk.EventSequenceState.DENIED)
            return
        self._dragging = False

    def _on_drag_update(self, gesture, dx, dy):
        if self._press_anchor is None:
            return
        if not self._dragging and math.hypot(dx, dy) < DRAG_THRESHOLD_PX:
            return
        self._dragging = True
        ok, sx, sy = gesture.get_start_point()
        if not ok:
            return
        ix, iy = self._image_point(sx + dx, sy + dy)
        focus = self._layout.nearest_word(ix, iy)
        if focus is not None:
            self.set_selection(Selection(self._press_anchor, focus))

    def _on_drag_end(self, _gesture, _dx, _dy):
        self._dragging = False

    def _on_context_click(self, gesture, _n_press, x, y):
        if not self.active:
            return
        gesture.set_state(Gtk.EventSequenceState.CLAIMED)
        index = self._word_at(x, y)
        if index is not None and (self._selection is None or index not in self._selection):
            # Botão direito numa palavra fora da seleção: selecioná-la primeiro.
            self.set_selection(self._layout.word_selection(index))
        self._show_menu(x, y)

    def _show_menu(self, x: float, y: float) -> None:
        if not self.active:
            return
        if self._menu is None:
            menu = Gio.Menu()
            menu.append('_Copiar', 'win.copy')
            menu.append('Copiar _tudo', 'win.copy-all')
            menu.append('_Selecionar tudo', 'win.select-all')
            self._menu = Gtk.PopoverMenu.new_from_model(menu)
            self._menu.set_has_arrow(False)
            self._menu.set_halign(Gtk.Align.START)
            self._menu.set_parent(self._canvas)
        rect = Gdk.Rectangle()
        rect.x, rect.y, rect.width, rect.height = int(x), int(y), 1, 1
        self._menu.set_pointing_to(rect)
        self._menu.popup()

    # --- desenho -------------------------------------------------------------

    def _lines_path(self) -> Gsk.Path:
        """Pílulas por linha. As linhas do mesmo parágrafo prolongam-se até ao meio do
        intervalo e mais `r` (o raio dos cantos nesse lado): sobrepõem-se o suficiente
        para formar um só bloco, sem entalhes, com degraus arredondados."""
        to_widget = self._canvas.image_to_widget
        scale = self._canvas.scale
        builder = Gsk.PathBuilder.new()
        for quad, above, below in self._layout.line_bands():
            points = [to_widget(x, y) for x, y in quad]
            h = quad_height(points)
            pad_y = _clamp(0.25 * h, 2.0, 12.0)
            pad_x = _clamp(0.45 * h, 3.0, 16.0)
            radius = 0.3 * (h + 2 * pad_y)
            joint = _clamp(0.2 * h, 2.0, 14.0)
            pad_top, r_top = (pad_y, radius) if above is None else (above * scale / 2 + joint, joint)
            pad_bottom, r_bottom = (pad_y, radius) if below is None else (below * scale / 2 + joint, joint)
            add_rounded_quad(builder, points, pad_x, pad_top, pad_bottom, r_top, r_bottom)
        return builder.to_path()

    def _selection_path(self, quads) -> Gsk.Path:
        """Faixa da seleção, mais justa ao texto do que as pílulas."""
        to_widget = self._canvas.image_to_widget
        builder = Gsk.PathBuilder.new()
        for quad in quads:
            points = [to_widget(x, y) for x, y in quad]
            h = quad_height(points)
            pad_y = _clamp(0.08 * h, 1.0, 4.0)
            radius = 0.2 * (h + 2 * pad_y)
            add_rounded_quad(builder, points, _clamp(0.12 * h, 1.0, 5.0), pad_y, pad_y, radius, radius)
        return builder.to_path()

    def do_snapshot(self, snapshot: Gtk.Snapshot) -> None:
        canvas = self._canvas
        if canvas is None or canvas.get_texture() is None:
            return
        width, height = canvas.image_size
        x0, y0 = canvas.image_to_widget(0, 0)
        x1, y1 = canvas.image_to_widget(width, height)
        image_rect = Graphene.Rect().init(x0, y0, x1 - x0, y1 - y0)
        layout = self._layout
        # Pílulas por linha; as de linhas vizinhas fundem-se num bloco por parágrafo.
        path = self._lines_path() if layout.boxes else None

        # Véu sobre a imagem, recortado onde há texto (máscara invertida): o texto
        # fica com o aspeto original e o resto escurece, como no Fotos do Windows.
        snapshot.push_mask(Gsk.MaskMode.INVERTED_ALPHA)
        if path is not None:
            snapshot.append_fill(path, Gsk.FillRule.WINDING, MASK_COLOR)
        snapshot.pop()
        snapshot.append_color(VEIL_COLOR, image_rect)
        snapshot.pop()

        if path is None:
            return
        # Contorno exterior subtil: desenhado só fora das pílulas, para não tocar no texto.
        snapshot.push_mask(Gsk.MaskMode.INVERTED_ALPHA)
        snapshot.append_fill(path, Gsk.FillRule.WINDING, MASK_COLOR)
        snapshot.pop()
        snapshot.append_stroke(path, Gsk.Stroke.new(2.0), EDGE_COLOR)
        snapshot.pop()

        if self._selection is not None:
            selected = Adw.StyleManager.get_default().get_accent_color_rgba().copy()
            selected.alpha = SELECTION_ALPHA
            quads = layout.highlight_quads(self._selection)
            snapshot.append_fill(self._selection_path(quads), Gsk.FillRule.WINDING, selected)
