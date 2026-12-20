//! Janela principal: navegação na pasta, OCR, editor (v2) e atalhos.
//! Template em data/ui/window.blp → window.ui (GResource).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, gio, glib};

use crate::canvas::OpticCanvas;
use crate::crop_overlay::CropOverlay;
use crate::edit::EditState;
use crate::editor::{EditorPanel, STRAIGHTEN_STEP};
use crate::export::{self, ExportError, Rendered, Target};
use crate::folder::{list_images, sort_natural, IMAGE_SUFFIXES};
use crate::loader::{ImageLoader, LoadResult};
use crate::ocr::service::OcrService;
use crate::ocr::{OcrOptions, OcrResult};
use crate::ocr_overlay::OcrOverlay;
use crate::preferences::{self, OpticPreferences};
use crate::rename;
use crate::timing_enabled;

const SPINNER_DELAY: Duration = Duration::from_millis(300);
const LOADER_CACHE_SIZE: usize = 2;
/// Passo das setas no editor, em pixels do ecrã.
const NUDGE_PX: f64 = 10.0;
/// Espera depois de uma mudança nas preferências do OCR antes de reler a imagem
/// (o deslizador da confiança muda várias vezes seguidas).
const OCR_SETTINGS_DELAY: Duration = Duration::from_millis(400);

/// O que fazer com o resultado da edição.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExportKind {
    /// Para a área de transferência.
    Clipboard,
    /// `nome (editada).ext` ao lado do original.
    SaveCopy,
    /// Por cima do original (depois de confirmar).
    Replace,
}

enum ExportOutput {
    Image(Rendered),
    Saved(PathBuf),
}

mod imp {
    use super::*;

    #[derive(Default, gtk::CompositeTemplate)]
    #[template(resource = "/io/github/mr0xff/Optic/ui/window.ui")]
    pub struct OpticWindow {
        #[template_child]
        pub header_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub window_title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub title_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub name_entry: TemplateChild<gtk::Entry>,
        #[template_child]
        pub ext_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub editor_title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub zoom_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub canvas: TemplateChild<OpticCanvas>,
        #[template_child]
        pub ocr_overlay: TemplateChild<OcrOverlay>,
        #[template_child]
        pub crop_overlay: TemplateChild<CropOverlay>,
        #[template_child]
        pub editor_panel: TemplateChild<EditorPanel>,
        #[template_child]
        pub export_status: TemplateChild<gtk::Box>,
        #[template_child]
        pub export_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub spinner: TemplateChild<gtk::Widget>,
        #[template_child]
        pub ocr_status: TemplateChild<gtk::Box>,
        #[template_child]
        pub error_page: TemplateChild<adw::StatusPage>,

        pub t0_us: Cell<i64>,
        pub first_frame_logged: Cell<bool>,
        pub nav_start_us: Cell<i64>,
        pub image_id: Cell<u64>,
        pub current: RefCell<Option<PathBuf>>,
        pub folder: RefCell<Vec<PathBuf>>,
        pub index: Cell<isize>,
        pub direction: Cell<isize>,
        pub spinner_source: RefCell<Option<glib::SourceId>>,
        pub loader: RefCell<Option<ImageLoader>>,
        pub settings: RefCell<Option<gio::Settings>>,
        pub ocr_options: RefCell<OcrOptions>,
        pub ocr: RefCell<Option<OcrService>>,
        /// Aumenta a cada serviço de OCR novo: resultados de um serviço antigo
        /// (opções antigas) ainda no canal são ignorados.
        pub ocr_generation: Cell<u64>,
        pub ocr_settings_source: RefCell<Option<glib::SourceId>>,
        /// Imagem cujas caixas estão no overlay.
        pub ocr_image_id: Cell<u64>,
        /// Imagem cuja textura está no canvas.
        pub shown_image_id: Cell<u64>,
        /// Exportação em curso (v2): sinal para a cancelar.
        pub export_cancel: RefCell<Option<Arc<AtomicBool>>>,
        /// O nome do ficheiro está a ser editado no título.
        pub renaming: Cell<bool>,
        /// Rodar e gravar (Ctrl+R fora do editor): um ficheiro a ser gravado e as
        /// rotações ainda por fazer (+1 por quarto de volta à direita, −1 à esquerda).
        pub rotating: Cell<bool>,
        pub rotate_queue: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for OpticWindow {
        const NAME: &'static str = "OpticWindow";
        type Type = super::OpticWindow;
        type ParentType = adw::ApplicationWindow;

        fn class_init(klass: &mut Self::Class) {
            OpticCanvas::ensure_type();
            OcrOverlay::ensure_type();
            CropOverlay::ensure_type();
            EditorPanel::ensure_type();
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for OpticWindow {}
    impl WidgetImpl for OpticWindow {}
    impl WindowImpl for OpticWindow {}
    impl ApplicationWindowImpl for OpticWindow {}
    impl AdwApplicationWindowImpl for OpticWindow {}
}

glib::wrapper! {
    pub struct OpticWindow(ObjectSubclass<imp::OpticWindow>)
        @extends adw::ApplicationWindow, gtk::ApplicationWindow, gtk::Window, gtk::Widget,
        @implements gio::ActionGroup, gio::ActionMap, gtk::Accessible, gtk::Buildable,
                    gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

fn set_accels(app: &adw::Application, action: &str, accels: &[&str]) {
    app.set_accels_for_action(action, accels);
}

impl OpticWindow {
    /// `settings`: o GSettings da aplicação; sem ele o OCR usa as opções por
    /// omissão e as Preferências ficam desativadas.
    pub fn new(app: &adw::Application, t0_us: i64, settings: Option<gio::Settings>) -> Self {
        let win: Self = glib::Object::builder().property("application", app).build();
        let imp = win.imp();
        imp.t0_us.set(t0_us);
        imp.index.set(-1);
        imp.direction.set(1);
        if let Some(settings) = &settings {
            imp.ocr_options.replace(preferences::read_options(settings));
            settings.connect_changed(None, glib::clone!(#[weak] win, move |_, key| {
                if preferences::is_ocr_key(key) {
                    win.on_ocr_settings_changed();
                }
            }));
        }
        imp.settings.replace(settings);
        win.setup(app);
        win
    }

    fn setup(&self, app: &adw::Application) {
        let imp = self.imp();
        imp.ocr_overlay.attach(&imp.canvas);
        imp.ocr_overlay.connect_selection_changed(glib::clone!(#[weak(rename_to = win)] self, move |_| {
            win.update_text_actions();
        }));
        imp.canvas.connect_transform_changed(glib::clone!(#[weak(rename_to = win)] self, move |_| {
            win.update_zoom_label();
        }));
        imp.canvas.connect_navigate(glib::clone!(#[weak(rename_to = win)] self, move |_, delta| {
            if !win.is_editing() {
                win.step(delta as isize);
            }
        }));
        imp.crop_overlay.attach(&imp.canvas);
        imp.editor_panel.attach(&imp.canvas, &imp.crop_overlay);
        imp.editor_panel.connect_changed(glib::clone!(#[weak(rename_to = win)] self, move |_| {
            win.update_edit_actions();
        }));
        self.setup_editor_keys();
        self.setup_rename();

