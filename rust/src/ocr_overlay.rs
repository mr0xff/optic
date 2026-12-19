//! Porta de src/ocr_overlay.py: caixas de texto, seleção e cópia (Fases 2–3).
//!
//! Converte coordenadas só através do canvas (regra 3). O overlay não recebe
//! eventos: os controladores de seleção vivem no canvas, que lhes cede o
//! arrasto e o duplo clique sobre texto. A lógica está em `selection.rs`.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, OnceLock};

use adw::prelude::*;
use gtk::glib::subclass::Signal;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib, graphene, gsk};

use crate::canvas::OpticCanvas;
use crate::ocr::TextBox;
use crate::selection::{Quad, Selection, TextLayout};

const VEIL_COLOR: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 0.55);
const MASK_COLOR: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 1.0);
const EDGE_COLOR: gdk::RGBA = gdk::RGBA::new(1.0, 1.0, 1.0, 0.35);
const SELECTION_ALPHA: f32 = 0.40;
/// Cónica com este peso = arco de circunferência a 90°.
const CORNER_WEIGHT: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// Tolerância, em pixels do ecrã, para acertar numa palavra.
const HIT_SLOP_PX: f64 = 4.0;
/// Movimento mínimo para um clique passar a arrasto.
const DRAG_THRESHOLD_PX: f64 = 3.0;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct OcrOverlay {
        pub canvas: glib::WeakRef<OpticCanvas>,
        pub layout: RefCell<TextLayout>,
        pub selection: Cell<Option<Selection>>,
        pub press_anchor: Cell<Option<usize>>,
        pub dragging: Cell<bool>,
        pub menu: RefCell<Option<gtk::PopoverMenu>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for OcrOverlay {
        const NAME: &'static str = "OpticOcrOverlay";
        type Type = super::OcrOverlay;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for OcrOverlay {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![Signal::builder("selection-changed").build()])
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_can_target(false);
            adw::StyleManager::default().connect_accent_color_rgba_notify(glib::clone!(
                #[weak] obj,
                move |_| obj.queue_draw()
            ));
            obj.connect_visible_notify(|obj| {
                if !obj.is_visible() {
                    obj.clear_selection();
                    if let Some(canvas) = obj.imp().canvas.upgrade() {
                        canvas.set_cursor_override(None);
                    }
                }
            });
        }

        fn dispose(&self) {
            if let Some(menu) = self.menu.take() {
                menu.unparent();
            }
        }
    }

    impl WidgetImpl for OcrOverlay {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw(snapshot);
        }
    }
}

