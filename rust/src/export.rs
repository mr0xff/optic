//! Exportador (v2, Fase 8): aplica a edição à imagem original em resolução total.
//! Sem widgets: corre numa thread de trabalho (regra 4 da v2) e é testável à parte.
//!
//! A matriz é a mesma da pré-visualização: orientação EXIF (`orientation_ops`) →
//! `EditState::matrix()` → recorte a começar em (0, 0). Sem endireitar, rotações de
//! 90°, espelhos e um recorte inteiro levam píxeis a píxeis: o filtro `Nearest`
//! copia-os sem reamostrar. Com endireitar usa-se o filtro `Best` do cairo.
//!
//! Gravar escreve primeiro num ficheiro temporário na mesma pasta e só no fim
//! faz `rename`: um original nunca fica meio escrito.
//!
//! Os metadados (EXIF, XMP, IPTC: data, câmara, GPS…) passam do original para o
//! ficheiro gravado com o gexiv2, com a orientação a 1 (os píxeis já vão
//! rodados), as dimensões novas e sem a miniatura antiga.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use gtk::cairo;
use gtk::gdk_pixbuf::{Colorspace, Pixbuf};
use gtk::glib;

use crate::edit::{Affine, EditState, Rect};
use crate::exif::{orientation_ops, oriented_size, read_orientation};

/// Qualidade JPEG ao gravar.
pub const JPEG_QUALITY: &str = "92";

#[derive(Debug, Clone, PartialEq)]
pub enum ExportError {
    Cancelled,
    Failed(String),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExportError::Cancelled => write!(f, "cancelado"),
            ExportError::Failed(msg) => write!(f, "{msg}"),
        }
    }
}

fn failed(msg: impl std::fmt::Display) -> ExportError {
    ExportError::Failed(msg.to_string())
}

fn check(cancel: &AtomicBool) -> Result<(), ExportError> {
    if cancel.load(Ordering::Relaxed) {
        Err(ExportError::Cancelled)
    } else {
        Ok(())
    }
}

/// Resultado da edição: RGBA de 8 bits, alfa não pré-multiplicado.
#[derive(Debug, Clone)]
pub struct Rendered {
    pub width: u32,
    pub height: u32,
    /// Sem alfa, cada píxel tem A = 255.
    pub has_alpha: bool,
    pub rgba: Vec<u8>,
}

impl Rendered {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2], self.rgba[i + 3]]
    }

    fn to_pixbuf(&self) -> Pixbuf {
        let (data, channels) = if self.has_alpha {
            (self.rgba.clone(), 4)
        } else {
            (self.rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect(), 3)
        };
        Pixbuf::from_bytes(
            &glib::Bytes::from_owned(data),
            Colorspace::Rgb,
            self.has_alpha,
            8,
            self.width as i32,
            self.height as i32,
            (self.width * channels) as i32,
        )
    }
}

/// Retângulo de saída: o recorte arredondado a píxeis inteiros, dentro de F.
pub fn output_rect(edit: &EditState) -> Rect {
    let (rw, rh) = edit.rotated_size();
    let c = edit.crop;
    // Primeiro o tamanho, depois a posição: o tamanho não depende de onde o
    // recorte começa (37,3 + 400,2 dá 400 px, não 401).
    let w = c.w.round().clamp(1.0, rw.floor());
    let h = c.h.round().clamp(1.0, rh.floor());
    let x = c.x.round().clamp(0.0, rw.floor() - w);
    let y = c.y.round().clamp(0.0, rh.floor() - h);
    Rect::new(x, y, w, h)
}

/// Matriz píxeis do ficheiro (antes do EXIF) → píxeis do resultado.
pub fn export_matrix(edit: &EditState, orientation: u8, raw_w: f64, raw_h: f64) -> Affine {
    let out = output_rect(edit);
    Affine::from_ops(&orientation_ops(orientation, raw_w as f32, raw_h as f32))
        .then(&edit.matrix())
        .then(&Affine::translate(-out.x, -out.y))
}

