//! Exportador (Fase 8) contra as fixtures: tamanho do resultado e amostras de
//! píxeis comparadas com a mesma matriz da pré-visualização.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use gtk::gdk_pixbuf::{Colorspace, Pixbuf};
use optic::edit::{EditState, Rect};
use optic::exif::{oriented_size, read_orientation};
use optic::export::{self, ExportError, Target};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures").join(name)
}

/// Pasta temporária limpa, só deste teste.
fn temp_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("export-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn never() -> AtomicBool {
    AtomicBool::new(false)
}

fn new_edit(path: &Path) -> EditState {
    let (_, w, h) = Pixbuf::file_info(path).unwrap();
    let (w, h) = oriented_size(w, h, read_orientation(path));
    EditState::new(w as f64, h as f64)
}

/// Píxel do ficheiro original (antes do EXIF) que a matriz põe no centro de (u, v).
fn source_pixel(raw: &Pixbuf, m: &optic::edit::Affine, u: u32, v: u32) -> [u8; 4] {
    let (x, y) = m.invert().apply(u as f64 + 0.5, v as f64 + 0.5);
    let (x, y) = (x.floor().clamp(0.0, raw.width() as f64 - 1.0) as usize, y.floor().clamp(0.0, raw.height() as f64 - 1.0) as usize);
    let n = raw.n_channels() as usize;
    let bytes = raw.read_pixel_bytes();
    let i = y * raw.rowstride() as usize + x * n;
    let a = if raw.has_alpha() { bytes[i + 3] } else { 255 };
    [bytes[i], bytes[i + 1], bytes[i + 2], a]
}

#[test]
fn every_rotation_and_flip_is_pixel_exact_on_the_exif6_fixture() {
    let path = fixture("aviso-exif6.jpg");
    assert_eq!(read_orientation(&path), 6);
    let raw = Pixbuf::from_file(&path).unwrap();
    let base = new_edit(&path);
    for q in 0..4 {
        for (fh, fv) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut e = base;
            for _ in 0..q {
                e = e.rotate_cw();
            }
            if fh {
                e = e.flip_horizontal();
            }
            if fv {
                e = e.flip_vertical();
            }
            // Recorte fracionário: a saída arredonda-o a píxeis inteiros.
            let e = e.with_crop(Rect::new(37.3, 51.6, 400.2, 300.4));
            let out = export::render(&path, &e, &never()).unwrap();
            let r = export::output_rect(&e);
            assert_eq!((out.width, out.height), (r.w as u32, r.h as u32), "q={q} fh={fh} fv={fv}");
            assert_eq!((out.width, out.height), (400, 300));
            let m = export::export_matrix(&e, 6, raw.width() as f64, raw.height() as f64);
            for i in 0..12 {
                for j in 0..12 {
                    let (u, v) = (i * (out.width - 1) / 11, j * (out.height - 1) / 11);
                    assert_eq!(out.pixel(u, v), source_pixel(&raw, &m, u, v), "q={q} fh={fh} fv={fv} em ({u},{v})");
                }
            }
        }
    }
}

#[test]
fn uncropped_export_has_the_oriented_size() {
    let path = fixture("aviso-exif6.jpg");
    let e = new_edit(&path);
    let out = export::render(&path, &e, &never()).unwrap();
    assert_eq!((out.width, out.height), (1600, 1200)); // ficheiro 1200×1600 com EXIF 6
    let out = export::render(&path, &e.rotate_ccw(), &never()).unwrap();
    assert_eq!((out.width, out.height), (1200, 1600));
}

#[test]
fn straightened_export_follows_the_preview_matrix() {
    let path = fixture("aviso-exif6.jpg");
    let raw = Pixbuf::from_file(&path).unwrap();
    let e = new_edit(&path).with_straighten(10.0);
    let out = export::render(&path, &e, &never()).unwrap();
    let r = export::output_rect(&e);
    assert_eq!((out.width, out.height), (r.w as u32, r.h as u32));
    let m = export::export_matrix(&e, 6, raw.width() as f64, raw.height() as f64);
    // Reamostrado (filtro BEST): perto, não igual. Bordos de letras contam pouco na média.
    let (mut total, mut n) = (0u64, 0u64);
    for i in 1..20 {
        for j in 1..20 {
            let (u, v) = (i * out.width / 20, j * out.height / 20);
            let (a, b) = (out.pixel(u, v), source_pixel(&raw, &m, u, v));
            total += (0..3).map(|c| (a[c] as i32 - b[c] as i32).unsigned_abs() as u64).sum::<u64>();
            n += 3;
        }
    }
    let mean = total as f64 / n as f64;
    assert!(mean < 8.0, "diferença média {mean:.1}");
}