glib::wrapper! {
    pub struct OcrOverlay(ObjectSubclass<imp::OcrOverlay>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for OcrOverlay {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl OcrOverlay {
    pub fn attach(&self, canvas: &OpticCanvas) {
        self.imp().canvas.set(Some(canvas));
        canvas.connect_transform_changed(glib::clone!(#[weak(rename_to = obj)] self, move |_| obj.queue_draw()));
        let weak = self.downgrade();
        canvas.set_text_hit_test(Some(Box::new(move |x, y| weak.upgrade().is_some_and(|o| o.word_at(x, y).is_some()))));
        self.setup_controllers(canvas);
    }

    fn canvas(&self) -> Option<OpticCanvas> {
        self.imp().canvas.upgrade()
    }

    // --- caixas e seleção ----------------------------------------------------

    pub fn set_boxes(&self, boxes: &Arc<Vec<TextBox>>) {
        let imp = self.imp();
        imp.layout.replace(TextLayout::new(boxes.as_ref().clone()));
        imp.selection.set(None);
        imp.press_anchor.set(None);
        self.queue_draw();
        self.emit_selection_changed();
    }

    pub fn n_boxes(&self) -> usize {
        self.imp().layout.borrow().len()
    }

    pub fn is_active(&self) -> bool {
        self.is_visible() && self.n_boxes() > 0
    }

    pub fn selection(&self) -> Option<Selection> {
        self.imp().selection.get()
    }

    pub fn has_selection(&self) -> bool {
        self.selection().is_some()
    }

    pub fn set_selection(&self, selection: Option<Selection>) {
        if selection != self.selection() {
            self.imp().selection.set(selection);
            self.queue_draw();
            self.emit_selection_changed();
        }
    }

    pub fn select_all(&self) {
        let all = self.imp().layout.borrow().all_selection();
        self.set_selection(all);
    }

    pub fn clear_selection(&self) {
        self.set_selection(None);
    }

    pub fn selected_text(&self) -> String {
        match self.selection() {
            Some(sel) => self.imp().layout.borrow().text(Some(sel)),
            None => String::new(),
        }
    }

    pub fn all_text(&self) -> String {
        self.imp().layout.borrow().text(None)
    }

    fn emit_selection_changed(&self) {
        self.emit_by_name::<()>("selection-changed", &[]);
    }

    pub fn connect_selection_changed<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("selection-changed", false, move |values| {
            f(&values[0].get::<Self>().unwrap());
            None
        })
    }

    // --- coordenadas -----------------------------------------------------------

    fn image_point(&self, x: f64, y: f64) -> (f32, f32) {
        let (ix, iy) = self.canvas().map(|c| c.widget_to_image(x, y)).unwrap_or((x, y));
        (ix as f32, iy as f32)
    }

    fn word_at(&self, x: f64, y: f64) -> Option<usize> {
        if !self.is_active() {
            return None;
        }
        let canvas = self.canvas()?;
        let (ix, iy) = self.image_point(x, y);
        self.imp().layout.borrow().word_at(ix, iy, (HIT_SLOP_PX / canvas.scale()) as f32)
    }

    // --- interação (controladores instalados no canvas) -----------------------

    fn setup_controllers(&self, canvas: &OpticCanvas) {
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(#[weak(rename_to = obj)] self, move |_, x, y| {
            if obj.imp().dragging.get() {
                return;
            }
            if let Some(canvas) = obj.canvas() {
                canvas.set_cursor_override(obj.word_at(x, y).map(|_| "text"));
            }
        }));
        motion.connect_leave(glib::clone!(#[weak] canvas, move |_| canvas.set_cursor_override(None)));
        canvas.add_controller(motion);

        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        click.connect_pressed(glib::clone!(#[weak(rename_to = obj)] self, move |g, n, x, y| {
            obj.on_pressed(g.current_event_state(), n, x, y);
        }));
        canvas.add_controller(click);

        let drag = gtk::GestureDrag::new();
        drag.set_button(gdk::BUTTON_PRIMARY);
        drag.connect_drag_begin(glib::clone!(#[weak(rename_to = obj)] self, move |g, x, y| {
            if obj.word_at(x, y).is_none() {
                g.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            obj.imp().dragging.set(false);
        }));
        drag.connect_drag_update(glib::clone!(#[weak(rename_to = obj)] self, move |g, dx, dy| {
            obj.on_drag_update(g, dx, dy);
        }));
        drag.connect_drag_end(glib::clone!(#[weak(rename_to = obj)] self, move |_, _, _| {
            obj.imp().dragging.set(false);
        }));
        canvas.add_controller(drag);

        let context = gtk::GestureClick::new();
        context.set_button(gdk::BUTTON_SECONDARY);
        context.connect_pressed(glib::clone!(#[weak(rename_to = obj)] self, move |g, _, x, y| {
            if !obj.is_active() {
                return;
            }
            g.set_state(gtk::EventSequenceState::Claimed);
            if let Some(index) = obj.word_at(x, y) {
                if !obj.selection().is_some_and(|s| s.contains(index)) {
                    // Botão direito numa palavra fora da seleção: selecioná-la primeiro.
                    obj.set_selection(Some(Selection::new(index, index)));
                }
            }
            obj.show_menu(x, y);
        }));
        canvas.add_controller(context);

        let long_press = gtk::GestureLongPress::new();
        long_press.set_touch_only(true);
        long_press.connect_pressed(glib::clone!(#[weak(rename_to = obj)] self, move |_, x, y| obj.show_menu(x, y)));
        canvas.add_controller(long_press);
    }

    pub fn on_pressed(&self, state: gdk::ModifierType, n_press: i32, x: f64, y: f64) {
        if !self.is_active() {
            return;
        }
        let imp = self.imp();
        let Some(index) = self.word_at(x, y) else {
            imp.press_anchor.set(None);
            if n_press == 1 {
                self.clear_selection();
            }
            return;
        };
        match n_press {
            1 => {
                if let (true, Some(sel)) = (state.contains(gdk::ModifierType::SHIFT_MASK), self.selection()) {
                    // Shift+clique estende a seleção a partir da âncora atual.
                    imp.press_anchor.set(Some(sel.anchor));
                    self.set_selection(Some(Selection::new(sel.anchor, index)));
                } else {
                    // Como num editor: o clique só coloca a âncora; selecionar é arrastar.
                    imp.press_anchor.set(Some(index));
                    self.clear_selection();
                }
            }
            2 => {
                imp.press_anchor.set(Some(index));
                self.set_selection(Some(Selection::new(index, index)));
            }
            _ => {
                let sel = imp.layout.borrow().line_selection(index);
                imp.press_anchor.set(Some(sel.anchor));
                self.set_selection(Some(sel));
            }
        }
    }

    fn on_drag_update(&self, gesture: &gtk::GestureDrag, dx: f64, dy: f64) {
        if let Some(start) = gesture.start_point() {
            self.drag_selection(start, dx, dy);
        }
    }

    /// Arrasto a partir de `start` (coordenadas do widget): estende a seleção
    /// desde a âncora do clique até à palavra mais próxima do ponteiro.
    pub fn drag_selection(&self, start: (f64, f64), dx: f64, dy: f64) {
        let imp = self.imp();
        let Some(anchor) = imp.press_anchor.get() else { return };
        if !imp.dragging.get() && dx.hypot(dy) < DRAG_THRESHOLD_PX {
            return;
        }
        imp.dragging.set(true);
        let (sx, sy) = start;
        let (ix, iy) = self.image_point(sx + dx, sy + dy);
        let focus = imp.layout.borrow().nearest_word(ix, iy);
        if let Some(focus) = focus {
            self.set_selection(Some(Selection::new(anchor, focus)));
        }
    }

    /// Fim do arrasto (também usado por testes).
    pub fn end_drag(&self) {
        self.imp().dragging.set(false);
    }

    pub fn layout(&self) -> std::cell::Ref<'_, TextLayout> {
        self.imp().layout.borrow()
    }

    pub fn show_menu(&self, x: f64, y: f64) {
        if !self.is_active() {
            return;
        }
        let Some(canvas) = self.canvas() else { return };
        let imp = self.imp();
        if imp.menu.borrow().is_none() {
            let model = gio::Menu::new();
            model.append(Some("_Copiar"), Some("win.copy"));
            model.append(Some("Copiar _tudo"), Some("win.copy-all"));
            model.append(Some("_Selecionar tudo"), Some("win.select-all"));
            let menu = gtk::PopoverMenu::from_model(Some(&model));
            menu.set_has_arrow(false);
            menu.set_halign(gtk::Align::Start);
            menu.set_parent(&canvas);
            imp.menu.replace(Some(menu));
        }
        let menu = imp.menu.borrow().clone().unwrap();
        menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        menu.popup();
    }

    pub fn is_menu_visible(&self) -> bool {
        self.imp().menu.borrow().as_ref().is_some_and(|m| m.is_visible())
    }

    // --- desenho -------------------------------------------------------------

    fn to_widget(canvas: &OpticCanvas, quad: &Quad) -> [(f32, f32); 4] {
        quad.map(|(x, y)| {
            let (wx, wy) = canvas.image_to_widget(x as f64, y as f64);
            (wx as f32, wy as f32)
        })
    }

    /// Pílulas por linha. As linhas do mesmo parágrafo prolongam-se até ao meio do
    /// intervalo e mais `r` (o raio dos cantos nesse lado): sobrepõem-se o suficiente
    /// para formar um só bloco, sem entalhes, com degraus arredondados.
    fn lines_path(canvas: &OpticCanvas, layout: &TextLayout) -> gsk::Path {
        let scale = canvas.scale() as f32;
        let builder = gsk::PathBuilder::new();
        for (quad, above, below) in layout.line_bands() {
            let points = Self::to_widget(canvas, &quad);
            let h = quad_height(&points);
            let pad_y = (0.25 * h).clamp(2.0, 12.0);
            let pad_x = (0.45 * h).clamp(3.0, 16.0);
            let radius = 0.3 * (h + 2.0 * pad_y);
            let joint = (0.2 * h).clamp(2.0, 14.0);
            let side = |gap: Option<f32>| gap.map_or((pad_y, radius), |g| (g * scale / 2.0 + joint, joint));
            let ((pad_top, r_top), (pad_bottom, r_bottom)) = (side(above), side(below));
            add_rounded_quad(&builder, &points, pad_x, pad_top, pad_bottom, r_top, r_bottom);
        }
        builder.to_path()
    }

    /// Faixa da seleção, mais justa ao texto do que as pílulas.
    fn selection_path(canvas: &OpticCanvas, quads: &[Quad]) -> gsk::Path {
        let builder = gsk::PathBuilder::new();
        for quad in quads {
            let points = Self::to_widget(canvas, quad);
            let h = quad_height(&points);
            let pad_y = (0.08 * h).clamp(1.0, 4.0);
            let radius = 0.2 * (h + 2.0 * pad_y);
            add_rounded_quad(&builder, &points, (0.12 * h).clamp(1.0, 5.0), pad_y, pad_y, radius, radius);
        }
        builder.to_path()
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let Some(canvas) = self.canvas() else { return };
        if canvas.texture().is_none() {
            return;
        }
        // Tudo fica dentro da região visível (o recorte, na v2).
        let visible = canvas.visible_rect();
        snapshot.push_clip(&graphene::Rect::new(visible.x as f32, visible.y as f32, visible.w as f32, visible.h as f32));
        self.draw_layers(snapshot, &canvas);
        snapshot.pop();
    }

    fn draw_layers(&self, snapshot: &gtk::Snapshot, canvas: &OpticCanvas) {
        // Contorno da imagem no ecrã: um quadrilátero, rodado se houver endireitar.
        let outline = gsk::PathBuilder::new();
        let corners = canvas.image_outline();
        outline.move_to(corners[0].0 as f32, corners[0].1 as f32);
        for &(x, y) in &corners[1..] {
            outline.line_to(x as f32, y as f32);
        }
        outline.close();
        let image_path = outline.to_path();
        let canvas = canvas.clone();
        let layout = self.imp().layout.borrow();
        // Pílulas por linha; as de linhas vizinhas fundem-se num bloco por parágrafo.
        let path = (!layout.is_empty()).then(|| Self::lines_path(&canvas, &layout));

        // Véu sobre a imagem, recortado onde há texto (máscara invertida): o texto
        // fica com o aspeto original e o resto escurece, como no Fotos do Windows.
        snapshot.push_mask(gsk::MaskMode::InvertedAlpha);
        if let Some(path) = &path {
            snapshot.append_fill(path, gsk::FillRule::Winding, &MASK_COLOR);
        }
        snapshot.pop();
        snapshot.append_fill(&image_path, gsk::FillRule::Winding, &VEIL_COLOR);
        snapshot.pop();

        let Some(path) = path else { return };
        // Contorno exterior subtil: desenhado só fora das pílulas, para não tocar no texto.
        snapshot.push_mask(gsk::MaskMode::InvertedAlpha);
        snapshot.append_fill(&path, gsk::FillRule::Winding, &MASK_COLOR);
        snapshot.pop();
        snapshot.append_stroke(&path, &gsk::Stroke::new(2.0), &EDGE_COLOR);
        snapshot.pop();

        if let Some(sel) = self.selection() {
            let accent = adw::StyleManager::default().accent_color_rgba();
            let color = gdk::RGBA::new(accent.red(), accent.green(), accent.blue(), SELECTION_ALPHA);
            let highlight = Self::selection_path(&canvas, &layout.highlight_quads(sel));
            snapshot.append_fill(&highlight, gsk::FillRule::Winding, &color);
        }
    }
}

fn unit(dx: f32, dy: f32, fallback: (f32, f32)) -> (f32, f32) {
    let length = dx.hypot(dy);
    if length > 1e-6 { (dx / length, dy / length) } else { fallback }
}

fn quad_height(q: &[(f32, f32); 4]) -> f32 {
    ((q[3].0 - q[0].0).hypot(q[3].1 - q[0].1) + (q[2].0 - q[1].0).hypot(q[2].1 - q[1].1)) / 2.0
}

/// Acrescenta ao caminho o quadrilátero (no ecrã) alargado `pad_x` ao longo da
/// linha e `pad_top`/`pad_bottom` na perpendicular, com cantos arredondados.
fn add_rounded_quad(
    builder: &gsk::PathBuilder,
    q: &[(f32, f32); 4],
    pad_x: f32,
    pad_top: f32,
    pad_bottom: f32,
    r_top: f32,
    r_bottom: f32,
) {
    let (ux, uy) = unit(q[1].0 - q[0].0, q[1].1 - q[0].1, (1.0, 0.0));
    let (vx, vy) = unit(q[3].0 - q[0].0, q[3].1 - q[0].1, (-uy, ux));
    let corners = [
        (q[0].0 - ux * pad_x - vx * pad_top, q[0].1 - uy * pad_x - vy * pad_top),
        (q[1].0 + ux * pad_x - vx * pad_top, q[1].1 + uy * pad_x - vy * pad_top),
        (q[2].0 + ux * pad_x + vx * pad_bottom, q[2].1 + uy * pad_x + vy * pad_bottom),
        (q[3].0 - ux * pad_x + vx * pad_bottom, q[3].1 - uy * pad_x + vy * pad_bottom),
    ];
    let radii = [r_top, r_top, r_bottom, r_bottom];
    // (entrada no canto, canto, saída do canto)
    let points: Vec<_> = (0..4)
        .map(|i| {
            let c = corners[i];
            let p = corners[(i + 3) % 4];
            let n = corners[(i + 1) % 4];
            let r = radii[i].min((p.0 - c.0).hypot(p.1 - c.1) / 2.0).min((n.0 - c.0).hypot(n.1 - c.1) / 2.0);
            let a = unit(p.0 - c.0, p.1 - c.1, (0.0, 0.0));
            let b = unit(n.0 - c.0, n.1 - c.1, (0.0, 0.0));
            ((c.0 + a.0 * r, c.1 + a.1 * r), c, (c.0 + b.0 * r, c.1 + b.1 * r))
        })
        .collect();
    builder.move_to(points[0].2 .0, points[0].2 .1);
    for i in [1, 2, 3, 0] {
        let (entry, corner, exit) = points[i];
        builder.line_to(entry.0, entry.1);
        builder.conic_to(corner.0, corner.1, exit.0, exit.1, CORNER_WEIGHT);
    }
    builder.close();
}
