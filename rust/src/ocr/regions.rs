//! Texto que a primeira passagem do Tesseract não viu.
//!
//! Com `--psm 3`, uma coluna isolada (os preços de um menu, os valores de um
//! talão) pode ser deitada fora na análise da página. Linhas só com algarismos
//! e maiúsculas, sem minúsculas de onde tirar a altura do texto, são ainda mal
//! lidas quando a letra é grande ("3,20 €" sai como lixo a 56 px e certo a 28 px).
//!
//! Aqui encontra-se a tinta (escuro sobre claro) que nenhuma caixa cobre e
//! agrupa-se em linhas; o motor junta essas linhas numa imagem só, todas com
//! ~26 px de altura, e lê-as com `--psm 6` numa única chamada. As palavras
//! novas entram na linha da primeira passagem à mesma altura (o preço fica na
//! linha do prato), ou em blocos novos no fim. Sem GTK: testável à parte.

use std::collections::HashMap;

use super::TextBox;

/// Imagem em tons de cinzento (PGM sem cabeçalho).
pub struct Gray<'a> {
    pub width: usize,
    pub height: usize,
    pub data: &'a [u8],
}

impl<'a> Gray<'a> {
    /// Lê um PGM binário (P5, 8 bits) como os de `image::prepare`.
    pub fn from_pgm(pgm: &'a [u8]) -> Option<Self> {
        let mut fields = Vec::new();
        let mut i = 0;
        while fields.len() < 4 {
            while pgm.get(i)?.is_ascii_whitespace() {
                i += 1;
            }
            let start = i;
            while !pgm.get(i)?.is_ascii_whitespace() {
                i += 1;
            }
            fields.push(std::str::from_utf8(&pgm[start..i]).ok()?);
        }
        let (width, height): (usize, usize) = (fields[1].parse().ok()?, fields[2].parse().ok()?);
        let data = pgm.get(i + 1..i + 1 + width * height)?;
        (fields[0] == "P5" && fields[3] == "255").then_some(Self { width, height, data })
    }

    fn at(&self, x: usize, y: usize) -> u8 {
        self.data[y * self.width + x]
    }
}

/// Retângulo em pixels da imagem do OCR.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Region {
    fn right(&self) -> f32 {
        self.x + self.w
    }
    fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

/// Diferença mínima entre a tinta e o fundo à volta.
const INK_CONTRAST: u8 = 60;
/// Fundo mais escuro do que isto não é papel (uma mesa, uma foto).
const MIN_BACKGROUND: u8 = 120;
/// Raio do fundo local, em pixels: maior do que o interior das letras.
const BACKGROUND_RADIUS_PX: usize = 24;
/// Uma "letra" com mais tinta do que isto na sua caixa é uma mancha (a borda de
/// uma folha, uma sombra), não texto.
const MAX_INK_DENSITY: f32 = 0.8;
/// Alturas aceites para uma linha de texto, em pixels do OCR.
const MIN_LINE_PX: f32 = 10.0;
const MAX_LINE_PX: f32 = 250.0;
/// Acima disto a imagem é ruído (padrões, fotos): não se tenta.
const MAX_BLOBS: usize = 4000;
pub const MAX_REGIONS: usize = 60;

