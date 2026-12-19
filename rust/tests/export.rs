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

/// Metadados inventados, como os de uma câmara.
fn tag_camera_metadata(path: &Path) {
    export::init_metadata();
    let meta = rexiv2::Metadata::new_from_path(path).unwrap();
    meta.set_tag_string("Exif.Image.Make", "Optic Teste").unwrap();
    meta.set_tag_string("Exif.Photo.DateTimeOriginal", "2024:05:01 10:20:30").unwrap();
    meta.set_tag_numeric("Exif.Photo.PixelXDimension", 1200).unwrap();
    meta.set_tag_numeric("Exif.Photo.PixelYDimension", 1600).unwrap();
    meta.set_gps_info(&rexiv2::GpsInfo { longitude: -9.5, latitude: 38.5, altitude: 10.0 }).unwrap();
    meta.set_tag_string("Xmp.dc.title", "Aviso de teste").unwrap();
    // Miniatura (ainda por editar): tem de desaparecer na cópia.
    let thumb = Pixbuf::new(Colorspace::Rgb, false, 8, 16, 12).unwrap();
    thumb.fill(0x336699ff);
    meta.set_thumbnail_from_buffer(&thumb.save_to_bufferv("jpeg", &[]).unwrap());
    meta.save_to_file(path).unwrap();
}

#[test]
fn metadata_is_kept_with_new_orientation_and_size() {
    let dir = temp_dir("metadados");
    let src = dir.join("aviso.jpg");
    std::fs::copy(fixture("aviso-exif6.jpg"), &src).unwrap();
    tag_camera_metadata(&src);
    assert_eq!(read_orientation(&src), 6);
    let e = new_edit(&src).rotate_cw().with_crop(Rect::new(100.0, 200.0, 640.0, 480.0));
    let saved = export::save(&src, &e, Target::Copy, &never()).unwrap();
    let meta = rexiv2::Metadata::new_from_path(&saved).unwrap();
    assert_eq!(meta.get_tag_string("Exif.Image.Make").unwrap(), "Optic Teste");
    assert_eq!(meta.get_tag_string("Exif.Photo.DateTimeOriginal").unwrap(), "2024:05:01 10:20:30");
    assert_eq!(meta.get_tag_string("Xmp.dc.title").unwrap(), "lang=\"x-default\" Aviso de teste");
    let gps = meta.get_gps_info().unwrap();
    assert!((gps.latitude - 38.5).abs() < 1e-6 && (gps.longitude + 9.5).abs() < 1e-6, "{gps:?}");
    assert_eq!(meta.get_orientation(), rexiv2::Orientation::Normal);
    assert_eq!(read_orientation(&saved), 1);
    assert_eq!(meta.get_tag_numeric("Exif.Photo.PixelXDimension"), 640);
    assert_eq!(meta.get_tag_numeric("Exif.Photo.PixelYDimension"), 480);
    assert!(meta.get_thumbnail().is_none(), "a miniatura antiga ficou");
    // A imagem continua a ser a editada.
    let (_, w, h) = Pixbuf::file_info(&saved).unwrap();
    assert_eq!((w, h), (640, 480));
    assert_no_temp_files(&dir);
}

