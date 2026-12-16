//! O cenário: paredes, janela, móveis e iluminação.

use super::canvas::{Canvas, dark, light, mix};
use super::people::seed;
use tupin_core::theme::Palette;

pub const W: i32 = 420;
pub const H: i32 = 236;
pub const FLOOR: i32 = 104;
pub const DESKS: [(i32, i32); 8] =
    [(94, 142), (164, 142), (94, 192), (164, 192), (234, 142), (234, 192), (24, 142), (24, 192)];
/// Largura da mesa; a pessoa senta em `x + SEAT`.
pub const DESK_W: i32 = 56;
pub const SEAT: i32 = 19;

const WOOD: u32 = 0xa8703f;
const WALL: u32 = 0x5d4a66;

/// O que a tela da mesa mostra.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Screen {
    Off,
    Idle,
    Code,
    Shell,
    Page,
    Plan,
    Error,
}

/// Ambiente do quadro.
pub struct Mood<'a> {
    pub tick: u64,
    /// Hora local com fração, 0 a 24.
    pub hour: f32,
    pub music: bool,
    pub building: bool,
    pub shell: bool,
    pub web: bool,
    pub palette: &'a Palette,
}

impl Mood<'_> {
    /// 0 de dia, 1 de noite.
    pub fn night(&self) -> f32 {
        let h = self.hour;
        let k = if h < 12. { (7.5 - h) / 2. } else { (h - 17.5) / 2. };
        k.clamp(0., 1.)
    }
}

/// Parte fixa, refeita só quando o tema muda.
pub fn background(p: &Palette) -> Canvas {
    let mut c = Canvas::new(W, H);
    // parede com listras discretas e lambri de madeira
    c.rect(0, 0, W, FLOOR, WALL);
    for x in (0..W).step_by(12) {
        c.shade(x, 0, 6, FLOOR, 0xffe2b8, 0.035);
    }
    let panel = 0x7d5238;
    c.rect(0, 80, W, 24, panel);
    c.rect(0, 80, W, 2, light(panel, 0.3));
    c.rect(0, 82, W, 1, dark(panel, 0.4));
    for x in (0..W).step_by(20) {
        c.rect(x, 84, 1, 18, dark(panel, 0.3));
        c.rect(x + 1, 84, 1, 18, light(panel, 0.1));
    }
    c.rect(0, 101, W, 3, dark(panel, 0.35));
    // tábuas do piso
    let floor = 0xb27c4c;
    for row in 0..(H - FLOOR + 10) / 11 {
        let y = FLOOR + row * 11;
        let mut x = -((row * 37) % 60);
        let mut n = 0;
        while x < W {
            let len = 46 + (seed(&format!("{row}/{n}")) % 26) as i32;
            let tone = (seed(&format!("t{row}/{n}")) % 5) as f32 * 0.035;
            c.rect(x, y, len, 11, dark(floor, tone));
            c.rect(x, y, len, 1, light(floor, 0.12));
            c.rect(x, y + 10, len, 1, dark(floor, 0.3));
            c.rect(x + len - 1, y, 1, 11, dark(floor, 0.28));
            x += len;
            n += 1;
        }
    }
    for i in 0..5 {
        c.shade(0, FLOOR, W, 5 - i, 0x1c1226, 0.1);
    }
    rug(&mut c, 157, 171, 136, 50, p.accent, p.magenta);
    rug(&mut c, 362, 190, 50, 34, p.orange, p.yellow);
    door(&mut c);
    shelf(&mut c);
    board_frame(&mut c);
    posters(&mut c, p);
    counter(&mut c);
    fireplace(&mut c);
    c
}

fn rug(c: &mut Canvas, cx: i32, cy: i32, rx: i32, ry: i32, a: u32, b: u32) {
    // cores do tema, puxadas para um tom de lã
    let (a, b) = (mix(a, 0x7a5348, 0.68), mix(b, 0xe3bd92, 0.68));
    for (k, col) in [(0, dark(a, 0.35)), (2, b), (5, a), (8, dark(a, 0.15)), (11, a)] {
        c.oval(cx, cy, rx - k, ry - k, |c, x, y| c.dot(x, y, col));
    }
    for i in 0..48 {
        let t = i as f32 / 48. * std::f32::consts::TAU;
        let (x, y) = (cx + (t.cos() * (rx - 16) as f32) as i32, cy + (t.sin() * (ry - 14) as f32) as i32);
        c.rect(x - 1, y, 3, 1, b);
        c.rect(x, y - 1, 1, 3, b);
    }
}

