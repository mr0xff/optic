//! Optic em Rust (Fase 4): porta módulo a módulo da implementação Python em `src/`.
//!
//! Os módulos sem GTK (`exif`, `folder`, `selection`, `ocr`) espelham os
//! ficheiros Python com o mesmo nome e têm os mesmos testes. Os widgets
//! (`canvas`, `ocr_overlay`, `window`) usam os mesmos `.ui` do GResource.
//! `edit` (v2) é o modelo de edição puro: rotação, espelho, endireitar e recorte.

pub mod canvas;
pub mod edit;
pub mod exif;
pub mod folder;
pub mod loader;
pub mod ocr;
pub mod ocr_overlay;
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
