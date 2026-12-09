//! Dessin de l'overlay (Direct2D / DirectWrite). Cotes en « unités 1080p » ; `Painter::k` les convertit en
//! pixels : même netteté en 1080p ou en 4K. Verre dépoli (dégradés + ombre douce + lueur d'ambiance),
//! jauges circulaires, courbe lissée en aire, interrupteurs/curseurs animés.
use crate::metrics::Metrics;
use crate::scan;
use crate::settings::*;
use crate::stats::Summary;
use std::collections::HashMap;
use windows::core::w;
use windows::Foundation::Numerics::Vector2;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;

pub const TABS: [&str; 6] = ["Performance", "Affichage", "Joueur", "Mods", "Trainer", "À propos"];
pub const TAB_SUB: [&str; 6] = [
    "Fluidité et ressources en direct",
    "Position, taille et mesures du HUD",
    "Soin, véhicules, recherche de police, météo",
    "Trouve et modifie une valeur du jeu",
    "Options des autres mods chargés",
    "Leonida Menu",
];
pub const MENU_W: f32 = 1000.0;
pub const MENU_H: f32 = 640.0;
/// Marge autour du panneau pour l'ombre portée.
pub const SM: f32 = 34.0;
const RAIL_W: f32 = 232.0;
const CX: f32 = RAIL_W + 30.0; // origine du contenu
const CY: f32 = 132.0;
const CW: f32 = MENU_W - CX - 30.0;
pub const SCAN_HEAD: usize = 5;
pub const SCAN_SHOWN: usize = 6;

pub struct Line {
    pub label: String,
    pub switch: bool,
    pub on: bool,
}

pub struct ScanView {
    pub float: bool,
    pub filter: usize,
    pub searched: bool,
    pub input: String,
    pub msg: String,
    pub total: usize,
    pub hits: Vec<(String, bool)>,
}

/// État animé : chaque valeur rejoint sa cible en douceur.
#[derive(Default)]
pub struct Anim {
    pub open: f32,
    pub fps: f32,
    pub cpu: f32,
    pub ram: f32,
    pub vram: f32,
    pub nav: f32,
    pub cur: [f32; 4], // rectangle du curseur (x, y, w, h)
    pub knob: [f32; OPTS.len()],
    pub kline: [f32; 12],
    pub caret: f32,
    inited: bool,
}

fn ease(v: &mut f32, target: f32, dt: f32, rate: f32) -> bool {
    let d = target - *v;
    *v += d * (1.0 - (-dt * rate).exp());
    if d.abs() < 0.002 {
        *v = target;
        false
    } else {
        true
    }
}

impl Anim {
    /// Avance les animations de `dt` secondes ; vrai tant que quelque chose bouge.
    pub fn step(&mut self, dt: f32, v: &View) -> bool {
        if !self.inited {
            self.inited = true;
            self.fps = v.sum.fps;
            self.cur = cursor_target(v);
            for (i, k) in self.knob.iter_mut().enumerate() {
                *k = v.s.0[i] as f32 / (OPTS[i].values.len() - 1) as f32;
            }
        }
        let mut m = false;
        m |= ease(&mut self.open, if v.menu { 1.0 } else { 0.0 }, dt, 14.0);
        m |= ease(&mut self.fps, v.sum.fps, dt, 6.0);
        m |= ease(&mut self.cpu, v.m.cpu, dt, 5.0);
        m |= ease(&mut self.ram, v.m.ram_used / v.m.ram_total.max(0.1), dt, 5.0);
        m |= ease(&mut self.vram, v.m.vram_used / v.m.vram_budget.max(0.1), dt, 5.0);
        m |= ease(&mut self.nav, v.tab as f32, dt, 16.0);
        let t = cursor_target(v);
        for i in 0..4 {
            m |= ease(&mut self.cur[i], t[i], dt, 22.0);
        }
        for (i, k) in self.knob.iter_mut().enumerate() {
            m |= ease(k, v.s.0[i] as f32 / (OPTS[i].values.len() - 1) as f32, dt, 18.0);
        }
        for (i, k) in self.kline.iter_mut().enumerate() {
            m |= ease(k, v.lines.get(i).map_or(0.0, |l| l.on as u8 as f32), dt, 18.0);
        }
        self.caret = (self.caret + dt * 1.6) % 1.0;
        m
    }
}

pub struct View<'a> {
    pub sc: &'a ScanView,
    pub s: &'a Settings,
    pub sum: Summary,
    pub ms: &'a [f32],
    pub m: Metrics,
    pub menu: bool,
    pub tab: usize,
    pub cursor: usize,
    pub lines: &'a [Line],
    pub clock: &'a str,
    pub pstatus: &'a str,
    pub game_ready: bool,
}

type Rgb = (f32, f32, f32);
const THEMES: [(Rgb, Rgb); 5] = [
    ((1.0, 0.31, 0.56), (1.0, 0.64, 0.25)),  // coucher de soleil
    ((0.10, 0.88, 1.0), (0.66, 0.30, 1.0)),  // néon
    ((0.22, 0.60, 1.0), (0.12, 0.92, 0.82)), // océan
    ((0.22, 0.90, 0.62), (0.74, 1.0, 0.42)), // menthe
    ((0.80, 0.80, 0.86), (1.0, 1.0, 1.0)),   // mono
];
const GOOD: Rgb = (0.36, 0.92, 0.58);
const WARN: Rgb = (1.0, 0.78, 0.30);
const BAD: Rgb = (1.0, 0.36, 0.42);
const WHITE: Rgb = (0.97, 0.97, 1.0);
const MUTED: Rgb = (0.63, 0.64, 0.76);
const DIM: Rgb = (0.45, 0.46, 0.58);

fn col(c: Rgb, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.0, g: c.1, b: c.2, a: a.clamp(0.0, 1.0) }
}
fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Right,
    Center,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Wt {
    Light,
    Regular,
    Semi,
    Bold,
}

pub struct Painter {
    pub rt: ID2D1DCRenderTarget,
    d2d: ID2D1Factory,
    brush: ID2D1SolidColorBrush,
    dw: IDWriteFactory,
    round: Option<ID2D1StrokeStyle>,
    pub k: f32,
    pub alpha: f32,
    pub fade: f32,
    pub ox: f32,
    pub oy: f32,
    fmts: HashMap<(u32, u8, u8), IDWriteTextFormat>,
    accent: (Rgb, Rgb),
}