/// Linhas de texto escuro sobre claro que nenhuma das `covered` (pixels do OCR)
/// toca, da maior para a menor (no máximo `MAX_REGIONS`).
pub fn uncovered_text(gray: &Gray, covered: &[Region]) -> Vec<Region> {
    let (w, h) = (gray.width, gray.height);
    if w == 0 || h == 0 {
        return Vec::new();
    }
    // Grelha de células: o mínimo (tinta) e o máximo (fundo) de cada uma.
    let cell = ((w.max(h) as f32 / 1000.0).round() as usize).max(2);
    let (gw, gh) = (w.div_ceil(cell), h.div_ceil(cell));
    let mut cmin = vec![255u8; gw * gh];
    let mut cmax = vec![0u8; gw * gh];
    for y in 0..h {
        let row = (y / cell) * gw;
        for x in 0..w {
            let v = gray.at(x, y);
            let g = row + x / cell;
            cmin[g] = cmin[g].min(v);
            cmax[g] = cmax[g].max(v);
        }
    }
    // Fundo local: o máximo numa janela à volta (filtro separável).
    let r = (BACKGROUND_RADIUS_PX / cell).max(1);
    let bg = max_filter(&max_filter(&cmax, gw, gh, r, true), gw, gh, r, false);
    let mut ink: Vec<bool> =
        (0..gw * gh).map(|g| bg[g] >= MIN_BACKGROUND && bg[g].saturating_sub(cmin[g]) > INK_CONTRAST).collect();

    // Tinta já lida (com folga: acentos, vírgulas, sublinhados) não conta.
    for b in covered {
        let m = b.h * 0.3;
        let (x0, y0) = (((b.x - m) / cell as f32).floor().max(0.0) as usize, ((b.y - m) / cell as f32).floor().max(0.0) as usize);
        let x1 = (((b.right() + m) / cell as f32).ceil() as usize).min(gw);
        let y1 = (((b.bottom() + m) / cell as f32).ceil() as usize).min(gh);
        for gy in y0..y1 {
            ink[gy * gw + x0.min(x1)..gy * gw + x1].fill(false);
        }
    }

    let Some(blobs) = components(&ink, gw, gh, MAX_BLOBS) else { return Vec::new() };
    let c = cell as f32;
    let mut letters: Vec<(Region, usize)> = blobs
        .into_iter()
        .filter(|b| b.cells as f32 <= MAX_INK_DENSITY * (b.w * b.h) as f32)
        .map(|b| (Region { x: b.x as f32 * c, y: b.y as f32 * c, w: b.w as f32 * c, h: b.h as f32 * c }, 1))
        .filter(|(r, _)| r.h <= MAX_LINE_PX)
        .collect();
    letters.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));

    // Letras vizinhas à mesma altura formam uma linha.
    let mut lines: Vec<(Region, usize)> = Vec::new();
    for (letter, n) in letters {
        // A linha com que mais se sobrepõe na vertical (uma vírgula, mais baixa,
        // não pode roubar o algarismo seguinte à linha do anterior).
        let overlap = |line: &Region| line.bottom().min(letter.bottom()) - line.y.max(letter.y);
        let joined = lines
            .iter_mut()
            .filter(|(line, _)| {
                overlap(line) >= 0.4 * line.h.min(letter.h) && letter.x - line.right() <= 1.2 * line.h.max(letter.h)
            })
            .max_by(|a, b| overlap(&a.0).total_cmp(&overlap(&b.0)));
        match joined {
            Some((line, count)) => {
                let (x0, y0) = (line.x.min(letter.x), line.y.min(letter.y));
                *line = Region { x: x0, y: y0, w: line.right().max(letter.right()) - x0, h: line.bottom().max(letter.bottom()) - y0 };
                *count += n;
            }
            None => lines.push((letter, n)),
        }
    }
    let mut regions: Vec<Region> = lines
        .into_iter()
        .filter(|(r, n)| *n >= 2 && r.h >= MIN_LINE_PX && r.h <= MAX_LINE_PX && r.w >= 0.8 * r.h)
        .map(|(r, _)| r)
        .collect();
    regions.sort_by(|a, b| (b.w * b.h).total_cmp(&(a.w * a.h)));
    regions.truncate(MAX_REGIONS);
    regions
}

fn max_filter(src: &[u8], w: usize, h: usize, r: usize, horizontal: bool) -> Vec<u8> {
    let mut out = vec![0u8; src.len()];
    for y in 0..h {
        for x in 0..w {
            let v = if horizontal {
                let row = &src[y * w..y * w + w];
                *row[x.saturating_sub(r)..(x + r + 1).min(w)].iter().max().unwrap()
            } else {
                (y.saturating_sub(r)..(y + r + 1).min(h)).map(|yy| src[yy * w + x]).max().unwrap()
            };
            out[y * w + x] = v;
        }
    }
    out
}

struct Blob {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    cells: usize,
}

