//! The Ayu logo (assets/logo/ayu.svg) as text art for the terminal.

use std::io::IsTerminal;

/// The fish, then the word "ayu". Colors come from [`paint`].
const ART: [&str; 10] = [
    r"           _/\_",
    r"     _.--'''    ''''--..__         /|",
    r"  .-'  o  .              ''-.._  ,' /",
    r" <        :  (@)               >=  <",
    r"  '-._    '               _..-'  `. \",
    r"      ''--..________..--''         \|",
    r"            ,-.  .   .  .   .",
    r"            ,-|  |   |  |   |",
    r"            `-^  `---|  `---^",
    r"                 `---'",
];

/// The fish's rows, and the first column of its tail.
const FISH_ROWS: usize = 6;
const TAIL_COL: usize = 33;

#[derive(Clone, Copy, PartialEq)]
enum Paint {
    /// Olive back.
    Back,
    /// Silver-blue body.
    Body,
    /// Gold fins and tail.
    Fin,
    /// The yellow spot behind the gill.
    Spot,
    /// The eye.
    Eye,
    /// The word "ayu".
    Word,
}

impl Paint {
    /// 24-bit color and its nearest 256-color index (the palette of assets/logo/README.md).
    fn rgb(self) -> ((u8, u8, u8), u8) {
        match self {
            Paint::Back => ((0x7A, 0x8A, 0x2E), 100),
            Paint::Body | Paint::Word => ((0xA3, 0xBF, 0xD1), 110),
            Paint::Fin => ((0xC9, 0xA2, 0x27), 178),
            Paint::Spot => ((0xF5, 0xC8, 0x42), 221),
            Paint::Eye => ((0xE8, 0xF0, 0xF4), 255),
        }
    }

    fn escape(self, truecolor: bool) -> String {
        let ((r, g, b), index) = self.rgb();
        let bold = if matches!(self, Paint::Eye | Paint::Word) {
            "1;"
        } else {
            ""
        };
        if truecolor {
            format!("\x1b[0;{bold}38;2;{r};{g};{b}m")
        } else {
            format!("\x1b[0;{bold}38;5;{index}m")
        }
    }
}

/// The color of the character at `row`, `col`.
fn paint(row: usize, col: usize, c: char) -> Paint {
    if row >= FISH_ROWS {
        Paint::Word
    } else if row == 0 || col >= TAIL_COL {
        Paint::Fin
    } else if row == 2 && c == 'o' {
        Paint::Eye
    } else if row == 3 && (13..=15).contains(&col) {
        Paint::Spot
    } else if row <= 2 {
        Paint::Back
    } else {
        Paint::Body
    }
}

/// How to print the logo.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Color {
    None,
    Ansi256,
    Rgb,
}

impl Color {
    /// Colors for a stream: only on a terminal, and never with `NO_COLOR` set
    /// (https://no-color.org) or `TERM=dumb`.
    pub fn detect(is_terminal: bool) -> Color {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        let dumb = std::env::var("TERM").is_ok_and(|t| t == "dumb");
        if !is_terminal || no_color || dumb {
            Color::None
        } else if std::env::var("COLORTERM").is_ok_and(|t| t == "truecolor" || t == "24bit") {
            Color::Rgb
        } else {
            Color::Ansi256
        }
    }

    pub fn stdout() -> Color {
        Color::detect(std::io::stdout().is_terminal())
    }

    pub fn stderr() -> Color {
        Color::detect(std::io::stderr().is_terminal())
    }
}

/// The logo, one line per row, ending with a newline.
pub fn render(color: Color) -> String {
    let mut out = String::new();
    for (row, line) in ART.iter().enumerate() {
        let mut current = None;
        for (col, c) in line.chars().enumerate() {
            if color != Color::None && c != ' ' {
                let p = paint(row, col, c);
                if current != Some(p) {
                    out.push_str(&p.escape(color == Color::Rgb));
                    current = Some(p);
                }
            }
            out.push(c);
        }
        if current.is_some() {
            out.push_str("\x1b[0m");
        }
        out.push('\n');
    }
    out
}

/// What `ayu version` prints.
pub fn version(color: Color) -> String {
    format!("{}\nayu {}\n", render(color), env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_version_has_no_escapes() {
        let out = version(Color::None);
        assert!(out.contains(&format!("ayu {}", env!("CARGO_PKG_VERSION"))));
        assert!(!out.contains('\x1b'));
        assert_eq!(render(Color::None), ART.join("\n") + "\n");
    }

    #[test]
    fn fits_a_terminal() {
        assert!(ART.len() <= 10);
        assert!(ART.iter().all(|l| l.chars().count() <= 50));
    }

    #[test]
    fn colors_only_wrap_the_art() {
        for color in [Color::Ansi256, Color::Rgb] {
            let out = render(color);
            assert!(out.contains('\x1b'));
            let mut plain = String::new();
            let mut chars = out.chars();
            while let Some(c) = chars.next() {
                if c == '\x1b' {
                    chars.by_ref().find(|&c| c == 'm');
                } else {
                    plain.push(c);
                }
            }
            assert_eq!(plain, render(Color::None));
        }
    }
}