impl Painter {
    pub fn new(rt: ID2D1DCRenderTarget, dw: IDWriteFactory, d2d: ID2D1Factory) -> windows::core::Result<Self> {
        let brush = unsafe { rt.CreateSolidColorBrush(&col(WHITE, 1.0), None)? };
        let round = unsafe {
            d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, ..Default::default() },
                None,
            )
            .ok()
        };
        Ok(Painter { rt, d2d, brush, dw, round, k: 1.0, alpha: 1.0, fade: 1.0, ox: 0.0, oy: 0.0, fmts: HashMap::new(), accent: THEMES[0] })
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
        let (k, ox, oy) = (self.k, self.ox, self.oy);
        D2D_RECT_F { left: (x + ox) * k, top: (y + oy) * k, right: (x + ox + w) * k, bottom: (y + oy + h) * k }
    }
    fn pt(&self, x: f32, y: f32) -> Vector2 {
        v2((x + self.ox) * self.k, (y + self.oy) * self.k)
    }
    fn a(&self, a: f32) -> f32 {
        a * self.fade
    }

    fn fill(&self, x: f32, y: f32, w: f32, h: f32, rad: f32, c: Rgb, a: f32) {
        unsafe {
            self.brush.SetColor(&col(c, self.a(a)));
            let r = self.rect(x, y, w, h);
            if rad > 0.0 {
                self.rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: rad * self.k, radiusY: rad * self.k }, &self.brush);
            } else {
                self.rt.FillRectangle(&r, &self.brush);
            }
        }
    }

    fn stroke(&self, x: f32, y: f32, w: f32, h: f32, rad: f32, c: Rgb, a: f32, width: f32) {
        unsafe {
            self.brush.SetColor(&col(c, self.a(a)));
            let rr = D2D1_ROUNDED_RECT { rect: self.rect(x, y, w, h), radiusX: rad * self.k, radiusY: rad * self.k };
            self.rt.DrawRoundedRectangle(&rr, &self.brush, (width * self.k).max(1.0), None);
        }
    }

    fn gradient(&self, stops: &[(f32, Rgb, f32)], p0: Vector2, p1: Vector2) -> Option<ID2D1LinearGradientBrush> {
        unsafe {
            let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|(o, c, a)| D2D1_GRADIENT_STOP { position: *o, color: col(*c, self.a(*a)) }).collect();
            let coll = self.rt.CreateGradientStopCollection(&st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
            self.rt.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: p0, endPoint: p1 }, None, &coll).ok()
        }
    }

    fn accent_brush(&self, x: f32, y: f32, w: f32, h: f32, a: f32) -> Option<ID2D1LinearGradientBrush> {
        let (c1, c2) = self.accent;
        self.gradient(&[(0.0, c1, a), (1.0, c2, a)], self.pt(x, y), self.pt(x + w, y + h))
    }

    fn fill_accent(&self, x: f32, y: f32, w: f32, h: f32, rad: f32, a: f32) {
        if let Some(b) = self.accent_brush(x, y, w, h, a) {
            unsafe {
                self.rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: self.rect(x, y, w, h), radiusX: rad * self.k, radiusY: rad * self.k }, &b);
            }
        }
    }

    fn measure(&mut self, s: &str, size: f32, wt: Wt) -> f32 {
        let Some(f) = self.format(size, wt, Align::Left) else { return 0.0 };
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let Ok(l) = self.dw.CreateTextLayout(&wide, &f, 4000.0, 400.0) else { return 0.0 };
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            m.widthIncludingTrailingWhitespace / self.k
        }
    }

    fn format(&mut self, size: f32, wt: Wt, al: Align) -> Option<IDWriteTextFormat> {
        let key = ((size * self.k * 4.0) as u32, wt as u8, al as u8);
        if let Some(f) = self.fmts.get(&key) {
            return Some(f.clone());
        }
        let weight = match wt {
            Wt::Light => DWRITE_FONT_WEIGHT_LIGHT,
            Wt::Regular => DWRITE_FONT_WEIGHT_NORMAL,
            Wt::Semi => DWRITE_FONT_WEIGHT_SEMI_BOLD,
            Wt::Bold => DWRITE_FONT_WEIGHT_BOLD,
        };
        let f = unsafe { self.dw.CreateTextFormat(w!("Segoe UI Variable Display"), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size * self.k, w!("fr-FR")) }.ok()?;
        unsafe {
            let _ = f.SetTextAlignment(match al {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            });
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        }
        self.fmts.insert(key, f.clone());
        Some(f)
    }

    fn text(&mut self, s: &str, x: f32, y: f32, w: f32, h: f32, size: f32, wt: Wt, al: Align, c: Rgb, a: f32) {
        let Some(f) = self.format(size, wt, al) else { return };
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.brush.SetColor(&col(c, self.a(a)));
            self.rt.DrawText(&wide, &f, &self.rect(x, y, w, h), &self.brush, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    /// Arc de cercle : angles en degrés, 0 = droite, sens horaire (y vers le bas).
    fn arc_geom(&self, cx: f32, cy: f32, r: f32, start: f32, sweep: f32) -> Option<ID2D1PathGeometry> {
        unsafe {
            let g = self.d2d.CreatePathGeometry().ok()?;
            let sink = g.Open().ok()?;
            let at = |deg: f32| {
                let t = deg.to_radians();
                self.pt(cx + r * t.cos(), cy + r * t.sin())
            };
            sink.BeginFigure(at(start), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: at(start + sweep),
                size: D2D_SIZE_F { width: r * self.k, height: r * self.k },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if sweep > 180.0 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close().ok()?;
            Some(g)
        }
    }

    /// Jauge ouverte à 270° : piste + arc dégradé proportionnel à `f`.
    fn ring(&self, cx: f32, cy: f32, r: f32, f: f32, thick: f32) {
        let f = f.clamp(0.0, 1.0);
        unsafe {
            if let Some(g) = self.arc_geom(cx, cy, r, 135.0, 270.0) {
                self.brush.SetColor(&col(WHITE, self.a(0.09)));
                self.rt.DrawGeometry(&g, &self.brush, thick * self.k, self.round.as_ref());
            }
            if f > 0.01 {
                if let (Some(g), Some(b)) = (self.arc_geom(cx, cy, r, 135.0, 270.0 * f), self.accent_brush(cx - r, cy - r, 2.0 * r, 2.0 * r, 1.0)) {
                    self.rt.DrawGeometry(&g, &b, thick * self.k, self.round.as_ref());
                }
            }
        }
    }

    /// Courbe lissée (Catmull-Rom → Bézier) avec aire dégradée dessous.
    fn spark(&self, x: f32, y: f32, w: f32, h: f32, data: &[f32], ceil: f32) {
        self.fill(x, y, w, h, 12.0, WHITE, 0.035);
        if data.len() < 3 {
            return;
        }
        let n = data.len();
        let pts: Vec<(f32, f32)> = data
            .iter()
            .enumerate()
            .map(|(i, v)| (x + 6.0 + (w - 12.0) * i as f32 / (n - 1) as f32, y + h - 8.0 - (v / ceil).clamp(0.0, 1.0) * (h - 18.0)))
            .collect();
        unsafe {
            let (Ok(line), Ok(area)) = (self.d2d.CreatePathGeometry(), self.d2d.CreatePathGeometry()) else { return };
            for (g, close) in [(&line, false), (&area, true)] {
                let Ok(sink) = g.Open() else { return };
                if close {
                    sink.BeginFigure(self.pt(pts[0].0, y + h - 2.0), D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLine(self.pt(pts[0].0, pts[0].1));
                } else {
                    sink.BeginFigure(self.pt(pts[0].0, pts[0].1), D2D1_FIGURE_BEGIN_HOLLOW);
                }
                for i in 0..n - 1 {
                    let p0 = pts[i.saturating_sub(1)];
                    let (p1, p2) = (pts[i], pts[i + 1]);
                    let p3 = pts[(i + 2).min(n - 1)];
                    let c1 = (p1.0 + (p2.0 - p0.0) / 6.0, p1.1 + (p2.1 - p0.1) / 6.0);
                    let c2 = (p2.0 - (p3.0 - p1.0) / 6.0, p2.1 - (p3.1 - p1.1) / 6.0);
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: self.pt(c1.0, c1.1), point2: self.pt(c2.0, c2.1), point3: self.pt(p2.0, p2.1) });
                }
                if close {
                    sink.AddLine(self.pt(pts[n - 1].0, y + h - 2.0));
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                } else {
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }
                let _ = sink.Close();
            }
            let (c1, _) = self.accent;
            if let Some(b) = self.gradient(&[(0.0, c1, 0.34), (1.0, c1, 0.0)], self.pt(x, y), self.pt(x, y + h)) {
                self.rt.FillGeometry(&area, &b, None);
            }
            if let Some(b) = self.accent_brush(x, y, w, h, 1.0) {
                self.rt.DrawGeometry(&line, &b, 2.2 * self.k, self.round.as_ref());
            }
            // point lumineux sur la dernière valeur
            let (lx, ly) = pts[n - 1];
            for (r, a) in [(9.0, 0.10), (6.0, 0.18), (3.4, 1.0)] {
                self.brush.SetColor(&col(if a == 1.0 { WHITE } else { c1 }, self.a(a)));
                let c = self.pt(lx, ly);
                self.rt.FillEllipse(&D2D1_ELLIPSE { point: c, radiusX: r * self.k, radiusY: r * self.k }, &self.brush);
            }
        }
    }

    /// Verre dépoli : ombre douce, dégradé vertical, lueur d'ambiance, liseré clair.
    fn glass(&self, x: f32, y: f32, w: f32, h: f32, rad: f32, strong: f32) {
        for i in 0..9 {
            let g = (9 - i) as f32;
            self.fill(x - g * 1.7, y - g * 1.7 + 7.0, w + g * 3.4, h + g * 3.4, rad + g * 1.7, (0.0, 0.0, 0.02), 0.030 * strong);
        }
        let a = self.alpha;
        unsafe {
            let r = self.rect(x, y, w, h);
            let rr = D2D1_ROUNDED_RECT { rect: r, radiusX: rad * self.k, radiusY: rad * self.k };
            if let Some(b) = self.gradient(&[(0.0, (0.15, 0.14, 0.26), 0.92 * a), (1.0, (0.045, 0.04, 0.095), 0.95 * a)], self.pt(x, y), self.pt(x, y + h)) {
                self.rt.FillRoundedRectangle(&rr, &b);
            }
            // lueur d'ambiance de la couleur du thème, en haut à gauche
            let (c1, c2) = self.accent;
            let st = [D2D1_GRADIENT_STOP { position: 0.0, color: col(c1, self.a(0.20)) }, D2D1_GRADIENT_STOP { position: 1.0, color: col(c1, 0.0) }];
            let st2 = [D2D1_GRADIENT_STOP { position: 0.0, color: col(c2, self.a(0.12)) }, D2D1_GRADIENT_STOP { position: 1.0, color: col(c2, 0.0) }];
            for (stops, cx, cy, rad_) in [(st, x, y, w * 0.75), (st2, x + w, y + h, w * 0.6)] {
                if let Ok(coll) = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
                    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: self.pt(cx, cy), gradientOriginOffset: v2(0.0, 0.0), radiusX: rad_ * self.k, radiusY: rad_ * self.k };
                    if let Ok(b) = self.rt.CreateRadialGradientBrush(&props, None, &coll) {
                        self.rt.FillRoundedRectangle(&rr, &b);
                    }
                }
            }
            if let Some(b) = self.gradient(&[(0.0, WHITE, 0.26), (0.5, WHITE, 0.06), (1.0, WHITE, 0.10)], self.pt(x, y), self.pt(x, y + h)) {
                let inner = D2D1_ROUNDED_RECT { rect: self.rect(x + 0.5, y + 0.5, w - 1.0, h - 1.0), radiusX: rad * self.k, radiusY: rad * self.k };
                self.rt.DrawRoundedRectangle(&inner, &b, self.k.max(1.0), None);
            }
        }
    }

    fn card(&self, x: f32, y: f32, w: f32, h: f32) {
        self.fill(x, y, w, h, 14.0, WHITE, 0.05);
        self.stroke(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 14.0, WHITE, 0.07, 1.0);
    }

    fn switch(&self, x: f32, y: f32, f: f32) {
        // piste : grise -> dégradé thème ; pastille qui glisse
        self.fill(x, y, 44.0, 24.0, 12.0, WHITE, 0.14 * (1.0 - f));
        if f > 0.01 {
            self.fill_accent(x, y, 44.0, 24.0, 12.0, f);
        }
        let kx = x + 3.0 + 20.0 * f;
        self.fill(kx, y + 3.0 + 1.2, 18.0, 18.0, 9.0, (0.0, 0.0, 0.0), 0.25);
        self.fill(kx, y + 3.0, 18.0, 18.0, 9.0, WHITE, 1.0);
    }

    fn slider(&self, x: f32, y: f32, w: f32, f: f32) {
        self.fill(x, y + 9.0, w, 6.0, 3.0, WHITE, 0.14);
        if f > 0.01 {
            self.fill_accent(x, y + 9.0, w * f, 6.0, 3.0, 1.0);
        }
        let kx = x + w * f - 9.0;
        self.fill(kx, y + 4.2, 18.0, 18.0, 9.0, (0.0, 0.0, 0.0), 0.25);
        self.fill(kx, y + 3.0, 18.0, 18.0, 9.0, WHITE, 1.0);
    }

    fn pill(&mut self, x: f32, y: f32, w: f32, h: f32, label: &str, size: f32, on: bool) {
        if on {
            self.fill_accent(x, y, w, h, h / 2.0, 1.0);
        } else {
            self.fill(x, y, w, h, h / 2.0, WHITE, 0.08);
        }
        self.text(label, x, y, w, h, size, Wt::Semi, Align::Center, if on { (0.06, 0.04, 0.12) } else { MUTED }, 1.0);
    }

    fn keycap(&mut self, x: f32, y: f32, key: &str, label: &str) -> f32 {
        let kw = self.measure(key, 11.0, Wt::Semi) + 14.0;
        self.fill(x, y, kw, 22.0, 6.0, WHITE, 0.10);
        self.stroke(x + 0.5, y + 0.5, kw - 1.0, 21.0, 6.0, WHITE, 0.12, 1.0);
        self.text(key, x, y, kw, 22.0, 11.0, Wt::Semi, Align::Center, WHITE, 0.9);
        let lw = self.measure(label, 11.5, Wt::Regular);
        self.text(label, x + kw + 7.0, y, lw + 4.0, 22.0, 11.5, Wt::Regular, Align::Left, MUTED, 1.0);
        kw + 7.0 + lw + 22.0
    }
}

