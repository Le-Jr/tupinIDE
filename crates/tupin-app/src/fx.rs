//! Movimento dentro do arquivo, no espírito do LazyVim: rolagem suave, rastro do cursor,
//! bloco de código atual e clarão ao copiar.

use gpui::*;
use gpui_component::input::{EditorState, Rope, RopeExt as _};
use std::ops::Range;
use std::time::{Duration, Instant};

const GLIDE: Duration = Duration::from_millis(220);
const SCOPE: Duration = Duration::from_millis(260);
const FLASH: Duration = Duration::from_millis(320);
/// Linhas examinadas em cada direção à procura do fim do bloco.
const REACH: usize = 3_000;

fn progress(start: Instant, total: Duration) -> f32 {
    (start.elapsed().as_secs_f32() / total.as_secs_f32()).min(1.)
}

fn ease(k: f32) -> f32 {
    1. - (1. - k).powi(3)
}

/// Rolagem de um ponto a outro, em pixels.
#[derive(Clone, Copy)]
pub struct Glide {
    from: f64,
    to: f64,
    start: Instant,
}

impl Glide {
    pub fn new(from: f64, to: f64) -> Self {
        Glide { from, to, start: Instant::now() }
    }
    /// Posição agora e se já terminou.
    pub fn now(&self) -> (f64, bool) {
        let k = progress(self.start, GLIDE);
        (self.from + (self.to - self.from) * ease(k) as f64, k >= 1.)
    }
}

/// Para onde rolar quando o cursor cai na linha `line`. Deslocamentos são negativos, como no editor.
pub fn reveal(line: usize, from: f64, row: f64, height: f64, content: f64) -> Option<f64> {
    let rows = (height / row).floor();
    if row <= 0. || rows < 1. {
        return None;
    }
    let (line, top) = (line as f64, -from / row);
    let out = (top - line).max(line - (top + rows - 1.));
    // passo curto: o próprio editor acompanha
    if out < 2. {
        return None;
    }
    let off = (rows / 3.).floor().min(4.);
    let to = if out > rows {
        line - (rows / 2.).floor()
    } else if line < top {
        line - off
    } else {
        line - rows + 1. + off
    };
    Some(limit(-to * row, height, content))
}

pub fn limit(y: f64, height: f64, content: f64) -> f64 {
    y.clamp(-(content - height).max(0.), 0.)
}

/// Bloco de código em volta de uma linha: linhas do miolo e coluna da guia.
pub fn scope(text: &Rope, line: usize, tab: usize) -> Option<(Range<usize>, usize)> {
    let total = text.lines_len();
    let indent = |l: usize| -> Option<usize> {
        let mut n = 0;
        for c in text.slice_line(l).chars() {
            match c {
                ' ' => n += 1,
                '\t' => n += tab - n % tab,
                '\n' | '\r' => return None,
                _ => return Some(n),
            }
        }
        None
    };
    let below = |from: usize| (from..total.min(from + REACH)).find_map(indent);
    let above = |to: usize| (to.saturating_sub(REACH)..to).rev().find_map(indent);
    if line >= total {
        return None;
    }
    let (up, down) = (above(line).unwrap_or(0), below(line + 1).unwrap_or(0));
    let here = indent(line).unwrap_or(up.max(down));
    // em cima de quem abre ou fecha, vale o bloco de dentro
    let (inside, level) = if down > here {
        (line + 1, here)
    } else if up > here && line > 0 {
        (line - 1, here)
    } else if here == 0 {
        return None;
    } else {
        let open = (line.saturating_sub(REACH)..line).rev().find_map(|l| indent(l).filter(|n| *n < here))?;
        (line, open)
    };
    let edge = |l: &usize| indent(*l).is_some_and(|n| n <= level);
    let start = (inside.saturating_sub(REACH)..inside).rev().find(edge).map_or(0, |l| l + 1);
    let mut end = (inside + 1..total.min(inside + REACH)).find(edge).unwrap_or(total.min(inside + REACH));
    // linhas vazias no fim não fazem parte do bloco
    while end > start + 1 && indent(end - 1).is_none() {
        end -= 1;
    }
    (start < end).then_some((start..end, level))
}