fn door(c: &mut Canvas) {
    c.boxed(6, 40, 32, 65, 0x5e3a26);
    c.boxed(9, 43, 26, 62, 0x8a5634);
    c.boxed(13, 48, 18, 22, 0x9fd0d8);
    c.rect(21, 48, 2, 22, 0x5e3a26);
    c.rect(13, 58, 18, 2, 0x5e3a26);
    c.boxed(13, 76, 18, 22, 0x7a4a2c);
    c.rect(30, 73, 2, 3, 0xffd166);
    c.rect(8, 104, 28, 4, 0x6b4d3f);
    c.rect(9, 105, 26, 2, 0x8f6a55);
}

fn shelf(c: &mut Canvas) {
    c.boxed(44, 30, 58, 76, 0x744626);
    for s in 0..4 {
        let y = 33 + s * 18;
        c.rect(47, y, 52, 15, 0x3b2418);
        let mut x = 48;
        let mut n = 0;
        while x < 94 {
            let r = seed(&format!("livro{s}.{n}"));
            n += 1;
            let w = 2 + (r % 3) as i32;
            let h = 9 + (r >> 8 & 3) as i32;
            match r >> 16 & 15 {
                0 => {
                    // vasinho entre os livros
                    c.rect(x + 1, y + 10, 5, 5, 0xc96f4a);
                    c.rect(x, y + 5, 7, 5, 0x5f9a5a);
                    c.rect(x + 2, y + 3, 3, 3, 0x7fbf6a);
                    x += 9;
                }
                1 | 2 => x += 2,
                _ => {
                    let col = [0xc8553d, 0x588b8b, 0xf2d0a9, 0x6d6fa8, 0x9bb26a, 0xd9a441, 0x8f4e6b][(r >> 24) as usize % 7];
                    c.rect(x, y + 15 - h, w, h, col);
                    c.rect(x, y + 15 - h, 1, h, light(col, 0.25));
                    c.rect(x, y + 18 - h, w, 1, dark(col, 0.3));
                    x += w + i32::from(r >> 32 & 3 == 0);
                }
            }
        }
        c.rect(46, y + 15, 54, 1, light(0x744626, 0.25));
    }
}

fn board_frame(c: &mut Canvas) {
    c.boxed(110, 34, 42, 34, 0x8a5634);
    c.rect(112, 36, 38, 30, 0xf6efe0);
    c.rect(114, 68, 34, 2, 0x5e3a26);
    c.rect(118, 67, 5, 1, 0xd9534f);
    c.rect(126, 67, 5, 1, 0x4a7fd1);
}

/// Letreiro em neon e quadros.
fn posters(c: &mut Canvas, p: &Palette) {
    c.boxed(304, 24, 18, 22, 0xe9c98f);
    c.disc(313, 33, 5, 5, 0xe07a5f);
    c.rect(306, 38, 14, 2, 0x3d6b6b);
    c.rect(306, 41, 14, 2, 0x2f5252);
    c.boxed(326, 28, 14, 14, mix(p.blue, 0xfff1d6, 0.35));
    c.rect(330, 33, 2, 5, 0x2a1c2e);
    c.rect(334, 31, 2, 7, 0x2a1c2e);
}

fn counter(c: &mut Canvas) {
    // prateleira com canecas
    c.rect(342, 52, 30, 3, 0x744626);
    for (i, col) in [0xe07a5f, 0x81b29a, 0xf2cc8f, 0x6d83c4].into_iter().enumerate() {
        let x = 344 + i as i32 * 7;
        c.rect(x, 47, 4, 5, col);
        c.dot(x + 4, 49, col);
        c.rect(x, 47, 4, 1, light(col, 0.4));
    }
    c.boxed(342, 82, 30, 26, 0x6f8f86);
    c.rect(341, 80, 32, 3, 0xe9d6b4);
    c.rect(356, 85, 1, 20, dark(0x6f8f86, 0.4));
    c.rect(353, 93, 2, 2, 0xffd166);
    c.rect(358, 93, 2, 2, 0xffd166);
    // cafeteira
    c.boxed(345, 64, 13, 16, 0x3b3440);
    c.rect(347, 67, 9, 3, 0xc8553d);
    c.rect(348, 74, 6, 5, 0xf2e8dc);
    c.boxed(361, 71, 8, 9, 0xd9b48a);
    c.rect(363, 69, 4, 2, 0x744626);
}

