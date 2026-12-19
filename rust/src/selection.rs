//! Porta de src/selection.py: modelo de seleção de texto, sem GTK.
//!
//! As palavras são as `TextBox` do OCR, na ordem da lista (= ordem de
//! leitura). Uma seleção é um intervalo contíguo de índices, como num editor.
//! Todas as coordenadas são da imagem orientada.

use crate::ocr::TextBox;

/// Entre duas linhas do mesmo bloco, um intervalo vertical maior do que esta
/// fração da altura da linha conta como mudança de parágrafo.
pub const PARAGRAPH_GAP: f32 = 0.9;

pub type Quad = [(f32, f32); 4];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub first: usize,
    pub last: usize,
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    /// Palavra onde a seleção começou.
    pub anchor: usize,
    /// Palavra onde está agora (pode ser anterior à âncora).
    pub focus: usize,
}

impl Selection {
    pub fn new(anchor: usize, focus: usize) -> Self {
        Self { anchor, focus }
    }
    pub fn start(&self) -> usize {
        self.anchor.min(self.focus)
    }
    pub fn end(&self) -> usize {
        self.anchor.max(self.focus)
    }
    pub fn contains(&self, index: usize) -> bool {
        self.start() <= index && index <= self.end()
    }
}

/// Ponto dentro de um quadrilátero convexo (qualquer sentido de rotação).
fn point_in_quad(quad: &Quad, x: f32, y: f32) -> bool {
    let mut sign = 0;
    for i in 0..4 {
        let (x1, y1) = quad[i];
        let (x2, y2) = quad[(i + 1) % 4];
        let cross = (x2 - x1) * (y - y1) - (y2 - y1) * (x - x1);
        if cross != 0.0 {
            let s = if cross > 0.0 { 1 } else { -1 };
            if sign == 0 {
                sign = s;
            } else if s != sign {
                return false;
            }
        }
    }
    true
}

fn axis_distance(start: f32, size: f32, v: f32) -> f32 {
    (start - v).max(0.0).max(v - (start + size))
}

#[derive(Debug, Default, Clone)]
pub struct TextLayout {
    pub boxes: Vec<TextBox>,
    pub lines: Vec<Line>,
    line_of: Vec<usize>,
}

impl TextLayout {
    pub fn new(boxes: Vec<TextBox>) -> Self {
        let mut lines = Vec::new();
        let mut start = 0;
        for i in 1..=boxes.len() {
            if i == boxes.len() || (boxes[i].block, boxes[i].line) != (boxes[start].block, boxes[start].line) {
                let words = &boxes[start..i];
                let fold = |init: f32, f: fn(f32, f32) -> f32, g: &dyn Fn(&TextBox) -> f32| words.iter().map(g).fold(init, f);
                lines.push(Line {
                    first: start,
                    last: i - 1,
                    top: fold(f32::INFINITY, f32::min, &|b| b.y),
                    bottom: fold(f32::NEG_INFINITY, f32::max, &|b| b.y + b.h),
                    left: fold(f32::INFINITY, f32::min, &|b| b.x),
                    right: fold(f32::NEG_INFINITY, f32::max, &|b| b.x + b.w),
                });
                start = i;
            }
        }
        let mut line_of = vec![0; boxes.len()];
        for (li, line) in lines.iter().enumerate() {
            for slot in &mut line_of[line.first..=line.last] {
                *slot = li;
            }
        }
        Self { boxes, lines, line_of }
    }

    pub fn len(&self) -> usize {
        self.boxes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.boxes.is_empty()
    }

    pub fn line_of(&self, index: usize) -> &Line {
        &self.lines[self.line_of[index]]
    }

