//! Personagens: cada agente ganha corpo, cabelo, roupa e nome a partir do seu id.

use super::canvas::{Canvas, dark, light, mix};

const NAMES: [&str; 32] = [
    "Iara", "Cauã", "Jaci", "Peri", "Moema", "Raoni", "Potira", "Rudá", "Tainá", "Kauê", "Anahí", "Aruã", "Iracema",
    "Ubirajara", "Jandira", "Guaraci", "Yara", "Tupã", "Janaína", "Apoena", "Inaiá", "Caubi", "Maiara", "Ibirá",
    "Ceci", "Araci", "Tibiriçá", "Jurema", "Endi", "Amana", "Porã", "Nina",
];

pub fn seed(id: &str) -> u64 {
    // FNV seguido de uma mistura: ids parecidos geram pessoas diferentes
    let h = id.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    let h = (h ^ (h >> 33)).wrapping_mul(0xff51afd7ed558ccd);
    h ^ (h >> 29)
}

/// Nome estável para o id, sem repetir quem já está no escritório.
pub fn name(s: u64, taken: impl Fn(&str) -> bool) -> &'static str {
    (0..NAMES.len())
        .map(|i| NAMES[(s as usize % NAMES.len() + i) % NAMES.len()])
        .find(|n| !taken(n))
        .unwrap_or(NAMES[s as usize % NAMES.len()])
}

#[derive(Clone, Copy, PartialEq)]
enum Outfit {
    Hoodie,
    Stripes,
    Overalls,
    Cardigan,
    Varsity,
    Plaid,
    Poncho,
    Heart,
}

#[derive(Clone, Copy)]
pub struct Look {
    skin: u32,
    hair: u32,
    style: usize,
    outfit: Outfit,
    cloth: u32,
    second: u32,
    pants: u32,
    shoes: u32,
    hat: usize,
    hat_color: u32,
    glasses: bool,
    scarf: bool,
}

impl Look {
    pub fn new(s: u64) -> Self {
        let pick = |n: u32, list: &[u32]| list[(s.rotate_right(n) as usize) % list.len()];
        let cloths = [0xe07a5f, 0x81b29a, 0xf2cc8f, 0x6d83c4, 0xc77dba, 0xd96c75, 0x5fa8a0, 0xe9a23b, 0x9a7fd1, 0x7fae5a];
        let cloth = pick(7, &cloths);
        let second = pick(13, &[0xfff1d6, 0xf7e1c0, 0x3d405b, 0xffd9a0, 0x2f3e46, 0xf4b6c2]);
        use Outfit::*;
        Look {
            skin: pick(3, &[0xffd9b8, 0xf2c097, 0xd99a6c, 0xb5764a, 0x8a5535, 0x6b4029]),
            hair: pick(17, &[0x2b2030, 0x4a2c20, 0x8a4b2a, 0xd79a4a, 0x6b3a5b, 0xb8452f, 0x3a5a6e, 0xe8c9a0]),
            style: (s.rotate_right(23) % 6) as usize,
            outfit: [Hoodie, Stripes, Overalls, Cardigan, Varsity, Plaid, Poncho, Heart][(s.rotate_right(29) % 8) as usize],
            cloth,
            second,
            pants: pick(37, &[0x46507a, 0x5a4a42, 0x3c4a4a, 0x7a6248, 0x53406b]),
            shoes: pick(41, &[0xf2e8dc, 0x8a3b32, 0x2f2a35, 0xd9a441]),
            hat: (s.rotate_right(43) % 9) as usize,
            hat_color: pick(47, &cloths),
            glasses: s.rotate_right(51).is_multiple_of(3),
            scarf: s.rotate_right(55).is_multiple_of(4),
        }
    }

    /// Cor da roupa, para o nome e a plaquinha combinarem.
    pub fn color(&self) -> u32 {
        self.cloth
    }

