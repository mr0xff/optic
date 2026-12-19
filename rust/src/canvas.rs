//! Porta de src/canvas.py: OpticCanvas desenha a textura com zoom e deslocamento.
//!
//! As coordenadas de imagem expostas são da imagem já orientada (EXIF); a
//! textura fica como vem do ficheiro e a orientação é aplicada em `snapshot()`.
//! `image_to_widget()`/`widget_to_image()` são a única fonte de verdade para
//! coordenadas (regra 3).
//!
//! v2: o canvas compõe orientação EXIF → edição (`EditState`) → zoom/deslocamento.
//! O zoom e o deslocamento referem-se à *região visível* em F: o recorte (modo
//! normal) ou a imagem editada inteira (modo editor, `whole`). A escala e o
//! deslocamento põem o canto superior esquerdo dessa região no ecrã.

use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

use gtk::glib::subclass::Signal;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

use crate::edit::{EditState, Rect};
use crate::exif::{orientation_ops, oriented_size, Op};

pub const MAX_SCALE: f64 = 32.0;
pub const ZOOM_STEP: f64 = 1.25;
const WHEEL_PAN_PX: f64 = 64.0;
const SWIPE_THRESHOLD_PX: f64 = 80.0;
const SWIPE_VELOCITY: f64 = 600.0;

/// Diz se um ponto (coordenadas do widget) está sobre texto (Fase 3).
pub type HitTest = Box<dyn Fn(f64, f64) -> bool>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct OpticCanvas {
        pub texture: RefCell<Option<gdk::Texture>>,
        pub orientation: Cell<u8>,
        pub img_w: Cell<i32>,
        pub img_h: Cell<i32>,
        pub scale: Cell<f64>,
        pub offset_x: Cell<f64>,
        pub offset_y: Cell<f64>,
        pub fit: Cell<bool>,
        pub pointer: Cell<Option<(f64, f64)>>,
        pub drag_start: Cell<(f64, f64)>,
        pub pinch_start_scale: Cell<f64>,
        pub pinch_anchor: Cell<(f64, f64)>,
        pub swipe_dx: Cell<f64>,
        pub swipe_done: Cell<bool>,
        pub text_hit_test: RefCell<Option<HitTest>>,
        pub cursor_override: RefCell<Option<String>>,
        pub edit: Cell<Option<EditState>>,
        pub edit_whole: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for OpticCanvas {
        const NAME: &'static str = "OpticCanvas";
        type Type = super::OpticCanvas;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for OpticCanvas {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    // A escala ou o deslocamento mudaram; o overlay redesenha.
                    Signal::builder("transform-changed").build(),
                    // Pedido de navegação (-1 anterior, +1 seguinte).
                    Signal::builder("navigate").param_types([i32::static_type()]).build(),
                ]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.scale.set(1.0);
            self.fit.set(true);
            self.orientation.set(1);
            let obj = self.obj();
            obj.set_overflow(gtk::Overflow::Hidden);
            obj.set_focusable(false);
            obj.setup_controllers();
        }

        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for OpticCanvas {
        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let obj = self.obj();
            // Popovers ancorados ao canvas (menu de contexto) são apresentados aqui.
            let mut child = obj.first_child();
            while let Some(c) = child {
                if let Some(popover) = c.downcast_ref::<gtk::Popover>() {
                    popover.present();
                }
                child = c.next_sibling();
            }
            if self.fit.get() {
                obj.apply_fit(width, height);
            } else {
                obj.clamp_offsets();
            }
            obj.emit_by_name::<()>("transform-changed", &[]);
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let Some(texture) = self.texture.borrow().clone() else { return };
            let obj = self.obj();
            let s = self.scale.get();
            let edit = obj.edit();
            let whole = self.edit_whole.get();
            let view = edit.view_rect(whole);
            let (ox, oy) = (self.offset_x.get() as f32, self.offset_y.get() as f32);
            snapshot.save();
            // Fora do editor, só a região recortada é visível.
            let clip = !whole && !edit.is_identity();
            if clip {
                snapshot.push_clip(&graphene::Rect::new(ox, oy, (view.w * s) as f32, (view.h * s) as f32));
            }
            snapshot.translate(&graphene::Point::new(ox, oy));
            // Sem edição, a escala vai no tamanho do retângulo da textura, como na v1.
            let (raw_w, raw_h) = if edit.is_identity() {
                ((texture.width() as f64 * s) as f32, (texture.height() as f64 * s) as f32)
            } else {
                snapshot.scale(s as f32, s as f32);
                snapshot.translate(&graphene::Point::new(-view.x as f32, -view.y as f32));
                apply_ops(snapshot, &edit.ops());
                (texture.width() as f32, texture.height() as f32)
            };
            apply_ops(snapshot, &orientation_ops(self.orientation.get(), raw_w, raw_h));
            // Trilinear (mipmaps) ao reduzir; ao ampliar muito, pixels nítidos.
            let filter = if s < 1.0 {
                gsk::ScalingFilter::Trilinear
            } else if s >= 4.0 {
                gsk::ScalingFilter::Nearest
            } else {
                gsk::ScalingFilter::Linear
            };
            snapshot.append_scaled_texture(&texture, filter, &graphene::Rect::new(0.0, 0.0, raw_w, raw_h));
            if clip {
                snapshot.pop();
            }
            snapshot.restore();
        }
    }

    fn apply_ops(snapshot: &gtk::Snapshot, ops: &[Op]) {
        for op in ops {
            match *op {
                Op::Translate(x, y) => snapshot.translate(&graphene::Point::new(x, y)),
                Op::Rotate(deg) => snapshot.rotate(deg),
                Op::Scale(x, y) => snapshot.scale(x, y),
            }
        }
    }
}

