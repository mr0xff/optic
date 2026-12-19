//! Imagem para o OCR: orientada (EXIF) e limitada a 40 MP, em duas versões.
//!
//! - `gray`: o canal mais claro de cada pixel (max(R, G, B)). Fundos coloridos
//!   claros (padrões de segurança, papel de cor) ficam quase brancos e o texto
//!   escuro, que é escuro nos três canais, mantém o contraste.
//! - `color`: a imagem tal como está, para a passagem com limiar adaptativo.

use std::path::Path;

use gtk::gdk_pixbuf::{InterpType, Pixbuf, PixbufRotation};

use super::OcrError;
use crate::exif::{oriented_size, read_orientation};

/// Acima disto (> 40 MP) o OCR corre numa versão reduzida.
pub const MAX_OCR_PIXELS: u64 = 40_000_000;

pub struct PreparedImage {
    /// Imagem orientada/reduzida em tons de cinzento (canal mais claro), em PGM.
    pub gray: Vec<u8>,
    /// A mesma imagem a cores, em PPM.
    pub color: Vec<u8>,
    /// Tamanho da imagem orientada (antes de reduzir).
    pub width: u32,
    pub height: u32,
    /// Pixels do OCR por pixel da imagem orientada (≤ 1).
    pub scale: f32,
    pub orientation: u8,
}

fn apply(orientation: u8, p: &Pixbuf) -> Option<Pixbuf> {
    match orientation {
        2 => p.flip(true),
        3 => p.rotate_simple(PixbufRotation::Upsidedown),
        4 => p.flip(false),
        5 => p.rotate_simple(PixbufRotation::Clockwise)?.flip(true),
        6 => p.rotate_simple(PixbufRotation::Clockwise),
        7 => p.rotate_simple(PixbufRotation::Clockwise)?.flip(false),
        8 => p.rotate_simple(PixbufRotation::Counterclockwise),
        _ => Some(p.clone()),
    }
}

pub fn prepare(path: &Path, max_pixels: u64) -> Result<PreparedImage, OcrError> {
    let orientation = read_orientation(path);
    let (_format, raw_w, raw_h) = Pixbuf::file_info(path)
        .ok_or_else(|| OcrError::Failed(format!("formato de imagem não reconhecido: {}", path.display())))?;
    let (raw_w, raw_h) = (raw_w as u32, raw_h as u32);
    let (width, height) = oriented_size(raw_w, raw_h, orientation);
    let pixels = width as u64 * height as u64;
    let scale = if pixels > max_pixels { (max_pixels as f64 / pixels as f64).sqrt() as f32 } else { 1.0 };

    let failed = || OcrError::Failed(format!("não foi possível preparar a imagem: {}", path.display()));
    let mut pixbuf = Pixbuf::from_file(path).map_err(|e| OcrError::Failed(e.message().to_string()))?;
    if scale < 1.0 {
        // Reduzir antes de rodar: menos pixels para mover.
        let w = ((raw_w as f32 * scale).round() as i32).max(1);
        let h = ((raw_h as f32 * scale).round() as i32).max(1);
        pixbuf = pixbuf.scale_simple(w, h, InterpType::Bilinear).ok_or_else(failed)?;
    }
    let pixbuf = apply(orientation, &pixbuf).ok_or_else(failed)?;
    Ok(PreparedImage { gray: brightest_channel_pgm(&pixbuf), color: ppm(&pixbuf), width, height, scale, orientation })
}

/// PPM (P6) a cores; o alfa é ignorado.
pub fn ppm(pixbuf: &Pixbuf) -> Vec<u8> {
    let (w, h) = (pixbuf.width() as usize, pixbuf.height() as usize);
    let n = pixbuf.n_channels() as usize;
    let stride = pixbuf.rowstride() as usize;
    let bytes = pixbuf.read_pixel_bytes();
    let header = format!("P6\n{w} {h}\n255\n");
    let mut out = Vec::with_capacity(header.len() + w * h * 3);
    out.extend_from_slice(header.as_bytes());
    for y in 0..h {
        let row = &bytes[y * stride..];
        for x in 0..w {
            out.extend_from_slice(&row[x * n..x * n + 3]);
        }
    }
    out
}

/// PGM (P5) com max(R, G, B) de cada pixel; o alfa é ignorado.
pub fn brightest_channel_pgm(pixbuf: &Pixbuf) -> Vec<u8> {
    let (w, h) = (pixbuf.width() as usize, pixbuf.height() as usize);
    let n = pixbuf.n_channels() as usize;
    let stride = pixbuf.rowstride() as usize;
    let bytes = pixbuf.read_pixel_bytes();
    let header = format!("P5\n{w} {h}\n255\n");
    let mut out = Vec::with_capacity(header.len() + w * h);
    out.extend_from_slice(header.as_bytes());
    for y in 0..h {
        let row = &bytes[y * stride..];
        out.extend((0..w).map(|x| {
            let p = &row[x * n..x * n + 3];
            p[0].max(p[1]).max(p[2])
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures").join(name)
    }

    #[test]
    fn upright_image_is_passed_through() {
        let img = prepare(&fixture("pagina-a4.png"), MAX_OCR_PIXELS).unwrap();
        assert_eq!((img.width, img.height, img.scale), (2480, 3508, 1.0));
        assert!(img.gray.starts_with(b"P5\n2480 3508\n255\n"));
        assert!(img.color.starts_with(b"P6\n2480 3508\n255\n"));
        assert_eq!(img.color.len(), "P6\n2480 3508\n255\n".len() + 2480 * 3508 * 3);
    }

    #[test]
    fn exif_image_is_rotated() {
        let img = prepare(&fixture("aviso-exif6.jpg"), MAX_OCR_PIXELS).unwrap();
        assert_eq!(img.orientation, 6);
        assert_eq!((img.width, img.height), (1600, 1200));
        assert!(img.gray.starts_with(b"P5\n1600 1200\n255\n"));
        assert!(img.color.starts_with(b"P6\n1600 1200\n255\n"));
    }

    #[test]
    fn grey_is_the_brightest_channel() {
        let p = Pixbuf::new(gtk::gdk_pixbuf::Colorspace::Rgb, true, 8, 3, 1).unwrap();
        p.put_pixel(0, 0, 230, 200, 235, 255); // fundo rosa claro → quase branco
        p.put_pixel(1, 0, 40, 35, 45, 255); // texto escuro → escuro
        p.put_pixel(2, 0, 20, 60, 140, 255); // texto azul → cinzento médio
        let pgm = brightest_channel_pgm(&p);
        assert_eq!(&pgm[..], b"P5\n3 1\n255\n\xeb\x2d\x8c");
    }

    #[test]
    fn large_image_is_reduced() {
        let img = prepare(&fixture("pagina-a4.png"), 2480 * 3508 / 4).unwrap();
        assert!((img.scale - 0.5).abs() < 1e-3);
        assert_eq!((img.width, img.height), (2480, 3508));
    }
}