fn status(fps: f32) -> (&'static str, Rgb) {
    if fps >= 55.0 { ("Fluide", GOOD) } else if fps >= 28.0 { ("Moyen", WARN) } else { ("Saccades", BAD) }
}

fn sparkdata(ms: &[f32]) -> Vec<f32> {
    // fps lissés, ~60 points
    let step = (ms.len() / 60).max(1);
    ms.chunks(step).map(|c| 1000.0 / (c.iter().sum::<f32>() / c.len() as f32).max(1.0)).collect()
}

fn ceil_fps(d: &[f32]) -> f32 {
    let peak = d.iter().cloned().fold(0.0, f32::max);
    ((peak / 30.0).ceil() * 30.0).max(60.0)
}

/// Taille du HUD (unités) : en phase avec `hud`.
pub fn hud_size(s: &Settings) -> (f32, f32) {
    if s.on(COMPACT) {
        return (196.0, 56.0);
    }
    let mut h = 20.0 + 70.0;
    if s.on(GRAPH) { h += 10.0 + 74.0; }
    if s.on(CPU) || s.on(RAM) || s.on(VRAM) { h += 12.0 + 90.0; }
    (330.0, h + 14.0)
}

pub fn draw(p: &mut Painter, v: &View, an: &Anim) {
    p.accent = THEMES[v.s.0[THEME] as usize];
    p.alpha = v.s.alpha();
    p.ox = SM;
    p.oy = SM;
    if v.menu || an.open > 0.01 {
        // fondu + glissement vers le haut à l'ouverture
        p.fade = an.open;
        p.oy = SM + (1.0 - an.open) * 16.0;
        menu(p, v, an);
    } else {
        p.fade = 1.0;
        hud(p, v, an);
    }
}

