//! Modelo de edição da v2: rotação de 90°, espelho, endireitar e recorte. Sem GTK.
//!
//! Espaços de coordenadas:
//! - **O**: imagem orientada (EXIF já aplicado), W×H. É o espaço das caixas do OCR.
//! - **F**: depois da edição. `matrix()` leva O → F: primeiro as voltas de 90°
//!   (e uma translação para F começar em (0, 0)), depois os espelhos e por fim o
//!   endireitar, em torno do centro de F. O recorte é um retângulo alinhado em F.
//!
//! `EditState` é imutável: cada operação devolve um estado novo, para o histórico
//! de anular/refazer ser uma pilha de estados.

use crate::exif::Op;

/// Ângulo máximo para endireitar, em graus.
pub const MAX_STRAIGHTEN_DEG: f64 = 45.0;
/// Lado mínimo do recorte, em pixels da imagem.
pub const MIN_CROP: f64 = 1.0;
const EPS: f64 = 1e-6;

/// Transformação afim 2D, com a convenção do cairo/GSK:
/// x' = xx·x + xy·y + x0, y' = yx·x + yy·y + y0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine {
    pub xx: f64,
    pub yx: f64,
    pub xy: f64,
    pub yy: f64,
    pub x0: f64,
    pub y0: f64,
}

impl Affine {
    pub const IDENTITY: Affine = Affine { xx: 1.0, yx: 0.0, xy: 0.0, yy: 1.0, x0: 0.0, y0: 0.0 };

    pub fn translate(x: f64, y: f64) -> Self {
        Affine { x0: x, y0: y, ..Self::IDENTITY }
    }

    pub fn scale(sx: f64, sy: f64) -> Self {
        Affine { xx: sx, yy: sy, ..Self::IDENTITY }
    }

    /// Rotação em graus; positivo = sentido horário no ecrã (y para baixo).
    pub fn rotate(deg: f64) -> Self {
        let (s, c) = exact_sin_cos(deg);
        Affine { xx: c, yx: s, xy: -s, yy: c, x0: 0.0, y0: 0.0 }
    }

    /// `self` seguido de `next` (ao ponto aplica-se primeiro `self`).
    pub fn then(&self, next: &Affine) -> Affine {
        Affine {
            xx: next.xx * self.xx + next.xy * self.yx,
            yx: next.yx * self.xx + next.yy * self.yx,
            xy: next.xx * self.xy + next.xy * self.yy,
            yy: next.yx * self.xy + next.yy * self.yy,
            x0: next.xx * self.x0 + next.xy * self.y0 + next.x0,
            y0: next.yx * self.x0 + next.yy * self.y0 + next.y0,
        }
    }

    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (self.xx * x + self.xy * y + self.x0, self.yx * x + self.yy * y + self.y0)
    }

    pub fn invert(&self) -> Affine {
        let det = self.xx * self.yy - self.xy * self.yx;
        let (xx, xy, yx, yy) = (self.yy / det, -self.xy / det, -self.yx / det, self.xx / det);
        Affine { xx, yx, xy, yy, x0: -(xx * self.x0 + xy * self.y0), y0: -(yx * self.x0 + yy * self.y0) }
    }

    /// Compõe operações de `snapshot()` pela ordem em que são chamadas
    /// (a última aplica-se primeiro ao ponto).
    pub fn from_ops(ops: &[Op]) -> Affine {
        ops.iter().rev().fold(Self::IDENTITY, |m, op| {
            let step = match *op {
                Op::Translate(x, y) => Affine::translate(x as f64, y as f64),
                Op::Rotate(deg) => Affine::rotate(deg as f64),
                Op::Scale(x, y) => Affine::scale(x as f64, y as f64),
            };
            m.then(&step)
        })
    }

    pub fn approx_eq(&self, other: &Affine, tol: f64) -> bool {
        [
            self.xx - other.xx,
            self.yx - other.yx,
            self.xy - other.xy,
            self.yy - other.yy,
            self.x0 - other.x0,
            self.y0 - other.y0,
        ]
        .iter()
        .all(|d| d.abs() <= tol)
    }
}

