//! Quadro em pixels: todo o escritório é composto aqui e depois ampliado.

pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

pub fn mix(a: u32, b: u32, k: f32) -> u32 {
    let k = (k.clamp(0., 1.) * 256.) as u32;
    let ch = |s: u32| (((a >> s & 255) * (256 - k) + (b >> s & 255) * k) >> 8) << s;
    ch(16) | ch(8) | ch(0)
}

pub fn dark(c: u32, k: f32) -> u32 {
    mix(c, 0x1c1226, k)
}

pub fn light(c: u32, k: f32) -> u32 {
    mix(c, 0xfff3d6, k)
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Self {
        Canvas { w, h, px: vec![0; (w * h) as usize] }
    }

    pub fn dot(&mut self, x: i32, y: i32, c: u32) {
        if (0..self.w).contains(&x) && (0..self.h).contains(&y) {
            self.px[(y * self.w + x) as usize] = c;
        }
    }

    pub fn tint(&mut self, x: i32, y: i32, c: u32, k: f32) {
        if (0..self.w).contains(&x) && (0..self.h).contains(&y) {
            let p = &mut self.px[(y * self.w + x) as usize];
            *p = mix(*p, c, k);
        }
    }

    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        let (x0, x1) = (x.clamp(0, self.w), (x + w).clamp(0, self.w));
        for y in y.max(0)..(y + h).min(self.h) {
            let row = (y * self.w) as usize;
            self.px[row + x0 as usize..row + x1.max(x0) as usize].fill(c);
        }
    }

    pub fn shade(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32, k: f32) {
        for y in y..y + h {
            for x in x..x + w {
                self.tint(x, y, c, k);
            }
        }
    }

    /// Caixa com contorno e brilho no topo: a base dos móveis.
    pub fn boxed(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        self.rect(x, y, w, h, dark(c, 0.6));
        self.rect(x + 1, y + 1, w - 2, h - 2, c);
        self.rect(x + 1, y + 1, w - 2, 1, light(c, 0.25));
    }

    pub fn oval(&mut self, cx: i32, cy: i32, rx: i32, ry: i32, mut f: impl FnMut(&mut Self, i32, i32)) {
        for dy in -ry..=ry {
            for dx in -rx..=rx {
                let (a, b) = (dx as f32 / (rx as f32 + 0.4), dy as f32 / (ry as f32 + 0.4));
                if a * a + b * b <= 1. {
                    f(self, cx + dx, cy + dy);
                }
            }
        }
    }

    pub fn disc(&mut self, cx: i32, cy: i32, rx: i32, ry: i32, c: u32) {
        self.oval(cx, cy, rx, ry, |s, x, y| s.dot(x, y, c));
    }

    pub fn shadow(&mut self, cx: i32, cy: i32, rx: i32, ry: i32) {
        self.oval(cx, cy, rx, ry, |s, x, y| s.tint(x, y, 0x1c1226, 0.3));
    }

    /// Mapa de caracteres. A função recebe também coluna e linha, para estampas.
    pub fn art(&mut self, x: i32, y: i32, flip: bool, art: &[&str], color: impl Fn(u8, i32, i32) -> Option<u32>) {
        for (r, line) in art.iter().enumerate() {
            let n = line.len() as i32;
            for (i, ch) in line.bytes().enumerate() {
                let i = i as i32;
                if ch != b'.'
                    && let Some(c) = color(ch, i, r as i32)
                {
                    self.dot(x + if flip { n - 1 - i } else { i }, y + r as i32, c);
                }
            }
        }
    }
}