#[test]
fn transparency_survives_a_rotated_png() {
    let dir = temp_dir("alfa");
    let (w, h) = (40, 30);
    let mut data = Vec::new();
    for y in 0..h {
        for x in 0..w {
            data.extend([(x * 6) as u8, (y * 8) as u8, 90, if x < 20 { 255 } else { (y * 8) as u8 }]);
        }
    }
    let src = Pixbuf::from_bytes(&gtk::glib::Bytes::from_owned(data), Colorspace::Rgb, true, 8, w, h, w * 4);
    let path = dir.join("alfa.png");
    src.savev(&path, "png", &[]).unwrap();
    let e = new_edit(&path).rotate_cw();
    let out = export::render(&path, &e, &never()).unwrap();
    assert!(out.has_alpha);
    assert_eq!((out.width, out.height), (30, 40));
    let raw = Pixbuf::from_file(&path).unwrap();
    let m = export::export_matrix(&e, 1, w as f64, h as f64);
    for (u, v) in [(0, 0), (29, 0), (5, 39), (17, 21), (29, 39)] {
        let (a, b) = (out.pixel(u, v), source_pixel(&raw, &m, u, v));
        assert_eq!(a[3], b[3], "alfa em ({u},{v})");
        if b[3] > 64 {
            for c in 0..3 {
                assert!((a[c] as i32 - b[c] as i32).abs() <= 2, "({u},{v}): {a:?} vs {b:?}");
            }
        }
    }
}

#[test]
fn copy_names_and_formats() {
    let dir = temp_dir("nomes");
    let jpg = dir.join("Foto 1.JPG");
    std::fs::copy(fixture("aviso-exif6.jpg"), &jpg).unwrap();
    assert_eq!(export::output_format(&jpg), ("jpeg", Some("JPG".into())));
    assert_eq!(export::copy_path(&jpg), dir.join("Foto 1 (editada).JPG"));
    std::fs::write(dir.join("Foto 1 (editada).JPG"), b"x").unwrap();
    assert_eq!(export::copy_path(&jpg), dir.join("Foto 1 (editada 2).JPG"));
    // Formatos que não se gravam: PNG.
    let gif = dir.join("anim.gif");
    let px = Pixbuf::new(Colorspace::Rgb, false, 8, 4, 4).unwrap();
    px.savev(dir.join("tmp.png"), "png", &[]).unwrap();
    std::fs::copy(fixture("inclinado.png"), dir.join("folha.png")).unwrap();
    assert_eq!(export::output_format(&dir.join("folha.png")).0, "png");
    // Um GIF mínimo válido (1×1).
    std::fs::write(&gif, b"GIF89a\x01\x00\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;").unwrap();
    assert_eq!(export::output_format(&gif), ("png", Some("png".into())));
    assert_eq!(export::copy_path(&gif), dir.join("anim (editada).png"));
    assert!(!export::can_replace(&gif));
    assert!(export::can_replace(&jpg));
}

#[test]
fn save_copy_leaves_the_original_untouched() {
    let dir = temp_dir("copia");
    let src = dir.join("aviso.jpg");
    std::fs::copy(fixture("aviso-exif6.jpg"), &src).unwrap();
    let before = std::fs::read(&src).unwrap();
    let e = new_edit(&src).rotate_cw().with_crop(Rect::new(100.0, 200.0, 640.0, 480.0));
    let saved = export::save(&src, &e, Target::Copy, &never()).unwrap();
    assert_eq!(saved, dir.join("aviso (editada).jpg"));
    assert_eq!(std::fs::read(&src).unwrap(), before);
    let (format, w, h) = Pixbuf::file_info(&saved).unwrap();
    assert_eq!((format.name().unwrap().as_str(), w, h), ("jpeg", 640, 480));
    // Sem EXIF: a orientação da cópia é 1 (os píxeis já estão rodados).
    assert_eq!(read_orientation(&saved), 1);
    assert_no_temp_files(&dir);
}

#[test]
fn replace_is_atomic_and_keeps_permissions() {
    let dir = temp_dir("substituir");
    let src = dir.join("folha.png");
    std::fs::copy(fixture("inclinado.png"), &src).unwrap();
    std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o640)).unwrap();
    let e = new_edit(&src).flip_horizontal().with_crop(Rect::new(10.0, 20.0, 300.0, 200.0));
    let saved = export::save(&src, &e, Target::Replace, &never()).unwrap();
    assert_eq!(saved, src);
    let (format, w, h) = Pixbuf::file_info(&src).unwrap();
    assert_eq!((format.name().unwrap().as_str(), w, h), ("png", 300, 200));
    assert_eq!(std::fs::metadata(&src).unwrap().permissions().mode() & 0o777, 0o640);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn cancelled_export_writes_nothing() {
    let dir = temp_dir("cancelar");
    let src = dir.join("aviso.jpg");
    std::fs::copy(fixture("aviso-exif6.jpg"), &src).unwrap();
    let before = std::fs::read(&src).unwrap();
    let e = new_edit(&src).rotate_cw();
    let cancel = AtomicBool::new(true);
    assert_eq!(export::save(&src, &e, Target::Replace, &cancel), Err(ExportError::Cancelled));
    assert_eq!(export::save(&src, &e, Target::Copy, &cancel), Err(ExportError::Cancelled));
    assert_eq!(std::fs::read(&src).unwrap(), before);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn a_changed_file_is_refused() {
    let dir = temp_dir("mudou");
    let src = dir.join("aviso.jpg");
    std::fs::copy(fixture("aviso-exif6.jpg"), &src).unwrap();
    let e = EditState::new(10.0, 10.0);
    assert!(matches!(export::render(&src, &e, &never()), Err(ExportError::Failed(_))));
}

fn assert_no_temp_files(dir: &Path) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.ends_with(".tmp"), "temporário esquecido: {name}");
    }
}