/// Sans source d'images (moteur qui ne signale rien) : pas de faux « 0 ».
fn fps_txt(v: &View, an: &Anim) -> String {
    if v.sum.fps <= 0.0 { "--".into() } else { format!("{:.0}", an.fps) }
}

fn hud(p: &mut Painter, v: &View, an: &Anim) {
    let (w, h) = hud_size(v.s);
    let (st, sc) = status(an.fps);
    if v.s.on(COMPACT) {
        p.glass(0.0, 0.0, w, h, 28.0, 1.0);
        p.fill(18.0, 22.0, 12.0, 12.0, 6.0, sc, 1.0);
        p.text(&fps_txt(v, an), 40.0, 4.0, 80.0, 48.0, 32.0, Wt::Light, Align::Left, WHITE, 1.0);
        let nw = p.measure(&fps_txt(v, an), 32.0, Wt::Light);
        p.text("FPS", 44.0 + nw, 22.0, 40.0, 18.0, 11.0, Wt::Semi, Align::Left, MUTED, 1.0);
        p.text(&format!("{:.1} ms", v.sum.ms_avg), w - 92.0, 4.0, 76.0, 48.0, 12.5, Wt::Semi, Align::Right, MUTED, 1.0);
        return;
    }
    p.glass(0.0, 0.0, w, h, 24.0, 1.0);
    let pad = 20.0;
    if v.s.on(CLOCK) {
        p.text(v.clock, pad, 8.0, 80.0, 16.0, 10.5, Wt::Semi, Align::Left, DIM, 1.0);
    }
    let num = fps_txt(v, an);
    p.text(&num, pad - 2.0, 16.0, 150.0, 64.0, 54.0, Wt::Light, Align::Left, WHITE, 1.0);
    let nw = p.measure(&num, 54.0, Wt::Light);
    p.text("FPS", pad + nw + 4.0, 44.0, 40.0, 20.0, 11.5, Wt::Semi, Align::Left, MUTED, 1.0);
    // pastille d'état + temps d'image
    let cw = p.measure(st, 11.5, Wt::Semi) + 30.0;
    p.fill(w - pad - cw, 20.0, cw, 24.0, 12.0, sc, 0.14);
    p.fill(w - pad - cw + 10.0, 28.0, 8.0, 8.0, 4.0, sc, 1.0);
    p.text(st, w - pad - cw + 24.0, 20.0, cw, 24.0, 11.5, Wt::Semi, Align::Left, sc, 1.0);
    p.text(&format!("{:.1} ms", v.sum.ms_avg), w - pad - 120.0, 46.0, 120.0, 20.0, 13.5, Wt::Semi, Align::Right, WHITE, 1.0);
    p.text(&format!("1 % bas {:.0}", v.sum.low1), w - pad - 120.0, 64.0, 120.0, 18.0, 11.0, Wt::Regular, Align::Right, MUTED, 1.0);
    let mut y = 20.0 + 70.0;
    if v.s.on(GRAPH) {
        let d = sparkdata(v.ms);
        p.spark(pad, y + 10.0, w - 2.0 * pad, 74.0, &d, ceil_fps(&d));
        y += 10.0 + 74.0;
    }
    let rings: Vec<(&str, f32, String)> = [
        (CPU, "Processeur", an.cpu, format!("{:.0}%", an.cpu * 100.0)),
        (RAM, "Mémoire", an.ram, format!("{:.0}%", an.ram * 100.0)),
        (VRAM, "VRAM", an.vram, format!("{:.0}%", an.vram * 100.0)),
    ]
    .into_iter()
    .filter(|r| v.s.on(r.0))
    .map(|r| (r.1, r.2, r.3))
    .collect();
    if !rings.is_empty() {
        y += 12.0;
        let slot = (w - 2.0 * pad) / rings.len() as f32;
        for (i, (label, f, txt)) in rings.iter().enumerate() {
            let cx = pad + slot * (i as f32 + 0.5);
            p.ring(cx, y + 34.0, 28.0, *f, 6.0);
            p.text(txt, cx - 30.0, y + 20.0, 60.0, 28.0, 14.0, Wt::Semi, Align::Center, WHITE, 1.0);
            p.text(label, cx - slot / 2.0, y + 70.0, slot, 18.0, 10.5, Wt::Semi, Align::Center, MUTED, 1.0);
        }
    }
}

