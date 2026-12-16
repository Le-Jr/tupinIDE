//! Paletas. Cada tema define poucas cores; a interface deriva o resto.

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub id: &'static str,
    pub name: &'static str,
    pub dark: bool,
    pub bg: u32,
    /// Barras e painéis laterais.
    pub panel: u32,
    /// Item ativo / realce.
    pub raised: u32,
    pub border: u32,
    pub fg: u32,
    pub muted: u32,
    pub comment: u32,
    pub selection: u32,
    pub accent: u32,
    pub red: u32,
    pub orange: u32,
    pub yellow: u32,
    pub green: u32,
    pub cyan: u32,
    pub blue: u32,
    pub magenta: u32,
}

macro_rules! themes {
    ($($id:literal $name:literal $dark:literal
       $bg:literal $panel:literal $raised:literal $border:literal $fg:literal $muted:literal $comment:literal $selection:literal
       $accent:literal $red:literal $orange:literal $yellow:literal $green:literal $cyan:literal $blue:literal $magenta:literal;)*) => {
        pub const THEMES: &[Palette] = &[$(Palette {
            id: $id, name: $name, dark: $dark, bg: $bg, panel: $panel, raised: $raised, border: $border,
            fg: $fg, muted: $muted, comment: $comment, selection: $selection, accent: $accent, red: $red,
            orange: $orange, yellow: $yellow, green: $green, cyan: $cyan, blue: $blue, magenta: $magenta,
        }),*];
    };
}

themes! {
    "tupi-noite" "Tupi Noite" true
        0x10161a 0x0c1114 0x1b242a 0x222d34 0xd5dde0 0x8a9aa2 0x62747d 0x27404a
        0x3ecf9b 0xf2777a 0xf0a065 0xe8c468 0x7fd08a 0x5fc9d0 0x6fb0f0 0xc79bf0;
    "tokyo-night" "Tokyo Night" true
        0x1a1b26 0x16161e 0x292e42 0x292e42 0xc0caf5 0x8089b3 0x636da6 0x2e3c64
        0x7aa2f7 0xf7768e 0xff9e64 0xe0af68 0x9ece6a 0x7dcfff 0x7aa2f7 0xbb9af7;
    "catppuccin-mocha" "Catppuccin Mocha" true
        0x1e1e2e 0x181825 0x313244 0x313244 0xcdd6f4 0x9399b2 0x7f849c 0x45475a
        0xcba6f7 0xf38ba8 0xfab387 0xf9e2af 0xa6e3a1 0x94e2d5 0x89b4fa 0xcba6f7;
    "catppuccin-latte" "Catppuccin Latte" false
        0xeff1f5 0xe6e9ef 0xd5d9e2 0xccd0da 0x4c4f69 0x62657c 0x73768a 0xc3c8d8
        0x8839ef 0xd20f39 0xc94c06 0xa86a12 0x32801f 0x12747a 0x1e66f5 0x8839ef;
    "gruvbox" "Gruvbox" true
        0x282828 0x1d2021 0x3c3836 0x3c3836 0xebdbb2 0xa89984 0x928374 0x504945
        0xfabd2f 0xfb4934 0xfe8019 0xfabd2f 0xb8bb26 0x8ec07c 0x83a598 0xd3869b;
    "kanagawa" "Kanagawa" true
        0x1f1f28 0x16161d 0x2a2a37 0x2a2a37 0xdcd7ba 0x938f84 0x7f7c75 0x2d4f67
        0x7e9cd8 0xe46876 0xffa066 0xe6c384 0x98bb6c 0x7fb4ca 0x7e9cd8 0x957fb8;
    "rose-pine" "Rosé Pine" true
        0x191724 0x13111c 0x26233a 0x26233a 0xe0def4 0x908caa 0x7a7692 0x403d52
        0xebbcba 0xeb6f92 0xea9a97 0xf6c177 0x8fc7a3 0x9ccfd8 0x6fa8c4 0xc4a7e7;
    "nord" "Nord" true
        0x2e3440 0x292e39 0x3b4252 0x3b4252 0xd8dee9 0xa0a9ba 0x7f8ca3 0x434c5e
        0x88c0d0 0xd0727c 0xd08770 0xebcb8b 0xa3be8c 0x8fbcbb 0x81a1c1 0xb48ead;
    "everforest" "Everforest" true
        0x2d353b 0x272e33 0x3d484d 0x3d484d 0xd3c6aa 0x9da9a0 0x859289 0x475258
        0xa7c080 0xe67e80 0xe69875 0xdbbc7f 0xa7c080 0x83c092 0x7fbbb3 0xd699b6;
}

pub fn get(id: &str) -> &'static Palette {
    THEMES.iter().find(|t| t.id == id).unwrap_or(&THEMES[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: u32) -> f64 {
        let f = |s: u32| {
            let v = ((c >> s) & 255) as f64 / 255.;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(16) + 0.7152 * f(8) + 0.0722 * f(0)
    }
    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_theme_is_readable() {
        let mut bad = vec![];
        for t in THEMES {
            for bg in [t.bg, t.panel] {
                let mut check = |what: &str, c: u32, min: f64| {
                    let r = contrast(c, bg);
                    if r < min {
                        bad.push(format!("{} {what} {c:06x}: {r:.2} < {min}", t.id));
                    }
                };
                check("fg", t.fg, 6.);
                check("muted", t.muted, 4.);
                check("comment", t.comment, 3.);
                for c in [t.accent, t.red, t.orange, t.yellow, t.green, t.cyan, t.blue, t.magenta] {
                    check("cor", c, 3.);
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }
}