/// Lê `path` e aplica-lhe a edição. Corre fora da thread da UI.
pub fn render(path: &Path, edit: &EditState, cancel: &AtomicBool) -> Result<Rendered, ExportError> {
    let orientation = read_orientation(path);
    let pixbuf = Pixbuf::from_file(path).map_err(|e| failed(e.message()))?;
    check(cancel)?;
    let (raw_w, raw_h) = (pixbuf.width(), pixbuf.height());
    let (ow, oh) = oriented_size(raw_w, raw_h, orientation);
    if (ow as f64, oh as f64) != (edit.width, edit.height) {
        return Err(failed("a imagem mudou no disco desde que foi aberta"));
    }
    let has_alpha = pixbuf.has_alpha();
    let source = pixbuf_to_surface(&pixbuf)?;
    drop(pixbuf);
    check(cancel)?;

    let out = output_rect(edit);
    let (w, h) = (out.w as i32, out.h as i32);
    let format = if has_alpha { cairo::Format::ARgb32 } else { cairo::Format::Rgb24 };
    let target = cairo::ImageSurface::create(format, w, h).map_err(failed)?;
    {
        let m = export_matrix(edit, orientation, raw_w as f64, raw_h as f64);
        let cr = cairo::Context::new(&target).map_err(failed)?;
        cr.set_matrix(cairo::Matrix::new(m.xx, m.yx, m.xy, m.yy, m.x0, m.y0));
        cr.set_source_surface(&source, 0.0, 0.0).map_err(failed)?;
        let pattern = cr.source();
        pattern.set_extend(cairo::Extend::Pad);
        pattern.set_filter(if edit.straighten_deg == 0.0 { cairo::Filter::Nearest } else { cairo::Filter::Best });
        cr.set_operator(cairo::Operator::Source);
        cr.paint().map_err(failed)?;
    }
    drop(source);
    check(cancel)?;
    target.flush();
    let stride = target.stride() as usize;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    target
        .with_data(|data| {
            for y in 0..h as usize {
                let row = &data[y * stride..y * stride + w as usize * 4];
                let dst = &mut rgba[y * w as usize * 4..(y + 1) * w as usize * 4];
                for (s, d) in row.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
                    // Cairo: 0xAARRGGBB na ordem nativa (BGRA em little-endian), pré-multiplicado.
                    let px = u32::from_ne_bytes([s[0], s[1], s[2], s[3]]);
                    let a = if has_alpha { (px >> 24) as u8 } else { 255 };
                    let un = |c: u32| if a == 0 { 0 } else { ((c * 255 + a as u32 / 2) / a as u32).min(255) as u8 };
                    d.copy_from_slice(&[un((px >> 16) & 0xff), un((px >> 8) & 0xff), un(px & 0xff), a]);
                }
            }
        })
        .map_err(failed)?;
    Ok(Rendered { width: w as u32, height: h as u32, has_alpha, rgba })
}

/// Pixbuf → superfície cairo (ARGB32 pré-multiplicado, ou RGB24 sem alfa).
fn pixbuf_to_surface(pixbuf: &Pixbuf) -> Result<cairo::ImageSurface, ExportError> {
    let (w, h) = (pixbuf.width(), pixbuf.height());
    let n = pixbuf.n_channels() as usize;
    let src_stride = pixbuf.rowstride() as usize;
    let has_alpha = pixbuf.has_alpha();
    let format = if has_alpha { cairo::Format::ARgb32 } else { cairo::Format::Rgb24 };
    let stride = format.stride_for_width(w as u32).map_err(failed)? as usize;
    let bytes = pixbuf.read_pixel_bytes();
    let mut data = vec![0u8; stride * h as usize];
    for y in 0..h as usize {
        let src = &bytes[y * src_stride..];
        let dst = &mut data[y * stride..y * stride + w as usize * 4];
        for (x, d) in dst.chunks_exact_mut(4).enumerate() {
            let p = &src[x * n..x * n + n];
            let a = if has_alpha { p[3] as u32 } else { 255 };
            let pm = |c: u8| (c as u32 * a + 127) / 255;
            let px = (a << 24) | (pm(p[0]) << 16) | (pm(p[1]) << 8) | pm(p[2]);
            d.copy_from_slice(&px.to_ne_bytes());
        }
    }
    cairo::ImageSurface::create_for_data(data, format, w, h, stride as i32).map_err(failed)
}

