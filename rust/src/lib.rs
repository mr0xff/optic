//! Optic: visualizador de imagens GTK4/Libadwaita com seleção de texto por OCR.
//!
//! Os módulos sem GTK (`exif`, `folder`, `selection`, `ocr`, `edit`) têm a lógica
//! pura e os testes unitários. Os widgets (`canvas`, `ocr_overlay`, `window`)
//! usam os `.ui` do GResource (data/ui/*.blp).
//! `edit` (v2) é o modelo de edição puro: rotação, espelho, endireitar e recorte;
//! `editor` (painel, data/ui/editor.blp) e `crop_overlay` são a sua interface.
//! `preferences` (data/ui/preferences.blp) edita as opções do OCR no GSettings.

pub mod canvas;
pub mod crop_overlay;
pub mod edit;
pub mod editor;
pub mod exif;
pub mod export;
pub mod folder;
pub mod loader;
pub mod ocr;
pub mod ocr_overlay;
pub mod preferences;
pub mod rename;
pub mod selection;
pub mod window;

/// Medições só quando `OPTIC_DEBUG_TIMING` está definido.
pub fn timing_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OPTIC_DEBUG_TIMING").is_some())
}

static T0_US: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// Regista o instante de arranque (µs, relógio de `glib::monotonic_time()`).
pub fn set_start_time(t0_us: i64) {
    T0_US.store(t0_us, std::sync::atomic::Ordering::Relaxed);
}

/// Com `OPTIC_DEBUG_TIMING`, escreve quanto tempo passou desde o arranque.
pub fn mark(label: &str) {
    let t0 = T0_US.load(std::sync::atomic::Ordering::Relaxed);
    if t0 != 0 && timing_enabled() {
        let ms = (gtk::glib::monotonic_time() - t0) as f64 / 1000.0;
        eprintln!("optic: [{ms:7.1} ms] {label}");
    }
}
