//! Ponto de entrada: Adw.Application, recursos e medição do arranque.

use std::path::PathBuf;

use adw::prelude::*;
use gtk::{gio, glib};

use optic::window::OpticWindow;

const APP_ID: &str = match option_env!("APP_ID") {
    Some(id) => id,
    None => "io.github.mr0xff.Optic",
};
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Pasta com optic.gresource: $OPTIC_PKGDATADIR, o prefixo dado pelo Meson
/// na compilação, ou <exe>/../share/optic.
fn pkgdatadir() -> PathBuf {
    if let Some(dir) = std::env::var_os("OPTIC_PKGDATADIR") {
        return dir.into();
    }
    if let Some(dir) = option_env!("PKGDATADIR") {
        if std::path::Path::new(dir).join("optic.gresource").exists() {
            return dir.into();
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent()?.parent().map(|p| p.join("share/optic")))
        .unwrap_or_else(|| PathBuf::from("/usr/share/optic"))
}

/// GSettings da aplicação, também num prefixo de desenvolvimento; None se não houver esquema.
fn load_settings(pkgdatadir: &std::path::Path) -> Option<gio::Settings> {
    let default = gio::SettingsSchemaSource::default();
    let local = pkgdatadir.parent().map(|share| share.join("glib-2.0/schemas"));
    let source = match local {
        Some(dir) if dir.join("gschemas.compiled").exists() => {
            gio::SettingsSchemaSource::from_directory(&dir, default.as_ref(), false).ok().or(default)
        }
        _ => default,
    }?;
    let schema = source.lookup(APP_ID, true)?;
    Some(gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None))
}

fn main() -> glib::ExitCode {
    // Instante de arranque, no mesmo relógio de glib::monotonic_time(), para
    // medir o tempo até ao primeiro frame.
    let t0_us = glib::monotonic_time();
    optic::set_start_time(t0_us);

    let datadir = pkgdatadir();
    match gio::Resource::load(datadir.join("optic.gresource")) {
        Ok(resource) => gio::resources_register(&resource),
        Err(err) => {
            eprintln!("optic: não foi possível carregar {}/optic.gresource: {err}", datadir.display());
            return glib::ExitCode::FAILURE;
        }
    }

    optic::mark("recursos registados");
    let (engine, languages) = load_settings(&datadir)
        .map(|s| (s.string("ocr-engine").to_string(), s.string("ocr-languages").to_string()))
        .unwrap_or_else(|| ("tesseract".into(), "por+eng".into()));

    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();

    let get_window = move |app: &adw::Application| -> OpticWindow {
        app.active_window()
            .and_downcast::<OpticWindow>()
            .unwrap_or_else(|| OpticWindow::new(app, t0_us, &engine, &languages))
    };
    app.connect_startup(|_| optic::mark("startup (GTK + Adwaita iniciados)"));
    let gw = get_window.clone();
    app.connect_activate(move |app| gw(app).present());
    app.connect_open(move |app, files, _hint| {
        let win = get_window(app);
        optic::mark("janela criada");
        if let Some(file) = files.first() {
            win.open_file(file);
        }
        win.present();
        optic::mark("janela apresentada");
    });

    app.add_action_entries([
        gio::ActionEntry::builder("quit").activate(|app: &adw::Application, _, _| app.quit()).build(),
        gio::ActionEntry::builder("about")
            .activate(|app: &adw::Application, _, _| {
                let about = adw::AboutDialog::builder()
                    .application_name("Optic")
                    .application_icon(APP_ID)
                    .version(VERSION)
                    .comments("Ver imagens e copiar o texto que contêm")
                    .developer_name("Cristo Muaco")
                    .developers(["Cristo Muaco (Samurai) https://www.linkedin.com/in/cristo-muaco"])
                    .copyright("© 2026 Cristo Muaco")
                    .license_type(gtk::License::Gpl30)
                    .website("https://github.com/mr0xff/optic")
                    .issue_url("https://github.com/mr0xff/optic/issues")
                    .build();
                about.present(app.active_window().as_ref());
            })
            .build(),
    ]);
    app.set_accels_for_action("app.quit", &["<primary>q"]);

    app.run()
}