    /// Índice da palavra sob o ponto (com `slop` pixels de tolerância).
    pub fn word_at(&self, x: f32, y: f32, slop: f32) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for (i, b) in self.boxes.iter().enumerate() {
            if point_in_quad(&b.quad, x, y) {
                return Some(i);
            }
            if slop > 0.0 {
                let dist = axis_distance(b.x, b.w, x).max(axis_distance(b.y, b.h, y));
                if dist <= slop && best.is_none_or(|(_, d)| dist < d) {
                    best = Some((i, dist));
                }
            }
        }
        best.map(|(i, _)| i)
    }

    /// Palavra a usar como extremo da seleção quando o ponteiro não está numa palavra.
    pub fn nearest_word(&self, x: f32, y: f32) -> Option<usize> {
        if self.boxes.is_empty() {
            return None;
        }
        if let Some(hit) = self.word_at(x, y, 0.0) {
            return Some(hit);
        }
        let line_distance = |l: &Line| (axis_distance(l.top, l.bottom - l.top, y), axis_distance(l.left, l.right - l.left, x));
        let line = self
            .lines
            .iter()
            .min_by(|a, b| line_distance(a).partial_cmp(&line_distance(b)).unwrap())?;
        (line.first..=line.last).min_by(|&a, &b| {
            let (ba, bb) = (&self.boxes[a], &self.boxes[b]);
            axis_distance(ba.x, ba.w, x).partial_cmp(&axis_distance(bb.x, bb.w, x)).unwrap()
        })
    }

    pub fn word_selection(&self, index: usize) -> Selection {
        Selection::new(index, index)
    }

    pub fn line_selection(&self, index: usize) -> Selection {
        let line = self.line_of(index);
        Selection::new(line.first, line.last)
    }

    pub fn all_selection(&self) -> Option<Selection> {
        (!self.boxes.is_empty()).then(|| Selection::new(0, self.boxes.len() - 1))
    }

    /// Texto selecionado: mesma linha → espaço; linha seguinte → '\n';
    /// novo bloco ou intervalo vertical grande → '\n\n'.
    pub fn text(&self, selection: Option<Selection>) -> String {
        let Some(sel) = selection.or_else(|| self.all_selection()) else { return String::new() };
        let mut out = String::new();
        for i in sel.start()..=sel.end() {
            if i > sel.start() {
                out.push_str(self.separator(i - 1, i));
            }
            out.push_str(&self.boxes[i].text);
        }
        out
    }

    fn separator(&self, prev: usize, cur: usize) -> &'static str {
        let (a, b) = (&self.boxes[prev], &self.boxes[cur]);
        if a.block != b.block {
            return "\n\n";
        }
        if a.line == b.line {
            return " ";
        }
        let (la, lb) = (self.line_of(prev), self.line_of(cur));
        let height = (la.bottom - la.top).max(1.0);
        if lb.top - la.bottom > PARAGRAPH_GAP * height {
            "\n\n"
        } else {
            "\n"
        }
    }

    /// Retângulo orientado que envolve as palavras `first..=last` (da mesma
    /// linha), alinhado com a direção da linha inteira: acompanha texto inclinado
    /// e tem a altura da linha, mesmo que as palavras nas pontas sejam baixas.
    pub fn span_quad(&self, first: usize, last: usize) -> Quad {
        let line = self.line_of(first);
        // Direção da linha: soma das arestas superiores das palavras. Vem do motor
        // (o Tesseract dá retângulos direitos; um motor que conheça a inclinação
        // dá quadriláteros inclinados); estimá-la pelas posições das palavras
        // inclinaria linhas direitas com palavras de alturas diferentes.
        let (dx, dy) = self.boxes[line.first..=line.last]
            .iter()
            .fold((0.0f32, 0.0f32), |(dx, dy), b| (dx + b.quad[1].0 - b.quad[0].0, dy + b.quad[1].1 - b.quad[0].1));
        let length = dx.hypot(dy);
        let (ux, uy) = if length > 1e-6 { (dx / length, dy / length) } else { (1.0, 0.0) };
        let (vx, vy) = (-uy, ux);
        let (mut a0, mut a1, mut c0, mut c1) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
        for (x, y) in self.boxes[first..=last].iter().flat_map(|b| b.quad) {
            let (a, c) = (x * ux + y * uy, x * vx + y * vy);
            (a0, a1, c0, c1) = (a0.min(a), a1.max(a), c0.min(c), c1.max(c));
        }
        let point = |a: f32, c: f32| (a * ux + c * vx, a * uy + c * vy);
        [point(a0, c0), point(a1, c0), point(a1, c1), point(a0, c1)]
    }

    /// Um quadrilátero por linha de texto: as zonas realçadas no modo texto.
    pub fn line_quads(&self) -> Vec<Quad> {
        self.lines.iter().map(|l| self.span_quad(l.first, l.last)).collect()
    }

    /// Se a linha `index` e a seguinte pertencem ao mesmo parágrafo, devolve o
    /// intervalo entre elas (≥ 0, pixels da imagem), medido na perpendicular da
    /// linha para funcionar com texto inclinado; senão None. O critério de
    /// parágrafo é o de `text()`: mesmo bloco e intervalo ≤ PARAGRAPH_GAP × altura.
    pub fn joined_to_next(&self, index: usize) -> Option<f32> {
        let (a, b) = (self.lines.get(index)?, self.lines.get(index + 1)?);
        if self.boxes[a.first].block != self.boxes[b.first].block {
            return None;
        }
        let [a0, _, a2, a3] = self.span_quad(a.first, a.last);
        let [b0, b1, _, _] = self.span_quad(b.first, b.last);
        let (vx, vy) = (a3.0 - a0.0, a3.1 - a0.1);
        let height = vx.hypot(vy);
        if height <= 1e-6 {
            return None;
        }
        let (vx, vy) = (vx / height, vy / height);
        // do meio da base da linha de cima ao meio do topo da linha de baixo
        let dx = (b0.0 + b1.0 - a3.0 - a2.0) / 2.0;
        let dy = (b0.1 + b1.1 - a3.1 - a2.1) / 2.0;
        let gap = dx * vx + dy * vy;
        (gap <= PARAGRAPH_GAP * height).then_some(gap.max(0.0))
    }

    /// (quadrilátero, intervalo para a linha de cima, para a de baixo) por linha;
    /// o intervalo é None quando a linha vizinha é de outro parágrafo.
    pub fn line_bands(&self) -> Vec<(Quad, Option<f32>, Option<f32>)> {
        self.line_quads()
            .into_iter()
            .enumerate()
            .map(|(i, quad)| (quad, i.checked_sub(1).and_then(|p| self.joined_to_next(p)), self.joined_to_next(i)))
            .collect()
    }

    /// Um quadrilátero por linha tocada pela seleção, da primeira à última palavra
    /// selecionada nessa linha: uma faixa contínua, como num editor.
    pub fn highlight_quads(&self, sel: Selection) -> Vec<Quad> {
        self.lines
            .iter()
            .filter_map(|line| {
                let (first, last) = (line.first.max(sel.start()), line.last.min(sel.end()));
                (first <= last).then(|| self.span_quad(first, last))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(text: &str, x: f32, y: f32, w: f32, h: f32, block: u32, line: u32, word: u32) -> TextBox {
        TextBox {
            text: text.into(),
            x,
            y,
            w,
            h,
            quad: [(x, y), (x + w, y), (x + w, y + h), (x, y + h)],
            block,
            line,
            word,
            confidence: 0.9,
        }
    }

    fn layout() -> TextLayout {
        TextLayout::new(vec![
            bx("Olá", 10.0, 10.0, 40.0, 20.0, 1, 0, 1),
            bx("mundo", 60.0, 10.0, 60.0, 20.0, 1, 0, 2),
            bx("segunda", 10.0, 40.0, 80.0, 20.0, 1, 1, 1),
            bx("linha", 100.0, 40.0, 50.0, 20.0, 1, 1, 2),
            bx("Fim", 10.0, 120.0, 40.0, 20.0, 2, 0, 1),
        ])
    }

    #[test]
    fn lines() {
        let l = layout();
        let spans: Vec<(usize, usize)> = l.lines.iter().map(|l| (l.first, l.last)).collect();
        assert_eq!(spans, [(0, 1), (2, 3), (4, 4)]);
        assert_eq!(l.line_of(3).first, 2);
    }

    #[test]
    fn word_at() {
        let l = layout();
        assert_eq!(l.word_at(20.0, 20.0, 0.0), Some(0));
        assert_eq!(l.word_at(149.0, 59.0, 0.0), Some(3));
        assert_eq!(l.word_at(55.0, 20.0, 0.0), None);
        assert_eq!(l.word_at(53.0, 20.0, 4.0), Some(0));
        assert_eq!(l.word_at(500.0, 500.0, 4.0), None);
    }

    #[test]
    fn word_at_tilted_quad() {
        let mut b = bx("x", 0.0, 0.0, 20.0, 20.0, 1, 0, 1);
        b.quad = [(10.0, 0.0), (20.0, 10.0), (10.0, 20.0), (0.0, 10.0)];
        let l = TextLayout::new(vec![b]);
        assert_eq!(l.word_at(10.0, 10.0, 0.0), Some(0));
        assert_eq!(l.word_at(1.0, 1.0, 0.0), None);
    }

    #[test]
    fn nearest_word() {
        let l = layout();
        assert_eq!(l.nearest_word(500.0, 20.0), Some(1));
        assert_eq!(l.nearest_word(0.0, 50.0), Some(2));
        assert_eq!(l.nearest_word(55.0, 20.0), Some(0));
        assert_eq!(l.nearest_word(30.0, 1000.0), Some(4));
        assert_eq!(l.nearest_word(30.0, -50.0), Some(0));
        assert_eq!(TextLayout::default().nearest_word(0.0, 0.0), None);
    }

    #[test]
    fn selections() {
        let s = Selection::new(3, 1);
        assert_eq!((s.start(), s.end()), (1, 3));
        assert!(s.contains(2) && !s.contains(4));
        let l = layout();
        assert_eq!(l.word_selection(2), Selection::new(2, 2));
        assert_eq!(l.line_selection(3), Selection::new(2, 3));
        assert_eq!(l.all_selection(), Some(Selection::new(0, 4)));
        assert_eq!(TextLayout::default().all_selection(), None);
    }

    #[test]
    fn text_keeps_lines_and_paragraphs() {
        let l = layout();
        assert_eq!(l.text(None), "Olá mundo\nsegunda linha\n\nFim");
        assert_eq!(l.text(Some(Selection::new(1, 2))), "mundo\nsegunda");
        assert_eq!(l.text(Some(Selection::new(3, 3))), "linha");
        assert_eq!(TextLayout::default().text(None), "");
        let gap = TextLayout::new(vec![
            bx("a", 0.0, 0.0, 10.0, 20.0, 1, 0, 1),
            bx("b", 0.0, 25.0, 10.0, 20.0, 1, 1, 1),
            bx("c", 0.0, 100.0, 10.0, 20.0, 1, 2, 1),
        ]);
        assert_eq!(gap.text(None), "a\nb\n\nc");
    }

    #[test]
    fn highlight_one_band_per_line() {
        let l = layout();
        assert_eq!(
            l.highlight_quads(Selection::new(1, 2)),
            [
                [(60.0, 10.0), (120.0, 10.0), (120.0, 30.0), (60.0, 30.0)],
                [(10.0, 40.0), (90.0, 40.0), (90.0, 60.0), (10.0, 60.0)],
            ]
        );
        assert_eq!(l.highlight_quads(Selection::new(0, 1)), [[(10.0, 10.0), (120.0, 10.0), (120.0, 30.0), (10.0, 30.0)]]);
    }

    #[test]
    fn line_quad_follows_tilted_word_quads() {
        let mut b = bx("x", 0.0, 0.0, 10.0, 10.0, 1, 0, 1);
        b.quad = [(0.0, 0.0), (10.0, -10.0), (20.0, 0.0), (10.0, 10.0)]; // rodada 45°
        let q = TextLayout::new(vec![b]).line_quads()[0];
        let expected = [(0.0, 0.0), (10.0, -10.0), (20.0, 0.0), (10.0, 10.0)];
        for (p, e) in q.iter().zip(expected) {
            assert!((p.0 - e.0).abs() < 1e-4 && (p.1 - e.1).abs() < 1e-4, "{q:?}");
        }
    }

    #[test]
    fn line_quad_covers_the_whole_line_height() {
        // "em" (sem ascendentes) é mais baixa: o retângulo continua com a altura da linha
        let l = TextLayout::new(vec![bx("Este", 0.0, 0.0, 40.0, 20.0, 1, 0, 1), bx("em", 50.0, 6.0, 20.0, 14.0, 1, 0, 2)]);
        assert_eq!(l.line_quads(), [[(0.0, 0.0), (70.0, 0.0), (70.0, 20.0), (0.0, 20.0)]]);
    }

    #[test]
    fn line_quads_and_bands() {
        let l = layout();
        assert_eq!(l.line_quads()[1], [(10.0, 40.0), (150.0, 40.0), (150.0, 60.0), (10.0, 60.0)]);
        let joins: Vec<_> = l.line_bands().iter().map(|(_, a, b)| (*a, *b)).collect();
        assert_eq!(joins, [(None, Some(10.0)), (Some(10.0), None), (None, None)]);
        let far = TextLayout::new(vec![bx("a", 0.0, 0.0, 10.0, 20.0, 1, 0, 1), bx("b", 0.0, 100.0, 10.0, 20.0, 1, 1, 1)]);
        assert!(far.line_bands().iter().all(|(_, a, b)| a.is_none() && b.is_none()));
    }
}
