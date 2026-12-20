//! Janela de Preferências (data/ui/preferences.blp): opções do OCR guardadas no
//! GSettings. A janela principal ouve as alterações e recria o serviço de OCR
//! (ver `OpticWindow::on_ocr_settings_changed`); aqui só se lê e escreve o GSettings.

use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gio, glib};

use crate::ocr::options::{language_name, selectable_languages, toggle_language, Accuracy, Layout};
use crate::ocr::{tesseract, OcrOptions};

pub const KEY_ENGINE: &str = "ocr-engine";
pub const KEY_LANGUAGES: &str = "ocr-languages";
pub const KEY_LAYOUT: &str = "ocr-layout";
pub const KEY_ACCURACY: &str = "ocr-accuracy";
pub const KEY_MIN_CONFIDENCE: &str = "ocr-min-confidence";
const OCR_KEYS: [&str; 5] = [KEY_ENGINE, KEY_LANGUAGES, KEY_LAYOUT, KEY_ACCURACY, KEY_MIN_CONFIDENCE];

/// Opções do OCR tal como estão no GSettings.
pub fn read_options(settings: &gio::Settings) -> OcrOptions {
    OcrOptions::new(
        &settings.string(KEY_ENGINE),
        &settings.string(KEY_LANGUAGES),
        &settings.string(KEY_LAYOUT),
        &settings.string(KEY_ACCURACY),
        settings.double(KEY_MIN_CONFIDENCE),
    )
}

/// `true` para as chaves que mudam o OCR.
pub fn is_ocr_key(key: &str) -> bool {
    OCR_KEYS.contains(&key)
}

fn layout_hint(layout: Layout) -> &'static str {
    match layout {
        Layout::Auto => "Deteta colunas e parágrafos: páginas, documentos, fotos de texto",
        Layout::Block => "Lê tudo como um só parágrafo: texto recortado, uma etiqueta",
        Layout::Sparse => "Procura palavras soltas: capturas de ecrã, placas, interfaces",
    }
}

fn accuracy_hint(accuracy: Accuracy) -> &'static str {
    match accuracy {
        Accuracy::Fast => "Uma só leitura; a melhor escolha em computadores lentos",
        Accuracy::Balanced => "Lê outra vez só quando a primeira leitura é fraca",
        Accuracy::Thorough => "Tenta sempre tudo; mais lenta, melhor em fotos difíceis",
    }
}

mod imp {
    use super::*;

    #[derive(Default, gtk::CompositeTemplate)]
    #[template(resource = "/io/github/mr0xff/Optic/ui/preferences.ui")]
    pub struct OpticPreferences {
        #[template_child]
        pub engine_row: TemplateChild<adw::ActionRow>,
        #[template_child]
        pub layout_row: TemplateChild<adw::ComboRow>,
        #[template_child]
        pub accuracy_row: TemplateChild<adw::ComboRow>,
        #[template_child]
        pub confidence_row: TemplateChild<adw::SpinRow>,
        #[template_child]
        pub languages_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub reset_row: TemplateChild<adw::ButtonRow>,

        pub settings: RefCell<Option<gio::Settings>>,
        /// (código, interruptor) de cada idioma instalado.
        pub language_rows: RefCell<Vec<(String, adw::SwitchRow)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for OpticPreferences {
        const NAME: &'static str = "OpticPreferences";
        type Type = super::OpticPreferences;
        type ParentType = adw::PreferencesDialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for OpticPreferences {}
    impl WidgetImpl for OpticPreferences {}
    impl AdwDialogImpl for OpticPreferences {}
    impl PreferencesDialogImpl for OpticPreferences {}
}

glib::wrapper! {
    pub struct OpticPreferences(ObjectSubclass<imp::OpticPreferences>)
        @extends adw::PreferencesDialog, adw::Dialog, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::ShortcutManager;
}

impl OpticPreferences {
    pub fn new(settings: &gio::Settings) -> Self {
        let dialog: Self = glib::Object::new();
        dialog.imp().settings.replace(Some(settings.clone()));
        dialog.bind(settings);
        dialog.load_languages();
        dialog
    }