fn menu(p: &mut Painter, v: &View, an: &Anim) {
    p.glass(0.0, 0.0, MENU_W, MENU_H, 28.0, 1.0);
    // rail latéral
    p.fill(12.0, 12.0, RAIL_W - 18.0, MENU_H - 24.0, 20.0, (0.0, 0.0, 0.04), 0.30);
    p.fill_accent(30.0, 32.0, 44.0, 44.0, 13.0, 1.0);
    p.text("L", 30.0, 32.0, 44.0, 44.0, 24.0, Wt::Bold, Align::Center, (0.06, 0.03, 0.12), 1.0);
    p.text("Leonida", 86.0, 30.0, 130.0, 26.0, 18.0, Wt::Bold, Align::Left, WHITE, 1.0);
    p.text("NIGHTS", 86.0, 52.0, 130.0, 20.0, 11.0, Wt::Semi, Align::Left, MUTED, 1.0);
    // pastille de navigation qui glisse entre les onglets
    let ny = 116.0 + an.nav * 52.0;
    p.fill_accent(26.0, ny, RAIL_W - 50.0, 44.0, 12.0, 0.20);
    p.fill_accent(26.0, ny + 12.0, 3.5, 20.0, 1.75, 1.0);
    for (i, t) in TABS.iter().enumerate() {
        let on = (an.nav - i as f32).abs() < 0.5;
        p.text(t, 46.0, 116.0 + i as f32 * 52.0, RAIL_W - 80.0, 44.0, 14.5, if on { Wt::Semi } else { Wt::Regular }, Align::Left, if on { WHITE } else { MUTED }, 1.0);
    }
    // bas du rail : FPS en direct
    let (st, sc) = status(an.fps);
    p.card(26.0, MENU_H - 108.0, RAIL_W - 50.0, 78.0);
    p.text(&format!("{:.0}", an.fps), 42.0, MENU_H - 104.0, 80.0, 52.0, 32.0, Wt::Light, Align::Left, WHITE, 1.0);
    p.text("FPS", 42.0, MENU_H - 62.0, 50.0, 22.0, 11.0, Wt::Semi, Align::Left, MUTED, 1.0);
    p.fill(RAIL_W - 100.0, MENU_H - 84.0, 8.0, 8.0, 4.0, sc, 1.0);
    p.text(st, RAIL_W - 88.0, MENU_H - 94.0, 60.0, 28.0, 12.0, Wt::Semi, Align::Left, sc, 1.0);

    // titre de l'onglet
    p.text(TABS[v.tab], CX, 28.0, CW, 48.0, 32.0, Wt::Light, Align::Left, WHITE, 1.0);
    p.text(TAB_SUB[v.tab], CX, 74.0, CW, 24.0, 13.0, Wt::Regular, Align::Left, MUTED, 1.0);
    p.fill(CX, 108.0, CW, 1.0, 0.0, WHITE, 0.07);

    // curseur animé (sauf onglets sans lignes)
    if matches!(v.tab, 1..=4) {
        let c = an.cur;
        p.fill_accent(c[0], c[1], c[2], c[3], 11.0, 0.18);
        p.stroke(c[0] + 0.5, c[1] + 0.5, c[2] - 1.0, c[3] - 1.0, 11.0, WHITE, 0.14, 1.0);
    }
    match v.tab {
        0 => tab_perf(p, v, an),
        1 => tab_options(p, v, an),
        2 => tab_player(p, v),
        3 => tab_mods(p, v, an),
        4 => tab_trainer(p, v, an),
        _ => tab_about(p),
    }
    // pied : aide aux touches
    let mut x = CX;
    for (k, l) in [("↑↓", "Naviguer"), ("←→", "Modifier"), ("Entrée", "Valider"), ("PgUp PgDn", "Onglets"), ("Insert", "Fermer")] {
        x += p.keycap(x, MENU_H - 44.0, k, l);
    }
}