fn fireplace(c: &mut Canvas) {
    c.rect(380, 0, 34, 54, 0x8a5a4c);
    for y in (0..54).step_by(6) {
        c.rect(380, y, 34, 1, 0x6d443a);
        for x in (380 + (y / 6 % 2) * 5..414).step_by(10) {
            c.rect(x, y, 1, 6, 0x6d443a);
        }
    }
    c.boxed(376, 58, 42, 50, 0x94614f);
    for y in (62..106).step_by(6) {
        c.rect(377, y, 40, 1, 0x744639);
        for x in (378 + (y / 6 % 2) * 5..416).step_by(10) {
            c.rect(x, y, 1, 6, 0x744639);
        }
    }
    c.boxed(374, 53, 46, 6, 0xa8703f);
    c.rect(383, 74, 28, 33, 0x1d1218);
    c.rect(385, 72, 24, 2, 0x1d1218);
    // enfeites na cornija
    c.rect(379, 46, 5, 7, 0xe9d6b4);
    c.rect(380, 41, 3, 5, 0x5f9a5a);
    c.rect(392, 47, 8, 6, 0x744626);
    c.rect(394, 48, 4, 4, 0xfbf0d9);
    c.rect(408, 45, 3, 8, 0xf6efe0);
}

/// Tudo da parede que se mexe ou depende da hora.
pub fn wall(c: &mut Canvas, m: &Mood) {
    window(c, m);
    let t = m.tick;
    // fio de luzes em barrigas, preso entre a estante e a chaminé
    for x in 116..380i32 {
        let k = (x - 116) % 44;
        let y = 5 + k * (44 - k) / 52;
        c.dot(x, y, 0x2f2433);
        if k % 11 == 5 {
            let i = (x - 116) / 11;
            let col = [0xffd166, 0xf4978e, 0x9ad1c9, 0xffb86b][i as usize % 4];
            let on = !(t / 10 + i as u64 * 3).is_multiple_of(9);
            c.rect(x - 1, y + 1, 2, 3, if on { col } else { dark(col, 0.45) });
        }
    }
    // quadro: plano em tópicos, obra em blocos
    if m.building {
        let n = (t / 10 % 12) as i32;
        for i in 0..9.min(n + 2) {
            let col = [0xe07a5f, 0x81b29a, 0x6d83c4, 0xf2cc8f, 0xc77dba][i as usize % 5];
            c.boxed(116 + i % 3 * 11, 57 - i / 3 * 8, 10, 7, col);
        }
    } else {
        let n = (t / 8 % 70) as i32;
        for (i, w) in [22, 16, 26, 20, 12].into_iter().enumerate() {
            let i = i as i32;
            c.rect(115, 39 + i * 5, 2, 2, 0xe07a5f);
            c.rect(119, 39 + i * 5, w.min((n - i * 8).clamp(0, 99)), 1, 0x57506b);
        }
    }
    // relógio com a hora de verdade
    c.disc(104 + 2, 22, 7, 7, 0x3b2418);
    c.disc(106, 22, 6, 6, 0xfbf0d9);
    for (len, turn) in [(3., m.hour / 12.), (5., m.hour.fract())] {
        let a = turn * std::f32::consts::TAU;
        for k in 0..len as i32 {
            c.dot(106 + (a.sin() * k as f32).round() as i32, 22 - (a.cos() * k as f32).round() as i32, 0x2a1c2e);
        }
    }
    // servidores
    c.boxed(296, 50, 26, 56, 0x3a3547);
    for i in 0..6u64 {
        let y = 54 + i as i32 * 8;
        c.rect(299, y, 20, 6, 0x221e2c);
        for k in 0..4u64 {
            let fast = if m.shell { t / 2 + k * 5 + i * 3 } else { t / 14 + k * 5 + i * 3 };
            let on = !fast.is_multiple_of(3);
            let col = if k == 3 { 0xffd166 } else { 0x7ee08a };
            c.rect(301 + k as i32 * 3, y + 2, 2, 2, if on { col } else { 0x35404a });
        }
        c.rect(314, y + 2, 4, 1, 0x57506b);
        c.rect(314, y + 4, 4, 1, 0x57506b);
    }
    // globo
    c.rect(326, 96, 14, 3, WOOD);
    c.rect(328, 99, 2, 9, dark(WOOD, 0.3));
    c.rect(336, 99, 2, 9, dark(WOOD, 0.3));
    c.rect(332, 92, 2, 4, 0xd9a441);
    c.disc(333, 85, 7, 7, 0x2a4a6b);
    c.disc(333, 85, 6, 6, 0x5fa8d3);
    let spin = if m.web { (t / 2 % 24) as i32 } else { 4 };
    for (lx, ly, lw, lh) in [(0, -3, 4, 3), (9, 0, 5, 4), (17, -4, 3, 3)] {
        for x in lx..lx + lw {
            let gx = (x + spin) % 24 - 6;
            if (-5..=5).contains(&gx) {
                for y in ly..ly + lh {
                    if gx * gx + y * y <= 34 {
                        c.dot(333 + gx, 85 + y, 0x8cc68a);
                    }
                }
            }
        }
    }
    c.rect(330, 81, 2, 2, 0xc8ecf7);
    // vapor do café
    steam(c, 351, 72, t);
    // fogo
    c.rect(388, 102, 18, 3, 0x5a3420);
    c.rect(390, 100, 14, 3, 0x7a4a2c);
    for i in 0..18i32 {
        let r = seed(&format!("{}", (t / 2) * 31 + i as u64));
        let edge = 9 - (i - 9).abs();
        let h = 3 + edge + (r % 7) as i32;
        c.rect(388 + i, 102 - h, 1, h, 0xe2572b);
        c.rect(388 + i, 102 - h * 2 / 3, 1, h * 2 / 3, 0xf79a35);
        c.rect(388 + i, 102 - h / 3, 1, h / 3, 0xffe08a);
    }
    for i in 0..3u64 {
        let k = (t + i * 9) % 26;
        c.dot(392 + (i * 5 + k / 5 % 3) as i32, 92 - k as i32 / 2, 0xffb347);
    }
    neon(c, m);
}

