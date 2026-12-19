//! Porta de src/ocr/image.py: imagem orientada (EXIF) e limitada a 40 MP para o OCR.

use std::path::{Path, PathBuf};

use gtk::gdk_pixbuf::{InterpType, Pixbuf, PixbufRotation};

use super::OcrError;
use crate::exif::{oriented_size, read_orientation};

/// Acima disto (> 40 MP) o OCR corre numa versão reduzida.
pub const MAX_OCR_PIXELS: u64 = 40_000_000;

pub struct PreparedImage {
    /// Ficheiro original, se puder ser usado tal como está.
    pub path: Option<PathBuf>,
    /// Ou a imagem orientada/reduzida, codificada em BMP.
    pub data: Option<Vec<u8>>,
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

    if orientation == 1 && scale == 1.0 {
        return Ok(PreparedImage { path: Some(path.to_path_buf()), data: None, width, height, scale, orientation });
    }

    let failed = || OcrError::Failed(format!("não foi possível preparar a imagem: {}", path.display()));
    let mut pixbuf = Pixbuf::from_file(path).map_err(|e| OcrError::Failed(e.message().to_string()))?;
    if scale < 1.0 {
        // Reduzir antes de rodar: menos pixels para mover.
        let w = ((raw_w as f32 * scale).round() as i32).max(1);
        let h = ((raw_h as f32 * scale).round() as i32).max(1);
        pixbuf = pixbuf.scale_simple(w, h, InterpType::Bilinear).ok_or_else(failed)?;
    }
    let pixbuf = apply(orientation, &pixbuf).ok_or_else(failed)?;
    let data = pixbuf.save_to_bufferv("bmp", &[]).map_err(|e| OcrError::Failed(e.message().to_string()))?;
    Ok(PreparedImage { path: None, data: Some(data), width, height, scale, orientation })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures").join(name)
    }

    #[test]
    fn upright_image_is_passed_through() {
        let img = prepare(&fixture("pagina-a4.png"), MAX_OCR_PIXELS).unwrap();
        assert!(img.path.is_some() && img.data.is_none());
        assert_eq!((img.width, img.height, img.scale), (2480, 3508, 1.0));
    }

    #[test]
    fn exif_image_is_rotated() {
        let img = prepare(&fixture("aviso-exif6.jpg"), MAX_OCR_PIXELS).unwrap();
        assert_eq!(img.orientation, 6);
        assert_eq!((img.width, img.height), (1600, 1200));
        let data = img.data.unwrap();
        assert_eq!(&data[..2], b"BM");
        let w = i32::from_le_bytes(data[18..22].try_into().unwrap());
        let h = i32::from_le_bytes(data[22..26].try_into().unwrap());
        assert_eq!((w, h.abs()), (1600, 1200));
    }

    #[test]
    fn large_image_is_reduced() {
        let img = prepare(&fixture("pagina-a4.png"), 2480 * 3508 / 4).unwrap();
        assert!((img.scale - 0.5).abs() < 1e-3);
        assert_eq!((img.width, img.height), (2480, 3508));
    }
}