/// sin/cos exatos para múltiplos de 90° (evita resíduos como 6e-17).
fn exact_sin_cos(deg: f64) -> (f64, f64) {
    let r = deg.rem_euclid(360.0);
    match r {
        r if r == 0.0 => (0.0, 1.0),
        r if r == 90.0 => (1.0, 0.0),
        r if r == 180.0 => (0.0, -1.0),
        r if r == 270.0 => (-1.0, 0.0),
        _ => deg.to_radians().sin_cos(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Rect { x, y, w, h }
    }

    pub fn centered(cx: f64, cy: f64, w: f64, h: f64) -> Self {
        Rect::new(cx - w / 2.0, cy - h / 2.0, w, h)
    }

    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn corners(&self) -> [(f64, f64); 4] {
        [(self.x, self.y), (self.x + self.w, self.y), (self.x + self.w, self.y + self.h), (self.x, self.y + self.h)]
    }

    pub fn ratio(&self) -> f64 {
        self.w / self.h
    }

    /// Retângulo envolvente de um conjunto de pontos.
    pub fn bounding(points: &[(f64, f64)]) -> Rect {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(x, y) in points {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    pub fn approx_eq(&self, other: &Rect, tol: f64) -> bool {
        (self.x - other.x).abs() <= tol
            && (self.y - other.y).abs() <= tol
            && (self.w - other.w).abs() <= tol
            && (self.h - other.h).abs() <= tol
    }
}

/// Proporção do recorte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aspect {
    Free,
    /// A da imagem depois das voltas de 90°.
    Original,
    /// Largura : altura.
    Ratio(u32, u32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EditState {
    /// Tamanho da imagem orientada (espaço O).
    pub width: f64,
    pub height: f64,
    /// 0–3 voltas de 90° no sentido horário.
    pub quarter_turns: u8,
    /// Espelhos, aplicados depois das voltas de 90°.
    pub flip_h: bool,
    pub flip_v: bool,
    /// −45..=45 graus, sentido horário positivo, em torno do centro.
    pub straighten_deg: f64,
    /// Recorte em F.
    pub crop: Rect,
    pub aspect: Aspect,
    /// O recorte ainda não foi ajustado à mão: acompanha o endireitar e as
    /// proporções ocupando o maior espaço possível.
    pub crop_auto: bool,
}

impl EditState {
    /// Sem edição: a imagem inteira.
    pub fn new(width: f64, height: f64) -> Self {
        EditState {
            width,
            height,
            quarter_turns: 0,
            flip_h: false,
            flip_v: false,
            straighten_deg: 0.0,
            crop: Rect::new(0.0, 0.0, width, height),
            aspect: Aspect::Free,
            crop_auto: true,
        }
    }

    pub fn is_identity(&self) -> bool {
        *self == EditState::new(self.width, self.height)
    }

    /// Tamanho de F (a imagem depois das voltas de 90°).
    pub fn rotated_size(&self) -> (f64, f64) {
        if self.quarter_turns % 2 == 1 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }

    /// Operações de `snapshot()` (pela ordem de chamada) que levam O → F.
    pub fn ops(&self) -> Vec<Op> {
        let (w, h) = (self.width as f32, self.height as f32);
        let (rw, rh) = self.rotated_size();
        let (rw, rh) = (rw as f32, rh as f32);
        let mut ops = Vec::new();
        if self.straighten_deg != 0.0 {
            ops.push(Op::Translate(rw / 2.0, rh / 2.0));
            ops.push(Op::Rotate(self.straighten_deg as f32));
            ops.push(Op::Translate(-rw / 2.0, -rh / 2.0));
        }
        if self.flip_v {
            ops.extend([Op::Translate(0.0, rh), Op::Scale(1.0, -1.0)]);
        }
        if self.flip_h {
            ops.extend([Op::Translate(rw, 0.0), Op::Scale(-1.0, 1.0)]);
        }
        match self.quarter_turns % 4 {
            1 => ops.extend([Op::Translate(h, 0.0), Op::Rotate(90.0)]),
            2 => ops.extend([Op::Translate(w, h), Op::Rotate(180.0)]),
            3 => ops.extend([Op::Translate(0.0, w), Op::Rotate(270.0)]),
            _ => {}
        }
        ops
    }

    /// Matriz O → F.
    pub fn matrix(&self) -> Affine {
        let (w, h) = (self.width, self.height);
        let (rw, rh) = self.rotated_size();
        let q = self.quarter_turns % 4;
        let mut m = Affine::rotate(90.0 * q as f64).then(&match q {
            1 => Affine::translate(h, 0.0),
            2 => Affine::translate(w, h),
            3 => Affine::translate(0.0, w),
            _ => Affine::IDENTITY,
        });
        if self.flip_h {
            m = m.then(&Affine::scale(-1.0, 1.0)).then(&Affine::translate(rw, 0.0));
        }
        if self.flip_v {
            m = m.then(&Affine::scale(1.0, -1.0)).then(&Affine::translate(0.0, rh));
        }
        if self.straighten_deg != 0.0 {
            m = m.then(&straighten_about(self.straighten_deg, rw / 2.0, rh / 2.0));
        }
        m
    }

    /// Cantos da imagem em F (um retângulo rodado quando há endireitar).
    pub fn image_polygon(&self) -> [(f64, f64); 4] {
        let m = self.matrix();
        Rect::new(0.0, 0.0, self.width, self.height).corners().map(|(x, y)| m.apply(x, y))
    }

    /// O retângulo `r` (em F) está todo dentro da imagem?
    pub fn contains(&self, r: &Rect) -> bool {
        let inv = self.matrix().invert();
        let tol = EPS * self.width.max(self.height).max(1.0);
        r.corners().iter().all(|&(x, y)| {
            let (ox, oy) = inv.apply(x, y);
            ox >= -tol && oy >= -tol && ox <= self.width + tol && oy <= self.height + tol
        })
    }

    /// Proporção pedida, ou None para recorte livre.
    pub fn aspect_ratio(&self, aspect: Aspect) -> Option<f64> {
        match aspect {
            Aspect::Free => None,
            Aspect::Original => {
                let (rw, rh) = self.rotated_size();
                Some(rw / rh)
            }
            Aspect::Ratio(w, h) => Some(w as f64 / h as f64),
        }
    }

    /// Maior retângulo com proporção `ratio` centrado em F e dentro da imagem
    /// endireitada. Os cantos (±u, ±v) do retângulo, rodados de volta, têm de
    /// caber em (±W'/2, ±H'/2): u·|cos| + v·|sin| ≤ W'/2 e u·|sin| + v·|cos| ≤ H'/2.
    pub fn largest_inscribed(&self, ratio: f64) -> Rect {
        let (rw, rh) = self.rotated_size();
        let (s, c) = exact_sin_cos(self.straighten_deg);
        let (s, c) = (s.abs(), c.abs());
        let u = (rw / 2.0 / (c + s / ratio)).min(rh / 2.0 / (s + c / ratio));
        Rect::centered(rw / 2.0, rh / 2.0, 2.0 * u, 2.0 * u / ratio)
    }

    /// Maior retângulo com proporção `ratio`, centrado em `r`, dentro de `r`.
    fn fit_ratio_in(r: &Rect, ratio: f64) -> Rect {
        let (cx, cy) = r.center();
        if r.ratio() > ratio {
            Rect::centered(cx, cy, r.h * ratio, r.h)
        } else {
            Rect::centered(cx, cy, r.w, r.w / ratio)
        }
    }

    /// Encolhe `r` em torno do seu centro até caber na imagem (pesquisa binária
    /// no fator de escala). Se o centro estiver fora, recorre ao maior inscrito.
    fn shrink_to_fit(&self, r: Rect) -> Rect {
        if self.contains(&r) {
            return r;
        }
        let (cx, cy) = r.center();
        if !self.contains(&Rect::centered(cx, cy, 0.0, 0.0)) {
            return self.largest_inscribed(r.ratio());
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..50 {
            let mid = (lo + hi) / 2.0;
            if self.contains(&Rect::centered(cx, cy, r.w * mid, r.h * mid)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Rect::centered(cx, cy, r.w * lo, r.h * lo)
    }

    /// Recorte depois de a geometria mudar: automático ocupa o máximo; manual só encolhe.
    fn refit_crop(mut self, ratio: f64) -> Self {
        self.crop = if self.crop_auto { self.largest_inscribed(ratio) } else { self.shrink_to_fit(self.crop) };
        self
    }

    fn current_ratio(&self) -> f64 {
        self.aspect_ratio(self.aspect).unwrap_or(if self.crop_auto {
            let (rw, rh) = self.rotated_size();
            rw / rh
        } else {
            self.crop.ratio()
        })
    }

    /// Aplica uma transformação de F (rotação de 90° ou espelho) ao recorte.
    fn map_crop(mut self, before: &EditState) -> Self {
        let change = before.matrix().invert().then(&self.matrix());
        self.crop = Rect::bounding(&before.crop.corners().map(|(x, y)| change.apply(x, y)));
        self
    }

    /// Roda o resultado 90° no sentido horário. R·Fh = Fv·R: os espelhos trocam.
    pub fn rotate_cw(&self) -> Self {
        let mut next = *self;
        next.quarter_turns = (self.quarter_turns + 1) % 4;
        (next.flip_h, next.flip_v) = (self.flip_v, self.flip_h);
        next.aspect = swap_ratio(self.aspect);
        next.map_crop(self)
    }

    pub fn rotate_ccw(&self) -> Self {
        let mut next = *self;
        next.quarter_turns = (self.quarter_turns + 3) % 4;
        (next.flip_h, next.flip_v) = (self.flip_v, self.flip_h);
        next.aspect = swap_ratio(self.aspect);
        next.map_crop(self)
    }

    /// Espelha o resultado na horizontal. Espelhar inverte o sentido do
    /// endireitar (Fh·S(θ) = S(−θ)·Fh), por isso o ângulo muda de sinal.
    pub fn flip_horizontal(&self) -> Self {
        let mut next = *self;
        next.flip_h = !self.flip_h;
        next.straighten_deg = -self.straighten_deg;
        next.map_crop(self)
    }

    pub fn flip_vertical(&self) -> Self {
        let mut next = *self;
        next.flip_v = !self.flip_v;
        next.straighten_deg = -self.straighten_deg;
        next.map_crop(self)
    }

    /// Novo ângulo de endireitar (limitado a ±45°); o recorte ajusta-se.
    pub fn with_straighten(&self, deg: f64) -> Self {
        let mut next = *self;
        next.straighten_deg = deg.clamp(-MAX_STRAIGHTEN_DEG, MAX_STRAIGHTEN_DEG);
        let ratio = self.current_ratio();
        next.refit_crop(ratio)
    }

    /// Nova proporção: o maior recorte com essa proporção, centrado no atual.
    pub fn with_aspect(&self, aspect: Aspect) -> Self {
        let mut next = *self;
        next.aspect = aspect;
        let Some(ratio) = self.aspect_ratio(aspect) else { return next };
        next.crop = if self.crop_auto { self.largest_inscribed(ratio) } else { Self::fit_ratio_in(&self.crop, ratio) };
        next
    }

    /// Recorte escolhido à mão; é limitado à imagem e a um tamanho mínimo.
    pub fn with_crop(&self, crop: Rect) -> Self {
        let mut next = *self;
        let (cx, cy) = crop.center();
        let crop = Rect::centered(cx, cy, crop.w.max(MIN_CROP), crop.h.max(MIN_CROP));
        next.crop = self.shrink_to_fit(crop);
        next.crop_auto = false;
        next
    }

    /// Região de F mostrada: o recorte (resultado) ou toda a imagem editada (editor).
    pub fn view_rect(&self, whole: bool) -> Rect {
        if whole {
            Rect::bounding(&self.image_polygon())
        } else {
            self.crop
        }
    }

    /// Matriz O → ecrã do canvas: edição, depois a região visível começa em
    /// (0, 0), escala do zoom e deslocamento.
    pub fn display_matrix(&self, whole: bool, scale: f64, offset: (f64, f64)) -> Affine {
        self.matrix().then(&self.view_matrix(whole, scale, offset))
    }

    /// Matriz F → ecrã: a região visível começa em (0, 0), escala e deslocamento.
    /// O recorte (alinhado em F) continua alinhado no ecrã.
    pub fn view_matrix(&self, whole: bool, scale: f64, offset: (f64, f64)) -> Affine {
        let view = self.view_rect(whole);
        Affine::translate(-view.x, -view.y)
            .then(&Affine::scale(scale, scale))
            .then(&Affine::translate(offset.0, offset.1))
    }

    /// Arrasta uma pega do recorte (ou o interior) por (dx, dy) em F, a partir do
    /// recorte `start`. Mantém a proporção fixa, o lado mínimo `min` e o recorte
    /// dentro da imagem: o movimento para no limite e continua a deslizar pelo
    /// eixo que ainda tem espaço.
    pub fn drag_crop(&self, handle: Handle, start: Rect, dx: f64, dy: f64, min: f64) -> Self {
        let ratio = self.aspect_ratio(self.aspect);
        let min = min.max(MIN_CROP);
        let target = |dx: f64, dy: f64| resize_rect(handle, start, dx, dy, ratio, min);
        let fits = |dx: f64, dy: f64| self.contains(&target(dx, dy));
        let mut next = *self;
        next.crop_auto = false;
        if !self.contains(&start) {
            next.crop = self.shrink_to_fit(target(dx, dy));
            return next;
        }
        // Maior fração do movimento que cabe; depois cada eixo sozinho.
        let largest = |from: f64, ok: &dyn Fn(f64) -> bool| {
            if ok(1.0) {
                return 1.0;
            }
            let (mut lo, mut hi) = (from, 1.0);
            for _ in 0..40 {
                let mid = (lo + hi) / 2.0;
                if ok(mid) { lo = mid } else { hi = mid }
            }
            lo
        };
        let t = largest(0.0, &|t| fits(dx * t, dy * t));
        let tx = largest(t, &|u| fits(dx * u, dy * t));
        let ty = largest(t, &|u| fits(dx * tx, dy * u));
        next.crop = target(dx * tx, dy * ty);
        next
    }

    /// Deslocamento que põe o ponto `point` (espaço O) no ponto `widget` do ecrã,
    /// com a escala dada: mantém o que estava no centro ao rodar ou espelhar.
    pub fn offset_keeping(&self, whole: bool, scale: f64, point: (f64, f64), widget: (f64, f64)) -> (f64, f64) {
        let (dx, dy) = self.display_matrix(whole, scale, (0.0, 0.0)).apply(point.0, point.1);
        (widget.0 - dx, widget.1 - dy)
    }
}

/// Parte do recorte agarrada pelo rato: um canto, um lado ou o interior.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    Move,
    N,
    S,
    E,
    W,
    NE,
    NW,
    SE,
    SW,
}

impl Handle {
    /// Lados que a pega move: (esquerdo, direito, cima, baixo).
    fn edges(self) -> (bool, bool, bool, bool) {
        use Handle::*;
        match self {
            Move => (true, true, true, true),
            N => (false, false, true, false),
            S => (false, false, false, true),
            E => (false, true, false, false),
            W => (true, false, false, false),
            NE => (false, true, true, false),
            NW => (true, false, true, false),
            SE => (false, true, false, true),
            SW => (true, false, false, true),
        }
    }

    pub fn is_corner(self) -> bool {
        matches!(self, Handle::NE | Handle::NW | Handle::SE | Handle::SW)
    }

    /// Nome do cursor CSS.
    pub fn cursor(self) -> &'static str {
        use Handle::*;
        match self {
            Move => "move",
            N => "n-resize",
            S => "s-resize",
            E => "e-resize",
            W => "w-resize",
            NE => "ne-resize",
            NW => "nw-resize",
            SE => "se-resize",
            SW => "sw-resize",
        }
    }
}

/// Recorte depois de arrastar `handle` por (dx, dy), sem olhar para a imagem.
/// Os lados opostos ficam fixos; com proporção, um lado arrastado ajusta o outro
/// eixo em torno do centro e um canto segue o eixo que mais cresceu.
fn resize_rect(handle: Handle, r: Rect, dx: f64, dy: f64, ratio: Option<f64>, min: f64) -> Rect {
    if handle == Handle::Move {
        return Rect::new(r.x + dx, r.y + dy, r.w, r.h);
    }
    let (left, right, top, bottom) = handle.edges();
    let mut w = r.w + if right { dx } else if left { -dx } else { 0.0 };
    let mut h = r.h + if bottom { dy } else if top { -dy } else { 0.0 };
    w = w.max(min);
    h = h.max(min);
    if let Some(k) = ratio {
        if handle.is_corner() {
            if w / k >= h { h = w / k } else { w = h * k }
        } else if left || right {
            h = w / k;
        } else {
            w = h * k;
        }
        // Lado mínimo também com proporção.
        let grow = (min / w).max(min / h).max(1.0);
        (w, h) = (w * grow, h * grow);
    }
    let x = if left { r.x + r.w - w } else if right { r.x } else { r.x + (r.w - w) / 2.0 };
    let y = if top { r.y + r.h - h } else if bottom { r.y } else { r.y + (r.h - h) / 2.0 };
    Rect::new(x, y, w, h)
}

/// Histórico de anular/refazer: uma pilha de estados. Um gesto (arrasto de uma
/// pega, do deslizador) abre um grupo com `begin`, atualiza com `preview` e
/// conta como um único passo em `end`.
#[derive(Debug, Clone)]
pub struct History {
    past: Vec<EditState>,
    present: EditState,
    future: Vec<EditState>,
    group: Option<EditState>,
}

impl History {
    pub fn new(state: EditState) -> Self {
        History { past: Vec::new(), present: state, future: Vec::new(), group: None }
    }

    pub fn present(&self) -> EditState {
        self.present
    }

    /// Estado no início do gesto em curso.
    pub fn group_base(&self) -> Option<EditState> {
        self.group
    }

    pub fn in_group(&self) -> bool {
        self.group.is_some()
    }

    /// Um passo completo.
    pub fn apply(&mut self, state: EditState) {
        if self.group.is_some() {
            self.present = state;
            return;
        }
        if state != self.present {
            self.past.push(self.present);
            self.present = state;
            self.future.clear();
        }
    }

    pub fn begin(&mut self) {
        if self.group.is_none() {
            self.group = Some(self.present);
        }
    }

    pub fn preview(&mut self, state: EditState) {
        self.present = state;
    }

    pub fn end(&mut self) {
        let Some(base) = self.group.take() else { return };
        if base != self.present {
            self.past.push(base);
            self.future.clear();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        self.end();
        let Some(prev) = self.past.pop() else { return false };
        self.future.push(self.present);
        self.present = prev;
        true
    }

    pub fn redo(&mut self) -> bool {
        self.end();
        let Some(next) = self.future.pop() else { return false };
        self.past.push(self.present);
        self.present = next;
        true
    }
}

fn swap_ratio(aspect: Aspect) -> Aspect {
    match aspect {
        Aspect::Ratio(w, h) => Aspect::Ratio(h, w),
        other => other,
    }
}

fn straighten_about(deg: f64, cx: f64, cy: f64) -> Affine {
    Affine::translate(-cx, -cy).then(&Affine::rotate(deg)).then(&Affine::translate(cx, cy))
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f64 = 400.0;
    const H: f64 = 300.0;
    const TOL: f64 = 1e-6;

    fn base() -> EditState {
        EditState::new(W, H)
    }

    /// Transformações de F usadas para verificar as operações sobre o resultado.
    fn rotate_f_cw(rw: f64, rh: f64) -> Affine {
        let _ = rw;
        Affine::rotate(90.0).then(&Affine::translate(rh, 0.0))
    }

    fn mirror_f(rw: f64, rh: f64, horizontal: bool) -> Affine {
        if horizontal {
            Affine::scale(-1.0, 1.0).then(&Affine::translate(rw, 0.0))
        } else {
            Affine::scale(1.0, -1.0).then(&Affine::translate(0.0, rh))
        }
    }

    #[test]
    fn identity() {
        let e = base();
        assert!(e.is_identity());
        assert!(e.matrix().approx_eq(&Affine::IDENTITY, TOL));
        assert!(e.ops().is_empty());
        assert_eq!(e.view_rect(false), Rect::new(0.0, 0.0, W, H));
    }

    #[test]
    fn all_eight_rotation_and_flip_combinations() {
        // Para onde vai o canto superior esquerdo de O, e o tamanho de F.
        let expected = [
            ((0, false), (0.0, 0.0), (W, H)),
            ((1, false), (H, 0.0), (H, W)),
            ((2, false), (W, H), (W, H)),
            ((3, false), (0.0, W), (H, W)),
            ((0, true), (W, 0.0), (W, H)),
            ((1, true), (0.0, 0.0), (H, W)),
            ((2, true), (0.0, H), (W, H)),
            ((3, true), (H, W), (H, W)),
        ];
        let mut seen = Vec::new();
        for ((q, fh), corner, size) in expected {
            let e = EditState { quarter_turns: q, flip_h: fh, ..base() };
            let m = e.matrix();
            let (x, y) = m.apply(0.0, 0.0);
            assert!((x - corner.0).abs() < TOL && (y - corner.1).abs() < TOL, "q={q} fh={fh}: ({x},{y})");
            assert_eq!(e.rotated_size(), size);
            // A imagem ocupa exatamente F.
            assert!(Rect::bounding(&e.image_polygon()).approx_eq(&Rect::new(0.0, 0.0, size.0, size.1), TOL));
            assert!(Affine::from_ops(&e.ops()).approx_eq(&m, 1e-3), "ops q={q} fh={fh}");
            assert!(!seen.iter().any(|s: &Affine| s.approx_eq(&m, TOL)), "combinações repetidas");
            seen.push(m);
        }
        // Os dois espelhos juntos = meia volta.
        let both = EditState { flip_h: true, flip_v: true, ..base() };
        let half = EditState { quarter_turns: 2, ..base() };
        assert!(both.matrix().approx_eq(&half.matrix(), TOL));
    }

    #[test]
    fn operations_act_on_the_visible_result() {
        let starts = [
            base(),
            base().with_straighten(12.5),
            base().rotate_cw().flip_horizontal().with_straighten(-7.0),
            base().with_crop(Rect::new(20.0, 30.0, 100.0, 80.0)),
        ];
        for start in starts {
            let (rw, rh) = start.rotated_size();
            let m = start.matrix();
            let cw = start.rotate_cw();
            assert!(cw.matrix().approx_eq(&m.then(&rotate_f_cw(rw, rh)), 1e-9), "rotate_cw {start:?}");
            let fh = start.flip_horizontal();
            assert!(fh.matrix().approx_eq(&m.then(&mirror_f(rw, rh, true)), 1e-9), "flip_h {start:?}");
            let fv = start.flip_vertical();
            assert!(fv.matrix().approx_eq(&m.then(&mirror_f(rw, rh, false)), 1e-9), "flip_v {start:?}");
            // Desfazer com a operação inversa volta ao estado inicial.
            for back in [cw.rotate_ccw(), fh.flip_horizontal(), fv.flip_vertical(), start.rotate_cw().rotate_cw().rotate_cw().rotate_cw()] {
                assert!(back.matrix().approx_eq(&m, 1e-9));
                assert!(back.crop.approx_eq(&start.crop, 1e-6), "{back:?}");
            }
            for e in [cw, fh, fv] {
                assert!(Affine::from_ops(&e.ops()).approx_eq(&e.matrix(), 1e-3));
            }
        }
    }

    #[test]
    fn crop_follows_rotation_and_flip() {
        let e = base().with_crop(Rect::new(0.0, 0.0, 100.0, 50.0)); // canto superior esquerdo
        assert!(e.rotate_cw().crop.approx_eq(&Rect::new(H - 50.0, 0.0, 50.0, 100.0), TOL)); // → superior direito
        assert!(e.flip_horizontal().crop.approx_eq(&Rect::new(W - 100.0, 0.0, 100.0, 50.0), TOL));
        assert!(e.flip_vertical().crop.approx_eq(&Rect::new(0.0, H - 50.0, 100.0, 50.0), TOL));
    }

    #[test]
    fn straighten_rotates_about_the_centre() {
        let e = base().with_straighten(30.0);
        let (cx, cy) = e.matrix().apply(W / 2.0, H / 2.0);
        assert!((cx - W / 2.0).abs() < TOL && (cy - H / 2.0).abs() < TOL);
        // Sentido horário: o canto superior esquerdo sobe e o direito desce.
        let poly = e.image_polygon();
        assert!(poly[0].1 < 0.0 && poly[1].1 > 0.0);
        assert_eq!(base().with_straighten(80.0).straighten_deg, MAX_STRAIGHTEN_DEG);
        assert_eq!(base().with_straighten(-80.0).straighten_deg, -MAX_STRAIGHTEN_DEG);
        assert!(Affine::from_ops(&e.ops()).approx_eq(&e.matrix(), 1e-3));
    }

    #[test]
    fn largest_inscribed_is_inside_and_maximal() {
        for deg in [0.0, 1.0, 5.0, -12.0, 30.0, 45.0, -45.0] {
            for ratio in [W / H, 1.0, 16.0 / 9.0, 9.0 / 16.0, 3.0] {
                let e = EditState { straighten_deg: deg, ..base() };
                let r = e.largest_inscribed(ratio);
                assert!((r.ratio() - ratio).abs() < 1e-9);
                assert!(e.contains(&r), "deg={deg} ratio={ratio}");
                let (cx, cy) = r.center();
                assert!(!e.contains(&Rect::centered(cx, cy, r.w * 1.001, r.h * 1.001)), "não é máximo: deg={deg} ratio={ratio}");
            }
        }
        assert!(base().largest_inscribed(W / H).approx_eq(&Rect::new(0.0, 0.0, W, H), TOL));
    }

    #[test]
    fn straightening_keeps_the_crop_inside() {
        let mut e = base();
        for deg in [3.0, 10.0, 25.0, 45.0, -20.0, 0.0] {
            e = e.with_straighten(deg);
            assert!(e.contains(&e.crop), "deg={deg}");
        }
        // Recorte automático: volta à imagem inteira quando o ângulo regressa a 0.
        assert!(e.crop.approx_eq(&Rect::new(0.0, 0.0, W, H), 1e-6));
        // Recorte manual: só encolhe, em torno do próprio centro.
        let manual = base().with_crop(Rect::new(10.0, 10.0, 380.0, 280.0)).with_straighten(15.0);
        assert!(manual.contains(&manual.crop));
        let (cx, cy) = manual.crop.center();
        assert!((cx - 200.0).abs() < 1e-6 && (cy - 150.0).abs() < 1e-6);
        assert!((manual.crop.ratio() - 380.0 / 280.0).abs() < 1e-9);
    }

    #[test]
    fn aspect_ratios() {
        let square = base().with_aspect(Aspect::Ratio(1, 1));
        assert!(square.crop.approx_eq(&Rect::new(50.0, 0.0, H, H), TOL));
        let wide = base().with_aspect(Aspect::Ratio(16, 9));
        assert!((wide.crop.ratio() - 16.0 / 9.0).abs() < 1e-9 && (wide.crop.w - W).abs() < TOL);
        // Proporção "Original" segue as voltas de 90°.
        let turned = base().rotate_cw().with_aspect(Aspect::Original);
        assert!((turned.crop.ratio() - H / W).abs() < 1e-9);
        // Rodar troca a proporção fixa.
        assert_eq!(base().with_aspect(Aspect::Ratio(4, 3)).rotate_cw().aspect, Aspect::Ratio(3, 4));
        // Num recorte manual, a proporção nova centra-se no recorte atual.
        let manual = base().with_crop(Rect::new(100.0, 100.0, 200.0, 100.0)).with_aspect(Aspect::Ratio(1, 1));
        assert!(manual.crop.approx_eq(&Rect::new(150.0, 100.0, 100.0, 100.0), TOL));
        // Endireitar mantém a proporção fixa.
        let tilted = base().with_aspect(Aspect::Ratio(3, 2)).with_straighten(20.0);
        assert!((tilted.crop.ratio() - 1.5).abs() < 1e-9 && tilted.contains(&tilted.crop));
    }

    #[test]
    fn manual_crop_limits() {
        let e = base().with_crop(Rect::new(-50.0, -50.0, 600.0, 500.0));
        assert!(e.contains(&e.crop) && !e.crop_auto);
        let tiny = base().with_crop(Rect::new(10.0, 10.0, 0.0, 0.0));
        assert!(tiny.crop.w >= MIN_CROP && tiny.crop.h >= MIN_CROP);
        let outside = base().with_straighten(30.0).with_crop(Rect::new(-500.0, -500.0, 10.0, 10.0));
        assert!(outside.contains(&outside.crop));
    }

    #[test]
    fn display_matrix_round_trip() {
        let states = [
            base(),
            base().rotate_cw(),
            base().flip_vertical().with_straighten(-17.0),
            base().rotate_ccw().with_aspect(Aspect::Ratio(16, 9)).with_straighten(8.0),
        ];
        for e in states {
            for whole in [false, true] {
                let m = e.display_matrix(whole, 0.37, (12.5, -40.0));
                let inv = m.invert();
                for (x, y) in [(0.0, 0.0), (W, H), (123.4, 56.7)] {
                    let (wx, wy) = m.apply(x, y);
                    let (bx, by) = inv.apply(wx, wy);
                    assert!((bx - x).abs() < 1e-9 && (by - y).abs() < 1e-9);
                }
                // O canto superior esquerdo da região visível fica no deslocamento.
                let view = e.view_rect(whole);
                let (ox, oy) = e.matrix().invert().apply(view.x, view.y);
                let (wx, wy) = m.apply(ox, oy);
                assert!((wx - 12.5).abs() < 1e-9 && (wy + 40.0).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn offset_keeps_the_anchor_point() {
        let before = base();
        let (scale, offset, centre) = (2.0, (-300.0, -150.0), (500.0, 350.0));
        let point = before.display_matrix(false, scale, offset).invert().apply(centre.0, centre.1);
        for after in [before.rotate_cw(), before.rotate_ccw(), before.flip_horizontal(), before.flip_vertical()] {
            let new_offset = after.offset_keeping(false, scale, point, centre);
            let (x, y) = after.display_matrix(false, scale, new_offset).apply(point.0, point.1);
            assert!((x - centre.0).abs() < 1e-9 && (y - centre.1).abs() < 1e-9);
        }
    }
}

#[cfg(test)]
mod editor_tests {
    use super::*;

    const W: f64 = 400.0;
    const H: f64 = 300.0;

    #[test]
    fn view_matrix_composes_display_matrix() {
        let e = EditState::new(W, H).rotate_cw().with_straighten(7.0).with_crop(Rect::new(40.0, 50.0, 100.0, 80.0));
        for whole in [false, true] {
            let full = e.display_matrix(whole, 0.37, (12.0, -5.0));
            let composed = e.matrix().then(&e.view_matrix(whole, 0.37, (12.0, -5.0)));
            assert!(full.approx_eq(&composed, 1e-9));
        }
        // Fora do editor, o recorte começa no deslocamento.
        let m = e.view_matrix(false, 2.0, (10.0, 20.0));
        assert_eq!(m.apply(e.crop.x, e.crop.y), (10.0, 20.0));
    }

    #[test]
    fn drag_moves_and_stops_at_the_edges() {
        let e = EditState::new(W, H).with_crop(Rect::new(100.0, 100.0, 100.0, 50.0));
        let moved = e.drag_crop(Handle::Move, e.crop, 30.0, -20.0, 1.0);
        assert!(moved.crop.approx_eq(&Rect::new(130.0, 80.0, 100.0, 50.0), 1e-9));
        // Para a direita e para cima demais: encosta ao canto, sem mudar de tamanho.
        let far = e.drag_crop(Handle::Move, e.crop, 1000.0, -1000.0, 1.0);
        assert!(far.crop.approx_eq(&Rect::new(300.0, 0.0, 100.0, 50.0), 1e-3), "{:?}", far.crop);
        assert!(!far.crop_auto);
    }

    #[test]
    fn drag_slides_along_the_axis_with_room() {
        let e = EditState::new(W, H).with_crop(Rect::new(100.0, 100.0, 100.0, 50.0));
        // Na diagonal contra a margem de cima: x continua a andar.
        let r = e.drag_crop(Handle::Move, e.crop, 50.0, -500.0, 1.0).crop;
        assert!(r.approx_eq(&Rect::new(150.0, 0.0, 100.0, 50.0), 1e-3), "{r:?}");
    }

    #[test]
    fn corner_keeps_the_opposite_corner_fixed() {
        let e = EditState::new(W, H).with_crop(Rect::new(100.0, 100.0, 100.0, 50.0));
        let r = e.drag_crop(Handle::NW, e.crop, -40.0, -30.0, 1.0).crop;
        assert!(r.approx_eq(&Rect::new(60.0, 70.0, 140.0, 80.0), 1e-9));
        let r = e.drag_crop(Handle::SE, e.crop, 1000.0, 1000.0, 1.0).crop;
        assert!(r.approx_eq(&Rect::new(100.0, 100.0, 300.0, 200.0), 1e-3), "{r:?}");
    }

    #[test]
    fn handles_respect_the_minimum_size_and_never_invert() {
        let e = EditState::new(W, H).with_crop(Rect::new(100.0, 100.0, 100.0, 50.0));
        let r = e.drag_crop(Handle::E, e.crop, -500.0, 0.0, 20.0).crop;
        assert!(r.approx_eq(&Rect::new(100.0, 100.0, 20.0, 50.0), 1e-9), "{r:?}");
        let r = e.drag_crop(Handle::N, e.crop, 0.0, 500.0, 20.0).crop;
        assert!(r.approx_eq(&Rect::new(100.0, 130.0, 100.0, 20.0), 1e-9), "{r:?}");
    }

    #[test]
    fn handles_keep_a_fixed_ratio() {
        let e = EditState::new(W, H).with_aspect(Aspect::Ratio(1, 1));
        assert!((e.crop.ratio() - 1.0).abs() < 1e-9);
        for handle in [Handle::N, Handle::S, Handle::E, Handle::W, Handle::NE, Handle::NW, Handle::SE, Handle::SW] {
            for (dx, dy) in [(-37.0, 12.0), (25.0, -60.0), (-500.0, -500.0), (300.0, 300.0)] {
                let r = e.drag_crop(handle, e.crop, dx, dy, 10.0).crop;
                assert!((r.ratio() - 1.0).abs() < 1e-6, "{handle:?} {dx},{dy}: {r:?}");
                assert!(e.contains(&r), "{handle:?} {dx},{dy}: {r:?}");
                assert!(r.w >= 10.0 - 1e-9);
            }
        }
        // Lado direito: a altura acompanha, centrada.
        let small = e.with_crop(Rect::new(100.0, 100.0, 100.0, 100.0));
        let r = small.drag_crop(Handle::E, small.crop, 20.0, 0.0, 1.0).crop;
        assert!(r.approx_eq(&Rect::new(100.0, 90.0, 120.0, 120.0), 1e-9), "{r:?}");
    }

    #[test]
    fn drags_stay_inside_a_straightened_image() {
        let e = EditState::new(W, H).with_straighten(12.0);
        for handle in [Handle::Move, Handle::N, Handle::SE, Handle::W, Handle::NE] {
            for (dx, dy) in [(80.0, 0.0), (-200.0, 150.0), (0.0, -90.0), (500.0, 500.0)] {
                let r = e.drag_crop(handle, e.crop, dx, dy, 5.0).crop;
                assert!(e.contains(&r), "{handle:?} {dx},{dy}: {r:?}");
            }
        }
        // O recorte inicial já é o maior inscrito: crescer não é possível.
        let r = e.drag_crop(Handle::SE, e.crop, 50.0, 50.0, 5.0).crop;
        assert!(r.approx_eq(&e.crop, 5e-3), "{r:?} vs {:?}", e.crop);
    }

    #[test]
    fn history_undo_redo_and_groups() {
        let a = EditState::new(W, H);
        let mut h = History::new(a);
        assert!(!h.can_undo() && !h.can_redo());
        let b = a.rotate_cw();
        h.apply(b);
        h.apply(b); // repetido: não conta
        assert!(h.can_undo());
        // Um gesto com muitos passos intermédios é um só passo.
        h.begin();
        for deg in [1.0, 2.0, 3.0] {
            h.preview(h.group_base().unwrap().with_straighten(deg));
        }
        h.end();
        let c = h.present();
        assert_eq!(c.straighten_deg, 3.0);
        assert!(h.undo());
        assert_eq!(h.present(), b);
        assert!(h.undo());
        assert_eq!(h.present(), a);
        assert!(!h.undo());
        assert!(h.redo());
        assert!(h.redo());
        assert_eq!(h.present(), c);
        assert!(!h.redo());
        // Um passo novo apaga o "refazer".
        h.undo();
        h.apply(b.flip_horizontal());
        assert!(!h.can_redo());
        // Um gesto que volta ao início não cria passo.
        let before = h.present();
        h.begin();
        h.preview(before.rotate_cw());
        h.preview(before);
        h.end();
        assert_eq!(h.present(), before);
        h.undo();
        assert_eq!(h.present(), b);
    }
}