    fn fabric(&self, x: i32, y: i32) -> u32 {
        let (c, d, s) = (self.cloth, dark(self.cloth, 0.28), self.second);
        let sleeve = !(3..=10).contains(&x);
        match self.outfit {
            Outfit::Hoodie if y == 0 && (4..=9).contains(&x) => d,
            Outfit::Hoodie if (1..=2).contains(&y) && (x == 5 || x == 8) => s,
            Outfit::Hoodie if y >= 4 && (4..=9).contains(&x) => d,
            Outfit::Stripes if y % 2 == 1 => s,
            Outfit::Overalls if !sleeve && (y >= 3 || x == 4 || x == 9) => {
                if y == 3 && (x == 4 || x == 9) { 0xffd166 } else { mix(self.pants, 0x7f95d1, 0.35) }
            }
            Outfit::Overalls => s,
            Outfit::Cardigan if x == 6 || x == 7 => s,
            Outfit::Cardigan if (x == 5 || x == 8) && y > 0 => d,
            Outfit::Varsity if sleeve => s,
            Outfit::Varsity if x == 6 && y > 0 => light(c, 0.6),
            Outfit::Varsity if y == 5 => s,
            Outfit::Plaid if x % 3 == 0 && y % 3 == 1 => dark(c, 0.5),
            Outfit::Plaid if x % 3 == 0 || y % 3 == 1 => d,
            // faixas geométricas, inspiradas em cestaria
            Outfit::Poncho if y == 2 || y == 4 => s,
            Outfit::Poncho if y == 3 => if x % 2 == 0 { 0xb8452f } else { s },
            Outfit::Heart if y == 2 && (x == 5 || x == 6 || x == 8) => s,
            Outfit::Heart if y == 3 && (5..=8).contains(&x) => s,
            Outfit::Heart if y == 4 && (6..=7).contains(&x) => s,
            _ => c,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Legs {
    Stand,
    Walk(u64),
    /// Atrás da mesa: só o tronco aparece.
    Desk,
    Sofa,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Arms {
    Down,
    Type(u64),
    /// Mão levantada, chamando.
    Raise(u64),
    Cheer,
    Book(u64),
    Mug(u64),
    /// Mãos na cabeça.
    Face,
    Chin,
}

#[derive(Clone, Copy)]
pub struct Pose {
    pub legs: Legs,
    pub arms: Arms,
    pub back: bool,
    /// -1 olha para a esquerda, 1 para a direita.
    pub gaze: i32,
    pub eyes_closed: bool,
    pub bob: i32,
}

const HEAD: [&str; 12] = [
    "...oooooooo...",
    ".oossssssssoo.",
    ".osssssssssso.",
    "osssssssssssso",
    "osssssssssssso",
    "osssssssssssso",
    "osssssssssssso",
    "ossbssssssbsso",
    "osssssmmssssso",
    ".osssssssssso.",
    "..oossssssoo..",
    "....oSSSSo....",
];

/// Frente dos penteados; `h` cabelo, `H` brilho, `d` contorno.
const HAIR: [&[&str]; 6] = [
    // curto com franja
    &[
        "...dddddddd...", ".ddhhhHHhhhdd.", "ddhhhHHHHhhhdd", "dhhhhhhhhhhhhd", "dhhhh.hhh.hhhd", "dhh........hhd",
        "dh..........hd",
    ],
    // chanel
    &[
        "...dddddddd...", ".ddhhHHHhhhdd.", "ddhhHHHHhhhhdd", "dhhhhhhhhhhhhd", "dhhhhhhhh.hhhd", "dhhh.......hhd",
        "dhh........hhd", "dhh........hhd", "dhh........hhd", "dhhd......dhhd", ".dd........dd.",
    ],
    // comprido
    &[
        "...dddddddd...", ".ddhhHHHhhhdd.", "ddhhHHHHhhhhdd", "dhhhhhhhhhhhhd", "dhhh.hhhhhhhhd", "dhh......hhhhd",
        "dhh........hhd", "dhh........hhd", "dhh........hhd", "dhh........hhd", "dhh........hhd", "dhh........hhd",
        "dhh........hhd", "dhh........hhd", ".dd........dd.",
    ],
    // espetado
    &[
        "..d..dd..d.d..", ".dhddhhddhdhd.", "dhhhhHHhhhhhhd", "dhhhHHHHhhhhhd", "dhhhhhhhhhhhhd", "dh.hh.hh.hh.hd",
        "d............d",
    ],
    // cacheado
    &[
        "..dddddddddd..", "ddhhdhHhdhhhdd", "dhHhhhhhhHhhhd", "dhhhdhhdhhhdhd", "dhdhh.hh.hhhhd", "dhhh......hhhd",
        "dhhd......dhhd", "dhh........hhd", ".dd........dd.",
    ],
    // raspado com topete
    &[
        "...ddddddddd..", "..dhhHHhhhhhd.", ".dhhHHHhhhhhd.", ".ddhhhhhhhhdd.", "d............d",
    ],
];

const BUN: [&str; 4] = ["..dddd..", ".dhHHhd.", ".dhhhhd.", "..dddd.."];

const BODY: [&str; 7] = [
    "..ooTTTTTToo..",
    ".oTTTTTTTTTTo.",
    ".oToTTTTTToTo.",
    ".oToTTTTTToTo.",
    ".oToTTTTTToTo.",
    ".osoTTTTTToso.",
    "..ooTTTTTToo..",
];
/// Tronco sem braços, para as poses que os desenham à parte.
const TRUNK: [&str; 7] = [
    "..ooTTTTTToo..",
    "..oTTTTTTTTo..",
    "..oTTTTTTTTo..",
    "...oTTTTTTo...",
    "...oTTTTTTo...",
    "...oTTTTTTo...",
    "...oTTTTTTo...",
];
const LEGS: [&str; 3] = ["...oPPooPPo...", "...oPPooPPo...", "...oBBooBBo..."];
const LEGS_A: [&str; 3] = ["...oPPooPPo...", "...oPPooBBo...", "...oBBo.oo...."];
const LEGS_B: [&str; 3] = ["...oPPooPPo...", "...oBBooPPo...", "....oo.oBBo..."];
const LEGS_SOFA: [&str; 3] = ["..oPPPooPPPo..", "..oPPPooPPPo..", "..oBBBooBBBo.."];

/// Desenha a pessoa com os pés em (`cx`, `y`).
pub fn draw(c: &mut Canvas, look: &Look, cx: i32, y: i32, pose: Pose) {
    let out = 0x2a1c2e;
    let hair_line = dark(look.hair, 0.45);
    let walking = matches!(pose.legs, Legs::Walk(_));
    let bob = if let Legs::Walk(f) = pose.legs { -((f / 2 % 2) as i32) } else { pose.bob };
    let x = cx - 7;
    let top = y - 22 + bob;
    let cloth = |ch: u8, i: i32, r: i32| {
        Some(match ch {
            b'o' => out,
            b's' => look.skin,
            _ => look.fabric(i, r),
        })
    };
    let leg = |ch: u8, _: i32, _: i32| {
        Some(match ch {
            b'o' => out,
            b'P' => look.pants,
            _ => look.shoes,
        })
    };
    match pose.legs {
        Legs::Stand => c.art(x, y - 3, false, &LEGS, leg),
        Legs::Walk(f) => {
            let step = match f / 2 % 4 {
                0 => &LEGS_A,
                2 => &LEGS_B,
                _ => &LEGS,
            };
            c.art(x, y - 3, false, step, leg)
        }
        Legs::Sofa => c.art(x, y - 3, false, &LEGS_SOFA, leg),
        Legs::Desk => {}
    }
    let t = top + 12;
    // cabelo comprido cai por trás do tronco quando a pessoa está de frente
    let simple = matches!(pose.arms, Arms::Down) || walking;
    c.art(x, t, false, if simple { &BODY } else { &TRUNK }, cloth);
    if look.scarf && !pose.back {
        c.rect(x + 4, t, 6, 2, look.hat_color);
        c.rect(x + 8, t + 2, 2, 3, dark(look.hat_color, 0.15));
    }

    head(c, look, x, top, pose);
    if simple {
        return;
    }

    let (sleeve, hand) = (look.fabric(1, 2), look.skin);
    // braço: contorno, manga e mão na ponta
    let mut arm = |ax: i32, ay: i32, w: i32, h: i32, hx: i32, hy: i32| {
        c.rect(ax - 1, ay - 1, w + 2, h + 2, out);
        c.rect(hx - 1, hy - 1, 4, 4, out);
        c.rect(ax, ay, w, h, sleeve);
        c.rect(hx, hy, 2, 2, hand);
    };
    match pose.arms {
        Arms::Type(f) => {
            let (a, b) = ((f / 2 % 2) as i32, ((f / 2 + 1) % 2) as i32);
            arm(x + 1, t + 2, 2, 3, x + 2, t + 5 - a);
            arm(x + 11, t + 2, 2, 3, x + 10, t + 5 - b);
        }
        Arms::Raise(f) => {
            let w = [0, 1, 2, 1][(f / 3 % 4) as usize];
            arm(x + 1, t + 2, 2, 3, x + 1, t + 5);
            arm(x + 12, t - 5, 2, 7, x + 12 + w - 1, t - 8);
        }
        Arms::Cheer => {
            arm(x, t - 5, 2, 7, x - 1, t - 8);
            arm(x + 12, t - 5, 2, 7, x + 13, t - 8);
        }
        Arms::Book(f) => {
            arm(x + 1, t + 2, 2, 3, x + 2, t + 4);
            arm(x + 11, t + 2, 2, 3, x + 10, t + 4);
            c.rect(x + 1, t + 1, 12, 7, out);
            c.rect(x + 2, t + 2, 10, 5, 0xb8452f);
            c.rect(x + 3, t + 2, 8, 4, 0xfbf0d9);
            c.rect(x + 7, t + 2, 1, 4, 0xcdb48e);
            let page = (f / 4 % 10) as i32;
            if page < 4 {
                c.rect(x + 10 - page * 2, t + 1, 1, 4, 0xffffff);
            }
        }
        Arms::Mug(f) => {
            let sip = f % 90 < 18;
            let m = if sip { t - 3 } else { t + 2 };
            arm(x + 1, t + 2, 2, 3, x + 2, t + 5);
            arm(x + 11, (m + 1).min(t + 2), 2, 4, x + 9, m + 1);
            c.rect(x + 5, m - 1, 5, 5, out);
            c.rect(x + 6, m, 3, 3, 0xf2e8dc);
        }
        Arms::Face => {
            arm(x + 1, t, 2, 3, x + 1, t - 3);
            arm(x + 11, t, 2, 3, x + 11, t - 3);
        }
        Arms::Chin => {
            arm(x + 1, t + 3, 2, 2, x + 3, t + 5);
            arm(x + 11, t + 1, 2, 4, x + 9, t - 2);
        }
        Arms::Down => {}
    }
    let _ = hair_line;
}

fn head(c: &mut Canvas, look: &Look, x: i32, y: i32, pose: Pose) {
    let out = 0x2a1c2e;
    let line = dark(look.hair, 0.45);
    let hair = |ch: u8, _: i32, _: i32| {
        Some(match ch {
            b'd' => line,
            b'H' => light(look.hair, 0.28),
            _ => look.hair,
        })
    };
    let bald = look.style == 5;
    c.art(x, y, false, &HEAD, |ch, _, r| {
        Some(match ch {
            b'o' => out,
            b'S' => dark(look.skin, 0.25),
            b's' if pose.back && (!bald || r < 4) && r < 10 => look.hair,
            b'b' | b'm' if pose.back => if bald { look.skin } else { look.hair },
            b'b' => mix(look.skin, 0xe8604c, 0.45),
            b'm' => dark(look.skin, 0.5),
            _ => look.skin,
        })
    });
    if !pose.back {
        let g = pose.gaze;
        for ex in [x + 3 + g, x + 9 + g] {
            if pose.eyes_closed {
                c.rect(ex, y + 6, 2, 1, out);
            } else {
                c.rect(ex, y + 5, 2, 2, out);
                c.dot(ex, y + 5, 0xffffff);
            }
        }
        if look.glasses {
            let f = 0x3a2c3f;
            for ex in [x + 2 + g, x + 8 + g] {
                c.rect(ex, y + 4, 4, 1, f);
                c.rect(ex, y + 7, 4, 1, f);
                c.rect(ex, y + 4, 1, 4, f);
                c.rect(ex + 3, y + 4, 1, 4, f);
            }
            c.rect(x + 6 + g, y + 5, 2, 1, f);
        }
    }
    // topo do cabelo aparece igual de frente e de costas
    c.art(x, y, false, HAIR[look.style], hair);
    let (k, kd, kl) = (look.hat_color, dark(look.hat_color, 0.3), light(look.hat_color, 0.35));
    let kout = dark(look.hat_color, 0.6);
    match look.hat {
        // gorro com pompom
        0 => {
            c.rect(x + 1, y - 1, 12, 5, kout);
            c.rect(x + 3, y - 3, 8, 3, kout);
            c.rect(x + 4, y - 2, 6, 2, k);
            c.rect(x + 2, y, 10, 2, k);
            c.rect(x + 1, y + 2, 12, 2, kl);
            for i in (x + 2..x + 12).step_by(2) {
                c.rect(i, y + 2, 1, 2, k);
            }
            c.rect(x + 5, y - 6, 4, 4, kout);
            c.rect(x + 6, y - 5, 2, 2, 0xfff1d6);
        }
        // fones
        1 | 2 => {
            c.rect(x + 2, y - 2, 10, 2, kout);
            c.rect(x + 3, y - 2, 8, 1, kl);
            for ex in [x - 1, x + 12] {
                c.rect(ex, y + 3, 3, 6, kout);
                c.rect(ex + 1, y + 4, 1, 4, k);
            }
            c.rect(x + 1, y - 1, 2, 4, kout);
            c.rect(x + 11, y - 1, 2, 4, kout);
        }
        // capuz de gatinho
        3 => {
            for (ex, i) in [(x + 1, 0), (x + 9, 1)] {
                c.rect(ex, y - 2, 4, 3, kout);
                c.rect(ex + 1 + i, y - 3, 1, 1, kout);
                c.rect(ex + 1, y - 1, 2, 2, 0xf4b6c2);
            }
            c.rect(x + 2, y, 10, 1, kout);
            c.rect(x + 1, y + 1, 12, 2, k);
        }
        // boné
        4 => {
            c.rect(x + 2, y - 2, 10, 5, kout);
            c.rect(x + 3, y - 1, 8, 3, k);
            c.rect(x + 3, y - 1, 8, 1, kl);
            if !pose.back {
                c.rect(x, y + 2, 14, 2, kout);
                c.rect(x + 1, y + 2, 12, 1, kd);
            }
        }
        // coque
        5 if look.style != 5 => c.art(x + 3, y - 3, false, &BUN, hair),
        // boina
        6 => {
            c.rect(x, y - 1, 13, 4, kout);
            c.rect(x + 2, y - 2, 9, 1, kout);
            c.rect(x + 1, y, 11, 2, k);
            c.rect(x + 2, y - 1, 8, 1, kl);
            c.rect(x + 6, y - 4, 1, 2, kout);
        }
        _ => {}
    }
}

const CAPY: [&str; 11] = [
    "..............oo..o...",
    "............oobboob...",
    "..oooooooooobbbbbbbo..",
    ".obbbbbbbbbbbbbebbbbo.",
    "obbbbbbbbbbbbbbbbbbddo",
    "obbbbbbbbbbbbbbbbbbddo",
    "obbbbbbbbbbbbbbbbbddo.",
    "obBBbbbbbbbBBbboooo...",
    ".oBBBBBBBBBBBBo.......",
    ".oBo.oBo.oBo.oBo......",
    ".oo..oo..oo..oo.......",
];

/// A capivara da casa, com a laranja na cabeça.
pub fn capybara(c: &mut Canvas, cx: i32, y: i32, flip: bool, frame: u64, walking: bool, asleep: bool) {
    let breathe = i32::from(asleep && frame / 14 % 2 == 1);
    let top = y - if asleep { 8 } else { 11 } + breathe;
    c.shadow(cx, y, 10, 2);
    let legs_up = walking && frame / 3 % 2 == 1;
    let rows = if asleep { 9 } else { 11 };
    c.art(cx - 11, top, flip, &CAPY[..rows], |ch, i, r| {
        if legs_up && r == 10 && (i / 4) % 2 == 0 {
            return None;
        }
        Some(match ch {
            b'o' => 0x2c1810,
            b'b' => 0x8a5232,
            b'B' => 0x6d3f27,
            b'd' => 0x4f2d1d,
            b'e' if asleep => 0x5a3421,
            b'e' => 0x1d120b,
            _ => return None,
        })
    });
    let hx = if flip { cx - 6 } else { cx + 3 };
    c.rect(hx, top - 3, 5, 4, 0x8a4a12);
    c.rect(hx + 1, top - 2, 3, 2, 0xf59a2c);
    c.dot(hx + 1, top - 2, 0xffd08a);
    c.dot(hx + 2, top - 4, 0x5f9a4a);
}

const CAT: [&str; 7] =
    ["o.o...........", "ooo...oooooo..", "oyoo.oooooooo.", "oooooooooooooo", ".ooooooooooooo", "..oooooooooooo", "..oo.oo..oo.oo"];

pub fn cat(c: &mut Canvas, x: i32, y: i32, frame: u64) {
    let blink = frame % 70 < 4;
    c.art(x, y - 6, false, &CAT[..6], |ch, _, _| Some(if ch == b'y' && !blink { 0xf7d154 } else { 0x2a2433 }));
    let sway = [0, 1, 2, 1][(frame / 8 % 4) as usize];
    c.rect(x + 13, y - 1, 2, 4, 0x2a2433);
    c.rect(x + 13 + sway - 1, y + 3, 2, 3, 0x2a2433);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn art_is_aligned() {
        let maps: Vec<(&[&str], usize)> = HAIR
            .iter()
            .map(|h| (*h, 14))
            .chain([(&HEAD[..], 14), (&BODY, 14), (&TRUNK, 14), (&LEGS, 14), (&LEGS_A, 14), (&LEGS_B, 14)])
            .chain([(&LEGS_SOFA[..], 14), (&BUN, 8), (&CAPY, 22), (&CAT, 14)])
            .collect();
        for (art, w) in maps {
            for l in art {
                assert_eq!(l.len(), w, "{l}");
            }
        }
    }

    #[test]
    fn names_do_not_repeat_until_exhausted() {
        let mut used: Vec<&str> = vec![];
        for i in 0..NAMES.len() {
            let n = name(seed(&format!("agente{i}")), |n| used.contains(&n));
            assert!(!used.contains(&n));
            used.push(n);
        }
    }
}