#[derive(Default)]
pub struct Fx {
    /// Cantos do cursor na tela, perseguindo a posição real.
    trail: Option<([Point<Pixels>; 4], Instant)>,
    scope: Option<(Range<usize>, usize, Instant)>,
    scope_for: Option<(usize, usize)>,
    flash: Option<(Range<usize>, Instant)>,
}

pub struct Look {
    pub accent: Hsla,
    pub yank: Hsla,
    /// Cursor em bloco (Vim fora do insert).
    pub block: bool,
    pub smear: bool,
    pub scope: bool,
    pub animate: bool,
    pub font: Font,
    pub size: Pixels,
    pub tab: usize,
}

impl Fx {
    pub fn yank(&mut self, range: Range<usize>) {
        self.flash = Some((range, Instant::now()));
    }

    /// Desenha por cima do editor. Pede outro quadro só enquanto algo se move.
    pub fn paint(&mut self, area: Bounds<Pixels>, state: &Entity<EditorState>, look: &Look, window: &mut Window, cx: &App) {
        let s = state.read(cx);
        let id = window.text_system().resolve_font(&look.font);
        let cell = window.text_system().advance(id, look.size, 'm').map_or(px(8.), |a| a.width);
        let focused = s.focus_handle(cx).is_focused(window);
        let moving = window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
            let a = look.scope && self.paint_scope(s, look, cell, window);
            let b = self.paint_flash(s, look, window);
            let c = self.paint_cursor(s, look, cell, focused, window);
            a | b | c
        });
        if moving {
            window.request_animation_frame();
        }
    }

    fn paint_scope(&mut self, s: &EditorState, look: &Look, cell: Pixels, window: &mut Window) -> bool {
        let line = s.cursor_position().line as usize;
        let key = (line, s.text().len());
        if self.scope_for != Some(key) {
            self.scope_for = Some(key);
            let new = scope(s.text(), line, look.tab);
            self.scope = match (new, self.scope.take()) {
                // mesmo bloco, talvez com uma linha a mais: não recomeça a animação
                (Some((r, c)), Some((old, oc, at))) if c == oc && r.start < old.end && old.start < r.end => {
                    Some((r, c, at))
                }
                (Some((r, c)), _) => Some((r, c, Instant::now())),
                _ => None,
            };
        }
        let (Some((rows, col, at)), Some(seen)) = (&self.scope, s.visible_row_range()) else { return false };
        let drawn: Vec<_> = (rows.start.max(seen.start)..rows.end.min(seen.end + 1))
            .filter_map(|r| Some((r, s.row_bounds(r)?)))
            .collect();
        let (Some((first, top)), Some((_, last))) = (drawn.first(), drawn.last()) else { return false };
        let begin = s.text().line_start_offset(*first);
        let Some(x) = s.range_to_bounds(&(begin..begin)).map(|b| b.left() + cell * *col as f32) else { return false };
        if x < s.text_bounds().map_or(top.left(), |b| b.left().max(s.input_bounds().left() + s.line_number_width())) {
            return false;
        }
        let k = if look.animate { ease(progress(*at, SCOPE)) } else { 1. };
        let (top, bottom) = (top.top(), last.bottom());
        // cresce a partir do cursor
        let middle = s.row_bounds(line).map_or(if line < rows.start { top } else { bottom }, |b| b.center().y.clamp(top, bottom));
        let (a, b) = (middle + (top - middle) * k, middle + (bottom - middle) * k);
        window.paint_quad(fill(Bounds::from_corners(point(x, a), point(x + px(1.5), b)), look.accent.opacity(0.35 + 0.45 * k)));
        k < 1.
    }

    fn paint_flash(&mut self, s: &EditorState, look: &Look, window: &mut Window) -> bool {
        let Some((range, at)) = self.flash.clone() else { return false };
        let k = progress(at, FLASH);
        if k >= 1. || !look.animate {
            self.flash = None;
            return false;
        }
        let text = s.text();
        let end = range.end.min(text.len());
        let (first, last) = (text.offset_to_position(range.start.min(end)).line, text.offset_to_position(end).line);
        let seen = s.visible_row_range().unwrap_or_default();
        for r in (first as usize).max(seen.start)..=(last as usize).min(seen.end) {
            let a = text.line_start_offset(r).max(range.start);
            let b = text.line_end_offset(r).min(end);
            if a > b || (a == b && r == last as usize && first != last) {
                continue;
            }
            if let Some(mut q) = s.range_to_bounds(&(a..b)) {
                q.size.width = q.size.width.max(px(6.));
                window.paint_quad(fill(q, look.yank.opacity(0.4 * (1. - k))).corner_radii(px(3.)));
            }
        }
        true
    }

    fn paint_cursor(&mut self, s: &EditorState, look: &Look, cell: Pixels, focused: bool, window: &mut Window) -> bool {
        let Some(g) = s.prepaint_caret_geometry().filter(|_| focused) else {
            self.trail = None;
            return false;
        };
        let c = g.cursor_bounds();
        let goal = Bounds::new(c.origin, size(if look.block { cell } else { px(2.) }, c.size.height));
        let corners = [goal.origin, goal.top_right(), goal.bottom_right(), goal.bottom_left()];
        let color = look.accent.opacity(0.5);
        let now = Instant::now();
        let smear = look.smear && look.animate;
        let Some((mut pts, last)) = self.trail.filter(|_| smear) else {
            self.trail = Some((corners, now));
            if look.block {
                window.paint_quad(fill(goal, color));
            }
            return false;
        };
        let far = |p: &[Point<Pixels>; 4]| {
            p.iter().zip(&corners).map(|(a, b)| (a.x - b.x).abs().max((a.y - b.y).abs())).fold(px(0.), Pixels::max)
        };
        let distance = far(&pts);
        // digitar e andar um caractere não deixa rastro
        if distance < px(0.6) || distance <= cell * 1.5 {
            self.trail = Some((corners, now));
            if look.block {
                window.paint_quad(fill(goal, color));
            }
            return false;
        }
        let dt = now.duration_since(last).as_secs_f32().clamp(0.004, 0.024);
        let middle = pts.iter().fold(point(px(0.), px(0.)), |a, p| a + *p) / 4.;
        let dir = goal.center() - middle;
        let norm = dir.x.as_f32().hypot(dir.y.as_f32()).max(0.001);
        for (p, to) in pts.iter_mut().zip(corners) {
            let arm = to - goal.center();
            let len = arm.x.as_f32().hypot(arm.y.as_f32()).max(0.001);
            // a frente chega antes; a cauda vem atrás
            let lead = (arm.x.as_f32() * dir.x.as_f32() + arm.y.as_f32() * dir.y.as_f32()) / (norm * len);
            let k = 1. - (-(30. + 16. * lead) * dt).exp();
            *p += (to - *p) * k;
        }
        self.trail = Some((pts, now));
        let mut path = PathBuilder::fill();
        path.add_polygon(&pts, true);
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn finds_the_scope_around_the_cursor() {
        let t = Rope::from("function a() {\n  if (b) {\n    c();\n\n    d();\n  }\n  e();\n}\nf();\n");
        assert_eq!(scope(&t, 2, 2), Some((2..5, 2)));
        assert_eq!(scope(&t, 3, 2), Some((2..5, 2)), "linha vazia pertence ao bloco");
        assert_eq!(scope(&t, 1, 2), Some((2..5, 2)), "quem abre mostra o miolo");
        assert_eq!(scope(&t, 5, 2), Some((2..5, 2)), "quem fecha também");
        assert_eq!(scope(&t, 6, 2), Some((1..7, 0)));
        assert_eq!(scope(&t, 8, 2), None);
        assert_eq!(scope(&Rope::from(""), 0, 2), None);
    }

    #[test]
    fn long_jumps_center_and_short_steps_are_left_alone() {
        // 20 linhas visíveis de 10px, 1000 no total
        assert_eq!(reveal(10, 0., 10., 200., 10_000.), None);
        assert_eq!(reveal(20, 0., 10., 200., 10_000.), None);
        assert_eq!(reveal(25, 0., 10., 200., 10_000.), Some(-100.));
        assert_eq!(reveal(500, 0., 10., 200., 10_000.), Some(-4900.));
        assert_eq!(reveal(999, 0., 10., 200., 10_000.), Some(-9800.));
        assert_eq!(reveal(0, -5000., 10., 200., 10_000.), Some(0.));
        assert_eq!(reveal(5, 0., 0., 200., 0.), None);
    }
}