pub fn steam(c: &mut Canvas, x: i32, y: i32, t: u64) {
    for i in 0..3u64 {
        let k = ((t / 2 + i * 5) % 15) as i32;
        c.tint(x + [0, 1, 0, -1][(k / 2 % 4) as usize], y - k, 0xffffff, 0.5 - k as f32 * 0.03);
    }
}

fn neon(c: &mut Canvas, m: &Mood) {
    const TUPI: [&str; 5] = ["###.#.#.##..#", ".#..#.#.#.#.#", ".#..#.#.##..#", ".#..#.#.#...#", ".#..###.#...#"];
    let off = m.tick % 190 < 3;
    let col = if off { 0x6b5a70 } else { light(m.palette.accent, 0.25) };
    if !off {
        c.oval(57, 18, 18, 9, |c, x, y| c.tint(x, y, m.palette.accent, 0.16));
    }
    c.art(51, 15, false, &TUPI, |_, _, _| Some(col));
}

fn window(c: &mut Canvas, m: &Mood) {
    let (x, y, w, h) = (166, 24, 122, 54);
    let t = m.tick as i32;
    let night = m.night();
    let dusk = (1. - (night - 0.5).abs() * 2.).max(0.);
    let sky = |k: f32| {
        let day = mix(0x6fb7e0, 0xd6eef2, k);
        let dark = mix(0x141a3a, 0x3a3566, k);
        mix(mix(day, dark, night), mix(0x7a5aa0, 0xff9e6b, k), dusk * 0.8)
    };
    for r in 0..h {
        c.rect(x, y + r, w, 1, sky((r / 6 * 6) as f32 / h as f32));
    }
    if night > 0.5 {
        for i in 0..34 {
            let s = seed(&format!("estrela{i}"));
            let lit = !(m.tick / 6 + s % 40).is_multiple_of(17);
            if lit {
                c.dot(x + (s % w as u64) as i32, y + (s >> 12 & 0xffff) as i32 % 34, 0xfff3d6);
            }
        }
        c.disc(x + 96, y + 13, 7, 7, 0xfdf3cf);
        c.disc(x + 99, y + 11, 6, 6, sky(0.2));
    } else {
        c.disc(x + 92, y + 14 + (dusk * 22.) as i32, 8, 8, mix(0xfff0b0, 0xff8a5c, dusk));
    }
    // nuvens atravessando devagar
    let cloud = mix(mix(0xffffff, 0x4a4a78, night), 0xffc4a0, dusk * 0.6);
    for (i, cy) in [9, 18, 27].into_iter().enumerate() {
        let i = i as i32;
        let cx = (t / (14 + i * 6) + i * 61) % (w + 40) - 20;
        for (dx, dy, r) in [(0, 0, 6), (8, -2, 7), (16, 0, 5)] {
            c.oval(x + cx + dx, y + cy + dy, r, r / 2, |c, px, py| {
                if (x..x + w).contains(&px) && py >= y {
                    c.dot(px, py, cloud);
                }
            });
        }
    }
    // serra e mata em camadas
    for (k, (base, amp, col)) in [(34, 9., 0x7a9cb8), (41, 6., 0x5a8a7a), (47, 4., 0x3d6b4f)].into_iter().enumerate() {
        let col = mix(mix(col, 0x1a1f3a, night * 0.75), 0xb0607a, dusk * 0.3);
        for i in 0..w {
            let f = i as f32 * (0.05 + k as f32 * 0.04) + k as f32 * 2.1;
            let top = base - ((f.sin() + (f * 2.3).sin() * 0.5) * amp / 1.5) as i32 - if k == 2 { i * 7 % 3 } else { 0 };
            c.rect(x + i, y + top, 1, h - top, col);
        }
    }
    if night > 0.4 {
        for i in 0..9u64 {
            let s = seed(&format!("casa{i}"));
            c.rect(x + 6 + (s % 108) as i32, y + 47 + (s >> 9 & 0xffff) as i32 % 5, 1, 1, 0xffc65c);
        }
    } else {
        // pássaros
        let bx = t / 3 % 260 - 40;
        for (dx, dy) in [(0, 0), (9, 4), (15, -2)] {
            let (px, py) = (x + bx + dx, y + 12 + dy);
            if px > x + 3 && px < x + w - 4 {
                let up = i32::from((m.tick / 4 + dx as u64).is_multiple_of(2));
                c.dot(px - 1, py - up, 0x2a3a4a);
                c.dot(px, py, 0x2a3a4a);
                c.dot(px + 1, py - up, 0x2a3a4a);
            }
        }
    }
    // esquadria, cortinas e peitoril
    let f = 0x744626;
    for (fx, fy, fw, fh) in [(x - 4, y - 4, w + 8, 4), (x - 4, y, 4, h), (x + w, y, 4, h), (x + w / 3, y, 3, h), (x + w * 2 / 3, y, 3, h), (x, y + 18, w, 2)] {
        c.rect(fx, fy, fw, fh, f);
        c.rect(fx, fy, fw.min(1).max(fw * i32::from(fh < 5)), 1, light(f, 0.3));
    }
    for (cx, flip) in [(x - 8, false), (x + w - 8, true)] {
        for i in 0..16 {
            let k = if flip { 15 - i } else { i };
            let len = 58 - k / 3;
            let sway = ((t / 12 + k / 3) % 2) * i32::from(k > 12);
            c.rect(cx + i, y - 6, 1, len - sway, if k % 4 < 2 { 0xc96f5a } else { 0xa85548 });
        }
    }
    c.rect(x - 14, y - 8, w + 28, 3, 0x4a2c20);
    c.boxed(x - 8, y + h, w + 16, 5, 0x8f5a34);
    for (i, col) in [0xe07a5f, 0xf2cc8f, 0x9ad1c9, 0xe8a0b4].into_iter().enumerate() {
        let px = x + 14 + i as i32 * 30;
        c.rect(px, y + h - 6, 7, 6, col);
        c.rect(px, y + h - 6, 7, 1, light(col, 0.4));
        c.rect(px - 1, y + h - 11, 9, 5, 0x4f8a55);
        c.rect(px + 1, y + h - 14, 5, 4, 0x6fae66);
    }
}

