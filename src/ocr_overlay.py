"""OcrOverlay: desenha as caixas de texto por cima do canvas (Fases 2–3).

Converte coordenadas só através de OpticCanvas.image_to_widget() (regra 3).
"""

from collections.abc import Sequence

from gi.repository import Gdk, Gsk, Gtk

from .canvas import OpticCanvas
from .ocr.engine import TextBox  # só a dataclass; nenhum motor é importado aqui

BOX_COLOR = Gdk.RGBA(red=0.21, green=0.52, blue=0.89, alpha=0.25)


class OcrOverlay(Gtk.Widget):
    __gtype_name__ = 'OpticOcrOverlay'

    def __init__(self, **kwargs):
        super().__init__(**kwargs)
        self._canvas: OpticCanvas | None = None
        self._boxes: Sequence[TextBox] = ()
        # TODO(Fase 3): passar a receber eventos para seleção (cursor 'text',
        # clique/arrasto, duplo/triplo clique, Ctrl+A/Ctrl+C, menu de contexto).
        self.set_can_target(False)

    def attach(self, canvas: OpticCanvas) -> None:
        self._canvas = canvas
        canvas.connect('transform-changed', lambda *_: self.queue_draw())

    def set_boxes(self, boxes: Sequence[TextBox]) -> None:
        self._boxes = boxes
        self.queue_draw()

    def do_snapshot(self, snapshot: Gtk.Snapshot) -> None:
        if self._canvas is None or not self._boxes:
            return
        to_widget = self._canvas.image_to_widget
        builder = Gsk.PathBuilder.new()
        for box in self._boxes:
            # Desenha o polígono, não o retângulo, por causa do texto inclinado.
            first, *rest = box.quad
            builder.move_to(*to_widget(*first))
            for point in rest:
                builder.line_to(*to_widget(*point))
            builder.close()
        snapshot.append_fill(builder.to_path(), Gsk.FillRule.WINDING, BOX_COLOR)