fn big_card(p: &mut Painter, x: f32, y: f32, w: f32, label: &str, value: &str, c: Rgb) {
    p.card(x, y, w, 84.0);
    p.text(label, x + 18.0, y + 8.0, w - 36.0, 22.0, 11.5, Wt::Semi, Align::Left, MUTED, 1.0);
    p.text(value, x + 18.0, y + 28.0, w - 36.0, 48.0, 32.0, Wt::Light, Align::Left, c, 1.0);
}

fn tab_perf(p: &mut Painter, v: &View, an: &Anim) {
    let cw = (CW - 32.0) / 3.0;
    big_card(p, CX, CY, cw, "FPS MOYENS", &format!("{:.1}", v.sum.fps), WHITE);
    big_card(p, CX + cw + 16.0, CY, cw, "1 % BAS", &format!("{:.1}", v.sum.low1), status(v.sum.low1).1);
    big_card(p, CX + 2.0 * (cw + 16.0), CY, cw, "TEMPS D'IMAGE", &format!("{:.1} ms", v.sum.ms_avg), WHITE);
    p.card(CX, CY + 100.0, CW, 190.0);
    p.text("Fluidité (images par seconde)", CX + 18.0, CY + 106.0, 300.0, 24.0, 12.5, Wt::Semi, Align::Left, MUTED, 1.0);
    p.text(&format!("min {:.1} ms   max {:.1} ms", v.sum.ms_min, v.sum.ms_max), CX + CW - 318.0, CY + 106.0, 300.0, 24.0, 11.5, Wt::Regular, Align::Right, DIM, 1.0);
    let d = sparkdata(v.ms);
    p.spark(CX + 14.0, CY + 134.0, CW - 28.0, 144.0, &d, ceil_fps(&d));
    let slot = CW / 3.0;
    let rings = [
        ("Processeur", an.cpu, format!("{:.0} %", v.m.cpu * 100.0)),
        ("Mémoire", an.ram, format!("{:.1} / {:.0} Go", v.m.ram_used, v.m.ram_total)),
        ("VRAM du jeu", an.vram, format!("{:.1} / {:.1} Go", v.m.vram_used, v.m.vram_budget)),
    ];
    for (i, (l, f, t)) in rings.iter().enumerate() {
        let x = CX + slot * i as f32;
        p.card(x + if i == 0 { 0.0 } else { 8.0 }, CY + 306.0, slot - 8.0, 92.0);
        p.ring(x + 48.0, CY + 352.0, 26.0, *f, 6.0);
        p.text(&format!("{:.0}", f * 100.0), x + 22.0, CY + 338.0, 52.0, 28.0, 13.0, Wt::Semi, Align::Center, WHITE, 1.0);
        p.text(l, x + 88.0, CY + 322.0, slot - 100.0, 24.0, 12.0, Wt::Semi, Align::Left, MUTED, 1.0);
        p.text(t, x + 88.0, CY + 346.0, slot - 100.0, 30.0, 15.0, Wt::Semi, Align::Left, WHITE, 1.0);
    }
    if v.m.vram_budget > 0.0 && v.m.vram_used / v.m.vram_budget > 0.92 {
        p.text("VRAM presque pleine : baisse stream_budget dans options.ini si les textures clignotent.", CX, CY + 406.0, CW, 22.0, 12.0, Wt::Semi, Align::Left, WARN, 1.0);
    }
}

const COL_W: f32 = (CW - 24.0) / 2.0;
const ROW_H: f32 = 46.0;

/// Position (x, y) de la ligne d'option `i` : colonne 1 = HUD + apparence, colonne 2 = mesures.
fn opt_pos(i: usize) -> (f32, f32) {
    if i < 6 {
        let sect = if i < 3 { 0.0 } else { 1.0 };
        (CX, CY + 26.0 + i as f32 * ROW_H + sect * 36.0)
    } else {
        (CX + COL_W + 24.0, CY + 26.0 + (i - 6) as f32 * ROW_H)
    }
}

fn mods_row_y(i: usize) -> f32 {
    if i < SCAN_HEAD { CY + 4.0 + i as f32 * 40.0 } else { CY + 4.0 + SCAN_HEAD as f32 * 40.0 + 50.0 + (i - SCAN_HEAD) as f32 * 34.0 }
}

pub fn cursor_target(v: &View) -> [f32; 4] {
    match v.tab {
        1 => {
            let (x, y) = opt_pos(v.cursor.min(OPTS.len() - 1));
            [x - 8.0, y - 2.0, COL_W + 16.0, ROW_H - 4.0]
        }
        2 => {
            let (x, y) = player_pos(v.cursor);
            [x - 8.0, y - 2.0, COL_W + 16.0, 38.0]
        }
        3 => {
            let h = if v.cursor < SCAN_HEAD { 38.0 } else { 32.0 };
            [CX - 8.0, mods_row_y(v.cursor) - 2.0, CW + 16.0, h]
        }
        4 => [CX - 8.0, CY + 4.0 + v.cursor as f32 * ROW_H - 2.0, CW + 16.0, ROW_H - 4.0],
        _ => [CX, CY, 0.0, 0.0],
    }
}

