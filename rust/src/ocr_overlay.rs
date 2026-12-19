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

const VEIL_COLOR: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 0.45);
const MASK_COLOR: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 1.0);
const BOX_PADDING_PX: f64 = 2.0;
const FILL_ALPHA: f32 = 0.12;
const STROKE_ALPHA: f32 = 0.85;
const STROKE_WIDTH: f32 = 1.5;
const SELECTION_ALPHA: f32 = 0.45;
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

    fn widget_quad(canvas: &OpticCanvas, quad: &Quad, padding: f64) -> [(f32, f32); 4] {
        let points = quad.map(|(x, y)| canvas.image_to_widget(x as f64, y as f64));
        let cx = points.iter().map(|p| p.0).sum::<f64>() / 4.0;
        let cy = points.iter().map(|p| p.1).sum::<f64>() / 4.0;
        points.map(|(x, y)| {
            let (dx, dy) = (x - cx, y - cy);
            let length = dx.hypot(dy).max(1e-9);
            let pad = padding * std::f64::consts::SQRT_2;
            ((x + dx / length * pad) as f32, (y + dy / length * pad) as f32)
        })
    }

    fn path(canvas: &OpticCanvas, quads: &[Quad]) -> gsk::Path {
        let builder = gsk::PathBuilder::new();
        for quad in quads {
            // Desenha o polígono, não o retângulo, por causa do texto inclinado.
            let [first, rest @ ..] = Self::widget_quad(canvas, quad, BOX_PADDING_PX);
            builder.move_to(first.0, first.1);
            for (x, y) in rest {
                builder.line_to(x, y);
            }
            builder.close();
        }
        builder.to_path()
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let Some(canvas) = self.canvas() else { return };
        if canvas.texture().is_none() {
            return;
        }
        let (w, h) = canvas.image_size();
        let (x0, y0) = canvas.image_to_widget(0.0, 0.0);
        let (x1, y1) = canvas.image_to_widget(w as f64, h as f64);
        let image_rect = graphene::Rect::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32);
        let layout = self.imp().layout.borrow();
        let quads: Vec<Quad> = layout.boxes.iter().map(|b| b.quad).collect();
        let path = (!quads.is_empty()).then(|| Self::path(&canvas, &quads));

        // Véu sobre a imagem, recortado onde há palavras (máscara invertida).
        snapshot.push_mask(gsk::MaskMode::InvertedAlpha);
        if let Some(path) = &path {
            snapshot.append_fill(path, gsk::FillRule::Winding, &MASK_COLOR);
        }
        snapshot.pop();
        snapshot.append_color(&VEIL_COLOR, &image_rect);
        snapshot.pop();

        let Some(path) = path else { return };
        let accent = adw::StyleManager::default().accent_color_rgba();
        let with_alpha = |a: f32| gdk::RGBA::new(accent.red(), accent.green(), accent.blue(), a);
        snapshot.append_fill(&path, gsk::FillRule::Winding, &with_alpha(FILL_ALPHA));
        snapshot.append_stroke(&path, &gsk::Stroke::new(STROKE_WIDTH), &with_alpha(STROKE_ALPHA));

        if let Some(sel) = self.selection() {
            let highlight = Self::path(&canvas, &layout.highlight_quads(sel));
            snapshot.append_fill(&highlight, gsk::FillRule::Winding, &with_alpha(SELECTION_ALPHA));
        }
    }
}