/// Componentes ligadas (8 vizinhos); `None` se houver mais do que `max`.
fn components(mask: &[bool], w: usize, h: usize, max: usize) -> Option<Vec<Blob>> {
    let mut seen = vec![false; mask.len()];
    let mut blobs = Vec::new();
    let mut stack = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] || seen[start] {
            continue;
        }
        if blobs.len() >= max {
            return None;
        }
        seen[start] = true;
        stack.push(start);
        let (mut x0, mut y0, mut x1, mut y1, mut cells) = (usize::MAX, usize::MAX, 0, 0, 0);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            cells += 1;
            for ny in y.saturating_sub(1)..(y + 2).min(h) {
                for nx in x.saturating_sub(1)..(x + 2).min(w) {
                    let j = ny * w + nx;
                    if mask[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        blobs.push(Blob { x: x0, y: y0, w: x1 - x0 + 1, h: y1 - y0 + 1, cells });
    }
    Some(blobs)
}

/// Uma região na imagem empilhada: onde está e com que escala.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    /// Recorte na imagem do OCR (com margem).
    pub src: Region,
    /// Posição (canto superior esquerdo) na imagem empilhada.
    pub dst_x: usize,
    pub dst_y: usize,
    pub dst_w: usize,
    pub dst_h: usize,
    /// Pixels da imagem empilhada por pixel do OCR.
    pub scale: f32,
}

/// Altura das linhas na imagem empilhada: o Tesseract lê mal algarismos grandes
/// (e pequenos). Medido em menus de 30 a 80 px: 26 px, ampliando até 2×.
const TARGET_LINE_PX: f32 = 26.0;
const MIN_SCALE: f32 = 0.25;
const MAX_SCALE: f32 = 2.0;