fn tab_options(p: &mut Painter, v: &View, an: &Anim) {
    p.text("HUD", CX, CY - 4.0, 200.0, 24.0, 11.0, Wt::Semi, Align::Left, DIM, 1.0);
    p.text("APPARENCE", CX, CY - 4.0 + 36.0 + 3.0 * ROW_H, 200.0, 24.0, 11.0, Wt::Semi, Align::Left, DIM, 1.0);
    p.text("MESURES AFFICHÉES", CX + COL_W + 24.0, CY - 4.0, 200.0, 24.0, 11.0, Wt::Semi, Align::Left, DIM, 1.0);
    for (i, o) in OPTS.iter().enumerate() {
        let (x, y) = opt_pos(i);
        let sel = i == v.cursor;
        p.text(o.label, x, y, COL_W - 150.0, ROW_H - 8.0, 14.0, if sel { Wt::Semi } else { Wt::Regular }, Align::Left, if sel { WHITE } else { (0.82, 0.83, 0.92) }, 1.0);
        let rx = x + COL_W - 170.0;
        let f = an.knob[i];
        if o.values == NO_YES {
            p.switch(x + COL_W - 52.0, y + 8.0, f);
        } else if i == SIZE || i == OPACITY {
            p.slider(rx + 20.0, y + 7.0, 100.0, f);
            p.text(o.values[v.s.0[i] as usize], rx + 124.0, y, 46.0, ROW_H - 8.0, 11.5, Wt::Semi, Align::Right, MUTED, 1.0);
        } else {
            p.text(&format!("‹  {}  ›", o.values[v.s.0[i] as usize]), rx - 10.0, y, 180.0, ROW_H - 8.0, 13.0, Wt::Semi, Align::Right, WHITE, 1.0);
        }
    }
}

pub const PLAYER_ROWS: usize = 13;
const PLAYER_LABELS: [&str; 5] = ["Soigner (santé, armure, véhicule)", "Réparer mon véhicule", "Ajouter une étoile de recherche", "Retirer une étoile de recherche", "Météo suivante"];

/// Colonne de gauche : 5 actions ; colonne de droite : les 8 véhicules.
fn player_pos(i: usize) -> (f32, f32) {
    if i < 5 { (CX, CY + 36.0 + i as f32 * 44.0) } else { (CX + COL_W + 24.0, CY + 36.0 + (i - 5) as f32 * 44.0) }
}

fn tab_player(p: &mut Painter, v: &View) {
    p.text("ACTIONS", CX, CY - 4.0, 200.0, 24.0, 11.0, Wt::Semi, Align::Left, DIM, 1.0);
    p.text("FAIRE APPARAÎTRE UN VÉHICULE", CX + COL_W + 24.0, CY - 4.0, 300.0, 24.0, 11.0, Wt::Semi, Align::Left, DIM, 1.0);
    for i in 0..PLAYER_ROWS {
        let (x, y) = player_pos(i);
        let sel = i == v.cursor;
        let label = if i < 5 { PLAYER_LABELS[i].to_string() } else { format!("Véhicule {}", i - 4) };
        p.text(&label, x, y, COL_W - 90.0, 34.0, 14.0, if sel { Wt::Semi } else { Wt::Regular }, Align::Left, if sel { WHITE } else { (0.82, 0.83, 0.92) }, 1.0);
        p.text("Lancer  ›", x + COL_W - 100.0, y, 92.0, 34.0, 12.5, Wt::Semi, Align::Right, if sel { WHITE } else { DIM }, 1.0);
    }
    let (txt, c) = if !v.game_ready {
        ("En attente du jeu : charge une partie.", WARN)
    } else if v.pstatus.is_empty() {
        ("Prêt. Entrée lance l'action choisie.", MUTED)
    } else {
        (v.pstatus, WHITE)
    };
    p.card(CX, CY + 36.0 + 5.0 * 44.0 + 14.0, COL_W, 74.0);
    p.text(txt, CX + 16.0, CY + 36.0 + 5.0 * 44.0 + 14.0, COL_W - 32.0, 74.0, 12.5, Wt::Semi, Align::Left, c, 1.0);
}

fn tab_mods(p: &mut Painter, v: &View, an: &Anim) {
    let sc = v.sc;
    let c = v.cursor;
    let lab = |p: &mut Painter, y: f32, sel: bool, t: &str| p.text(t, CX, y, 300.0, ROW_H - 8.0, 14.0, if sel { Wt::Semi } else { Wt::Regular }, Align::Left, if sel { WHITE } else { (0.82, 0.83, 0.92) }, 1.0);
    lab(p, mods_row_y(0), c == 0, "Type de valeur");
    p.pill(CX + CW - 232.0, mods_row_y(0) + 6.0, 112.0, 28.0, "Entier", 12.0, !sc.float);
    p.pill(CX + CW - 112.0, mods_row_y(0) + 6.0, 112.0, 28.0, "Décimal", 12.0, sc.float);
    lab(p, mods_row_y(1), c == 1, "Valeur à chercher");
    let bx = CX + CW - 232.0;
    p.fill(bx, mods_row_y(1) + 4.0, 232.0, 32.0, 10.0, (0.0, 0.0, 0.0), 0.35);
    p.stroke(bx + 0.5, mods_row_y(1) + 4.5, 231.0, 31.0, 10.0, WHITE, if c == 1 { 0.35 } else { 0.10 }, 1.0);
    if sc.input.is_empty() {
        p.text("tape des chiffres…", bx + 12.0, mods_row_y(1) + 4.0, 210.0, 32.0, 12.5, Wt::Regular, Align::Left, DIM, 1.0);
    } else {
        p.text(&sc.input, bx + 12.0, mods_row_y(1) + 4.0, 210.0, 32.0, 14.0, Wt::Semi, Align::Left, WHITE, 1.0);
        if an.caret < 0.55 {
            let tw = p.measure(&sc.input, 14.0, Wt::Semi);
            p.fill(bx + 14.0 + tw, mods_row_y(1) + 11.0, 1.5, 18.0, 0.0, WHITE, 0.9);
        }
    }
    lab(p, mods_row_y(2), c == 2, "Nouvelle recherche");
    p.pill(CX + CW - 140.0, mods_row_y(2) + 6.0, 140.0, 28.0, "Lancer", 12.0, true);
    lab(p, mods_row_y(3), c == 3, "Affiner les résultats");
    let f = scan::FILTERS[sc.filter].1;
    p.text(&if sc.searched { format!("‹  {f}  ›") } else { "fais d'abord une recherche".into() }, CX + CW - 300.0, mods_row_y(3), 300.0, ROW_H - 8.0, 13.0, Wt::Semi, Align::Right, if sc.searched { WHITE } else { DIM }, 1.0);
    lab(p, mods_row_y(4), c == 4, "Tout effacer");
    p.text("Remise à zéro  ›", CX + CW - 300.0, mods_row_y(4), 300.0, ROW_H - 8.0, 13.0, Wt::Semi, Align::Right, WARN, 1.0);
    let my = mods_row_y(SCAN_HEAD) - 36.0;
    p.text(&format!("{}{}", sc.msg, if sc.searched { format!("   ·   {} endroits", sc.total) } else { String::new() }), CX, my, CW, 24.0, 12.0, Wt::Semi, Align::Left, MUTED, 1.0);
    for (i, (t, frozen)) in sc.hits.iter().enumerate() {
        let y = mods_row_y(SCAN_HEAD + i);
        p.text(t, CX + 6.0, y, 300.0, 32.0, 13.0, Wt::Semi, Align::Left, WHITE, 1.0);
        p.text(if *frozen { "Figé  (→ dégeler)" } else { "Entrée écrire   → figer" }, CX + CW - 300.0, y, 292.0, 32.0, 12.0, Wt::Semi, Align::Right, if *frozen { GOOD } else { DIM }, 1.0);
    }
    if sc.searched && sc.hits.is_empty() {
        p.text("Plus aucun endroit : recommence une recherche.", CX, mods_row_y(SCAN_HEAD), CW, 28.0, 13.0, Wt::Semi, Align::Left, WARN, 1.0);
    } else if !sc.searched {
        p.text("1  Tape la valeur affichée par le jeu   2  Lance   3  Change-la en jeu, retape, affine", CX, mods_row_y(SCAN_HEAD), CW, 28.0, 12.0, Wt::Regular, Align::Left, DIM, 1.0);
    }
}