// --- formatos e nomes -------------------------------------------------------------

/// Formato de gravação (nome do GdkPixbuf) e extensão para uma imagem de origem:
/// JPEG, PNG e WebP mantêm o formato; os outros gravam PNG.
pub fn output_format(source: &Path) -> (&'static str, Option<String>) {
    let format = Pixbuf::file_info(source).and_then(|(f, _, _)| f.name()).map(|n| n.to_string());
    let keep = match format.as_deref() {
        Some("jpeg") => Some("jpeg"),
        Some("png") => Some("png"),
        Some("webp") if writable("webp") => Some("webp"),
        _ => None,
    };
    match keep {
        // Mantém a extensão original (.jpg, .JPEG, …).
        Some(f) => (f, source.extension().map(|e| e.to_string_lossy().into_owned())),
        None => ("png", Some("png".into())),
    }
}

/// O GdkPixbuf sabe gravar este formato (o WebP depende de um módulo opcional)?
pub fn writable(name: &str) -> bool {
    Pixbuf::formats().iter().any(|f| f.name().as_deref() == Some(name) && f.is_writable())
}

/// Pode substituir-se o original (mesmo formato)?
pub fn can_replace(source: &Path) -> bool {
    let format = Pixbuf::file_info(source).and_then(|(f, _, _)| f.name()).map(|n| n.to_string());
    matches!(format.as_deref(), Some("jpeg") | Some("png")) || (format.as_deref() == Some("webp") && writable("webp"))
}

/// `nome (editada).ext` ao lado do original; `nome (editada 2).ext`, … se já existir.
pub fn copy_path(source: &Path) -> PathBuf {
    let (_, ext) = output_format(source);
    let dir = source.parent().unwrap_or(Path::new("."));
    let stem = source.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = |n: u32| {
        let suffix = if n == 1 { "(editada)".to_string() } else { format!("(editada {n})") };
        match &ext {
            Some(e) => format!("{stem} {suffix}.{e}"),
            None => format!("{stem} {suffix}"),
        }
    };
    (1..).map(|n| dir.join(name(n))).find(|p| !p.exists()).unwrap()
}

/// Codifica no formato pedido.
pub fn encode(image: &Rendered, format: &str) -> Result<Vec<u8>, ExportError> {
    let pixbuf = image.to_pixbuf();
    let options: &[(&str, &str)] = match format {
        "jpeg" => &[("quality", JPEG_QUALITY)],
        "webp" => &[("quality", JPEG_QUALITY)],
        _ => &[],
    };
    pixbuf.save_to_bufferv(format, options).map_err(|e| failed(e.message()))
}

/// Escreve `data` em `dest` de forma atómica: temporário na mesma pasta, `fsync`
/// e `rename`. Com `mode`, o ficheiro novo fica com essas permissões.
pub fn write_atomic(dest: &Path, data: &[u8], mode: Option<u32>, cancel: &AtomicBool) -> Result<(), ExportError> {
    write_atomic_with(dest, data, mode, cancel, &|_| Ok(()))
}