#[test]
fn metadata_survives_replacing_a_png() {
    let dir = temp_dir("metadados-png");
    let src = dir.join("folha.png");
    std::fs::copy(fixture("inclinado.png"), &src).unwrap();
    std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o600)).unwrap();
    export::init_metadata();
    let meta = rexiv2::Metadata::new_from_path(&src).unwrap();
    meta.set_tag_string("Exif.Photo.DateTimeOriginal", "2023:01:02 03:04:05").unwrap();
    meta.save_to_file(&src).unwrap();
    let e = new_edit(&src).rotate_ccw();
    export::save(&src, &e, Target::Replace, &never()).unwrap();
    let meta = rexiv2::Metadata::new_from_path(&src).unwrap();
    assert_eq!(meta.get_tag_string("Exif.Photo.DateTimeOriginal").unwrap(), "2023:01:02 03:04:05");
    let (_, w, h) = Pixbuf::file_info(&src).unwrap();
    assert_eq!((w, h), (1000, 1800));
    assert_eq!(std::fs::metadata(&src).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn a_source_without_metadata_still_saves() {
    let dir = temp_dir("sem-metadados");
    let bmp = dir.join("icone.bmp");
    let px = Pixbuf::new(Colorspace::Rgb, false, 8, 8, 6).unwrap();
    px.fill(0x80c040ff);
    px.savev(&bmp, "bmp", &[]).unwrap();
    let saved = export::save(&bmp, &new_edit(&bmp).rotate_cw(), Target::Copy, &never()).unwrap();
    assert_eq!(saved, dir.join("icone (editada).png"));
    let (format, w, h) = Pixbuf::file_info(&saved).unwrap();
    assert_eq!((format.name().unwrap().as_str(), w, h), ("png", 6, 8));
}

// --- rodar e guardar (Ctrl+R no visualizador) ----------------------------------

#[test]
fn rotated_orientation_matches_the_geometry() {
    use optic::exif::orient_point;
    let (w, h) = (40.0, 30.0);
    for o in 1..=8u8 {
        let (x, y) = (7.0, 3.0);
        let (px, py) = orient_point(o, w, h, x, y);
        let (ow, oh) = oriented_size(w, h, o);
        // Rodar a imagem mostrada 90° no sentido horário: (x, y) → (H − y, x).
        let cw = export::rotate_orientation(o, true);
        assert_eq!(orient_point(cw, w, h, x, y), (oh - py, px), "cw de {o}");
        let ccw = export::rotate_orientation(o, false);
        assert_eq!(orient_point(ccw, w, h, x, y), (py, ow - px), "ccw de {o}");
        assert_eq!(export::rotate_orientation(cw, false), o);
    }
}

#[test]
fn rotating_a_jpeg_only_changes_its_orientation() {
    let dir = temp_dir("rodar-jpeg");
    let src = dir.join("aviso.jpg");
    std::fs::copy(fixture("aviso-exif6.jpg"), &src).unwrap();
    std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o640)).unwrap();
    export::init_metadata();
    let meta = rexiv2::Metadata::new_from_path(&src).unwrap();
    meta.set_tag_string("Exif.Photo.DateTimeOriginal", "2024:05:01 10:20:30").unwrap();
    meta.save_to_file(&src).unwrap();
    let pixels = Pixbuf::from_file(&src).unwrap().read_pixel_bytes();

    assert_eq!(export::rotate_file(&src, true, &never()), Ok(export::Rotated::Orientation(3)));
    assert_eq!(read_orientation(&src), 3);
    // Sem perdas: os píxeis gravados são os mesmos; os metadados ficam.
    assert_eq!(Pixbuf::from_file(&src).unwrap().read_pixel_bytes(), pixels);
    let meta = rexiv2::Metadata::new_from_path(&src).unwrap();
    assert_eq!(meta.get_tag_string("Exif.Photo.DateTimeOriginal").unwrap(), "2024:05:01 10:20:30");
    assert_eq!(std::fs::metadata(&src).unwrap().permissions().mode() & 0o777, 0o640);
    // Quatro vezes para a direita voltam ao início; para a esquerda desfaz.
    for _ in 0..3 {
        export::rotate_file(&src, true, &never()).unwrap();
    }
    assert_eq!(read_orientation(&src), 6);
    assert_eq!(export::rotate_file(&src, false, &never()), Ok(export::Rotated::Orientation(1)));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn rotating_a_jpeg_without_exif_adds_the_orientation() {
    let dir = temp_dir("rodar-sem-exif");
    let src = dir.join("foto.jpg");
    let px = Pixbuf::new(Colorspace::Rgb, false, 8, 64, 48).unwrap();
    px.fill(0x4080c0ff);
    px.savev(&src, "jpeg", &[("quality", "90")]).unwrap();
    assert_eq!(read_orientation(&src), 1);
    assert_eq!(export::rotate_file(&src, true, &never()), Ok(export::Rotated::Orientation(6)));
    assert_eq!(read_orientation(&src), 6);
}

#[test]
fn rotating_a_png_rotates_its_pixels() {
    let dir = temp_dir("rodar-png");
    let src = dir.join("folha.png");
    std::fs::copy(fixture("inclinado.png"), &src).unwrap();
    let old = Pixbuf::from_file(&src).unwrap();
    let (w, h) = (old.width(), old.height());
    assert_eq!(export::rotate_file(&src, true, &never()), Ok(export::Rotated::Pixels));
    let new = Pixbuf::from_file(&src).unwrap();
    assert_eq!((new.width(), new.height()), (h, w));
    let px = |p: &Pixbuf, x: i32, y: i32| {
        let i = (y * p.rowstride() + x * p.n_channels()) as usize;
        p.read_pixel_bytes()[i..i + 3].to_vec()
    };
    // Rodar 90° no sentido horário: o píxel (x, y) vai para (h − 1 − y, x).
    for (x, y) in [(0, 0), (w - 1, 0), (300, 270), (900, 500), (w - 1, h - 1)] {
        assert_eq!(px(&new, h - 1 - y, x), px(&old, x, y), "({x},{y})");
    }
    assert_no_temp_files(&dir);
}

#[test]
fn other_formats_cannot_be_rotated_in_place() {
    let dir = temp_dir("rodar-bmp");
    let bmp = dir.join("icone.bmp");
    Pixbuf::new(Colorspace::Rgb, false, 8, 8, 6).unwrap().savev(&bmp, "bmp", &[]).unwrap();
    let before = std::fs::read(&bmp).unwrap();
    assert!(matches!(export::rotate_file(&bmp, true, &never()), Err(ExportError::Failed(_))));
    assert_eq!(std::fs::read(&bmp).unwrap(), before);
}
