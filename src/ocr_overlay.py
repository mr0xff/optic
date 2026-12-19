"""OcrOverlay: desenha as caixas de texto por cima do canvas (Fases 2–3).

Converte coordenadas só através de OpticCanvas.image_to_widget() (regra 3):
as caixas acompanham o zoom, o arrasto e o redimensionamento porque são
transformadas de novo em cada frame.

Aspeto (inspirado no Fotos do Windows): a imagem fica escurecida fora das
palavras e cada palavra tem um contorno na cor de acento do sistema.
"""

import math
from collections.abc import Sequence
from typing import TYPE_CHECKING

from gi.repository import Adw, Gdk, Graphene, Gsk, Gtk

from .canvas import OpticCanvas

if TYPE_CHECKING:  # regra 5: o pacote ocr não é importado no arranque
    from .ocr.engine import TextBox


def rgba(red: float, green: float, blue: float, alpha: float) -> Gdk.RGBA:
    """Gdk.RGBA(red=…) ignora os argumentos no PyGObject atual: preencher campo a campo."""
    color = Gdk.RGBA()
    color.red, color.green, color.blue, color.alpha = red, green, blue, alpha
    return color


VEIL_COLOR = rgba(0.0, 0.0, 0.0, 0.45)
MASK_COLOR = rgba(0.0, 0.0, 0.0, 1.0)
BOX_PADDING_PX = 2.0
FILL_ALPHA = 0.12
STROKE_ALPHA = 0.85
STROKE_WIDTH = 1.5


class OcrOverlay(Gtk.Widget):
    __gtype_name__ = 'OpticOcrOverlay'

    def __init__(self, **kwargs):
        super().__init__(**kwargs)
        self._canvas: OpticCanvas | None = None
        self._boxes: Sequence['TextBox'] = ()
        # TODO(Fase 3): passar a receber eventos para seleção (cursor 'text',
        # clique/arrasto, duplo/triplo clique, Ctrl+A/Ctrl+C, menu de contexto).
        self.set_can_target(False)
        style = Adw.StyleManager.get_default()
        style.connect('notify::accent-color-rgba', lambda *_: self.queue_draw())

    def attach(self, canvas: OpticCanvas) -> None:
        self._canvas = canvas
        canvas.connect('transform-changed', lambda *_: self.queue_draw())

    def set_boxes(self, boxes: Sequence['TextBox']) -> None:
        self._boxes = boxes
        self.queue_draw()

    def get_boxes(self) -> Sequence['TextBox']:
        return self._boxes

    # --- desenho -------------------------------------------------------------

    def _widget_quad(self, box: 'TextBox') -> list[tuple[float, float]]:
        """Cantos da caixa no ecrã, afastados do centro `BOX_PADDING_PX`."""
        to_widget = self._canvas.image_to_widget
        points = [to_widget(x, y) for x, y in box.quad]
        cx = sum(p[0] for p in points) / len(points)
        cy = sum(p[1] for p in points) / len(points)
        padded = []
        for x, y in points:
            dx, dy = x - cx, y - cy
            length = math.hypot(dx, dy) or 1.0
            pad = BOX_PADDING_PX * math.sqrt(2)
            padded.append((x + dx / length * pad, y + dy / length * pad))
        return padded

    def _boxes_path(self) -> Gsk.Path:
        builder = Gsk.PathBuilder.new()
        for box in self._boxes:
            # Desenha o polígono, não o retângulo, por causa do texto inclinado.
            first, *rest = self._widget_quad(box)
            builder.move_to(*first)
            for point in rest:
                builder.line_to(*point)
            builder.close()
        return builder.to_path()

    def do_snapshot(self, snapshot: Gtk.Snapshot) -> None:
        canvas = self._canvas
        if canvas is None or canvas.get_texture() is None:
            return
        width, height = canvas.image_size
        x0, y0 = canvas.image_to_widget(0, 0)
        x1, y1 = canvas.image_to_widget(width, height)
        image_rect = Graphene.Rect().init(x0, y0, x1 - x0, y1 - y0)
        path = self._boxes_path() if self._boxes else None

        # Véu sobre a imagem, recortado onde há palavras (máscara invertida).
        snapshot.push_mask(Gsk.MaskMode.INVERTED_ALPHA)
        if path is not None:
            snapshot.append_fill(path, Gsk.FillRule.WINDING, MASK_COLOR)
        snapshot.pop()
        snapshot.append_color(VEIL_COLOR, image_rect)
        snapshot.pop()

        if path is None:
            return
        accent = Adw.StyleManager.get_default().get_accent_color_rgba()
        fill = accent.copy()
        fill.alpha = FILL_ALPHA
        stroke = accent.copy()
        stroke.alpha = STROKE_ALPHA
        snapshot.append_fill(path, Gsk.FillRule.WINDING, fill)
        snapshot.append_stroke(path, Gsk.Stroke.new(STROKE_WIDTH), stroke)