    fn bind(&self, settings: &gio::Settings) {
        let imp = self.imp();

        settings
            .bind(KEY_LAYOUT, &*imp.layout_row, "selected")
            .mapping(|v, _| {
                let id = v.str()?;
                let i = Layout::ALL.iter().position(|l| *l == Layout::from_id(id))?;
                Some((i as u32).to_value())
            })
            .set_mapping(|v, _| {
                let i = v.get::<u32>().ok()? as usize;
                Some(Layout::ALL.get(i)?.id().to_variant())
            })
            .build();
        settings
            .bind(KEY_ACCURACY, &*imp.accuracy_row, "selected")
            .mapping(|v, _| {
                let id = v.str()?;
                let i = Accuracy::ALL.iter().position(|a| *a == Accuracy::from_id(id))?;
                Some((i as u32).to_value())
            })
            .set_mapping(|v, _| {
                let i = v.get::<u32>().ok()? as usize;
                Some(Accuracy::ALL.get(i)?.id().to_variant())
            })
            .build();
        // O GSettings guarda 0.2–0.8; a linha mostra percentagens.
        settings
            .bind(KEY_MIN_CONFIDENCE, &*imp.confidence_row, "value")
            .mapping(|v, _| Some((v.get::<f64>()? * 100.0).round().to_value()))
            .set_mapping(|v, _| Some((v.get::<f64>().ok()? / 100.0).to_variant()))
            .build();

        let update_hints = glib::clone!(#[weak(rename_to = dialog)] self, move || dialog.update_hints());
        let u1 = update_hints.clone();
        imp.layout_row.connect_selected_notify(move |_| u1());
        imp.accuracy_row.connect_selected_notify(move |_| update_hints());
        self.update_hints();

        settings.connect_changed(
            Some(KEY_LANGUAGES),
            glib::clone!(#[weak(rename_to = dialog)] self, move |_, _| dialog.sync_languages()),
        );

        imp.reset_row.connect_activated(glib::clone!(#[weak] settings, move |_| {
            for key in OCR_KEYS {
                settings.reset(key);
            }
        }));
    }

    fn update_hints(&self) {
        let imp = self.imp();
        let layout = Layout::ALL.get(imp.layout_row.selected() as usize).copied().unwrap_or_default();
        let accuracy = Accuracy::ALL.get(imp.accuracy_row.selected() as usize).copied().unwrap_or_default();
        imp.layout_row.set_subtitle(layout_hint(layout));
        imp.accuracy_row.set_subtitle(accuracy_hint(accuracy));
    }

    /// `tesseract --list-langs` corre numa thread de trabalho; as linhas aparecem
    /// quando a lista chega.
    fn load_languages(&self) {
        let weak = self.downgrade();
        glib::spawn_future_local(async move {
            let installed = gio::spawn_blocking(|| tesseract::installed_languages().to_vec()).await.unwrap_or_default();
            if let Some(dialog) = weak.upgrade() {
                dialog.fill_languages(&installed);
            }
        });
    }

    fn fill_languages(&self, installed: &[String]) {
        let imp = self.imp();
        let group = &imp.languages_group;
        let langs = selectable_languages(installed);
        if langs.is_empty() {
            let (title, subtitle) = if installed.is_empty() {
                ("O Tesseract não está instalado", "Instale-o com: sudo apt install tesseract-ocr")
            } else {
                ("Nenhum idioma instalado", "Instale um com: sudo apt install tesseract-ocr-por")
            };
            group.add(&adw::ActionRow::builder().title(title).subtitle(subtitle).subtitle_selectable(true).build());
            imp.engine_row.set_subtitle("Tesseract (indisponível)");
            return;
        }
        for code in langs {
            let row = adw::SwitchRow::builder()
                .title(language_name(&code).unwrap_or(&code))
                .subtitle(&code)
                .build();
            row.connect_active_notify(glib::clone!(
                #[weak(rename_to = dialog)] self,
                #[strong] code,
                move |row| dialog.on_language_toggled(&code, row)
            ));
            group.add(&row);
            imp.language_rows.borrow_mut().push((code, row));
        }
        group.add(
            &adw::ActionRow::builder()
                .title("Outros idiomas")
                .subtitle(glib::markup_escape_text(
                    "sudo apt install tesseract-ocr-<código>, por exemplo tesseract-ocr-fra; depois reabra o Optic",
                ))
                .subtitle_selectable(true)
                .css_classes(["dim-label"])
                .build(),
        );
        self.sync_languages();
    }

    /// Põe os interruptores de acordo com o GSettings.
    fn sync_languages(&self) {
        let imp = self.imp();
        let Some(settings) = imp.settings.borrow().clone() else { return };
        let current = settings.string(KEY_LANGUAGES);
        let active: Vec<&str> = current.split('+').collect();
        for (code, row) in imp.language_rows.borrow().iter() {
            row.set_active(active.contains(&code.as_str()));
        }
    }

    fn on_language_toggled(&self, code: &str, row: &adw::SwitchRow) {
        let Some(settings) = self.imp().settings.borrow().clone() else { return };
        let current = settings.string(KEY_LANGUAGES);
        // Os idiomas pedidos que não estão instalados não contam (o motor ignora-os).
        let installed: Vec<String> = self.imp().language_rows.borrow().iter().map(|(c, _)| c.clone()).collect();
        let usable: Vec<&str> = current.split('+').filter(|c| installed.iter().any(|i| i == c)).collect();
        match toggle_language(&usable.join("+"), code, row.is_active()) {
            Some(languages) if languages != current.as_str() => {
                let _ = settings.set_string(KEY_LANGUAGES, &languages);
            }
            Some(_) => {}
            None => {
                // Tem de haver pelo menos um idioma.
                row.set_active(true);
                self.add_toast(adw::Toast::new("É preciso pelo menos um idioma"));
            }
        }
    }
}