/// Cadeira, atrás de quem senta.
pub fn chair(c: &mut Canvas, (x, y): (i32, i32), col: u32) {
    let cx = x + SEAT;
    c.boxed(cx - 9, y - 15, 18, 15, dark(col, 0.2));
    c.rect(cx - 7, y - 13, 14, 2, light(col, 0.1));
}

pub fn desk(c: &mut Canvas, n: usize, screen: Screen, busy: bool, tick: u64) {
    let (x, y) = DESKS[n];
    let s = seed(&format!("mesa{n}"));
    c.shadow(x + DESK_W / 2, y + 14, DESK_W / 2 + 2, 3);
    // monitor voltado para cá, para dar para ver o trabalho
    let mx = x + 32;
    c.rect(mx + 8, y - 6, 4, 4, 0x2f2a38);
    c.rect(mx + 5, y - 3, 10, 1, 0x2f2a38);
    c.boxed(mx, y - 21, 21, 15, 0x3a3547);
    let (sx, sy) = (mx + 2, y - 19);
    display(c, sx, sy, screen, tick + s % 40);
    // tampo e frente
    let top = 0xc98d55;
    c.rect(x - 1, y - 3, DESK_W + 2, 6, dark(top, 0.6));
    c.rect(x, y - 2, DESK_W, 4, top);
    c.rect(x, y - 2, DESK_W, 1, light(top, 0.35));
    c.rect(x + 1, y + 3, DESK_W - 2, 11, dark(top, 0.6));
    c.rect(x + 2, y + 3, DESK_W - 4, 10, 0x9a6238);
    c.rect(x + 2, y + 3, DESK_W - 4, 1, dark(0x9a6238, 0.3));
    c.rect(x + 2, y + 13, 3, 2, dark(top, 0.6));
    c.rect(x + DESK_W - 5, y + 13, 3, 2, dark(top, 0.6));
    // teclado
    c.rect(x + SEAT - 7, y - 2, 14, 2, 0x3a3547);
    for i in 0..6 {
        let press = busy && (tick / 2 + i * 5).is_multiple_of(4);
        c.rect(x + SEAT - 6 + i as i32 * 2, y - 2, 1, 1, if press { 0xffd166 } else { 0x8a839b });
    }
    // enfeites próprios de cada mesa
    let side = x + 1;
    match s % 4 {
        0 => {
            c.rect(side + 1, y - 7, 5, 5, 0xc96f4a);
            c.rect(side, y - 12, 7, 5, 0x5f9a5a);
            c.rect(side + 2, y - 15, 3, 4, 0x7fbf6a);
        }
        1 => {
            lamp(c, side, y);
        }
        2 => {
            c.rect(side, y - 4, 7, 2, 0x588b8b);
            c.rect(side + 1, y - 6, 6, 2, 0xc8553d);
            c.rect(side, y - 8, 7, 2, 0xf2d0a9);
            c.rect(side + 2, y - 12, 3, 4, 0x81b29a);
        }
        _ => {
            // patinho de borracha, para depurar
            c.rect(side + 1, y - 6, 6, 4, 0xffd166);
            c.rect(side + 3, y - 9, 4, 4, 0xffd166);
            c.rect(side + 7, y - 7, 2, 1, 0xe9773b);
            c.dot(side + 5, y - 8, 0x2a1c2e);
        }
    }
    let mug = [0xe07a5f, 0xf2e8dc, 0x81b29a, 0x6d83c4][(s >> 8) as usize % 4];
    c.rect(x + 28, y - 5, 4, 4, mug);
    c.dot(x + 32, y - 4, mug);
    if screen != Screen::Off {
        steam(c, x + 29, y - 6, tick + s % 30);
    }
}