        // Carregador: os resultados entram com prioridade HIGH_IDLE (100), antes do
        // redesenho (120), para a textura aparecer já no próximo frame.
        let (loader, receiver) = ImageLoader::new(LOADER_CACHE_SIZE);
        imp.loader.replace(Some(loader));
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local_with_priority(glib::Priority::HIGH_IDLE, async move {
            while let Ok(result) = receiver.recv().await {
                let Some(win) = weak.upgrade() else { break };
                win.on_loaded(result);
            }
        });

        self.setup_actions(app);
        self.connect_map(|_| crate::mark("janela mapeada"));

        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        drop.connect_drop(glib::clone!(
            #[weak(rename_to = win)] self,
            #[upgrade_or] false,
            move |_, value, _, _| {
                if win.is_editing() {
                    return false;
                }
                let Ok(list) = value.get::<gdk::FileList>() else { return false };
                match list.files().first() {
                    Some(file) => {
                        win.open_file(file);
                        true
                    }
                    None => false,
                }
            }
        ));
        self.add_controller(drop);

        self.update_navigation();
        self.update_zoom_label();
        self.update_text_actions();
        self.update_edit_actions();
    }

    fn setup_actions(&self, app: &adw::Application) {
        let canvas = self.imp().canvas.get();
        let simple = |name: &'static str, f: Box<dyn Fn(&Self)>| {
            gio::ActionEntry::builder(name).activate(move |win: &Self, _, _| f(win)).build()
        };
        let c1 = canvas.clone();
        let c2 = canvas.clone();
        let c3 = canvas.clone();
        let c4 = canvas.clone();
        self.add_action_entries([
            simple("open", Box::new(|w| w.on_open())),
            simple("close", Box::new(|w| w.close())),
            simple("previous", Box::new(|w| w.step(-1))),
            simple("next", Box::new(|w| w.step(1))),
            simple("first", Box::new(|w| w.go_to(0))),
            simple("last", Box::new(|w| w.go_to(w.imp().folder.borrow().len() as isize - 1))),
            simple("zoom-in", Box::new(move |_| c1.zoom_in())),
            simple("zoom-out", Box::new(move |_| c2.zoom_out())),
            simple("zoom-reset", Box::new(move |_| c3.reset_zoom())),
            simple("zoom-original", Box::new(move |_| c4.zoom_original(None))),
            simple("zoom-toggle", Box::new(|w| {
                let canvas = &w.imp().canvas;
                if canvas.is_fit() { canvas.zoom_original(None) } else { canvas.reset_zoom() }
            })),
            // Ctrl+C: no editor copia a imagem recortada; no modo texto com uma
            // seleção, o texto; senão, a imagem como se vê.
            simple("copy", Box::new(|w| {
                if w.is_editing() {
                    w.export_edit(ExportKind::Clipboard);
                } else if w.has_text_selection() {
                    w.copy(w.imp().ocr_overlay.selected_text());
                } else {
                    w.copy_image();
                }
            })),
            simple("copy-all", Box::new(|w| w.copy(w.imp().ocr_overlay.all_text()))),
            simple("select-all", Box::new(|w| w.imp().ocr_overlay.select_all())),
            simple("clear-selection", Box::new(|w| w.imp().ocr_overlay.clear_selection())),
            simple("escape", Box::new(|w| {
                if w.is_renaming() {
                    w.finish_rename();
                } else if w.is_exporting() {
                    w.cancel_export();
                } else if w.is_editing() {
                    w.close_editor(true);
                } else {
                    w.imp().ocr_overlay.clear_selection();
                }
            })),
            simple("edit", Box::new(|w| w.open_editor())),
            simple("preferences", Box::new(|w| w.show_preferences())),
            simple("rename", Box::new(|w| w.start_rename())),
            simple("edit-copy", Box::new(|w| w.export_edit(ExportKind::Clipboard))),
            simple("edit-save-copy", Box::new(|w| w.export_edit(ExportKind::SaveCopy))),
            simple("edit-save-replace", Box::new(|w| w.confirm_replace())),
            simple("export-cancel", Box::new(|w| w.cancel_export())),
            simple("edit-cancel", Box::new(|w| w.close_editor(true))),
            simple("edit-undo", Box::new(|w| w.imp().editor_panel.undo())),
            simple("edit-redo", Box::new(|w| w.imp().editor_panel.redo())),
            simple("edit-reset", Box::new(|w| w.imp().editor_panel.reset())),
            // Ctrl+R / Ctrl+Shift+R: no editor roda a edição; fora dele roda a foto e grava-a.
            simple("rotate-cw", Box::new(|w| w.rotate(true))),
            simple("rotate-ccw", Box::new(|w| w.rotate(false))),
            simple("edit-rotate-cw", Box::new(|w| w.imp().editor_panel.update(|e| e.rotate_cw()))),
            simple("edit-rotate-ccw", Box::new(|w| w.imp().editor_panel.update(|e| e.rotate_ccw()))),
            simple("edit-flip-h", Box::new(|w| w.imp().editor_panel.update(|e| e.flip_horizontal()))),
            simple("edit-flip-v", Box::new(|w| w.imp().editor_panel.update(|e| e.flip_vertical()))),
            simple("edit-straighten-less", Box::new(|w| w.imp().editor_panel.straighten_by(-STRAIGHTEN_STEP))),
            simple("edit-straighten-more", Box::new(|w| w.imp().editor_panel.straighten_by(STRAIGHTEN_STEP))),
            gio::ActionEntry::builder("text-mode")
                .state(false.to_variant())
                .change_state(|win: &Self, action, value| {
                    if let Some(value) = value {
                        action.set_state(value);
                        win.on_text_mode(value.get::<bool>().unwrap_or(false));
                    }
                })
                .build(),
        ]);

        set_accels(app, "win.open", &["<primary>o"]);
        set_accels(app, "win.preferences", &["<primary>comma"]);
        self.action("preferences").set_enabled(self.imp().settings.borrow().is_some());
        set_accels(app, "win.close", &["<primary>w"]);
        set_accels(app, "win.previous", &["Left", "Page_Up"]);
        set_accels(app, "win.next", &["Right", "Page_Down"]);
        set_accels(app, "win.first", &["Home"]);
        set_accels(app, "win.last", &["End"]);
        set_accels(app, "win.zoom-in", &["plus", "equal", "KP_Add", "<primary>plus", "<primary>equal"]);
        set_accels(app, "win.zoom-out", &["minus", "KP_Subtract", "<primary>minus"]);
        set_accels(app, "win.zoom-reset", &["0", "KP_0", "<primary>0"]);
        set_accels(app, "win.zoom-original", &["1", "KP_1"]);
        set_accels(app, "win.text-mode", &["<primary>t"]);
        set_accels(app, "win.copy", &["<primary>c", "<primary>Insert"]);
        set_accels(app, "win.copy-all", &["<primary><shift>c"]);
        set_accels(app, "win.select-all", &["<primary>a"]);
        // Escape: cancela o editor ou limpa a seleção de texto.
        set_accels(app, "win.escape", &["Escape"]);
        set_accels(app, "win.edit", &["<primary>e"]);
        set_accels(app, "win.rename", &["F2"]);
        set_accels(app, "win.edit-save-copy", &["<primary>s"]);
        set_accels(app, "win.edit-undo", &["<primary>z"]);
        set_accels(app, "win.edit-redo", &["<primary><shift>z", "<primary>y"]);
        set_accels(app, "win.rotate-cw", &["<primary>r"]);
        set_accels(app, "win.rotate-ccw", &["<primary><shift>r"]);
        set_accels(app, "win.edit-straighten-less", &["bracketleft"]);
        set_accels(app, "win.edit-straighten-more", &["bracketright"]);
    }

    fn action(&self, name: &str) -> gio::SimpleAction {
        self.lookup_action(name).and_downcast::<gio::SimpleAction>().expect("ação em falta")
    }

    // --- abrir e navegar ---------------------------------------------------

    pub fn open_file(&self, file: &gio::File) {
        let Some(path) = file.path() else {
            self.toast("Só são suportados ficheiros locais");
            return;
        };
        let imp = self.imp();
        imp.folder.replace(vec![path.clone()]);
        imp.index.set(0);
        self.load(&path);
        // A pasta é lida depois de pedir a imagem, numa thread: numa pasta com
        // milhares de ficheiros isto não pode atrasar o primeiro frame.
        let weak = self.downgrade();
        glib::spawn_future_local(async move {
            let scan_path = path.clone();
            let entries = gio::spawn_blocking(move || {
                let mut entries = scan_path.parent().map(|p| list_images(p).unwrap_or_default()).unwrap_or_default();
                if !entries.contains(&scan_path) {
                    entries.push(scan_path);
                    sort_natural(&mut entries);
                }
                entries
            })
            .await
            .unwrap_or_default();
            if let Some(win) = weak.upgrade() {
                win.on_folder_scanned(&path, entries);
            }
        });
    }

    fn on_folder_scanned(&self, path: &Path, entries: Vec<PathBuf>) {
        let imp = self.imp();
        let current = imp.current.borrow().clone();
        let Some(current) = current else { return };
        if current.parent() != path.parent() {
            return; // entretanto abriu-se outra pasta
        }
        let index = entries.iter().position(|p| *p == current).unwrap_or(0);
        imp.folder.replace(entries);
        imp.index.set(index as isize);
        self.update_navigation();
        self.preload_neighbour();
    }

    fn step(&self, delta: isize) {
        self.go_to(self.imp().index.get() + delta);
    }

    fn go_to(&self, index: isize) {
        let imp = self.imp();
        let len = imp.folder.borrow().len() as isize;
        if len == 0 || index < 0 || index >= len || index == imp.index.get() {
            return;
        }
        imp.direction.set(if index > imp.index.get() { 1 } else { -1 });
        imp.index.set(index);
        imp.nav_start_us.set(glib::monotonic_time());
        let path = imp.folder.borrow()[index as usize].clone();
        self.load(&path);
    }

    fn load(&self, path: &Path) {
        let imp = self.imp();
        imp.image_id.set(imp.image_id.get() + 1);
        imp.current.replace(Some(path.to_path_buf()));
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.finish_rename();
        imp.window_title.set_title(&name);
        self.set_title(Some(&name));
        self.update_navigation();
        self.update_edit_actions();
        self.cancel_spinner();
        let id = glib::timeout_add_local_once(SPINNER_DELAY, glib::clone!(#[weak(rename_to = win)] self, move || {
            win.imp().spinner_source.take();
            win.imp().spinner.set_visible(true);
        }));
        imp.spinner_source.replace(Some(id));
        if let Some(loader) = imp.loader.borrow().as_ref() {
            loader.load(imp.image_id.get(), path);
        }
    }

    fn on_loaded(&self, result: LoadResult) {
        let imp = self.imp();
        if result.image_id != imp.image_id.get() {
            return; // imagem obsoleta
        }
        if !imp.first_frame_logged.get() {
            crate::mark("textura entregue à janela");
        }
        self.cancel_spinner();
        // Outra imagem (abrir ficheiro): o editor fecha sem guardar.
        self.close_editor(false);
        let Some(texture) = result.texture.as_ref() else {
            imp.canvas.set_texture(None, 1);
            imp.shown_image_id.set(0);
            self.set_ocr_busy(false);
            imp.error_page.set_description(Some(&glib::markup_escape_text(result.error.as_deref().unwrap_or(""))));
            imp.stack.set_visible_child_name("error");
            self.update_edit_actions();
            return;
        };
        imp.canvas.set_texture(Some(texture), result.orientation);
        imp.shown_image_id.set(result.image_id);
        imp.ocr_overlay.set_boxes(&Default::default());
        imp.ocr_image_id.set(0);
        imp.stack.set_visible_child_name("image");
        self.update_edit_actions();
        self.preload_neighbour();
        if self.text_mode_enabled() {
            self.request_ocr();
        }

        if !imp.first_frame_logged.get() {
            imp.first_frame_logged.set(true);
            // Regra 5: o OCR só é carregado depois de a imagem estar no ecrã.
            self.run_after_paint(glib::clone!(#[weak(rename_to = win)] self, move || {
                glib::idle_add_local_once(move || {
                    win.ensure_ocr();
                });
            }));
            if imp.t0_us.get() != 0 {
                self.report_after_paint(imp.t0_us.get(), "primeiro frame com imagem", &result);
            }
        } else if imp.nav_start_us.get() != 0 {
            self.report_after_paint(imp.nav_start_us.get(), "imagem seguinte", &result);
            imp.nav_start_us.set(0);
        }
    }

    fn preload_neighbour(&self) {
        let imp = self.imp();
        let next = imp.index.get() + imp.direction.get();
        let folder = imp.folder.borrow();
        if next >= 0 && (next as usize) < folder.len() {
            if let Some(loader) = imp.loader.borrow().as_ref() {
                loader.preload(&folder[next as usize]);
            }
        }
    }

    fn cancel_spinner(&self) {
        let imp = self.imp();
        if let Some(id) = imp.spinner_source.take() {
            id.remove();
        }
        imp.spinner.set_visible(false);
    }

    fn update_navigation(&self) {
        let imp = self.imp();
        let len = imp.folder.borrow().len() as isize;
        let index = imp.index.get();
        // No editor não se muda de imagem: as setas movem o recorte.
        let free = !self.is_editing() && !self.is_renaming();
        self.action("previous").set_enabled(free && index > 0);
        self.action("next").set_enabled(free && index >= 0 && index < len - 1);
        self.action("first").set_enabled(free && index > 0);
        self.action("last").set_enabled(free && index >= 0 && index < len - 1);
        if len > 1 {
            imp.window_title.set_subtitle(&format!("{} / {}", index + 1, len));
        } else {
            imp.window_title.set_subtitle("");
        }
    }

    // --- medições (meta da Fase 1) -----------------------------------------

    /// Chama `f` depois do próximo frame pintado (espera pelo map se preciso).
    fn run_after_paint<F: FnOnce() + 'static>(&self, f: F) {
        let f = RefCell::new(Some(f));
        match self.frame_clock() {
            Some(clock) => {
                let handler: std::rc::Rc<RefCell<Option<glib::SignalHandlerId>>> = Default::default();
                let h = handler.clone();
                let id = clock.connect_after_paint(move |clock| {
                    if let Some(id) = h.borrow_mut().take() {
                        clock.disconnect(id);
                    }
                    if let Some(f) = f.borrow_mut().take() {
                        f();
                    }
                });
                handler.replace(Some(id));
            }
            None => {
                let handler: std::rc::Rc<RefCell<Option<glib::SignalHandlerId>>> = Default::default();
                let h = handler.clone();
                let id = self.connect_map(move |win| {
                    if let Some(id) = h.borrow_mut().take() {
                        win.disconnect(id);
                    }
                    if let Some(f) = f.borrow_mut().take() {
                        win.run_after_paint(f);
                    }
                });
                handler.replace(Some(id));
            }
        }
    }

    fn report_after_paint(&self, start_us: i64, label: &'static str, result: &LoadResult) {
        if !timing_enabled() {
            return;
        }
        let (decode_ms, path) = (result.decode_ms, result.path.clone());
        let size = result.texture.as_ref().map(|t| (t.width(), t.height())).unwrap_or_default();
        self.run_after_paint(move || {
            let elapsed_ms = (glib::monotonic_time() - start_us) as f64 / 1000.0;
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            eprintln!(
                "optic: {label} em {elapsed_ms:.1} ms (decodificação {decode_ms:.1} ms, {}×{}, {name})",
                size.0, size.1
            );
        });
    }

    // --- zoom --------------------------------------------------------------

    fn update_zoom_label(&self) {
        let imp = self.imp();
        let has_image = imp.canvas.texture().is_some();
        imp.zoom_button.set_visible(has_image);
        if has_image {
            imp.zoom_button.set_label(&format!("{}%", (imp.canvas.scale() * 100.0).round()));
        }
    }

    // --- abrir ficheiros ---------------------------------------------------

    fn on_open(&self) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Imagens"));
        for suffix in IMAGE_SUFFIXES {
            filter.add_suffix(suffix);
        }
        filter.add_mime_type("image/*");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder().title("Abrir imagem").filters(&filters).build();
        if let Some(parent) = self.imp().current.borrow().as_ref().and_then(|p| p.parent()) {
            dialog.set_initial_folder(Some(&gio::File::for_path(parent)));
        }
        dialog.open(Some(self), gio::Cancellable::NONE, glib::clone!(#[weak(rename_to = win)] self, move |res| {
            if let Ok(file) = res {
                win.open_file(&file);
            }
        }));
    }

    // --- modo texto (Fase 2) -----------------------------------------------

    fn text_mode_enabled(&self) -> bool {
        self.action("text-mode").state().and_then(|v| v.get::<bool>()).unwrap_or(false)
    }

    fn ensure_ocr(&self) {
        let imp = self.imp();
        if imp.ocr.borrow().is_some() {
            return;
        }
        let (service, receiver) = OcrService::new(imp.ocr_options.borrow().clone(), None);
        imp.ocr.replace(Some(service));
        let generation = imp.ocr_generation.get() + 1;
        imp.ocr_generation.set(generation);
        let weak = self.downgrade();
        glib::spawn_future_local(async move {
            while let Ok(result) = receiver.recv().await {
                let Some(win) = weak.upgrade() else { break };
                if win.imp().ocr_generation.get() != generation {
                    break; // as opções mudaram: este serviço já foi largado
                }
                win.on_ocr_result(result);
            }
        });
    }

    fn show_preferences(&self) {
        let Some(settings) = self.imp().settings.borrow().clone() else { return };
        OpticPreferences::new(&settings).present(Some(self));
    }

    /// As opções do OCR mudaram no GSettings (Preferências ou `gsettings`):
    /// espera um pouco e aplica-as.
    fn on_ocr_settings_changed(&self) {
        let imp = self.imp();
        if let Some(source) = imp.ocr_settings_source.take() {
            source.remove();
        }
        let source = glib::timeout_add_local_once(OCR_SETTINGS_DELAY, glib::clone!(#[weak(rename_to = win)] self, move || {
            win.imp().ocr_settings_source.take();
            win.apply_ocr_settings();
        }));
        imp.ocr_settings_source.replace(Some(source));
    }

    /// Larga o serviço de OCR (interrompe o que está a correr) e, com o modo
    /// texto ligado, relê a imagem aberta com as opções novas.
    fn apply_ocr_settings(&self) {
        let imp = self.imp();
        let Some(settings) = imp.settings.borrow().clone() else { return };
        let options = preferences::read_options(&settings);
        if *imp.ocr_options.borrow() == options {
            return;
        }
        if timing_enabled() {
            eprintln!("optic: opções do OCR: {options:?}");
        }
        imp.ocr_options.replace(options);
        imp.ocr_generation.set(imp.ocr_generation.get() + 1);
        drop(imp.ocr.take());
        self.forget_ocr();
    }

    fn on_text_mode(&self, enabled: bool) {
        let imp = self.imp();
        imp.ocr_overlay.set_visible(enabled);
        self.update_text_actions();
        if enabled {
            self.request_ocr();
        } else {
            self.set_ocr_busy(false);
            if let Some(ocr) = imp.ocr.borrow().as_ref() {
                ocr.cancel();
            }
        }
    }

    fn request_ocr(&self) {
        let imp = self.imp();
        let shown = imp.shown_image_id.get();
        let Some(path) = imp.current.borrow().clone() else { return };
        if shown == 0 || imp.ocr_image_id.get() == shown {
            return; // sem imagem, ou as caixas desta imagem já estão no overlay
        }
        self.set_ocr_busy(true);
        self.ensure_ocr();
        if let Some(ocr) = imp.ocr.borrow().as_ref() {
            ocr.request(shown, &path);
        }
    }

    fn on_ocr_result(&self, result: OcrResult) {
        let imp = self.imp();
        if result.image_id != imp.shown_image_id.get() {
            return; // resultado de uma imagem que já não está aberta (regra 6)
        }
        self.set_ocr_busy(false);
        imp.ocr_image_id.set(result.image_id);
        imp.ocr_overlay.set_boxes(&result.boxes);
        if timing_enabled() {
            let origin = if result.cached { "cache".to_string() } else { format!("{:.0} ms", result.elapsed_ms) };
            eprintln!("optic: OCR com {} palavras ({origin})", result.boxes.len());
        }
        if !self.text_mode_enabled() {
            return;
        }
        if let Some(err) = &result.error {
            self.toast(&format!("Não foi possível reconhecer o texto: {err}"));
        } else if result.boxes.is_empty() {
            self.toast("Não foi encontrado texto nesta imagem");
        }
    }

    fn set_ocr_busy(&self, busy: bool) {
        self.imp().ocr_status.set_visible(busy && self.text_mode_enabled());
    }

    // --- seleção e cópia (Fase 3) ---------------------------------------------

    fn has_text_selection(&self) -> bool {
        let overlay = &self.imp().ocr_overlay;
        overlay.is_active() && overlay.has_selection()
    }

    fn update_text_actions(&self) {
        let imp = self.imp();
        let overlay = &imp.ocr_overlay;
        // A mudar o nome, Ctrl+A e Ctrl+C são do campo de texto.
        let renaming = self.is_renaming();
        let active = overlay.is_active() && !renaming;
        let selected = active && overlay.has_selection();
        let idle = !self.is_exporting();
        let can_copy_edit = self.is_editing() && idle;
        let has_image = imp.shown_image_id.get() != 0 && imp.canvas.texture().is_some();
        let can_copy_image = has_image && !self.is_editing() && !renaming && idle;
        self.action("copy").set_enabled(selected || can_copy_edit || can_copy_image);
        self.action("copy-all").set_enabled(active);
        self.action("select-all").set_enabled(active);
        self.action("clear-selection").set_enabled(selected);
    }

    /// Ctrl+C no visualizador: a imagem inteira como se vê, com a orientação
    /// EXIF aplicada. Sem rotação EXIF a textura mostrada serve tal como está;
    /// com ela, a imagem é rodada fora da thread da UI pelo exportador.
    fn copy_image(&self) {
        let imp = self.imp();
        let Some(texture) = imp.canvas.texture() else { return };
        let (w, h) = imp.canvas.image_size();
        if imp.canvas.orientation() == 1 {
            self.clipboard().set_texture(&texture);
            self.toast(&format!("Imagem copiada ({w} × {h})"));
        } else {
            self.export_with(ExportKind::Clipboard, EditState::new(w as f64, h as f64));
        }
    }

    fn copy(&self, text: String) {
        if text.is_empty() {
            return;
        }
        self.clipboard().set_text(&text);
        let words = text.split_whitespace().count();
        self.toast(&if words == 1 { "Copiada 1 palavra".to_string() } else { format!("Copiadas {words} palavras") });
    }

    // --- editor (v2) ----------------------------------------------------------

    pub fn is_editing(&self) -> bool {
        self.imp().editor_panel.is_open()
    }

    pub fn open_editor(&self) {
        let imp = self.imp();
        if self.is_editing() || imp.shown_image_id.get() == 0 || imp.canvas.texture().is_none() {
            return;
        }
        let start_us = glib::monotonic_time();
        // O modo texto desliga-se no editor.
        if self.text_mode_enabled() {
            self.action("text-mode").change_state(&false.to_variant());
        }
        imp.editor_panel.open();
        imp.editor_title.set_subtitle(&imp.window_title.title());
        imp.header_stack.set_visible_child_name("editor");
        self.update_navigation();
        self.update_edit_actions();
        if timing_enabled() {
            self.run_after_paint(move || {
                eprintln!("optic: editor aberto em {:.1} ms", (glib::monotonic_time() - start_us) as f64 / 1000.0);
            });
        }
    }

    /// Fecha o editor; `restore` repõe a imagem como estava (cancelar).
    pub fn close_editor(&self, restore: bool) {
        let imp = self.imp();
        if !self.is_editing() {
            return;
        }
        imp.editor_panel.close(restore);
        imp.header_stack.set_visible_child_name("viewer");
        self.update_navigation();
        self.update_edit_actions();
    }

    fn update_edit_actions(&self) {
        let imp = self.imp();
        let busy = self.is_exporting();
        let editing = self.is_editing();
        let has_image = imp.shown_image_id.get() != 0 && imp.canvas.texture().is_some();
        let renaming = self.is_renaming();
        let rotating = self.is_rotating();
        self.action("edit").set_enabled(has_image && !editing && !renaming && !rotating);
        self.action("rename").set_enabled(imp.current.borrow().is_some() && !editing && !renaming && !rotating);
        let can_rotate = if editing { !busy } else { has_image && !renaming };
        self.action("rotate-cw").set_enabled(can_rotate);
        self.action("rotate-ccw").set_enabled(can_rotate);
        self.action("text-mode").set_enabled(!editing);
        self.action("open").set_enabled(!editing);
        // A exportar: a edição fica parada (o zoom continua).
        let edit_ok = editing && !busy;
        for name in [
            "edit-cancel", "edit-reset", "edit-rotate-cw", "edit-rotate-ccw", "edit-flip-h", "edit-flip-v",
            "edit-straighten-less", "edit-straighten-more", "edit-copy", "edit-save-copy",
        ] {
            self.action(name).set_enabled(edit_ok);
        }
        let replace_ok = imp.current.borrow().as_deref().is_some_and(export::can_replace);
        self.action("edit-save-replace").set_enabled(edit_ok && replace_ok);
        self.action("export-cancel").set_enabled(busy);
        self.action("edit-undo").set_enabled(edit_ok && imp.editor_panel.can_undo());
        self.action("edit-redo").set_enabled(edit_ok && imp.editor_panel.can_redo());
        imp.editor_panel.set_sensitive(!busy);
        imp.crop_overlay.set_locked(busy);
        self.update_text_actions();
    }

    /// Setas no editor: movem o recorte; com Shift, redimensionam-no. Na fase de
    /// captura, para os botões do painel não as usarem para mudar o foco; o
    /// deslizador com foco continua a recebê-las.
    fn setup_editor_keys(&self) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = win)] self,
            #[upgrade_or] glib::Propagation::Proceed,
            move |_, key, _, state| {
                if !win.is_editing() {
                    return glib::Propagation::Proceed;
                }
                let on_scale = gtk::prelude::GtkWindowExt::focus(&win)
                    .is_some_and(|f| f.is::<gtk::Scale>() || f.ancestor(gtk::Scale::static_type()).is_some());
                let (dx, dy) = match key {
                    gdk::Key::Left | gdk::Key::KP_Left => (-NUDGE_PX, 0.0),
                    gdk::Key::Right | gdk::Key::KP_Right => (NUDGE_PX, 0.0),
                    gdk::Key::Up | gdk::Key::KP_Up => (0.0, -NUDGE_PX),
                    gdk::Key::Down | gdk::Key::KP_Down => (0.0, NUDGE_PX),
                    _ => return glib::Propagation::Proceed,
                };
                if on_scale || state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK) {
                    return glib::Propagation::Proceed;
                }
                win.imp().editor_panel.nudge(dx, dy, state.contains(gdk::ModifierType::SHIFT_MASK));
                glib::Propagation::Stop
            }
        ));
        self.add_controller(keys);
    }

    // --- rodar e gravar ---------------------------------------------------------

    /// Ctrl+R (`cw`) / Ctrl+Shift+R. No editor roda a edição (desfaz-se com
    /// Ctrl+Z); no visualizador roda a foto 90° e grava logo o ficheiro, como o
    /// Fotos do Windows.
    pub fn rotate(&self, cw: bool) {
        let imp = self.imp();
        if self.is_editing() {
            imp.editor_panel.update(|e| if cw { e.rotate_cw() } else { e.rotate_ccw() });
            return;
        }
        if imp.shown_image_id.get() == 0 || imp.current.borrow().is_none() {
            return;
        }
        imp.rotate_queue.set(imp.rotate_queue.get() + if cw { 1 } else { -1 });
        if !imp.rotating.get() {
            self.next_rotation();
        }
    }

    pub fn is_rotating(&self) -> bool {
        self.imp().rotating.get() || self.imp().rotate_queue.get() != 0
    }

    /// Grava um quarto de volta da fila, numa thread; no fim passa ao seguinte.
    fn next_rotation(&self) {
        let imp = self.imp();
        let queue = imp.rotate_queue.get();
        let Some(path) = imp.current.borrow().clone() else { return };
        if queue == 0 {
            return;
        }
        let cw = queue > 0;
        imp.rotate_queue.set(queue - if cw { 1 } else { -1 });
        imp.rotating.set(true);
        self.update_edit_actions();
        let image_id = imp.shown_image_id.get();
        let start_us = glib::monotonic_time();
        glib::spawn_future_local(glib::clone!(#[weak(rename_to = win)] self, async move {
            let job = path.clone();
            let result = gio::spawn_blocking(move || export::rotate_file(&job, cw, &AtomicBool::new(false)))
                .await
                .unwrap_or_else(|_| Err(ExportError::Failed("a gravação terminou de forma inesperada".into())));
            if timing_enabled() {
                eprintln!("optic: rodada e gravada em {:.0} ms", (glib::monotonic_time() - start_us) as f64 / 1000.0);
            }
            win.on_rotated(image_id, &path, result);
        }));
    }

    fn on_rotated(&self, image_id: u64, path: &Path, result: Result<export::Rotated, ExportError>) {
        let imp = self.imp();
        imp.rotating.set(false);
        // Entretanto mudou-se de imagem: o ficheiro já está gravado, o ecrã não muda.
        let same = image_id == imp.shown_image_id.get() && imp.current.borrow().as_deref() == Some(path);
        if !same {
            imp.rotate_queue.set(0);
        }
        match result {
            Ok(export::Rotated::Orientation(orientation)) if same => {
                // A textura carregada é o ficheiro sem orientação: basta a nova.
                let texture = imp.canvas.texture();
                imp.canvas.set_texture(texture.as_ref(), orientation);
                self.forget_ocr();
            }
            // Os píxeis mudaram: lê-se de novo, mas só depois das voltas em fila.
            Ok(export::Rotated::Pixels) if same && imp.rotate_queue.get() == 0 => self.load(path),
            Ok(_) => {}
            Err(e) => {
                imp.rotate_queue.set(0);
                let msg = match e {
                    ExportError::Failed(m) => m,
                    ExportError::Cancelled => "cancelado".into(),
                };
                self.toast(&format!("Não foi possível rodar a imagem: {msg}"));
            }
        }
        self.update_edit_actions();
        if imp.rotate_queue.get() != 0 {
            self.next_rotation();
        }
    }

    /// As caixas do OCR deixam de servir (a imagem rodou): pede-se outra vez.
    fn forget_ocr(&self) {
        let imp = self.imp();
        imp.ocr_overlay.set_boxes(&Default::default());
        imp.ocr_image_id.set(0);
        if self.text_mode_enabled() {
            self.request_ocr();
        }
    }

    // --- mudar o nome -----------------------------------------------------------

    pub fn is_renaming(&self) -> bool {
        self.imp().renaming.get()
    }

    fn setup_rename(&self) {
        let imp = self.imp();
        imp.name_entry.connect_activate(glib::clone!(#[weak(rename_to = win)] self, move |_| {
            win.commit_rename(true);
        }));
        imp.name_entry.connect_changed(|entry| entry.remove_css_class("error"));
        // Sair do campo (clicar na imagem, mudar de janela) confirma, como no Fotos.
        let focus = gtk::EventControllerFocus::new();
        focus.connect_leave(glib::clone!(#[weak(rename_to = win)] self, move |_| {
            if win.is_renaming() {
                win.commit_rename(false);
            }
        }));
        imp.name_entry.add_controller(focus);
        // A imagem não recebe o foco: um clique fora do campo também confirma.
        let click = gtk::GestureClick::new();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        click.connect_pressed(glib::clone!(#[weak(rename_to = win)] self, move |_, _, x, y| {
            win.rename_click_at(x, y);
        }));
        self.add_controller(click);
    }

    /// Clique em (x, y) da janela: fora do campo do nome, confirma-o.
    pub fn rename_click_at(&self, x: f64, y: f64) {
        if !self.is_renaming() {
            return;
        }
        let entry = self.imp().name_entry.get();
        let inside = self.pick(x, y, gtk::PickFlags::DEFAULT).is_some_and(|w| w == entry || w.is_ancestor(&entry));
        if !inside {
            self.commit_rename(false);
        }
    }

    /// Mostra o campo com o nome sem a extensão, todo selecionado.
    pub fn start_rename(&self) {
        let imp = self.imp();
        let Some(path) = imp.current.borrow().clone() else { return };
        if self.is_renaming() || self.is_editing() {
            return;
        }
        let (stem, ext) = rename::split_name(&path);
        imp.name_entry.set_text(&stem);
        // Mínimo pequeno (janelas estreitas); a largura preferida acompanha o nome.
        imp.name_entry.set_width_chars(5);
        imp.name_entry.set_max_width_chars((stem.chars().count() as i32 + 1).clamp(6, 32));
        imp.ext_label.set_label(&ext);
        imp.ext_label.set_visible(!ext.is_empty());
        imp.renaming.set(true);
        self.update_rename_actions();
        imp.title_stack.set_visible_child_name("rename");
        imp.name_entry.grab_focus();
        imp.name_entry.select_region(0, -1);
    }

    /// Volta a mostrar o título, sem mudar nada.
    pub fn finish_rename(&self) {
        let imp = self.imp();
        if !imp.renaming.replace(false) {
            return;
        }
        imp.name_entry.remove_css_class("error");
        imp.title_stack.set_visible_child_name("title");
        self.update_rename_actions();
        imp.canvas.grab_focus();
    }

    /// Muda o nome para o texto do campo. Com erro, `keep_open` deixa o campo
    /// aberto (Enter) para corrigir; senão (o foco saiu) desiste.
    pub fn commit_rename(&self, keep_open: bool) {
        let imp = self.imp();
        let Some(path) = imp.current.borrow().clone() else { return };
        let stem = imp.name_entry.text();
        // A chave antiga só se calcula enquanto o ficheiro ainda tem o nome antigo.
        let ocr_key = imp.ocr.borrow().as_ref().and_then(|ocr| ocr.key_for(&path));
        match rename::rename_keep_extension(&path, &stem) {
            Ok(new_path) => {
                self.finish_rename();
                if new_path != path {
                    self.on_renamed(&path, &new_path, ocr_key);
                }
            }
            Err(e) => {
                self.toast(&e.to_string());
                if keep_open {
                    imp.name_entry.add_css_class("error");
                    imp.name_entry.grab_focus();
                } else {
                    self.finish_rename();
                }
            }
        }
    }

    /// A imagem no ecrã é a mesma: atualiza o caminho, a lista da pasta, o título
    /// e a cache do OCR, sem a carregar de novo.
    fn on_renamed(&self, old: &Path, new: &Path, ocr_key: Option<String>) {
        let imp = self.imp();
        imp.current.replace(Some(new.to_path_buf()));
        {
            let mut folder = imp.folder.borrow_mut();
            folder.retain(|p| p != old && p != new);
            folder.push(new.to_path_buf());
            sort_natural(&mut folder);
            let index = folder.iter().position(|p| p == new).unwrap_or(0);
            imp.index.set(index as isize);
        }
        let name = new.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        imp.window_title.set_title(&name);
        self.set_title(Some(&name));
        self.update_navigation();
        if let (Some(ocr), Some(key)) = (imp.ocr.borrow().as_ref(), ocr_key) {
            ocr.renamed(&key, new);
        }
        if timing_enabled() {
            eprintln!("optic: nome mudado para {name}");
        }
    }

    /// Enquanto se escreve o nome, os atalhos de uma tecla (setas, 0, +, -) e
    /// Ctrl+A/Ctrl+C são do campo: as ações desativadas deixam passar a tecla.
    fn update_rename_actions(&self) {
        let free = !self.is_renaming();
        for name in ["zoom-in", "zoom-out", "zoom-reset", "zoom-original"] {
            self.action(name).set_enabled(free);
        }
        self.update_navigation();
        self.update_text_actions();
        self.update_edit_actions();
    }

    // --- exportação (v2, Fase 8) ------------------------------------------------

    pub fn is_exporting(&self) -> bool {
        self.imp().export_cancel.borrow().is_some()
    }

    pub fn cancel_export(&self) {
        if let Some(cancel) = self.imp().export_cancel.borrow().as_ref() {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    /// "Substituir original" pede confirmação: não se pode anular.
    fn confirm_replace(&self) {
        let imp = self.imp();
        let Some(path) = imp.current.borrow().clone() else { return };
        if !self.is_editing() || self.is_exporting() {
            return;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let dialog = adw::AlertDialog::new(
            Some("Substituir o original?"),
            Some(&format!("«{name}» vai ser substituída pela imagem editada. Não é possível anular.")),
        );
        dialog.add_responses(&[("cancel", "_Cancelar"), ("replace", "_Substituir")]);
        dialog.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        dialog.connect_response(None, glib::clone!(#[weak(rename_to = win)] self, move |_, response| {
            if response == "replace" {
                win.export_edit(ExportKind::Replace);
            }
        }));
        dialog.present(Some(self));
    }

    /// Aplica a edição à imagem em resolução total numa thread (regra 4 da v2) e
    /// copia-a ou grava-a. Substituir não pergunta nada aqui: ver `confirm_replace`.
    pub fn export_edit(&self, kind: ExportKind) {
        if let Some(edit) = self.imp().editor_panel.present() {
            self.export_with(kind, edit);
        }
    }

    /// Exporta `edit` (do editor, ou a identidade para copiar a imagem tal como está).
    fn export_with(&self, kind: ExportKind, edit: EditState) {
        let imp = self.imp();
        let Some(path) = imp.current.borrow().clone() else { return };
        if self.is_exporting() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        imp.export_cancel.replace(Some(cancel.clone()));
        imp.export_label.set_label(if kind == ExportKind::Clipboard { "A copiar…" } else { "A guardar…" });
        imp.export_status.set_visible(true);
        self.update_edit_actions();
        let start_us = glib::monotonic_time();
        let image_id = imp.shown_image_id.get();
        glib::spawn_future_local(glib::clone!(#[weak(rename_to = win)] self, async move {
            let job_path = path.clone();
            let result = gio::spawn_blocking(move || match kind {
                ExportKind::Clipboard => export::render(&job_path, &edit, &cancel).map(ExportOutput::Image),
                ExportKind::SaveCopy => export::save(&job_path, &edit, Target::Copy, &cancel).map(ExportOutput::Saved),
                ExportKind::Replace => export::save(&job_path, &edit, Target::Replace, &cancel).map(ExportOutput::Saved),
            })
            .await
            .unwrap_or_else(|_| Err(ExportError::Failed("a exportação terminou de forma inesperada".into())));
            if timing_enabled() {
                eprintln!("optic: exportação ({kind:?}) em {:.0} ms", (glib::monotonic_time() - start_us) as f64 / 1000.0);
            }
            win.on_exported(kind, image_id, &path, result);
        }));
    }

    fn on_exported(&self, kind: ExportKind, image_id: u64, path: &Path, result: Result<ExportOutput, ExportError>) {
        let imp = self.imp();
        imp.export_cancel.replace(None);
        imp.export_status.set_visible(false);
        self.update_edit_actions();
        let same_image = image_id == imp.shown_image_id.get();
        match result {
            Ok(ExportOutput::Image(image)) => {
                let texture = rendered_texture(&image);
                self.clipboard().set_texture(&texture);
                self.toast(&format!("Imagem copiada ({} × {})", image.width, image.height));
            }
            Ok(ExportOutput::Saved(saved)) => {
                let name = saved.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if same_image {
                    self.close_editor(false);
                }
                if kind == ExportKind::Replace {
                    // O ficheiro mudou (mtime novo): o carregador e o OCR leem-no de novo.
                    if same_image {
                        self.load(path);
                    }
                    self.toast(&format!("«{name}» foi substituída"));
                } else {
                    // Mostra a cópia; a pasta é lida de novo e já a inclui.
                    self.open_file(&gio::File::for_path(&saved));
                    self.toast(&format!("Guardada uma cópia: «{name}»"));
                }
            }
            Err(ExportError::Cancelled) => {}
            Err(ExportError::Failed(msg)) => {
                let what = if kind == ExportKind::Clipboard { "copiar" } else { "guardar" };
                self.toast(&format!("Não foi possível {what} a imagem: {msg}"));
            }
        }
    }

    pub fn editor_panel(&self) -> EditorPanel {
        self.imp().editor_panel.get()
    }

    pub fn crop_overlay(&self) -> CropOverlay {
        self.imp().crop_overlay.get()
    }

    // --- utilitários -------------------------------------------------------

    fn toast(&self, message: &str) {
        self.imp().toast_overlay.add_toast(adw::Toast::new(message));
    }

    /// Acesso para testes e medições.
    pub fn canvas(&self) -> OpticCanvas {
        self.imp().canvas.get()
    }

    pub fn ocr_overlay(&self) -> OcrOverlay {
        self.imp().ocr_overlay.get()
    }

    /// Título e subtítulo mostrados na barra (nome do ficheiro, "i / n").
    /// Largura mínima da barra do visualizador (harness).
    pub fn header_min_width(&self) -> i32 {
        self.imp().title_stack.parent().and_then(|p| p.parent()).map(|h| h.measure(gtk::Orientation::Horizontal, -1).0).unwrap_or(0)
    }

    pub fn current_path(&self) -> Option<PathBuf> {
        self.imp().current.borrow().clone()
    }

    pub fn name_entry(&self) -> gtk::Entry {
        self.imp().name_entry.get()
    }

    pub fn header_text(&self) -> (String, String) {
        let title = &self.imp().window_title;
        (title.title().to_string(), title.subtitle().to_string())
    }

    pub fn is_ocr_busy(&self) -> bool {
        self.imp().ocr_status.is_visible()
    }
}

/// Resultado da edição como textura (para a área de transferência).
fn rendered_texture(image: &Rendered) -> gdk::Texture {
    let (format, data, stride) = if image.has_alpha {
        (gdk::MemoryFormat::R8g8b8a8, image.rgba.clone(), image.width as usize * 4)
    } else {
        let rgb: Vec<u8> = image.rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        (gdk::MemoryFormat::R8g8b8, rgb, image.width as usize * 3)
    };
    gdk::MemoryTexture::new(image.width as i32, image.height as i32, format, &glib::Bytes::from_owned(data), stride)
        .upcast()
}
