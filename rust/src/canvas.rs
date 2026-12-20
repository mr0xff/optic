//! OpticCanvas: desenha a textura com zoom e deslocamento (regra 2).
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

use adw::prelude::*;
use gtk::glib::subclass::Signal;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

use crate::edit::{EditState, Rect};
use crate::exif::{orientation_ops, oriented_size, Op};

pub const MAX_SCALE: f64 = 32.0;
pub const ZOOM_STEP: f64 = 1.25;
/// Duração da animação de zoom (teclas, roda, duplo clique), em ms.
const ZOOM_ANIMATION_MS: u32 = 220;
const WHEEL_PAN_PX: f64 = 64.0;
const SWIPE_THRESHOLD_PX: f64 = 80.0;
const SWIPE_VELOCITY: f64 = 600.0;

/// Diz se um ponto (coordenadas do widget) pertence a outra camada: texto
/// (Fase 3) ou o recorte do editor (v2). Essa camada fica com o arrasto.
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
        pub edit_hit_test: RefCell<Option<HitTest>>,
        /// Margem livre à volta da imagem ajustada (editor: espaço para as pegas).
        pub margin: Cell<f64>,
        pub cursor_override: RefCell<Option<String>>,
        pub edit: Cell<Option<EditState>>,
        pub edit_whole: Cell<bool>,
        /// Animação de zoom em curso: estado de partida e de chegada (escala, x, y).
        pub animation: RefCell<Option<adw::TimedAnimation>>,
        pub anim_from: Cell<(f64, f64, f64)>,
        pub anim_to: Cell<(f64, f64, f64)>,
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
            // Redimensionar a meio de uma animação: salta para o fim e reajusta.
            obj.finish_animation();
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
                // A escala entra nas translações e no tamanho da textura (e não num
                // snapshot.scale antes da rotação): assim a textura chega à rotação
                // já ao tamanho do ecrã. Com a escala primeiro, o renderizador
                // rasterizava a foto inteira (12 MP) a cada frame ao endireitar.
                let sf = s as f32;
                snapshot.translate(&graphene::Point::new(-view.x as f32 * sf, -view.y as f32 * sf));
                apply_ops(snapshot, &scale_ops(&edit.ops(), sf));
                (texture.width() as f32 * sf, texture.height() as f32 * sf)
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

    /// As mesmas operações com as translações multiplicadas por `s`:
    /// S(s)·ops = ops'·S(s), porque rotações e espelhos comutam com a escala uniforme.
    fn scale_ops(ops: &[Op], s: f32) -> Vec<Op> {
        ops.iter()
            .map(|op| match *op {
                Op::Translate(x, y) => Op::Translate(x * s, y * s),
                other => other,
            })
            .collect()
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
        self.reset_zoom_now();
    }

    pub fn texture(&self) -> Option<gdk::Texture> {
        self.imp().texture.borrow().clone()
    }

    /// Orientação EXIF (1–8) da textura mostrada.
    pub fn orientation(&self) -> u8 {
        self.imp().orientation.get()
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
        self.finish_animation();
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

    /// Margem, em pixels do widget, entre a imagem ajustada e os bordos.
    pub fn set_fit_margin(&self, margin: f64) {
        let imp = self.imp();
        if imp.margin.get() == margin {
            return;
        }
        self.finish_animation();
        imp.margin.set(margin);
        if imp.fit.get() {
            self.apply_fit(self.width(), self.height());
        } else {
            self.clamp_offsets();
        }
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

    /// Espaço editado F → widget. O recorte, alinhado em F, fica alinhado no ecrã.
    pub fn edit_to_widget(&self, x: f64, y: f64) -> (f64, f64) {
        self.view_matrix().apply(x, y)
    }

    pub fn widget_to_edit(&self, x: f64, y: f64) -> (f64, f64) {
        self.view_matrix().invert().apply(x, y)
    }

    fn view_matrix(&self) -> crate::edit::Affine {
        let imp = self.imp();
        self.edit().view_matrix(imp.edit_whole.get(), imp.scale.get(), (imp.offset_x.get(), imp.offset_y.get()))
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
        let m = 2.0 * self.imp().margin.get();
        ((width as f64 - m).max(1.0) / iw).min((height as f64 - m).max(1.0) / ih).min(1.0)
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

    /// Multiplica a escala mantendo fixo o ponto `anchor` (coordenadas do widget),
    /// com animação. Pedidos seguidos (teclas repetidas, roda) acumulam-se sobre o
    /// destino da animação em curso.
    pub fn zoom_by(&self, factor: f64, anchor: Option<(f64, f64)>) {
        self.zoom_to(self.target_state().0 * factor, anchor);
    }

    /// Como `zoom_by`, mas sem animação (touchpad e pinça, que já são contínuos).
    pub fn zoom_by_now(&self, factor: f64, anchor: Option<(f64, f64)>) {
        self.zoom_to_now(self.target_state().0 * factor, anchor);
    }

    /// Zoom animado até `scale`, mantendo fixo o ponto `anchor`.
    pub fn zoom_to(&self, scale: f64, anchor: Option<(f64, f64)>) {
        if let Some((target, fit)) = self.zoom_target(scale, anchor) {
            self.animate_to(target, fit);
        }
    }

    /// Zoom imediato até `scale`, mantendo fixo o ponto `anchor`.
    pub fn zoom_to_now(&self, scale: f64, anchor: Option<(f64, f64)>) {
        if let Some((target, fit)) = self.zoom_target(scale, anchor) {
            self.finish_animation();
            self.set_state(target, fit);
        }
    }

    /// Estado final (escala, deslocamento) de um zoom, calculado sobre o destino
    /// da animação em curso, para o resultado ser o mesmo com ou sem animação.
    fn zoom_target(&self, scale: f64, anchor: Option<(f64, f64)>) -> Option<((f64, f64, f64), bool)> {
        if self.texture().is_none() {
            return None;
        }
        if scale <= self.fit_scale() * 1.0001 {
            // Não se afasta além de "ajustar à janela": volta ao modo ajustado.
            return Some((self.fit_state(), true));
        }
        let (ax, ay) = anchor.unwrap_or((self.width() as f64 / 2.0, self.height() as f64 / 2.0));
        let (s0, ox0, oy0) = self.target_state();
        let (cx, cy) = ((ax - ox0) / s0, (ay - oy0) / s0);
        let s = scale.min(MAX_SCALE);
        let (iw, ih) = self.content_size();
        let m = self.imp().margin.get();
        let ox = Self::clamp_axis(ax - cx * s, iw * s, self.width() as f64, m);
        let oy = Self::clamp_axis(ay - cy * s, ih * s, self.height() as f64, m);
        Some(((s, ox, oy), false))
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

    /// Volta ao modo "ajustar à janela", com animação.
    pub fn reset_zoom(&self) {
        if self.texture().is_none() || self.width() <= 0 {
            self.reset_zoom_now();
            return;
        }
        self.animate_to(self.fit_state(), true);
    }

    /// Volta ao modo "ajustar à janela" de imediato (nova imagem, fim da pinça).
    pub fn reset_zoom_now(&self) {
        self.finish_animation();
        self.imp().fit.set(true);
        self.apply_fit(self.width(), self.height());
        self.update_cursor();
        self.changed();
    }

    /// Escala e deslocamento do modo ajustado, para o tamanho atual.
    fn fit_state(&self) -> (f64, f64, f64) {
        let s = self.fit_scale();
        let (iw, ih) = self.content_size();
        (s, (self.width() as f64 - iw * s) / 2.0, (self.height() as f64 - ih * s) / 2.0)
    }

    /// Estado atual, ou o destino da animação em curso.
    fn target_state(&self) -> (f64, f64, f64) {
        let imp = self.imp();
        if imp.animation.borrow().is_some() {
            imp.anim_to.get()
        } else {
            (imp.scale.get(), imp.offset_x.get(), imp.offset_y.get())
        }
    }

    fn set_state(&self, (s, ox, oy): (f64, f64, f64), fit: bool) {
        let imp = self.imp();
        imp.scale.set(s);
        imp.offset_x.set(ox);
        imp.offset_y.set(oy);
        imp.fit.set(fit);
        self.update_cursor();
        self.changed();
    }

    /// Anima do estado atual até `target`. A escala varia de forma geométrica e o
    /// deslocamento acompanha-a em torno do ponto fixo da transformação, por isso
    /// o movimento é um zoom puro (aproximar ou afastar), sem derivar para o lado.
    fn animate_to(&self, target: (f64, f64, f64), fit: bool) {
        let imp = self.imp();
        if let Some(old) = imp.animation.take() {
            old.pause();
        }
        let from = (imp.scale.get(), imp.offset_x.get(), imp.offset_y.get());
        imp.fit.set(fit);
        if (from.0 - target.0).abs() < 1e-9 && (from.1 - target.1).abs() < 0.5 && (from.2 - target.2).abs() < 0.5 {
            self.set_state(target, fit);
            return;
        }
        imp.anim_from.set(from);
        imp.anim_to.set(target);
        let anim_target = adw::CallbackAnimationTarget::new(glib::clone!(
            #[weak(rename_to = obj)] self,
            move |t| {
                let imp = obj.imp();
                let state = interpolate(imp.anim_from.get(), imp.anim_to.get(), t);
                imp.scale.set(state.0);
                imp.offset_x.set(state.1);
                imp.offset_y.set(state.2);
                obj.changed();
            }
        ));
        let anim = adw::TimedAnimation::new(self, 0.0, 1.0, ZOOM_ANIMATION_MS, anim_target);
        anim.set_easing(adw::Easing::EaseOutCubic);
        anim.connect_done(glib::clone!(
            #[weak(rename_to = obj)] self,
            move |done| {
                let imp = obj.imp();
                // Só a animação atual limpa o estado (uma interrompida não).
                let current = imp.animation.borrow().as_ref() == Some(done);
                if current {
                    imp.animation.replace(None);
                    let fit = imp.fit.get();
                    obj.set_state(imp.anim_to.get(), fit);
                }
            }
        ));
        imp.animation.replace(Some(anim.clone()));
        anim.play();
    }

    /// Termina já a animação em curso (o estado salta para o destino).
    fn finish_animation(&self) {
        let anim = self.imp().animation.borrow().clone();
        if let Some(anim) = anim {
            anim.skip();
        }
    }

    pub fn is_animating(&self) -> bool {
        self.imp().animation.borrow().is_some()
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

    /// Com margem `m`, o conteúdo maior do que a vista pode afastar-se até `m` dos bordos.
    fn clamp_axis(offset: f64, content: f64, view: f64, m: f64) -> f64 {
        if content <= view - 2.0 * m {
            (view - content) / 2.0
        } else {
            offset.max(view - content - m).min(m)
        }
    }

    /// Centra o eixo que cabe na janela; no que não cabe, impede margens vazias.
    fn clamp_offsets(&self) {
        let imp = self.imp();
        let (iw, ih) = self.content_size();
        let s = imp.scale.get();
        let m = imp.margin.get();
        imp.offset_x.set(Self::clamp_axis(imp.offset_x.get(), iw * s, self.width() as f64, m));
        imp.offset_y.set(Self::clamp_axis(imp.offset_y.get(), ih * s, self.height() as f64, m));
        self.update_cursor();
    }

    fn can_pan(&self) -> bool {
        let (iw, ih) = self.content_size();
        let s = self.scale();
        let m = 2.0 * self.imp().margin.get();
        self.texture().is_some() && (iw * s > self.width() as f64 - m + 0.5 || ih * s > self.height() as f64 - m + 0.5)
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

    pub fn set_edit_hit_test(&self, func: Option<HitTest>) {
        self.imp().edit_hit_test.replace(func);
    }

    /// O ponto pertence a outra camada (texto ou recorte)?
    fn on_layer(&self, x: f64, y: f64) -> bool {
        let imp = self.imp();
        imp.text_hit_test.borrow().as_ref().is_some_and(|f| f(x, y))
            || imp.edit_hit_test.borrow().as_ref().is_some_and(|f| f(x, y))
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
            obj.finish_animation();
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
            obj.finish_animation();
            if !obj.can_pan() || obj.on_layer(x, y) {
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
                b if b == gdk::BUTTON_PRIMARY && n_press == 2 && !obj.on_layer(x, y) => {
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
        let state = controller.current_event_state();
        let input = ScrollInput {
            wheel: controller.unit() == gdk::ScrollUnit::Wheel,
            ctrl: state.contains(gdk::ModifierType::CONTROL_MASK),
            shift: state.contains(gdk::ModifierType::SHIFT_MASK),
            can_pan: self.can_pan(),
            dx,
            dy,
        };
        match scroll_action(input) {
            ScrollAction::Zoom { factor, animated: true } => self.zoom_by(factor, imp.pointer.get()),
            ScrollAction::Zoom { factor, animated: false } => self.zoom_by_now(factor, imp.pointer.get()),
            ScrollAction::Pan(x, y) => self.pan_by(x, y),
            ScrollAction::Navigate(step) => self.navigate(step),
            ScrollAction::Swipe(dx) => {
                if !imp.swipe_done.get() {
                    imp.swipe_dx.set(imp.swipe_dx.get() + dx);
                    if imp.swipe_dx.get().abs() >= SWIPE_THRESHOLD_PX {
                        imp.swipe_done.set(true);
                        self.navigate(if imp.swipe_dx.get() > 0.0 { 1 } else { -1 });
                    }
                }
            }
            ScrollAction::Consume => {}
            ScrollAction::Ignore => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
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
                self.reset_zoom_now();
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

/// Um evento de roda ou de deslize no touchpad, sem GTK (testável).
#[derive(Clone, Copy, Debug)]
struct ScrollInput {
    /// Roda com degraus (`gdk::ScrollUnit::Wheel`); falso no touchpad.
    wheel: bool,
    ctrl: bool,
    shift: bool,
    /// A imagem ampliada excede a janela.
    can_pan: bool,
    dx: f64,
    dy: f64,
}

#[derive(Debug, PartialEq)]
enum ScrollAction {
    /// Zoom à volta do cursor: animado na roda, a seguir os dedos no touchpad.
    Zoom { factor: f64, animated: bool },
    Pan(f64, f64),
    Navigate(i32),
    /// Deslize horizontal do touchpad, acumulado até `SWIPE_THRESHOLD_PX`.
    Swipe(f64),
    /// Evento usado sem efeito (Ctrl + deslize horizontal).
    Consume,
    Ignore,
}

/// Roda do rato: zoom à volta do cursor, com ou sem Ctrl (como no Fotos do
/// Windows); Shift+roda desloca na horizontal e a roda inclinada desloca ou muda
/// de imagem. Touchpad: o deslize de dois dedos desloca a imagem ampliada ou muda
/// de imagem, e o zoom é Ctrl + deslize ou pinça.
fn scroll_action(i: ScrollInput) -> ScrollAction {
    let wheel_zoom = i.wheel && !i.shift && i.dy != 0.0;
    if wheel_zoom || i.ctrl {
        if i.dy == 0.0 {
            return ScrollAction::Consume;
        }
        return if i.wheel {
            ScrollAction::Zoom { factor: ZOOM_STEP.powf(-i.dy), animated: true }
        } else {
            ScrollAction::Zoom { factor: (-i.dy / 100.0).exp(), animated: false }
        };
    }
    if i.can_pan {
        let step = if i.wheel { WHEEL_PAN_PX } else { 1.0 };
        let (dx, dy) = if i.shift && i.dx == 0.0 { (i.dy, 0.0) } else { (i.dx, i.dy) };
        return ScrollAction::Pan(-dx * step, -dy * step);
    }
    if i.dx != 0.0 && i.dx.abs() >= i.dy.abs() {
        return if i.wheel {
            ScrollAction::Navigate(if i.dx > 0.0 { 1 } else { -1 })
        } else {
            ScrollAction::Swipe(i.dx)
        };
    }
    ScrollAction::Ignore
}

/// Estado da animação de zoom no instante `t` (0–1), entre `from` e `to`
/// (escala, x, y). A escala é interpolada em escala logarítmica e o deslocamento
/// mantém fixo o ponto do ecrã que a transformação inicial e a final partilham.
fn interpolate(from: (f64, f64, f64), to: (f64, f64, f64), t: f64) -> (f64, f64, f64) {
    let (s0, x0, y0) = from;
    let (s1, x1, y1) = to;
    let s = s0 * (s1 / s0).powf(t);
    if (s1 / s0 - 1.0).abs() < 1e-3 {
        return (s, x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
    }
    // Ponto fixo p: (p - o0) / s0 = (p - o1) / s1.
    let px = (x1 * s0 - x0 * s1) / (s0 - s1);
    let py = (y1 * s0 - y0 * s1) / (s0 - s1);
    (s, px - (px - x0) * s / s0, py - (py - y0) * s / s0)
}

#[cfg(test)]
mod tests {
    use super::{interpolate, scroll_action, ScrollAction, ScrollInput, WHEEL_PAN_PX, ZOOM_STEP};

    fn ev(wheel: bool, ctrl: bool, shift: bool, can_pan: bool, dx: f64, dy: f64) -> ScrollAction {
        scroll_action(ScrollInput { wheel, ctrl, shift, can_pan, dx, dy })
    }

    #[test]
    fn mouse_wheel_zooms_without_ctrl_even_when_zoomed_in() {
        for can_pan in [false, true] {
            for ctrl in [false, true] {
                assert_eq!(ev(true, ctrl, false, can_pan, 0.0, -1.0), ScrollAction::Zoom { factor: ZOOM_STEP, animated: true });
                assert_eq!(ev(true, ctrl, false, can_pan, 0.0, 1.0), ScrollAction::Zoom { factor: 1.0 / ZOOM_STEP, animated: true });
            }
        }
        // rodas de alta resolução mandam frações de degrau
        let ScrollAction::Zoom { factor, .. } = ev(true, false, false, false, 0.0, -0.25) else { panic!() };
        assert!((factor - ZOOM_STEP.powf(0.25)).abs() < 1e-12);
    }

    #[test]
    fn shift_wheel_pans_horizontally_and_tilt_navigates() {
        assert_eq!(ev(true, false, true, true, 0.0, 1.0), ScrollAction::Pan(-WHEEL_PAN_PX, 0.0));
        assert_eq!(ev(true, false, true, false, 0.0, 1.0), ScrollAction::Ignore);
        assert_eq!(ev(true, false, false, false, 1.0, 0.0), ScrollAction::Navigate(1));
        assert_eq!(ev(true, false, false, false, -1.0, 0.0), ScrollAction::Navigate(-1));
        assert_eq!(ev(true, false, false, true, 1.0, 0.0), ScrollAction::Pan(-WHEEL_PAN_PX, 0.0));
    }

    #[test]
    fn touchpad_keeps_pan_swipe_and_ctrl_zoom() {
        assert_eq!(ev(false, false, false, true, 3.0, -5.0), ScrollAction::Pan(-3.0, 5.0));
        assert_eq!(ev(false, false, false, false, 4.0, 1.0), ScrollAction::Swipe(4.0));
        assert_eq!(ev(false, false, false, false, 0.0, 6.0), ScrollAction::Ignore);
        assert_eq!(ev(false, true, false, true, 0.0, -100.0), ScrollAction::Zoom { factor: 1f64.exp(), animated: false });
        assert_eq!(ev(false, true, false, true, 5.0, 0.0), ScrollAction::Consume);
    }

    #[test]
    fn interpolation_ends_match_and_is_a_pure_zoom() {
        let (from, to) = ((0.5, 100.0, 40.0), (2.0, -700.0, -500.0));
        let a = interpolate(from, to, 0.0);
        let b = interpolate(from, to, 1.0);
        assert!((a.0 - 0.5).abs() < 1e-12 && (a.1 - 100.0).abs() < 1e-9 && (a.2 - 40.0).abs() < 1e-9);
        assert!((b.0 - 2.0).abs() < 1e-12 && (b.1 + 700.0).abs() < 1e-9 && (b.2 + 500.0).abs() < 1e-9);
        // A meio, a escala é a média geométrica e o ponto fixo não se mexe.
        let m = interpolate(from, to, 0.5);
        assert!((m.0 - 1.0).abs() < 1e-12);
        let px = (to.1 * from.0 - from.1 * to.0) / (from.0 - to.0);
        let content = (px - from.1) / from.0;
        assert!((content * m.0 + m.1 - px).abs() < 1e-9);
        // Mesma escala: só desloca, em linha reta.
        let pan = interpolate((1.0, 0.0, 0.0), (1.0, 10.0, -20.0), 0.25);
        assert_eq!(pan, (1.0, 2.5, -5.0));
    }
}
