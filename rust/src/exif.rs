//! Porta de src/exif.py: orientação EXIF lida do cabeçalho, sem decodificar a imagem.

use std::fs::File;
use std::io::Read;
use std::path::Path;

pub const ORIENTATION_TAG: u16 = 0x0112;
pub const MAX_HEADER: u64 = 256 * 1024;

/// Orientação EXIF (1–8) de `path`; 1 se não houver ou for inválida.
pub fn read_orientation(path: &Path) -> u8 {
    let mut head = Vec::new();
    match File::open(path) {
        Ok(f) => {
            if f.take(MAX_HEADER).read_to_end(&mut head).is_err() {
                return 1;
            }
        }
        Err(_) => return 1,
    }
    orientation_from_bytes(&head)
}

pub fn orientation_from_bytes(data: &[u8]) -> u8 {
    match find_tiff_block(data).and_then(orientation_from_tiff) {
        Some(v @ 1..=8) => v as u8,
        _ => 1,
    }
}

fn be16(d: &[u8], at: usize) -> Option<u16> {
    d.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]))
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn le32(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn find_tiff_block(data: &[u8]) -> Option<&[u8]> {
    if data.starts_with(&[0xFF, 0xD8]) {
        jpeg_exif(data)
    } else if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        png_exif(data)
    } else if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        webp_exif(data)
    } else if data.starts_with(b"II*\0") || data.starts_with(b"MM\0*") {
        Some(data)
    } else {
        None
    }
}

fn jpeg_exif(data: &[u8]) -> Option<&[u8]> {
    let mut pos = 2;
    while pos + 4 <= data.len() {
        if data[pos] != 0xFF {
            return None;
        }
        let marker = data[pos + 1];
        if marker == 0xFF {
            pos += 1; // bytes de preenchimento
            continue;
        }
        if marker == 0xD9 || marker == 0xDA {
            return None; // fim da imagem ou início dos dados comprimidos
        }
        if (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            pos += 2;
            continue;
        }
        let length = be16(data, pos + 2)? as usize;
        let end = (pos + 2 + length).min(data.len());
        let segment = data.get(pos + 4..end)?;
        if marker == 0xE1 && segment.starts_with(b"Exif\0\0") {
            return Some(&segment[6..]);
        }
        pos += 2 + length;
    }
    None
}

fn png_exif(data: &[u8]) -> Option<&[u8]> {
    let mut pos = 8;
    while pos + 8 <= data.len() {
        let length = be32(data, pos)? as usize;
        let kind = &data[pos + 4..pos + 8];
        if kind == b"eXIf" {
            return data.get(pos + 8..(pos + 8 + length).min(data.len()));
        }
        if kind == b"IDAT" || kind == b"IEND" {
            return None; // eXIf tem de vir antes de IDAT
        }
        pos += 12 + length;
    }
    None
}

fn webp_exif(data: &[u8]) -> Option<&[u8]> {
    let mut pos = 12;
    while pos + 8 <= data.len() {
        let kind = &data[pos..pos + 4];
        let length = le32(data, pos + 4)? as usize;
        if kind == b"EXIF" {
            let block = data.get(pos + 8..(pos + 8 + length).min(data.len()))?;
            // Alguns codificadores mantêm o prefixo 'Exif\0\0' do JPEG.
            return Some(block.strip_prefix(b"Exif\0\0").unwrap_or(block));
        }
        pos += 8 + length + (length & 1);
    }
    None
}

fn orientation_from_tiff(tiff: &[u8]) -> Option<u16> {
    if tiff.len() < 8 {
        return None;
    }
    let big = match &tiff[..2] {
        b"II" => false,
        b"MM" => true,
        _ => return None,
    };
    let u16_at = |at: usize| {
        tiff.get(at..at + 2)
            .map(|b| if big { u16::from_be_bytes([b[0], b[1]]) } else { u16::from_le_bytes([b[0], b[1]]) })
    };
    let u32_at = |at: usize| {
        tiff.get(at..at + 4).map(|b| {
            let a = [b[0], b[1], b[2], b[3]];
            if big { u32::from_be_bytes(a) } else { u32::from_le_bytes(a) }
        })
    };
    let ifd = u32_at(4)? as usize;
    let count = u16_at(ifd)? as usize;
    for i in 0..count {
        let entry = ifd + 2 + i * 12;
        let (tag, kind) = (u16_at(entry)?, u16_at(entry + 2)?);
        if tag == ORIENTATION_TAG && kind == 3 {
            return u16_at(entry + 8);
        }
    }
    None
}

/// Tamanho da imagem depois de aplicada a orientação (5–8 trocam os eixos).
pub fn oriented_size<T: Copy>(width: T, height: T, orientation: u8) -> (T, T) {
    if orientation >= 5 { (height, width) } else { (width, height) }
}

/// Converte um ponto do ficheiro (w×h, sem orientação) para a imagem orientada.
/// Referência pura para os testes; o canvas usa `orientation_ops()`.
pub fn orient_point(orientation: u8, w: f64, h: f64, x: f64, y: f64) -> (f64, f64) {
    match orientation {
        2 => (w - x, y),
        3 => (w - x, h - y),
        4 => (x, h - y),
        5 => (y, x),
        6 => (h - y, x),
        7 => (h - y, w - x),
        8 => (y, w - x),
        _ => (x, y),
    }
}

/// Operação de snapshot; ver `orientation_ops`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Translate(f32, f32),
    Rotate(f32),
    Scale(f32, f32),
}