fn tab_trainer(p: &mut Painter, v: &View, an: &Anim) {
    if v.lines.is_empty() {
        p.card(CX, CY, CW, 92.0);
        p.text("Aucune option d'un autre mod pour l'instant.", CX + 20.0, CY + 8.0, CW - 40.0, 44.0, 14.5, Wt::Semi, Align::Left, WHITE, 1.0);
        p.text("Les interrupteurs et actions des mods du dossier mods\\ apparaissent ici.", CX + 20.0, CY + 46.0, CW - 40.0, 32.0, 12.5, Wt::Regular, Align::Left, MUTED, 1.0);
        return;
    }
    for (i, l) in v.lines.iter().take(10).enumerate() {
        let y = CY + 4.0 + i as f32 * ROW_H;
        let sel = i == v.cursor;
        p.text(&l.label, CX, y, CW - 120.0, ROW_H - 8.0, 14.0, if sel { Wt::Semi } else { Wt::Regular }, Align::Left, if sel { WHITE } else { (0.82, 0.83, 0.92) }, 1.0);
        if l.switch {
            p.switch(CX + CW - 52.0, y + 8.0, an.kline[i]);
        } else {
            p.text("Lancer  ›", CX + CW - 140.0, y, 132.0, ROW_H - 8.0, 13.0, Wt::Semi, Align::Right, WHITE, 1.0);
        }
    }
}

fn tab_about(p: &mut Painter) {
    p.card(CX, CY, CW, 250.0);
    let rows = [
        ("Leonida Menu 0.1", 20.0, Wt::Semi, WHITE),
        ("Overlay 4K pour Leonida Nights.", 14.0, Wt::Regular, MUTED),
        ("", 10.0, Wt::Regular, MUTED),
        ("Fenêtre transparente dessinée en Direct2D à la définition réelle du jeu :", 13.0, Wt::Regular, MUTED),
        ("rien n'est accroché dans le rendu du moteur, donc aucun risque pour l'image.", 13.0, Wt::Regular, MUTED),
        ("Fonctionne en fenêtre et en plein écran sans bordure.", 13.0, Wt::Regular, MUTED),
        ("", 10.0, Wt::Regular, MUTED),
        ("Réglages dans mods\\leonida-menu.ini.", 13.0, Wt::Regular, MUTED),
        ("© EI S.O.S INFO LUDO — mod solo, fichiers fournis par le joueur.", 13.0, Wt::Semi, WHITE),
    ];
    for (i, (t, s, w, c)) in rows.iter().enumerate() {
        p.text(t, CX + 22.0, CY + 14.0 + i as f32 * 25.0, CW - 44.0, 26.0, *s, *w, Align::Left, *c, 1.0);
    }
}

/// Nombre de lignes navigables de l'onglet.
pub fn rows(tab: usize, lines: usize) -> usize {
    match tab {
        1 => OPTS.len(),
        2 => PLAYER_ROWS,
        3 => SCAN_HEAD + SCAN_SHOWN,
        4 => lines.min(10),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hud_height_grows_with_each_block() {
        let mut s = Settings::default();
        let full = hud_size(&s).1;
        s.0[GRAPH] = 0;
        assert!(hud_size(&s).1 < full);
        s.0[COMPACT] = 1;
        assert_eq!(hud_size(&s), (196.0, 56.0));
    }
    #[test]
    fn rows_per_tab() {
        assert_eq!(rows(0, 5), 0);
        assert_eq!(rows(1, 0), OPTS.len());
        assert_eq!(rows(4, 30), 10);
        assert_eq!(rows(3, 0), SCAN_HEAD + SCAN_SHOWN);
        assert_eq!(rows(2, 0), PLAYER_ROWS);
        for i in 0..PLAYER_ROWS {
            let (x, y) = player_pos(i);
            assert!(x + COL_W <= MENU_W && y + 38.0 < MENU_H - 50.0, "joueur {i}");
        }
    }
    #[test]
    fn every_option_fits_inside_the_menu() {
        for i in 0..OPTS.len() {
            let (x, y) = opt_pos(i);
            assert!(x + COL_W <= MENU_W && y + ROW_H < MENU_H - 50.0, "option {i}");
        }
        assert!(mods_row_y(SCAN_HEAD + SCAN_SHOWN - 1) + 32.0 < MENU_H - 50.0);
    }
    #[test]
    fn ease_converges() {
        let mut v = 0.0;
        for _ in 0..200 {
            ease(&mut v, 1.0, 0.016, 14.0);
        }
        assert_eq!(v, 1.0);
    }
}