fn lamp(c: &mut Canvas, x: i32, y: i32) {
    c.rect(x + 1, y - 3, 5, 1, 0x2f2a38);
    c.rect(x + 3, y - 12, 1, 9, 0x2f2a38);
    c.rect(x, y - 15, 7, 4, 0xffb86b);
    c.rect(x + 1, y - 11, 5, 1, 0xfff1c9);
}

fn display(c: &mut Canvas, x: i32, y: i32, s: Screen, t: u64) {
    let (w, h) = (17, 11);
    match s {
        Screen::Off => c.rect(x, y, w, h, 0x1f1b28),
        Screen::Idle => {
            c.rect(x, y, w, h, 0x2c3a5c);
            let k = (t / 3 % 22) as i32;
            let (bx, by) = (if k > 11 { 22 - k } else { k }, (t / 5 % 12) as i32);
            c.rect(x + 1 + bx, y + 1 + if by > 6 { 12 - by } else { by }, 3, 2, 0xffd166);
        }
        Screen::Code => {
            c.rect(x, y, w, h, 0x221f33);
            let scroll = t / 6;
            for r in 0..5u64 {
                let q = seed(&format!("l{}", r + scroll));
                let ind = (q % 3) as i32 * 2;
                let typed = if r == 4 { (t % 6) as i32 * 2 } else { 99 };
                let (a, b) = (3 + (q >> 5 & 3) as i32, 2 + (q >> 9 & 3) as i32);
                let cols = [0xc792ea, 0x82aaff, 0xc3e88d, 0xf78c6c];
                c.rect(x + 1 + ind, y + 1 + r as i32 * 2, a.min(typed), 1, cols[(q >> 13) as usize % 4]);
                c.rect(x + 2 + ind + a, y + 1 + r as i32 * 2, b.min((typed - a).max(0)), 1, cols[(q >> 17) as usize % 4]);
            }
        }
        Screen::Shell => {
            c.rect(x, y, w, h, 0x0d1512);
            let scroll = t / 3;
            for r in 0..5u64 {
                let q = seed(&format!("s{}", r + scroll));
                c.rect(x + 1, y + 1 + r as i32 * 2, 3 + (q % 12) as i32, 1, 0x7ee08a);
            }
        }
        Screen::Page => {
            c.rect(x, y, w, h, 0xf6efe0);
            c.rect(x, y, w, 2, 0x6d83c4);
            c.rect(x + 1, y + 3, 6, 4, 0xe07a5f);
            for r in 0..3 {
                c.rect(x + 9, y + 3 + r * 2, 6 - r, 1, 0x8a839b);
            }
            c.rect(x + 15, y + 2 + (t / 6 % 6) as i32, 1, 3, 0x8a839b);
        }
        Screen::Plan => {
            c.rect(x, y, w, h, 0xfbf0d9);
            for r in 0..4i32 {
                let done = (t / 10 % 6) as i32 > r;
                c.rect(x + 2, y + 1 + r * 3 - i32::from(r > 2), 2, 2, if done { 0x5f9a5a } else { 0xd9b48a });
                c.rect(x + 6, y + 1 + r * 3 - i32::from(r > 2), 9 - r * 2 % 5, 1, 0x57506b);
            }
        }
        Screen::Error => {
            c.rect(x, y, w, h, if (t / 6).is_multiple_of(2) { 0x8a2f3b } else { 0x5c2230 });
            c.rect(x + 8, y + 2, 2, 5, 0xffffff);
            c.rect(x + 8, y + 8, 2, 2, 0xffffff);
        }
    }
}

