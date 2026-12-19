//! Painel do editor (v2): liga o painel de data/ui/editor.blp, o `CropOverlay` e o
//! canvas ao modelo de `edit.rs`. Cada alteração cria um `EditState` novo e passa
//! pelo `History` (um arrasto conta como um só passo); o canvas mostra sempre
//! `history.present()` em modo `whole` (regra 1 da v2: a textura nunca muda).

use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::glib::subclass::Signal;
use gtk::{gdk, glib};

use crate::canvas::OpticCanvas;
use crate::crop_overlay::{CropOverlay, Phase};
use crate::edit::{Aspect, EditState, History};

/// Passo de `[`/`]`, em graus.
pub const STRAIGHTEN_STEP: f64 = 0.5;
/// Margem à volta da imagem no editor, para as pegas não tocarem nos bordos.
const EDITOR_MARGIN: f64 = 24.0;

/// Proporções do painel (horizontais; o botão de troca vira-as na vertical).
const CHOICES: [(&str, Aspect); 7] = [
    ("Livre", Aspect::Free),
    ("Original", Aspect::Original),
    ("Quadrado", Aspect::Ratio(1, 1)),
    ("4:3", Aspect::Ratio(4, 3)),
    ("3:2", Aspect::Ratio(3, 2)),
    ("16:9", Aspect::Ratio(16, 9)),
    ("5:4", Aspect::Ratio(5, 4)),
];

mod imp {
    use super::*;

    #[derive(Default, gtk::CompositeTemplate)]
    #[template(resource = "/io/github/mr0xff/Optic/ui/editor.ui")]
    pub struct EditorPanel {
        #[template_child]
        pub straighten_scale: TemplateChild<gtk::Scale>,
        #[template_child]
        pub straighten_value: TemplateChild<gtk::Label>,
        #[template_child]
        pub portrait_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub aspect_grid: TemplateChild<gtk::Grid>,

        pub canvas: glib::WeakRef<OpticCanvas>,
        pub overlay: glib::WeakRef<CropOverlay>,
        pub history: RefCell<Option<History>>,
        /// Edição e modo do canvas ao abrir, repostos ao cancelar.
        pub entry: Cell<Option<(EditState, bool)>>,
        pub aspect_buttons: RefCell<Vec<gtk::ToggleButton>>,
        /// A sincronizar os controlos com o estado: não gerar passos novos.
        pub syncing: Cell<bool>,
        /// Orientação com que os rótulos das proporções foram escritos.
        pub labels_portrait: Cell<Option<bool>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for EditorPanel {
        const NAME: &'static str = "OpticEditorPanel";
        type Type = super::EditorPanel;
        type ParentType = gtk::Box;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for EditorPanel {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            // O histórico mudou (para a janela atualizar anular/refazer).
            SIGNALS.get_or_init(|| vec![Signal::builder("changed").build()])
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().setup();
        }
    }

    impl WidgetImpl for EditorPanel {}
    impl BoxImpl for EditorPanel {}
}

glib::wrapper! {
    pub struct EditorPanel(ObjectSubclass<imp::EditorPanel>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl EditorPanel {
    fn setup(&self) {
        let imp = self.imp();
        let scale = &imp.straighten_scale;
        for v in [-45.0, -30.0, -15.0, 15.0, 30.0, 45.0] {
            scale.add_mark(v, gtk::PositionType::Bottom, None);
        }
        scale.add_mark(0.0, gtk::PositionType::Bottom, None);
        scale.connect_value_changed(glib::clone!(#[weak(rename_to = panel)] self, move |s| {
            panel.on_straighten(s.value());
        }));
        // O arrasto do deslizador é um só passo: o controlador "legacy" vê o
        // botão premido e largado sem roubar o gesto ao Gtk.Scale.
        let legacy = gtk::EventControllerLegacy::new();
        legacy.set_propagation_phase(gtk::PropagationPhase::Capture);
        legacy.connect_event(glib::clone!(
            #[weak(rename_to = panel)] self,
            #[upgrade_or] glib::Propagation::Proceed,
            move |_, event| {
                match event.event_type() {
                    gdk::EventType::ButtonPress | gdk::EventType::TouchBegin => panel.begin_gesture(),
                    gdk::EventType::ButtonRelease | gdk::EventType::TouchEnd | gdk::EventType::TouchCancel => {
                        panel.end_gesture()
                    }
                    _ => {}
                }
                glib::Propagation::Proceed
            }
        ));
        scale.add_controller(legacy);

        let mut buttons: Vec<gtk::ToggleButton> = Vec::new();
        for (i, (label, _)) in CHOICES.iter().enumerate() {
            let button = gtk::ToggleButton::with_label(label);
            if let Some(first) = buttons.first() {
                button.set_group(Some(first));
            }
            button.connect_toggled(glib::clone!(#[weak(rename_to = panel)] self, move |b| {
                if b.is_active() {
                    panel.on_aspect_choice(i);
                }
            }));
            imp.aspect_grid.attach(&button, (i % 3) as i32, (i / 3) as i32, 1, 1);
            buttons.push(button);
        }
        imp.aspect_buttons.replace(buttons);
        imp.portrait_button.connect_toggled(glib::clone!(#[weak(rename_to = panel)] self, move |_| {
            panel.on_portrait_toggled();
        }));
    }