glib::wrapper! {
    pub struct OpticCanvas(ObjectSubclass<imp::OpticCanvas>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for OpticCanvas {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl OpticCanvas {
    // --- textura -----------------------------------------------------------

    pub fn set_texture(&self, texture: Option<&gdk::Texture>, orientation: u8) {
        let imp = self.imp();
        let orientation = if (1..=8).contains(&orientation) { orientation } else { 1 };
        imp.orientation.set(orientation);
        let (w, h) = texture.map(|t| oriented_size(t.width(), t.height(), orientation)).unwrap_or((0, 0));
        imp.img_w.set(w);
        imp.img_h.set(h);
        imp.texture.replace(texture.cloned());
        imp.edit.set(None);
        imp.edit_whole.set(false);
        self.reset_zoom();
    }

    pub fn texture(&self) -> Option<gdk::Texture> {
        self.imp().texture.borrow().clone()
    }

    /// Tamanho da imagem orientada, em pixels.
    pub fn image_size(&self) -> (i32, i32) {
        (self.imp().img_w.get(), self.imp().img_h.get())
    }

    // --- edição (v2) --------------------------------------------------------

    /// Edição atual; sem edição, a identidade para o tamanho da imagem.
    pub fn edit(&self) -> EditState {
        let (w, h) = self.image_size();
        self.imp().edit.get().unwrap_or_else(|| EditState::new(w as f64, h as f64))
    }

    /// Modo editor: mostra a imagem editada inteira em vez de só o recorte.
    pub fn edit_whole(&self) -> bool {
        self.imp().edit_whole.get()
    }

    /// Aplica uma edição. Com zoom, o ponto da imagem que estava no centro da
    /// janela continua no centro; em modo ajustado, volta a ajustar.
    pub fn set_edit(&self, edit: EditState, whole: bool) {
        if self.texture().is_none() {
            return;
        }
        let imp = self.imp();
        let centre = (self.width() as f64 / 2.0, self.height() as f64 / 2.0);
        let anchor = self.widget_to_image(centre.0, centre.1);
        imp.edit.set(Some(edit));
        imp.edit_whole.set(whole);
        if imp.fit.get() {
            self.apply_fit(self.width(), self.height());
        } else {
            let (ox, oy) = edit.offset_keeping(whole, imp.scale.get(), anchor, centre);
            imp.offset_x.set(ox);
            imp.offset_y.set(oy);
            self.clamp_offsets();
        }
        self.update_cursor();
        self.changed();
    }

    // --- transformações: única fonte de verdade ----------------------------

    fn display_matrix(&self) -> crate::edit::Affine {
        let imp = self.imp();
        self.edit().display_matrix(imp.edit_whole.get(), imp.scale.get(), (imp.offset_x.get(), imp.offset_y.get()))
    }

    /// Imagem orientada (pixels) → widget, com a edição, o zoom e o deslocamento.
    pub fn image_to_widget(&self, x: f64, y: f64) -> (f64, f64) {
        self.display_matrix().apply(x, y)
    }

    pub fn widget_to_image(&self, x: f64, y: f64) -> (f64, f64) {
        self.display_matrix().invert().apply(x, y)
    }

    /// Região visível (recorte ou imagem editada inteira), em coordenadas do widget.
    pub fn visible_rect(&self) -> Rect {
        let imp = self.imp();
        let (w, h) = self.content_size();
        let s = imp.scale.get();
        Rect::new(imp.offset_x.get(), imp.offset_y.get(), w * s, h * s)
    }

    /// Cantos da imagem no widget (um quadrilátero rodado se houver endireitar).
    pub fn image_outline(&self) -> [(f64, f64); 4] {
        let (w, h) = self.image_size();
        let m = self.display_matrix();
        Rect::new(0.0, 0.0, w as f64, h as f64).corners().map(|(x, y)| m.apply(x, y))
    }

    /// Tamanho da região visível em pixels da imagem (o que o zoom ajusta).
    fn content_size(&self) -> (f64, f64) {
        let view = self.edit().view_rect(self.imp().edit_whole.get());
        (view.w, view.h)
    }

    /// Widget → coordenadas da região visível sem escala (independe do deslocamento).
    fn widget_to_content(&self, x: f64, y: f64) -> (f64, f64) {
        let imp = self.imp();
        ((x - imp.offset_x.get()) / imp.scale.get(), (y - imp.offset_y.get()) / imp.scale.get())
    }

    pub fn offset(&self) -> (f64, f64) {
        (self.imp().offset_x.get(), self.imp().offset_y.get())
    }

    pub fn scale(&self) -> f64 {
        self.imp().scale.get()
    }

    pub fn is_fit(&self) -> bool {
        self.imp().fit.get()
    }

    // --- zoom --------------------------------------------------------------

    pub fn fit_scale_for(&self, width: i32, height: i32) -> f64 {
        let (iw, ih) = self.content_size();
        if iw <= 0.0 || ih <= 0.0 || width <= 0 || height <= 0 {
            return 1.0;
        }
        (width as f64 / iw).min(height as f64 / ih).min(1.0)
    }

    pub fn fit_scale(&self) -> f64 {
        self.fit_scale_for(self.width(), self.height())
    }

    pub fn zoom_in(&self) {
        self.zoom_by(ZOOM_STEP, None);
    }

    pub fn zoom_out(&self) {
        self.zoom_by(1.0 / ZOOM_STEP, None);
    }

    /// Multiplica a escala mantendo fixo o ponto `anchor` (coordenadas do widget).
    pub fn zoom_by(&self, factor: f64, anchor: Option<(f64, f64)>) {
        self.zoom_to(self.scale() * factor, anchor);
    }

    pub fn zoom_to(&self, scale: f64, anchor: Option<(f64, f64)>) {
        if self.texture().is_none() {
            return;
        }
        if scale <= self.fit_scale() * 1.0001 {
            // Não se afasta além de "ajustar à janela": volta ao modo ajustado.
            self.reset_zoom();
            return;
        }
        let (ax, ay) = anchor.unwrap_or((self.width() as f64 / 2.0, self.height() as f64 / 2.0));
        let (ix, iy) = self.widget_to_content(ax, ay);
        let imp = self.imp();
        let s = scale.min(MAX_SCALE);
        imp.scale.set(s);
        imp.offset_x.set(ax - ix * s);
        imp.offset_y.set(ay - iy * s);
        imp.fit.set(false);
        self.clamp_offsets();
        self.changed();
    }

    /// Tamanho real: um pixel da imagem por pixel lógico do ecrã.
    pub fn zoom_original(&self, anchor: Option<(f64, f64)>) {
        if self.texture().is_none() {
            return;
        }
        if self.fit_scale() >= 1.0 {
            self.reset_zoom();
        } else {
            self.zoom_to(1.0, anchor);
        }
    }

    /// Volta ao modo "ajustar à janela".
    pub fn reset_zoom(&self) {
        self.imp().fit.set(true);
        self.apply_fit(self.width(), self.height());
        self.update_cursor();
        self.changed();
    }

    fn apply_fit(&self, width: i32, height: i32) {
        if self.texture().is_none() || width <= 0 || height <= 0 {
            return;
        }
        let imp = self.imp();
        let s = self.fit_scale_for(width, height);
        let (iw, ih) = self.content_size();
        imp.scale.set(s);
        imp.offset_x.set((width as f64 - iw * s) / 2.0);
        imp.offset_y.set((height as f64 - ih * s) / 2.0);
    }

    fn clamp_axis(offset: f64, content: f64, view: f64) -> f64 {
        if content <= view {
            (view - content) / 2.0
        } else {
            offset.max(view - content).min(0.0)
        }
    }

    /// Centra o eixo que cabe na janela; no que não cabe, impede margens vazias.
    fn clamp_offsets(&self) {
        let imp = self.imp();
        let (iw, ih) = self.content_size();
        let s = imp.scale.get();
        imp.offset_x.set(Self::clamp_axis(imp.offset_x.get(), iw * s, self.width() as f64));
        imp.offset_y.set(Self::clamp_axis(imp.offset_y.get(), ih * s, self.height() as f64));
        self.update_cursor();
    }

    fn can_pan(&self) -> bool {
        let (iw, ih) = self.content_size();
        let s = self.scale();
        self.texture().is_some() && (iw * s > self.width() as f64 + 0.5 || ih * s > self.height() as f64 + 0.5)
    }

    pub fn pan_by(&self, dx: f64, dy: f64) {
        if !self.can_pan() {
            return;
        }
        let imp = self.imp();
        imp.offset_x.set(imp.offset_x.get() + dx);
        imp.offset_y.set(imp.offset_y.get() + dy);
        self.clamp_offsets();
        self.changed();
    }

    fn changed(&self) {
        self.queue_draw();
        self.emit_by_name::<()>("transform-changed", &[]);
    }

    fn update_cursor(&self) {
        let over = self.imp().cursor_override.borrow().clone();
        match over {
            Some(name) => self.set_cursor_from_name(Some(&name)),
            None => self.set_cursor_from_name(if self.can_pan() { Some("grab") } else { None }),
        }
    }

    /// Cursor imposto por outra camada (ex.: "text" sobre palavras); None repõe.
    pub fn set_cursor_override(&self, name: Option<&str>) {
        let changed = self.imp().cursor_override.borrow().as_deref() != name;
        if changed {
            self.imp().cursor_override.replace(name.map(str::to_string));
            self.update_cursor();
        }
    }

    pub fn set_text_hit_test(&self, func: Option<HitTest>) {
        self.imp().text_hit_test.replace(func);
    }

    fn on_text(&self, x: f64, y: f64) -> bool {
        self.imp().text_hit_test.borrow().as_ref().is_some_and(|f| f(x, y))
    }

    pub fn connect_transform_changed<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("transform-changed", false, move |values| {
            f(&values[0].get::<Self>().unwrap());
            None
        })
    }

    pub fn connect_navigate<F: Fn(&Self, i32) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("navigate", false, move |values| {
            f(&values[0].get::<Self>().unwrap(), values[1].get::<i32>().unwrap());
            None
        })
    }

    fn navigate(&self, delta: i32) {
        self.emit_by_name::<()>("navigate", &[&delta]);
    }

    // --- controladores de entrada ------------------------------------------

    fn setup_controllers(&self) {
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(#[weak(rename_to = obj)] self, move |_, x, y| {
            obj.imp().pointer.set(Some((x, y)));
        }));
        motion.connect_leave(glib::clone!(#[weak(rename_to = obj)] self, move |_| {
            obj.imp().pointer.set(None);
        }));
        self.add_controller(motion);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        scroll.connect_scroll_begin(glib::clone!(#[weak(rename_to = obj)] self, move |_| {
            obj.imp().swipe_dx.set(0.0);
            obj.imp().swipe_done.set(false);
        }));
        scroll.connect_scroll(glib::clone!(
            #[weak(rename_to = obj)] self,
            #[upgrade_or] glib::Propagation::Proceed,
            move |c, dx, dy| obj.on_scroll(c, dx, dy)
        ));
        scroll.connect_scroll_end(glib::clone!(#[weak(rename_to = obj)] self, move |_| {
            obj.imp().swipe_dx.set(0.0);
            obj.imp().swipe_done.set(false);
        }));
        self.add_controller(scroll);

        let zoom = gtk::GestureZoom::new();
        zoom.connect_begin(glib::clone!(#[weak(rename_to = obj)] self, move |g, _| {
            let imp = obj.imp();
            imp.pinch_start_scale.set(obj.scale());
            let (cx, cy) = g.bounding_box_center().unwrap_or((obj.width() as f64 / 2.0, obj.height() as f64 / 2.0));
            imp.pinch_anchor.set(obj.widget_to_content(cx, cy));
        }));
        zoom.connect_scale_changed(glib::clone!(#[weak(rename_to = obj)] self, move |g, delta| {
            obj.on_pinch(g, delta);
        }));
        self.add_controller(zoom);

        let drag = gtk::GestureDrag::new();
        drag.set_button(gdk::BUTTON_PRIMARY);
        drag.connect_drag_begin(glib::clone!(#[weak(rename_to = obj)] self, move |g, x, y| {
            if !obj.can_pan() || obj.on_text(x, y) {
                g.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            let imp = obj.imp();
            imp.drag_start.set((imp.offset_x.get(), imp.offset_y.get()));
            obj.set_cursor_from_name(Some("grabbing"));
        }));
        drag.connect_drag_update(glib::clone!(#[weak(rename_to = obj)] self, move |_, dx, dy| {
            let imp = obj.imp();
            let (sx, sy) = imp.drag_start.get();
            imp.offset_x.set(sx + dx);
            imp.offset_y.set(sy + dy);
            obj.clamp_offsets();
            obj.set_cursor_from_name(Some("grabbing"));
            obj.changed();
        }));
        drag.connect_drag_end(glib::clone!(#[weak(rename_to = obj)] self, move |_, _, _| obj.update_cursor()));
        self.add_controller(drag);

        let swipe = gtk::GestureSwipe::new();
        swipe.set_touch_only(true);
        swipe.connect_swipe(glib::clone!(#[weak(rename_to = obj)] self, move |_, vx, vy| {
            if obj.can_pan() || vx.abs() < SWIPE_VELOCITY || vx.abs() < vy.abs() {
                return;
            }
            // Dedo para a esquerda (vx < 0) mostra a imagem seguinte.
            obj.navigate(if vx < 0.0 { 1 } else { -1 });
        }));
        self.add_controller(swipe);

        let click = gtk::GestureClick::new();
        click.set_button(0);
        click.connect_pressed(glib::clone!(#[weak(rename_to = obj)] self, move |g, n_press, x, y| {
            match g.current_button() {
                8 => obj.navigate(-1), // botão "anterior" do rato
                9 => obj.navigate(1),  // botão "seguinte" do rato
                b if b == gdk::BUTTON_PRIMARY && n_press == 2 && !obj.on_text(x, y) => {
                    if obj.is_fit() {
                        obj.zoom_original(Some((x, y)));
                    } else {
                        obj.reset_zoom();
                    }
                }
                _ => {}
            }
        }));
        self.add_controller(click);
    }

    fn on_scroll(&self, controller: &gtk::EventControllerScroll, dx: f64, dy: f64) -> glib::Propagation {
        if self.texture().is_none() {
            return glib::Propagation::Proceed;
        }
        let imp = self.imp();
        let wheel = controller.unit() == gdk::ScrollUnit::Wheel;
        let state = controller.current_event_state();
        if state.contains(gdk::ModifierType::CONTROL_MASK) {
            if dy != 0.0 {
                let factor = if wheel { ZOOM_STEP.powf(-dy) } else { (-dy / 100.0).exp() };
                self.zoom_by(factor, imp.pointer.get());
            }
            return glib::Propagation::Stop;
        }
        if self.can_pan() {
            let step = if wheel { WHEEL_PAN_PX } else { 1.0 };
            let (dx, dy) = if state.contains(gdk::ModifierType::SHIFT_MASK) && dx == 0.0 { (dy, 0.0) } else { (dx, dy) };
            self.pan_by(-dx * step, -dy * step);
            return glib::Propagation::Stop;
        }
        if dx != 0.0 && dx.abs() >= dy.abs() {
            if wheel {
                // Roda inclinada ou rato com eixo horizontal.
                self.navigate(if dx > 0.0 { 1 } else { -1 });
            } else if !imp.swipe_done.get() {
                // Deslize de dois dedos no touchpad.
                imp.swipe_dx.set(imp.swipe_dx.get() + dx);
                if imp.swipe_dx.get().abs() >= SWIPE_THRESHOLD_PX {
                    imp.swipe_done.set(true);
                    self.navigate(if imp.swipe_dx.get() > 0.0 { 1 } else { -1 });
                }
            }
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    }

    fn on_pinch(&self, gesture: &gtk::GestureZoom, delta: f64) {
        if self.texture().is_none() {
            return;
        }
        let Some((cx, cy)) = gesture.bounding_box_center() else { return };
        let imp = self.imp();
        let target = imp.pinch_start_scale.get() * delta;
        if target <= self.fit_scale() * 1.0001 {
            if !self.is_fit() {
                self.reset_zoom();
            }
            return;
        }
        let (ix, iy) = imp.pinch_anchor.get();
        let s = target.min(MAX_SCALE);
        imp.scale.set(s);
        // O ponto da imagem que estava entre os dedos segue os dedos (pinça + arrasto).
        imp.offset_x.set(cx - ix * s);
        imp.offset_y.set(cy - iy * s);
        imp.fit.set(false);
        self.clamp_offsets();
        self.changed();
    }
}