pub fn sofa(c: &mut Canvas, accent: u32) {
    let col = mix(accent, 0x8a4f5a, 0.6);
    c.shadow(358, 186, 38, 4);
    c.boxed(326, 156, 64, 24, dark(col, 0.1));
    for i in 0..3 {
        c.boxed(330 + i * 19, 160, 18, 14, col);
        c.boxed(329 + i * 19, 173, 20, 8, light(col, 0.1));
    }
    c.boxed(321, 164, 9, 21, col);
    c.boxed(386, 164, 9, 21, col);
    c.rect(328, 180, 60, 5, dark(col, 0.35));
    // almofada e manta
    c.boxed(333, 163, 9, 9, 0xf2cc8f);
    c.rect(335, 166, 5, 1, 0xe07a5f);
    c.rect(335, 168, 5, 1, 0xe07a5f);
}

pub fn low_table(c: &mut Canvas, t: u64) {
    c.shadow(358, 209, 15, 3);
    c.rect(346, 205, 2, 5, 0x4a2c20);
    c.rect(368, 205, 2, 5, 0x4a2c20);
    c.oval(358, 203, 15, 4, |c, x, y| c.dot(x, y, 0x7a4a2c));
    c.oval(358, 202, 14, 3, |c, x, y| c.dot(x, y, 0xb27c4c));
    c.rect(351, 198, 4, 4, 0xf2e8dc);
    c.rect(361, 199, 7, 3, 0x588b8b);
    c.rect(362, 198, 6, 1, 0xc8553d);
    steam(c, 352, 197, t);
}