    pub fn attach(&self, canvas: &OpticCanvas, overlay: &CropOverlay) {
        let imp = self.imp();
        imp.canvas.set(Some(canvas));
        imp.overlay.set(Some(overlay));
        overlay.set_callback(Box::new(glib::clone!(#[weak(rename_to = panel)] self, move |phase, state| {
            match phase {
                Phase::Begin => panel.begin_gesture(),
                Phase::Update => panel.preview(state),
                Phase::End => panel.end_gesture(),
            }
        })));
    }

    fn canvas(&self) -> Option<OpticCanvas> {
        self.imp().canvas.upgrade()
    }

    fn overlay(&self) -> Option<CropOverlay> {
        self.imp().overlay.upgrade()
    }

    pub fn connect_changed<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("changed", false, move |values| {
            f(&values[0].get::<Self>().unwrap());
            None
        })
    }

    // --- abrir e fechar --------------------------------------------------------

    pub fn is_open(&self) -> bool {
        self.imp().history.borrow().is_some()
    }

    /// Abre o editor sobre a edição atual do canvas (mostrada inteira).
    pub fn open(&self) {
        let (Some(canvas), Some(overlay)) = (self.canvas(), self.overlay()) else { return };
        if canvas.texture().is_none() || self.is_open() {
            return;
        }
        let imp = self.imp();
        let edit = canvas.edit();
        imp.entry.set(Some((edit, canvas.edit_whole())));
        imp.history.replace(Some(History::new(edit)));
        canvas.set_fit_margin(EDITOR_MARGIN);
        canvas.set_edit(edit, true);
        canvas.reset_zoom_now();
        overlay.set_visible(true);
        self.set_visible(true);
        self.sync();
        self.emit_by_name::<()>("changed", &[]);
    }

    /// Fecha o editor. `restore` repõe a edição de antes de abrir (cancelar).
    pub fn close(&self, restore: bool) {
        let imp = self.imp();
        if imp.history.take().is_none() {
            return;
        }
        let entry = imp.entry.take();
        if let Some(overlay) = self.overlay() {
            overlay.set_visible(false);
        }
        self.set_visible(false);
        if let Some(canvas) = self.canvas() {
            canvas.set_fit_margin(0.0);
            if let (true, Some((edit, whole))) = (restore, entry) {
                if canvas.texture().is_some() {
                    canvas.set_edit(edit, whole);
                    canvas.reset_zoom_now();
                }
            }
        }
        self.emit_by_name::<()>("changed", &[]);
    }

    // --- estado e histórico ----------------------------------------------------

    pub fn present(&self) -> Option<EditState> {
        self.imp().history.borrow().as_ref().map(History::present)
    }

    pub fn can_undo(&self) -> bool {
        self.imp().history.borrow().as_ref().is_some_and(History::can_undo)
    }

    pub fn can_redo(&self) -> bool {
        self.imp().history.borrow().as_ref().is_some_and(History::can_redo)
    }

    /// Um passo completo (ou parte do gesto em curso).
    pub fn apply(&self, state: EditState) {
        {
            let mut history = self.imp().history.borrow_mut();
            let Some(history) = history.as_mut() else { return };
            history.apply(state);
        }
        self.show();
        self.emit_by_name::<()>("changed", &[]);
    }

    /// Aplica `f` ao estado atual (ou, durante um gesto, ao do seu início).
    pub fn update(&self, f: impl FnOnce(EditState) -> EditState) {
        if let Some(state) = self.present() {
            self.apply(f(state));
        }
    }

    pub fn begin_gesture(&self) {
        if let Some(history) = self.imp().history.borrow_mut().as_mut() {
            history.begin();
        }
        if let Some(overlay) = self.overlay() {
            overlay.set_grid(true);
        }
    }

    fn preview(&self, state: EditState) {
        if let Some(history) = self.imp().history.borrow_mut().as_mut() {
            history.preview(state);
        }
        self.show();
    }

    pub fn end_gesture(&self) {
        if let Some(history) = self.imp().history.borrow_mut().as_mut() {
            history.end();
        }
        if let Some(overlay) = self.overlay() {
            overlay.set_grid(false);
        }
        self.emit_by_name::<()>("changed", &[]);
    }

    pub fn undo(&self) {
        let done = self.imp().history.borrow_mut().as_mut().is_some_and(History::undo);
        if done {
            self.show();
            self.emit_by_name::<()>("changed", &[]);
        }
    }

    pub fn redo(&self) {
        let done = self.imp().history.borrow_mut().as_mut().is_some_and(History::redo);
        if done {
            self.show();
            self.emit_by_name::<()>("changed", &[]);
        }
    }

    /// Volta à imagem sem edição (um passo, que se pode anular).
    pub fn reset(&self) {
        self.update(|e| EditState::new(e.width, e.height));
    }

    /// Endireitar com `[`/`]`.
    pub fn straighten_by(&self, delta: f64) {
        self.update(|e| e.with_straighten(((e.straighten_deg + delta) / STRAIGHTEN_STEP).round() * STRAIGHTEN_STEP));
    }

    /// Setas: move o recorte; com Shift, redimensiona-o (pixels do ecrã).
    pub fn nudge(&self, dx: f64, dy: f64, resize: bool) {
        if let Some(next) = self.overlay().and_then(|o| o.nudge(dx, dy, resize)) {
            self.apply(next);
        }
    }

    /// Mostra o estado atual no canvas e nos controlos.
    fn show(&self) {
        let (Some(canvas), Some(state)) = (self.canvas(), self.present()) else { return };
        canvas.set_edit(state, true);
        self.sync();
    }

    // --- controlos ---------------------------------------------------------------

    fn on_straighten(&self, value: f64) {
        if self.imp().syncing.get() {
            return;
        }
        let base = {
            let history = self.imp().history.borrow();
            let Some(h) = history.as_ref() else { return };
            // Durante o arrasto, sempre a partir do início: o recorte manual só
            // encolhe e, calculado passo a passo, nunca voltaria a crescer.
            h.group_base().unwrap_or(h.present())
        };
        self.apply(base.with_straighten(value));
    }

    fn aspect_for(&self, index: usize) -> Aspect {
        match CHOICES[index].1 {
            Aspect::Ratio(w, h) if self.imp().portrait_button.is_active() => Aspect::Ratio(h, w),
            other => other,
        }
    }

    fn on_aspect_choice(&self, index: usize) {
        if self.imp().syncing.get() {
            return;
        }
        let aspect = self.aspect_for(index);
        self.update(|e| e.with_aspect(aspect));
    }

    fn on_portrait_toggled(&self) {
        self.update_aspect_labels();
        if self.imp().syncing.get() {
            return;
        }
        let Some(index) = self.active_choice() else { return };
        if matches!(CHOICES[index].1, Aspect::Ratio(w, h) if w != h) {
            let aspect = self.aspect_for(index);
            self.update(|e| e.with_aspect(aspect));
        }
    }

    fn active_choice(&self) -> Option<usize> {
        self.imp().aspect_buttons.borrow().iter().position(|b| b.is_active())
    }

    /// Rótulos e ícone conforme a orientação. Só quando ela muda: mudar o texto
    /// de um botão obriga a refazer o layout da janela (frames perdidos ao
    /// arrastar o deslizador).
    fn update_aspect_labels(&self) {
        let portrait = self.imp().portrait_button.is_active();
        if self.imp().labels_portrait.replace(Some(portrait)) == Some(portrait) {
            return;
        }
        self.imp().portrait_button.set_icon_name(if portrait {
            "orientation-portrait-right-symbolic"
        } else {
            "orientation-landscape-symbolic"
        });
        for (button, (label, aspect)) in self.imp().aspect_buttons.borrow().iter().zip(CHOICES) {
            match aspect {
                Aspect::Ratio(w, h) if w != h && portrait => button.set_label(&format!("{h}:{w}")),
                _ => button.set_label(label),
            }
        }
    }

    /// Controlos ← estado (depois de anular, rodar, espelhar…).
    fn sync(&self) {
        let Some(state) = self.present() else { return };
        let imp = self.imp();
        imp.syncing.set(true);
        if (imp.straighten_scale.value() - state.straighten_deg).abs() > 1e-9 {
            imp.straighten_scale.set_value(state.straighten_deg);
        }
        let deg = if state.straighten_deg.abs() < 0.05 { 0.0 } else { state.straighten_deg };
        let text = format!("{deg:.1}°").replace('.', ",");
        if imp.straighten_value.label() != text {
            imp.straighten_value.set_label(&text);
        }
        // Proporção: a escolha e a orientação correspondentes.
        let (choice, portrait) = match state.aspect {
            Aspect::Ratio(w, h) => {
                let (a, b) = (w.max(h), w.min(h));
                let index = CHOICES.iter().position(|(_, c)| *c == Aspect::Ratio(a, b));
                (index, w < h)
            }
            other => (CHOICES.iter().position(|(_, c)| *c == other), imp.portrait_button.is_active()),
        };
        if imp.portrait_button.is_active() != portrait {
            imp.portrait_button.set_active(portrait);
        }
        self.update_aspect_labels();
        if let Some(button) = choice.and_then(|i| imp.aspect_buttons.borrow().get(i).cloned()) {
            if !button.is_active() {
                button.set_active(true);
            }
        }
        imp.syncing.set(false);
    }

    /// Para testes: escolhe uma proporção do painel pelo rótulo ("4:3", "Livre"…).
    pub fn choose_aspect(&self, label: &str) -> bool {
        let Some(index) = CHOICES.iter().position(|(l, _)| *l == label) else { return false };
        let button = self.imp().aspect_buttons.borrow()[index].clone();
        if button.is_active() {
            self.on_aspect_choice(index);
        } else {
            button.set_active(true);
        }
        true
    }

    pub fn set_portrait(&self, portrait: bool) {
        self.imp().portrait_button.set_active(portrait);
    }

    pub fn straighten_scale(&self) -> gtk::Scale {
        self.imp().straighten_scale.get()
    }
}
