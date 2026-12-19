//! CropOverlay: véu fora do recorte, contorno, grelha de terços e pegas (v2).
//!
//! Como o `OcrOverlay`, não recebe eventos: os controladores vivem no canvas, que
//! lhe cede o arrasto sobre o recorte (`set_edit_hit_test`). Converte coordenadas
//! só através do canvas (`edit_to_widget`/`widget_to_edit`) e calcula o recorte
//! com `EditState::drag_crop` (regra 2 da v2): nunca faz geometria própria.

use std::cell::{Cell, RefCell};

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

use crate::canvas::OpticCanvas;
use crate::edit::{EditState, Handle, Rect};

const VEIL_COLOR: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 0.55);
const BORDER_COLOR: gdk::RGBA = gdk::RGBA::new(1.0, 1.0, 1.0, 0.9);
const GRID_COLOR: gdk::RGBA = gdk::RGBA::new(1.0, 1.0, 1.0, 0.5);
const HANDLE_COLOR: gdk::RGBA = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);
const SHADOW_COLOR: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 0.35);
/// Espessura e comprimento das pegas, em pixels do ecrã.
const HANDLE_WIDTH: f32 = 4.0;
const HANDLE_LENGTH: f64 = 22.0;
/// Distância, em pixels do ecrã, a que uma pega ainda é agarrada.
const GRAB_SLOP: f64 = 14.0;
/// Lado mínimo do recorte no ecrã.
pub const MIN_CROP_PX: f64 = 40.0;

/// Fase de um gesto sobre o recorte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Begin,
    Update,
    End,
}

/// Recebe cada novo `EditState` produzido por um gesto.
pub type EditCallback = Box<dyn Fn(Phase, EditState)>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct CropOverlay {
        pub canvas: glib::WeakRef<OpticCanvas>,
        pub callback: RefCell<Option<EditCallback>>,
        /// Gesto em curso: pega agarrada e estado no início.
        pub drag: Cell<Option<(Handle, EditState)>>,
        /// Grelha de terços pedida de fora (deslizador de endireitar).
        pub grid: Cell<bool>,
        /// Sem gestos (durante a exportação).
        pub locked: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CropOverlay {
        const NAME: &'static str = "OpticCropOverlay";
        type Type = super::CropOverlay;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for CropOverlay {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_can_target(false);
            obj.connect_visible_notify(|obj| {
                if !obj.is_visible() {
                    obj.imp().drag.set(None);
                    obj.imp().grid.set(false);
                    if let Some(canvas) = obj.canvas() {
                        canvas.set_cursor_override(None);
                    }
                }
            });
        }
    }

    impl WidgetImpl for CropOverlay {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw(snapshot);
        }
    }
}