/// Vitrola: o disco gira quando há música tocando de verdade.
pub fn turntable(c: &mut Canvas, m: &Mood) {
    c.shadow(405, 161, 13, 3);
    c.boxed(394, 143, 23, 17, 0x8a5634);
    c.rect(397, 148, 8, 9, 0xd9b48a);
    c.rect(407, 148, 7, 9, 0xd9b48a);
    for i in 0..4 {
        c.rect(397, 149 + i * 2, 8, 1, 0xa8703f);
        c.rect(407, 149 + i * 2, 7, 1, 0xa8703f);
    }
    c.rect(395, 141, 21, 2, 0x5e3a26);
    c.oval(404, 139, 8, 3, |c, x, y| c.dot(x, y, 0x1d1820));
    c.oval(404, 139, 3, 1, |c, x, y| c.dot(x, y, m.palette.accent));
    let a = if m.music { m.tick as f32 * 0.5 } else { 0.6 };
    c.dot(404 + (a.cos() * 6.) as i32, 139 + (a.sin() * 2.) as i32, 0x9a93a8);
    c.rect(413, 135, 1, 5, 0xd9d2e0);
    c.rect(409, 138, 4, 1, 0xd9d2e0);
    if m.music {
        for i in 0..3u64 {
            let k = ((m.tick / 2 + i * 9) % 27) as i32;
            let (x, y) = (400 + i as i32 * 5 + [0, 1, 2, 1][(k / 3 % 4) as usize], 132 - k);
            let col = light([m.palette.accent, 0xffd166, 0xf4978e][i as usize], 0.2);
            c.rect(x + 2, y - 4, 1, 5, col);
            c.rect(x, y, 3, 2, col);
            c.rect(x + 3, y - 4, 2, 1, col);
        }
    }
}

pub fn floor_lamp(c: &mut Canvas) {
    c.shadow(313, 182, 6, 2);
    c.rect(309, 180, 9, 2, 0x2f2a38);
    c.rect(313, 146, 1, 35, 0x2f2a38);
    c.rect(307, 136, 13, 10, 0xb5762f);
    c.rect(308, 137, 11, 8, 0xffc878);
    c.rect(308, 137, 11, 2, 0xffe6b0);
}

pub fn big_plant(c: &mut Canvas, x: i32, y: i32, t: u64) {
    c.shadow(x, y, 8, 2);
    c.boxed(x - 6, y - 11, 12, 11, 0xc96f4a);
    c.rect(x - 7, y - 12, 14, 3, 0xdb8560);
    let sway = [0, 0, 1, 1, 0, 0, -1, -1][(t / 9 % 8) as usize];
    for (i, (dx, dy)) in [(-9, -22), (-4, -30), (3, -32), (8, -24), (-11, -16), (10, -17)].into_iter().enumerate() {
        let col = [0x4f8a55, 0x6fae66, 0x3d6b4f][i % 3];
        for k in 0..12 {
            let f = k as f32 / 12.;
            let (px, py) = (x + (dx as f32 * f) as i32 + i32::from(k > 7) * sway, y - 11 + ((dy + 11) as f32 * f) as i32);
            c.rect(px - 1, py, 3, 2, col);
        }
        c.disc(x + dx + sway, y + dy, 3, 2, light(col, 0.12));
    }
}

/// Focos de luz: x, y, raio e cor.
pub fn lights(screens: &[Screen; 8], m: &Mood, out: &mut Vec<(i32, i32, i32, u32)>) {
    out.push((313, 144, 58, 0xffc878));
    out.push((351, 60, 26, 0xffd9a0));
    out.push((57, 18, 26, m.palette.accent));
    for i in 0..8 {
        out.push((126 + i * 34, 12, 20, 0xffd9a0));
    }
    for (n, (x, y)) in DESKS.iter().enumerate() {
        if screens[n] != Screen::Off {
            let col = match screens[n] {
                Screen::Shell => 0x9af0a8,
                Screen::Error => 0xff8a8a,
                _ => 0xcfe0ff,
            };
            out.push((x + 36, y - 12, 34, col));
        }
        if seed(&format!("mesa{n}")) % 4 == 1 {
            out.push((x + 4, y - 10, 30, 0xffc878));
        }
    }
}