/// Operações (exteriores → interiores) que levam a textura crua w×h para a
/// imagem orientada. Iguais às de src/canvas.py.
pub fn orientation_ops(orientation: u8, w: f32, h: f32) -> Vec<Op> {
    use Op::*;
    match orientation {
        2 => vec![Translate(w, 0.0), Scale(-1.0, 1.0)],
        3 => vec![Translate(w, h), Rotate(180.0)],
        4 => vec![Translate(0.0, h), Scale(1.0, -1.0)],
        5 => vec![Rotate(270.0), Scale(-1.0, 1.0)],
        6 => vec![Translate(h, 0.0), Rotate(90.0)],
        7 => vec![Translate(h, w), Rotate(90.0), Scale(-1.0, 1.0)],
        8 => vec![Translate(0.0, w), Rotate(270.0)],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiff(value: u16, big: bool) -> Vec<u8> {
        let mut t = Vec::new();
        let p16 = |v: u16| if big { v.to_be_bytes() } else { v.to_le_bytes() };
        let p32 = |v: u32| if big { v.to_be_bytes() } else { v.to_le_bytes() };
        t.extend_from_slice(if big { b"MM\0*" } else { b"II*\0" });
        t.extend_from_slice(&p32(8));
        t.extend_from_slice(&p16(1));
        t.extend_from_slice(&p16(ORIENTATION_TAG));
        t.extend_from_slice(&p16(3));
        t.extend_from_slice(&p32(1));
        t.extend_from_slice(&p16(value));
        t.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        t
    }

    fn jpeg(value: u16, big: bool) -> Vec<u8> {
        let mut payload = b"Exif\0\0".to_vec();
        payload.extend(tiff(value, big));
        let mut d = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16];
        d.extend_from_slice(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        d.extend_from_slice(&[0xFF, 0xE1]);
        d.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        d.extend(payload);
        d.extend_from_slice(&[0xFF, 0xDA, 0, 2]);
        d.extend_from_slice(&[0; 32]);
        d.extend_from_slice(&[0xFF, 0xD9]);
        d
    }

    #[test]
    fn jpeg_all_orientations_both_endians() {
        for big in [false, true] {
            for v in 1..=8u16 {
                assert_eq!(orientation_from_bytes(&jpeg(v, big)), v as u8);
            }
        }
    }

    #[test]
    fn png_webp_tiff() {
        let t = tiff(6, true);
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&[0; 17]);
        png.extend_from_slice(&(t.len() as u32).to_be_bytes());
        png.extend_from_slice(b"eXIf");
        png.extend(&t);
        png.extend_from_slice(&[0; 4]);
        assert_eq!(orientation_from_bytes(&png), 6);

        let t = tiff(8, false);
        let mut body = b"WEBP".to_vec();
        body.extend_from_slice(b"VP8 ");
        body.extend_from_slice(&4u32.to_le_bytes());
        body.extend_from_slice(&[0; 4]);
        body.extend_from_slice(b"EXIF");
        body.extend_from_slice(&(t.len() as u32).to_le_bytes());
        body.extend(&t);
        let mut webp = b"RIFF".to_vec();
        webp.extend_from_slice(&(body.len() as u32).to_le_bytes());
        webp.extend(body);
        assert_eq!(orientation_from_bytes(&webp), 8);

        assert_eq!(orientation_from_bytes(&tiff(3, true)), 3);
    }

    #[test]
    fn missing_or_invalid_defaults_to_1() {
        assert_eq!(orientation_from_bytes(b""), 1);
        assert_eq!(orientation_from_bytes(&[0xFF, 0xD8, 0xFF, 0xD9]), 1);
        assert_eq!(orientation_from_bytes(&jpeg(9, false)), 1);
        assert_eq!(orientation_from_bytes(&jpeg(3, false)[..30]), 1);
        assert_eq!(orientation_from_bytes(b"GIF89a\0\0\0\0\0\0\0\0"), 1);
    }

    #[test]
    fn ops_match_reference() {
        let (w, h) = (40.0f32, 30.0f32);
        for o in 1..=8u8 {
            let (ow, oh) = oriented_size(w, h, o);
            for (x, y) in [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h), (10.0, 5.0)] {
                let (mut px, mut py) = (x, y);
                // A última operação aplica-se primeiro ao ponto.
                for op in orientation_ops(o, w, h).iter().rev() {
                    match *op {
                        Op::Translate(tx, ty) => { px += tx; py += ty; }
                        Op::Scale(sx, sy) => { px *= sx; py *= sy; }
                        Op::Rotate(deg) => {
                            let (c, s) = match deg as i32 % 360 { 90 => (0.0, 1.0), 180 => (-1.0, 0.0), 270 => (0.0, -1.0), _ => (1.0, 0.0) };
                            (px, py) = (px * c - py * s, px * s + py * c);
                        }
                    }
                }
                let (ex, ey) = orient_point(o, w as f64, h as f64, x as f64, y as f64);
                assert!((px as f64 - ex).abs() < 1e-4 && (py as f64 - ey).abs() < 1e-4, "o={o} ({x},{y})");
                assert!(px >= -1e-4 && px <= ow + 1e-4 && py >= -1e-4 && py <= oh + 1e-4);
            }
        }
    }

    #[test]
    fn fixture_has_orientation_6() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/aviso-exif6.jpg");
        assert_eq!(read_orientation(&path), 6);
        assert_eq!(read_orientation(Path::new("/nao/existe.jpg")), 1);
    }
}