/// Empilha as `regions` numa imagem PGM, cada uma reduzida (ou ampliada) a
/// ~26 px de altura, com uma margem da cor do fundo à volta e branco entre elas.
pub fn stack(gray: &Gray, regions: &[Region]) -> (Vec<u8>, Vec<Tile>) {
    let mut tiles = Vec::new();
    let mut y = 0usize;
    let mut width = 0usize;
    for r in regions {
        let scale = (TARGET_LINE_PX / r.h).clamp(MIN_SCALE, MAX_SCALE);
        let m = 0.5 * r.h;
        let x0 = (r.x - m).max(0.0).floor();
        let y0 = (r.y - m).max(0.0).floor();
        let x1 = (r.right() + m).min(gray.width as f32).ceil();
        let y1 = (r.bottom() + m).min(gray.height as f32).ceil();
        let src = Region { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
        let (dw, dh) = (((src.w * scale).round() as usize).max(1), ((src.h * scale).round() as usize).max(1));
        let gap = ((0.6 * dh as f32) as usize).max(12);
        y += gap;
        tiles.push(Tile { src, dst_x: gap, dst_y: y, dst_w: dw, dst_h: dh, scale });
        y += dh;
        width = width.max(gap * 2 + dw);
    }
    let height = y + tiles.last().map_or(0, |t| ((0.6 * t.dst_h as f32) as usize).max(12));
    let header = format!("P5\n{width} {height}\n255\n");
    let mut out = vec![255u8; header.len() + width * height];
    out[..header.len()].copy_from_slice(header.as_bytes());
    let pixels = &mut out[header.len()..];
    for (t, r) in tiles.iter().zip(regions) {
        // Só a linha (com uma folga pequena) vem da imagem; a margem à volta é
        // o fundo da linha, para não trazer bordas, sombras ou a linha vizinha.
        let pad = (0.15 * r.h).max(2.0);
        let keep = Region { x: r.x - pad, y: r.y - pad, w: r.w + 2.0 * pad, h: r.h + 2.0 * pad };
        let bg = background(gray, r);
        let inv = 1.0 / t.scale;
        for dy in 0..t.dst_h {
            let sy0 = t.src.y + dy as f32 * inv;
            let sy1 = (sy0 + inv).min(t.src.bottom());
            for dx in 0..t.dst_w {
                let sx0 = t.src.x + dx as f32 * inv;
                let sx1 = (sx0 + inv).min(t.src.right());
                let inside = sx1 > keep.x && sx0 < keep.right() && sy1 > keep.y && sy0 < keep.bottom();
                pixels[(t.dst_y + dy) * width + t.dst_x + dx] = if inside { area_mean(gray, sx0, sy0, sx1, sy1) } else { bg };
            }
        }
    }
    (out, tiles)
}

/// Fundo de uma linha: o percentil 90 dos seus pixels (o papel, não a tinta).
fn background(gray: &Gray, r: &Region) -> u8 {
    let mut hist = [0u32; 256];
    let (x0, y0) = (r.x.max(0.0) as usize, r.y.max(0.0) as usize);
    let x1 = (r.right().ceil() as usize).min(gray.width);
    let y1 = (r.bottom().ceil() as usize).min(gray.height);
    for y in y0..y1 {
        for x in x0..x1 {
            hist[gray.at(x, y) as usize] += 1;
        }
    }
    let total: u32 = hist.iter().sum();
    let mut seen = 0;
    for (v, n) in hist.iter().enumerate() {
        seen += n;
        if seen as f32 >= 0.9 * total as f32 {
            return v as u8;
        }
    }
    255
}

/// Média dos pixels inteiros que o retângulo [x0, x1) × [y0, y1) toca.
fn area_mean(gray: &Gray, x0: f32, y0: f32, x1: f32, y1: f32) -> u8 {
    let (xa, ya) = (x0.floor() as usize, y0.floor() as usize);
    let xb = (x1.ceil() as usize).clamp(xa + 1, gray.width);
    let yb = (y1.ceil() as usize).clamp(ya + 1, gray.height);
    let (mut sum, mut n) = (0u32, 0u32);
    for y in ya.min(gray.height - 1)..yb {
        for x in xa.min(gray.width - 1)..xb {
            sum += gray.at(x, y) as u32;
            n += 1;
        }
    }
    (sum / n.max(1)) as u8
}

/// Leva as caixas lidas na imagem empilhada de volta à imagem do OCR. Palavras
/// fora de qualquer região são descartadas.
pub fn unstack(boxes: Vec<TextBox>, tiles: &[Tile]) -> Vec<TextBox> {
    boxes
        .into_iter()
        .filter_map(|mut b| {
            let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
            let t = tiles.iter().find(|t| {
                cx >= t.dst_x as f32 && cx < (t.dst_x + t.dst_w) as f32 && cy >= t.dst_y as f32 && cy < (t.dst_y + t.dst_h) as f32
            })?;
            let map = |x: f32, y: f32| (t.src.x + (x - t.dst_x as f32) / t.scale, t.src.y + (y - t.dst_y as f32) / t.scale);
            let (x, y) = map(b.x, b.y);
            (b.x, b.y, b.w, b.h) = (x, y, b.w / t.scale, b.h / t.scale);
            b.quad = b.quad.map(|(qx, qy)| map(qx, qy));
            Some(b)
        })
        .collect()
}

/// Junta as palavras `extra` às da primeira passagem, em ordem de leitura.
/// Uma palavra entra na linha cuja faixa vertical contém o seu centro (o preço
/// na linha do prato) e as palavras dessa linha são renumeradas da esquerda
/// para a direita. As restantes formam linhas novas, num bloco novo no fim, de
/// cima para baixo. `extra` tem de vir com a linha da passagem extra em
/// `block`/`line` (uma região por linha).
pub fn merge(mut boxes: Vec<TextBox>, extra: Vec<TextBox>) -> Vec<TextBox> {
    if extra.is_empty() {
        return boxes;
    }
    // Faixa vertical de cada linha da primeira passagem.
    let mut bands: HashMap<(u32, u32), (f32, f32)> = HashMap::new();
    for b in &boxes {
        let band = bands.entry((b.block, b.line)).or_insert((f32::MAX, f32::MIN));
        *band = (band.0.min(b.y), band.1.max(b.y + b.h));
    }
    let mut touched: Vec<(u32, u32)> = Vec::new();
    let mut orphans: Vec<TextBox> = Vec::new();
    for mut e in extra {
        let cy = e.y + e.h / 2.0;
        let best = bands
            .iter()
            .filter(|(_, (top, bottom))| cy >= *top && cy <= *bottom)
            .min_by(|a, b| {
                let d = |(top, bottom): &(f32, f32)| ((top + bottom) / 2.0 - cy).abs();
                d(a.1).total_cmp(&d(b.1)).then(a.0.cmp(b.0))
            })
            .map(|(k, _)| *k);
        match best {
            Some(key) => {
                (e.block, e.line) = key;
                touched.push(key);
                boxes.push(e);
            }
            None => orphans.push(e),
        }
    }
    // Linhas novas: as regiões sem linha, de cima para baixo, num bloco no fim.
    if !orphans.is_empty() {
        let block = boxes.iter().map(|b| b.block).max().unwrap_or(0) + 1;
        let mut groups: Vec<((u32, u32), f32)> = Vec::new();
        for o in &orphans {
            let key = (o.block, o.line);
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, top)) => *top = top.min(o.y),
                None => groups.push((key, o.y)),
            }
        }
        groups.sort_by(|a, b| a.1.total_cmp(&b.1));
        for mut o in orphans {
            let line = groups.iter().position(|(k, _)| *k == (o.block, o.line)).unwrap() as u32;
            (o.block, o.line) = (block, line);
            touched.push((block, line));
            boxes.push(o);
        }
    }
    // Ordem das palavras nas linhas que mudaram: da esquerda para a direita.
    touched.sort();
    touched.dedup();
    for key in touched {
        let mut idx: Vec<usize> = (0..boxes.len()).filter(|&i| (boxes[i].block, boxes[i].line) == key).collect();
        idx.sort_by(|&a, &b| boxes[a].x.total_cmp(&boxes[b].x));
        for (n, i) in idx.into_iter().enumerate() {
            boxes[i].word = n as u32 + 1;
        }
    }
    boxes.sort_by_key(|b| (b.block, b.line, b.word));
    boxes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, x: f32, y: f32, w: f32, h: f32, block: u32, line: u32, n: u32) -> TextBox {
        TextBox {
            text: text.into(), x, y, w, h,
            quad: [(x, y), (x + w, y), (x + w, y + h), (x, y + h)],
            block, line, word: n, confidence: 0.9,
        }
    }

    /// Página branca com "letras" (retângulos escuros com buracos) nos sítios dados.
    fn page(w: usize, h: usize, letters: &[(usize, usize, usize, usize)]) -> Vec<u8> {
        let mut px = vec![235u8; w * h];
        for &(x, y, lw, lh) in letters {
            for yy in y..y + lh {
                for xx in x..x + lw {
                    let edge = xx < x + 4 || xx >= x + lw - 4 || yy < y + 4 || yy >= y + lh - 4;
                    if edge {
                        px[yy * w + xx] = 30;
                    }
                }
            }
        }
        let mut pgm = format!("P5\n{w} {h}\n255\n").into_bytes();
        pgm.extend(px);
        pgm
    }

    /// Uma "linha" de `n` letras de 30×40 a começar em (x, y).
    fn line_of(n: usize, x: usize, y: usize) -> Vec<(usize, usize, usize, usize)> {
        (0..n).map(|i| (x + i * 40, y, 30, 40)).collect()
    }

    #[test]
    fn reads_pgm_headers() {
        let pgm = page(7, 3, &[]);
        let g = Gray::from_pgm(&pgm).unwrap();
        assert_eq!((g.width, g.height, g.data.len()), (7, 3, 21));
        assert!(Gray::from_pgm(b"P6\n1 1\n255\n\0\0\0").is_none());
        assert!(Gray::from_pgm(b"P5\n2 2\n255\n\0").is_none());
    }

    #[test]
    fn finds_only_the_column_nobody_read() {
        let mut letters = Vec::new();
        for i in 0..4 {
            letters.extend(line_of(6, 100, 100 + i * 120)); // pratos (lidos)
            letters.extend(line_of(3, 900, 100 + i * 120)); // preços (por ler)
        }
        let pgm = page(1200, 600, &letters);
        let gray = Gray::from_pgm(&pgm).unwrap();
        let covered: Vec<Region> = (0..4).map(|i| Region { x: 100.0, y: 100.0 + i as f32 * 120.0, w: 230.0, h: 40.0 }).collect();
        let mut found = uncovered_text(&gray, &covered);
        found.sort_by(|a, b| a.y.total_cmp(&b.y));
        assert_eq!(found.len(), 4, "{found:?}");
        for (i, r) in found.iter().enumerate() {
            let y = 100.0 + i as f32 * 120.0;
            assert!((r.x - 900.0).abs() <= 4.0 && (r.y - y).abs() <= 4.0, "{r:?}");
            assert!((r.w - 110.0).abs() <= 6.0 && (r.h - 40.0).abs() <= 6.0, "{r:?}");
        }
        // Tudo lido: nada a fazer.
        let all: Vec<Region> = found.iter().copied().chain(covered.iter().copied()).collect();
        assert!(uncovered_text(&gray, &all).is_empty());
    }

    #[test]
    fn a_low_comma_does_not_split_the_line() {
        // "2,90": a vírgula, mais baixa, não pode levar o "9" e deixar o "2" sozinho.
        let letters = [(600, 200, 30, 40), (636, 228, 8, 20), (650, 200, 30, 40), (690, 200, 30, 40)];
        let pgm = page(1000, 500, &letters);
        let found = uncovered_text(&Gray::from_pgm(&pgm).unwrap(), &[]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!((found[0].x - 600.0).abs() <= 4.0 && (found[0].w - 120.0).abs() <= 6.0, "{found:?}");
    }

    #[test]
    fn ignores_specks_and_dark_areas() {
        // Um ponto solto, e uma "mesa" escura com a borda de uma folha clara.
        let (w, h) = (800, 400);
        let mut px = vec![90u8; w * h];
        for y in 50..350 {
            for x in 100..700 {
                px[y * w + x] = 240;
            }
        }
        for y in 200..206 {
            for x in 300..306 {
                px[y * w + x] = 20;
            }
        }
        let mut pgm = format!("P5\n{w} {h}\n255\n").into_bytes();
        pgm.extend(px);
        assert!(uncovered_text(&Gray::from_pgm(&pgm).unwrap(), &[]).is_empty());
    }

    #[test]
    fn stacked_tiles_map_back_to_the_image() {
        let pgm = page(1000, 500, &line_of(3, 600, 200));
        let gray = Gray::from_pgm(&pgm).unwrap();
        let region = Region { x: 600.0, y: 200.0, w: 110.0, h: 52.0 };
        let (out, tiles) = stack(&gray, &[region]);
        let t = tiles[0];
        assert!((t.scale - 0.5).abs() < 1e-6);
        let stacked = Gray::from_pgm(&out).unwrap();
        // O canto da primeira letra (600, 200) cai em tinta na imagem empilhada.
        let (sx, sy) = (t.dst_x as f32 + (600.0 - t.src.x) * t.scale, t.dst_y as f32 + (200.0 - t.src.y) * t.scale);
        assert!(stacked.at(sx as usize + 1, sy as usize + 1) < 100);
        assert_eq!(stacked.at(0, 0), 255);
        // Uma caixa lida na imagem empilhada volta ao sítio da região.
        let b = word("3,20", sx, sy, 55.0, 20.0, 1, 0, 1);
        let back = unstack(vec![b, word("fora", 0.0, 0.0, 2.0, 2.0, 1, 0, 2)], &tiles);
        assert_eq!(back.len(), 1);
        assert!((back[0].x - 600.0).abs() < 1.0 && (back[0].y - 200.0).abs() < 1.0, "{:?}", back[0]);
        assert!((back[0].w - 110.0).abs() < 1e-3 && (back[0].h - 40.0).abs() < 1e-3);
        assert_eq!(back[0].quad[2], (back[0].x + back[0].w, back[0].y + back[0].h));
    }

    #[test]
    fn prices_join_the_line_of_their_dish() {
        let boxes = vec![
            word("Galão", 100.0, 100.0, 120.0, 40.0, 1, 0, 1),
            word("e", 230.0, 110.0, 20.0, 30.0, 1, 0, 2),
            word("Café", 100.0, 250.0, 100.0, 40.0, 1, 1, 1),
            word("Fim", 100.0, 900.0, 80.0, 40.0, 2, 0, 1),
        ];
        let extra = vec![
            word("3,20", 900.0, 102.0, 90.0, 45.0, 1, 0, 1),
            word("€", 1000.0, 102.0, 30.0, 40.0, 1, 0, 2),
            word("0,80", 900.0, 252.0, 90.0, 45.0, 1, 1, 1),
            word("Total", 100.0, 600.0, 90.0, 40.0, 1, 3, 1),
            word("Nota", 100.0, 500.0, 90.0, 40.0, 1, 2, 1),
            word("9,90", 300.0, 600.0, 90.0, 40.0, 1, 3, 2),
        ];
        let merged = merge(boxes, extra);
        let got: Vec<(&str, u32, u32, u32)> = merged.iter().map(|b| (b.text.as_str(), b.block, b.line, b.word)).collect();
        assert_eq!(
            got,
            [
                ("Galão", 1, 0, 1), ("e", 1, 0, 2), ("3,20", 1, 0, 3), ("€", 1, 0, 4),
                ("Café", 1, 1, 1), ("0,80", 1, 1, 2),
                ("Fim", 2, 0, 1),
                ("Nota", 3, 0, 1), ("Total", 3, 1, 1), ("9,90", 3, 1, 2),
            ]
        );
    }

    #[test]
    fn nothing_extra_changes_nothing() {
        let boxes = vec![word("a", 0.0, 0.0, 1.0, 1.0, 3, 1, 7)];
        assert_eq!(merge(boxes.clone(), Vec::new()), boxes);
    }
}