/// Como `write_atomic`, com `finish` a mexer no temporário antes do `fsync`.
/// `finish` pode trocar o ficheiro (o exiv2 grava à parte e faz `rename`), por
/// isso o temporário é reaberto depois.
fn write_atomic_with(
    dest: &Path,
    data: &[u8],
    mode: Option<u32>,
    cancel: &AtomicBool,
    finish: &dyn Fn(&Path) -> Result<(), ExportError>,
) -> Result<(), ExportError> {
    let dir = dest.parent().unwrap_or(Path::new("."));
    let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (tmp, mut file) = (0..100)
        .find_map(|i| {
            let tmp = dir.join(format!(".{name}.optic-{}-{i}.tmp", std::process::id()));
            OpenOptions::new().write(true).create_new(true).open(&tmp).ok().map(|f| (tmp, f))
        })
        .ok_or_else(|| failed(format!("não foi possível escrever em {}", dir.display())))?;
    let result = (|| {
        file.write_all(data).map_err(failed)?;
        drop(file);
        check(cancel)?;
        finish(&tmp)?;
        let file = OpenOptions::new().write(true).open(&tmp).map_err(failed)?;
        if let Some(mode) = mode {
            file.set_permissions(std::fs::Permissions::from_mode(mode)).map_err(failed)?;
        }
        file.sync_all().map_err(failed)?;
        check(cancel)?;
        std::fs::rename(&tmp, dest).map_err(failed)?;
        // A entrada nova na pasta também tem de chegar ao disco.
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Onde gravar.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// Cópia ao lado do original (`copy_path`).
    Copy,
    /// Substitui o original (mesmo formato).
    Replace,
}

/// Aplica a edição e grava. Devolve o caminho gravado.
pub fn save(source: &Path, edit: &EditState, target: Target, cancel: &AtomicBool) -> Result<PathBuf, ExportError> {
    let image = render(source, edit, cancel)?;
    let (format, dest, mode) = match target {
        Target::Copy => (output_format(source).0, copy_path(source), None),
        Target::Replace => {
            if !can_replace(source) {
                return Err(failed("este formato não pode ser substituído; use Guardar cópia"));
            }
            let mode = std::fs::metadata(source).map(|m| m.permissions().mode() & 0o7777).ok();
            (output_format(source).0, source.to_path_buf(), mode)
        }
    };
    let data = encode(&image, format)?;
    check(cancel)?;
    let (width, height) = (image.width, image.height);
    write_atomic_with(&dest, &data, mode, cancel, &|tmp| {
        // Sem metadados a imagem continua certa: um erro aqui não impede gravar.
        if let Err(e) = copy_metadata(source, tmp, width, height) {
            eprintln!("optic: metadados de {} não copiados: {e}", source.display());
            let _ = std::fs::write(tmp, &data);
        }
        Ok(())
    })?;
    Ok(dest)
}

/// Inicializa o gexiv2 uma vez por processo, antes de qualquer thread usar o XMP.
pub fn init_metadata() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let _ = rexiv2::initialize();
        rexiv2::set_log_level(rexiv2::LogLevel::MUTE);
    });
}

/// Etiquetas com a largura e a altura da imagem, se o original as tiver.
const WIDTH_TAGS: [&str; 4] =
    ["Exif.Photo.PixelXDimension", "Exif.Image.ImageWidth", "Xmp.exif.PixelXDimension", "Xmp.tiff.ImageWidth"];
const HEIGHT_TAGS: [&str; 4] =
    ["Exif.Photo.PixelYDimension", "Exif.Image.ImageLength", "Xmp.exif.PixelYDimension", "Xmp.tiff.ImageLength"];

/// Copia EXIF, XMP e IPTC de `source` para `dest` (já gravado), com orientação 1,
/// as dimensões `width`×`height` e sem miniatura (mostraria a imagem por editar).
/// Formatos sem metadados (GIF, BMP…) não copiam nada.
pub fn copy_metadata(source: &Path, dest: &Path, width: u32, height: u32) -> Result<(), String> {
    init_metadata();
    let Ok(meta) = rexiv2::Metadata::new_from_path(source) else { return Ok(()) };
    if !(meta.has_exif() || meta.has_xmp() || meta.has_iptc()) {
        return Ok(());
    }
    meta.set_orientation(rexiv2::Orientation::Normal);
    for (tags, value) in [(WIDTH_TAGS, width), (HEIGHT_TAGS, height)] {
        for tag in tags {
            if meta.has_tag(tag) {
                meta.set_tag_numeric(tag, value as i32).map_err(|e| e.to_string())?;
            }
        }
    }
    meta.erase_thumbnail();
    meta.save_to_file(dest).map_err(|e| e.to_string())
}