glib::wrapper! {
    pub struct CropOverlay(ObjectSubclass<imp::CropOverlay>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for CropOverlay {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl CropOverlay {
    pub fn attach(&self, canvas: &OpticCanvas) {
        self.imp().canvas.set(Some(canvas));
        canvas.connect_transform_changed(glib::clone!(#[weak(rename_to = obj)] self, move |_| obj.queue_draw()));
        let weak = self.downgrade();
        canvas.set_edit_hit_test(Some(Box::new(move |x, y| weak.upgrade().is_some_and(|o| o.handle_at(x, y).is_some()))));
        self.setup_controllers(canvas);
    }

    pub fn set_callback(&self, callback: EditCallback) {
        self.imp().callback.replace(Some(callback));
    }

    fn canvas(&self) -> Option<OpticCanvas> {
        self.imp().canvas.upgrade()
    }

    fn emit(&self, phase: Phase, state: EditState) {
        if let Some(cb) = self.imp().callback.borrow().as_ref() {
            cb(phase, state);
        }
    }

    /// Mostra a grelha de terços (durante o arrasto do deslizador).
    pub fn set_grid(&self, grid: bool) {
        self.imp().grid.set(grid);
        self.queue_draw();
    }

    /// Bloqueia os gestos sobre o recorte (o desenho continua).
    pub fn set_locked(&self, locked: bool) {
        self.imp().locked.set(locked);
        if locked {
            self.end_drag();
            if let Some(canvas) = self.canvas() {
                canvas.set_cursor_override(None);
            }
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.imp().drag.get().is_some()
    }

    // --- geometria no ecrã ---------------------------------------------------

    /// Recorte em coordenadas do widget (alinhado: F → ecrã é escala + translação).
    pub fn crop_rect(&self) -> Option<Rect> {
        let canvas = self.canvas()?;
        canvas.texture()?;
        let crop = canvas.edit().crop;
        let (x0, y0) = canvas.edit_to_widget(crop.x, crop.y);
        let (x1, y1) = canvas.edit_to_widget(crop.x + crop.w, crop.y + crop.h);
        Some(Rect::new(x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs()))
    }

    /// Pega sob o ponto (widget): cantos primeiro, depois lados, depois o interior.
    pub fn handle_at(&self, x: f64, y: f64) -> Option<Handle> {
        if !self.is_visible() || self.imp().locked.get() {
            return None;
        }
        let r = self.crop_rect()?;
        let (left, right, top, bottom) = (r.x, r.x + r.w, r.y, r.y + r.h);
        let near = |a: f64, b: f64| (a - b).abs() <= GRAB_SLOP;
        let inside_x = x >= left - GRAB_SLOP && x <= right + GRAB_SLOP;
        let inside_y = y >= top - GRAB_SLOP && y <= bottom + GRAB_SLOP;
        if !inside_x || !inside_y {
            return None;
        }
        let (w, e, n, s) = (near(x, left), near(x, right), near(y, top), near(y, bottom));
        Some(match (w, e, n, s) {
            (true, _, true, _) => Handle::NW,
            (_, true, true, _) => Handle::NE,
            (true, _, _, true) => Handle::SW,
            (_, true, _, true) => Handle::SE,
            (true, _, _, _) => Handle::W,
            (_, true, _, _) => Handle::E,
            (_, _, true, _) => Handle::N,
            (_, _, _, true) => Handle::S,
            _ if x > left && x < right && y > top && y < bottom => Handle::Move,
            _ => return None,
        })
    }

    /// Pixels do ecrã por pixel de F (o zoom do canvas).
    fn screen_scale(canvas: &OpticCanvas) -> f64 {
        let (ax, _) = canvas.edit_to_widget(0.0, 0.0);
        let (bx, _) = canvas.edit_to_widget(1.0, 0.0);
        (bx - ax).abs().max(1e-9)
    }

    // --- gestos ---------------------------------------------------------------

    fn setup_controllers(&self, canvas: &OpticCanvas) {
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(#[weak(rename_to = obj)] self, move |_, x, y| {
            if !obj.is_visible() || obj.is_dragging() {
                return;
            }
            if let Some(canvas) = obj.canvas() {
                canvas.set_cursor_override(obj.handle_at(x, y).map(Handle::cursor));
            }
        }));
        canvas.add_controller(motion);

        let drag = gtk::GestureDrag::new();
        drag.set_button(gdk::BUTTON_PRIMARY);
        drag.connect_drag_begin(glib::clone!(#[weak(rename_to = obj)] self, move |g, x, y| {
            if !obj.begin_drag(x, y) {
                g.set_state(gtk::EventSequenceState::Denied);
            }
        }));
        drag.connect_drag_update(glib::clone!(#[weak(rename_to = obj)] self, move |_, dx, dy| {
            obj.drag_update(dx, dy);
        }));
        drag.connect_drag_end(glib::clone!(#[weak(rename_to = obj)] self, move |_, _, _| obj.end_drag()));
        drag.connect_cancel(glib::clone!(#[weak(rename_to = obj)] self, move |_, _| obj.end_drag()));
        canvas.add_controller(drag);
    }

    /// Começa um gesto no ponto (widget); falso se não houver pega aí.
    pub fn begin_drag(&self, x: f64, y: f64) -> bool {
        let (Some(handle), Some(canvas)) = (self.handle_at(x, y), self.canvas()) else { return false };
        let base = canvas.edit();
        self.imp().drag.set(Some((handle, base)));
        canvas.set_cursor_override(Some(handle.cursor()));
        self.emit(Phase::Begin, base);
        self.queue_draw();
        true
    }

    /// Movimento desde o início do gesto, em pixels do ecrã.
    pub fn drag_update(&self, dx: f64, dy: f64) {
        let (Some((handle, base)), Some(canvas)) = (self.imp().drag.get(), self.canvas()) else { return };
        let scale = Self::screen_scale(&canvas);
        let next = base.drag_crop(handle, base.crop, dx / scale, dy / scale, MIN_CROP_PX / scale);
        self.emit(Phase::Update, next);
    }

    pub fn end_drag(&self) {
        let Some((handle, _)) = self.imp().drag.take() else { return };
        if let Some(canvas) = self.canvas() {
            self.emit(Phase::End, canvas.edit());
            canvas.set_cursor_override(Some(handle.cursor()));
        }
        self.queue_draw();
    }

    /// Passo de teclado: move (ou redimensiona pelo canto inferior direito) o
    /// recorte por (dx, dy) pixels do ecrã.
    pub fn nudge(&self, dx: f64, dy: f64, resize: bool) -> Option<EditState> {
        let canvas = self.canvas()?;
        canvas.texture()?;
        let scale = Self::screen_scale(&canvas);
        let edit = canvas.edit();
        let handle = if resize { Handle::SE } else { Handle::Move };
        Some(edit.drag_crop(handle, edit.crop, dx / scale, dy / scale, MIN_CROP_PX / scale))
    }

    // --- desenho --------------------------------------------------------------
    //
    // Só nós de cor (retângulos, alguns sob uma transformação): o renderizador
    // desenha-os na GPU. Caminhos (gsk::Path) seriam rasterizados no CPU a cada
    // frame e faziam perder frames ao arrastar numa foto grande.

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let Some(canvas) = self.canvas() else { return };
        let Some(r) = self.crop_rect() else { return };
        // Bordos em píxeis inteiros: faixas do véu com bordos fracionários deixavam
        // uma linha clara onde se tocam (antialiasing do recorte).
        let (x0, y0) = (r.x.round() as f32, r.y.round() as f32);
        let (x, y, w, h) = (x0, y0, (r.x + r.w).round() as f32 - x0, (r.y + r.h).round() as f32 - y0);
        let (ww, wh) = (self.width() as f32, self.height() as f32);

        // Véu: a imagem (rodada se houver endireitar) nas 4 faixas à volta do recorte.
        let [p0, p1, _, p3] = canvas.image_outline();
        let (iw, ih) = canvas.image_size();
        let (iw, ih) = (iw.max(1) as f64, ih.max(1) as f64);
        let matrix = graphene::Matrix::from_2d(
            (p1.0 - p0.0) / iw, (p1.1 - p0.1) / iw, (p3.0 - p0.0) / ih, (p3.1 - p0.1) / ih, p0.0, p0.1,
        );
        let bands = [
            (0.0, 0.0, ww, y),
            (0.0, y + h, ww, wh - y - h),
            (0.0, y, x, h),
            (x + w, y, ww - x - w, h),
        ];
        for (bx, by, bw, bh) in bands {
            if bw <= 0.0 || bh <= 0.0 {
                continue;
            }
            snapshot.push_clip(&graphene::Rect::new(bx, by, bw, bh));
            snapshot.save();
            snapshot.transform(Some(&gsk::Transform::new().matrix(&matrix)));
            snapshot.append_color(&VEIL_COLOR, &graphene::Rect::new(0.0, 0.0, iw as f32, ih as f32));
            snapshot.restore();
            snapshot.pop();
        }

        // Grelha de terços durante um gesto.
        if self.is_dragging() || self.imp().grid.get() {
            for k in [1.0 / 3.0, 2.0 / 3.0] {
                snapshot.append_color(&GRID_COLOR, &graphene::Rect::new((x + w * k).round() - 0.5, y, 1.0, h));
                snapshot.append_color(&GRID_COLOR, &graphene::Rect::new(x, (y + h * k).round() - 0.5, w, 1.0));
            }
        }

        // Contorno de 1 px.
        for (bx, by, bw, bh) in [(x, y, w, 1.0), (x, y + h - 1.0, w, 1.0), (x, y, 1.0, h), (x + w - 1.0, y, 1.0, h)] {
            snapshot.append_color(&BORDER_COLOR, &graphene::Rect::new(bx, by, bw, bh));
        }

        // Pegas, por fora do contorno: cantos em L e barras a meio dos lados.
        let t = HANDLE_WIDTH;
        let len = HANDLE_LENGTH.min(r.w / 3.0).min(r.h / 3.0) as f32;
        let (l, top, right, bottom) = (x, y, x + w, y + h);
        let mut rects: Vec<(f32, f32, f32, f32)> = vec![
            // noroeste, nordeste, sudoeste, sudeste: braço horizontal e vertical
            (l - t, top - t, len + t, t), (l - t, top - t, t, len + t),
            (right - len, top - t, len + t, t), (right, top - t, t, len + t),
            (l - t, bottom, len + t, t), (l - t, bottom - len, t, len + t),
            (right - len, bottom, len + t, t), (right, bottom - len, t, len + t),
        ];
        if r.w >= 4.0 * HANDLE_LENGTH {
            let mx = x + w / 2.0 - len / 2.0;
            rects.extend([(mx, top - t, len, t), (mx, bottom, len, t)]);
        }
        if r.h >= 4.0 * HANDLE_LENGTH {
            let my = y + h / 2.0 - len / 2.0;
            rects.extend([(l - t, my, t, len), (right, my, t, len)]);
        }
        for &(bx, by, bw, bh) in &rects {
            snapshot.append_color(&SHADOW_COLOR, &graphene::Rect::new(bx - 1.0, by - 1.0, bw + 2.0, bh + 2.0));
        }
        for &(bx, by, bw, bh) in &rects {
            snapshot.append_color(&HANDLE_COLOR, &graphene::Rect::new(bx, by, bw, bh));
        }
    }
}