// --- rodar e guardar (visualizador: Ctrl+R / Ctrl+Shift+R) ------------------------

/// Orientação EXIF depois de rodar a imagem mostrada 90° (`cw`: no sentido horário).
pub fn rotate_orientation(orientation: u8, cw: bool) -> u8 {
    const CW: [u8; 9] = [6, 6, 7, 8, 5, 2, 3, 4, 1];
    const CCW: [u8; 9] = [8, 8, 5, 6, 7, 4, 1, 2, 3];
    let o = if (1..=8).contains(&orientation) { orientation as usize } else { 1 };
    if cw { CW[o] } else { CCW[o] }
}

/// Como ficou o ficheiro depois de `rotate_file`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rotated {
    /// JPEG: só a orientação EXIF mudou (sem perdas); a textura já carregada
    /// serve, com esta orientação.
    Orientation(u8),
    /// PNG/WebP: os píxeis foram rodados e regravados; é preciso ler de novo.
    Pixels,
}

/// Roda a imagem gravada 90° e guarda-a no mesmo ficheiro, de forma atómica e
/// com as mesmas permissões. Num JPEG muda só a orientação EXIF (sem perdas,
/// como o `jpegtran`, e instantâneo); em PNG e WebP roda os píxeis.
pub fn rotate_file(path: &Path, cw: bool, cancel: &AtomicBool) -> Result<Rotated, ExportError> {
    let format = Pixbuf::file_info(path).and_then(|(f, _, _)| f.name()).map(|n| n.to_string());
    let mode = std::fs::metadata(path).map(|m| m.permissions().mode() & 0o7777).ok();
    match format.as_deref() {
        Some("jpeg") => {
            let new = rotate_orientation(read_orientation(path), cw);
            let data = std::fs::read(path).map_err(failed)?;
            write_atomic_with(path, &data, mode, cancel, &|tmp| set_orientation(tmp, new).map_err(failed))?;
            Ok(Rotated::Orientation(new))
        }
        Some("png") | Some("webp") if can_replace(path) => {
            let (_, w, h) = Pixbuf::file_info(path).ok_or_else(|| failed("formato de imagem não reconhecido"))?;
            let (w, h) = oriented_size(w as f64, h as f64, read_orientation(path));
            let edit = EditState::new(w, h);
            let edit = if cw { edit.rotate_cw() } else { edit.rotate_ccw() };
            save(path, &edit, Target::Replace, cancel)?;
            Ok(Rotated::Pixels)
        }
        _ => Err(failed("este formato não pode ser rodado e guardado; use o editor (Ctrl+E) e Guardar cópia")),
    }
}

/// Grava a orientação EXIF `orientation` em `path` e confirma que o Optic a lê.
fn set_orientation(path: &Path, orientation: u8) -> Result<(), String> {
    use rexiv2::Orientation as O;
    init_metadata();
    let meta = rexiv2::Metadata::new_from_path(path).map_err(|e| e.to_string())?;
    meta.set_orientation(match orientation {
        2 => O::HorizontalFlip,
        3 => O::Rotate180,
        4 => O::VerticalFlip,
        5 => O::Rotate90HorizontalFlip,
        6 => O::Rotate90,
        7 => O::Rotate90VerticalFlip,
        8 => O::Rotate270,
        _ => O::Normal,
    });
    meta.save_to_file(path).map_err(|e| e.to_string())?;
    if read_orientation(path) != orientation {
        return Err("a orientação gravada não foi lida de volta".into());
    }
    Ok(())
}
