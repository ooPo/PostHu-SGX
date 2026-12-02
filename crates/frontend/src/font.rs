//! A small pixel font (drawn for this project) and a surface to draw the
//! menu and messages on.
//!
//! Glyphs are 5 × 8: capitals and digits use rows 0-6, descenders row 7.
//! Each line of `GLYPHS` is the character, then its rows (`#` = ink);
//! missing rows are blank.

const GLYPHS: &str = r#"
! ..#.. ..#.. ..#.. ..#.. ..#.. ..... ..#..
" .#.#. .#.#.
# ..... .#.#. ##### .#.#. ##### .#.#.
$ ..#.. .#### #.#.. .###. ..#.# ####. ..#..
% ##... ##..# ...#. ..#.. .#... #..## ...##
& .##.. #..#. #.#.. .#... #.#.# #..#. .##.#
' ..#.. ..#..
( ...#. ..#.. .#... .#... .#... ..#.. ...#.
) .#... ..#.. ...#. ...#. ...#. ..#.. .#...
* ..... ..#.. #.#.# .###. #.#.# ..#..
+ ..... ..#.. ..#.. ##### ..#.. ..#..
, ..... ..... ..... ..... ..... ..#.. ..#.. .#...
- ..... ..... ..... #####
. ..... ..... ..... ..... ..... ..... ..#..
/ ....# ...#. ...#. ..#.. .#... .#... #....
0 .###. #...# #..## #.#.# ##..# #...# .###.
1 ..#.. .##.. ..#.. ..#.. ..#.. ..#.. .###.
2 .###. #...# ....# ...#. ..#.. .#... #####
3 .###. #...# ....# ..##. ....# #...# .###.
4 ...#. ..##. .#.#. #..#. ##### ...#. ...#.
5 ##### #.... ####. ....# ....# #...# .###.
6 ..##. .#... #.... ####. #...# #...# .###.
7 ##### ....# ...#. ..#.. .#... .#... .#...
8 .###. #...# #...# .###. #...# #...# .###.
9 .###. #...# #...# .#### ....# ...#. .##..
: ..... ..... ..#.. ..... ..... ..#..
; ..... ..... ..#.. ..... ..... ..#.. ..#.. .#...
< ...#. ..#.. .#... #.... .#... ..#.. ...#.
= ..... ..... ##### ..... #####
> .#... ..#.. ...#. ....# ...#. ..#.. .#...
? .###. #...# ....# ...#. ..#.. ..... ..#..
@ .###. #...# #.### #.#.# #.### #.... .####
A .###. #...# #...# ##### #...# #...# #...#
B ####. #...# #...# ####. #...# #...# ####.
C .###. #...# #.... #.... #.... #...# .###.
D ###.. #..#. #...# #...# #...# #..#. ###..
E ##### #.... #.... ####. #.... #.... #####
F ##### #.... #.... ####. #.... #.... #....
G .###. #...# #.... #.### #...# #...# .####
H #...# #...# #...# ##### #...# #...# #...#
I .###. ..#.. ..#.. ..#.. ..#.. ..#.. .###.
J ..### ...#. ...#. ...#. ...#. #..#. .##..
K #...# #..#. #.#.. ##... #.#.. #..#. #...#
L #.... #.... #.... #.... #.... #.... #####
M #...# ##.## #.#.# #.#.# #...# #...# #...#
N #...# #...# ##..# #.#.# #..## #...# #...#
O .###. #...# #...# #...# #...# #...# .###.
P ####. #...# #...# ####. #.... #.... #....
Q .###. #...# #...# #...# #.#.# #..#. .##.#
R ####. #...# #...# ####. #.#.. #..#. #...#
S .#### #.... #.... .###. ....# ....# ####.
T ##### ..#.. ..#.. ..#.. ..#.. ..#.. ..#..
U #...# #...# #...# #...# #...# #...# .###.
V #...# #...# #...# #...# #...# .#.#. ..#..
W #...# #...# #...# #.#.# #.#.# #.#.# .#.#.
X #...# #...# .#.#. ..#.. .#.#. #...# #...#
Y #...# #...# .#.#. ..#.. ..#.. ..#.. ..#..
Z ##### ....# ...#. ..#.. .#... #.... #####
[ .###. .#... .#... .#... .#... .#... .###.
\ #.... .#... .#... ..#.. ...#. ...#. ....#
] .###. ...#. ...#. ...#. ...#. ...#. .###.
^ ..#.. .#.#. #...#
_ ..... ..... ..... ..... ..... ..... #####
` .#... ..#..
a ..... ..... .###. ....# .#### #...# .####
b #.... #.... ####. #...# #...# #...# ####.
c ..... ..... .###. #.... #.... #...# .###.
d ....# ....# .#### #...# #...# #...# .####
e ..... ..... .###. #...# ##### #.... .###.
f ..##. .#..# .#... ###.. .#... .#... .#...
g ..... ..... .#### #...# #...# .#### ....# .###.
h #.... #.... ####. #...# #...# #...# #...#
i ..#.. ..... .##.. ..#.. ..#.. ..#.. .###.
j ...#. ..... ..##. ...#. ...#. ...#. #..#. .##..
k #.... #.... #..#. #.#.. ##... #.#.. #..#.
l .##.. ..#.. ..#.. ..#.. ..#.. ..#.. .###.
m ..... ..... ##.#. #.#.# #.#.# #.#.# #...#
n ..... ..... ####. #...# #...# #...# #...#
o ..... ..... .###. #...# #...# #...# .###.
p ..... ..... ####. #...# #...# ####. #.... #....
q ..... ..... .#### #...# #...# .#### ....# ....#
r ..... ..... #.##. ##..# #.... #.... #....
s ..... ..... .#### #.... .###. ....# ####.
t .#... .#... ###.. .#... .#... .#..# ..##.
u ..... ..... #...# #...# #...# #..## .##.#
v ..... ..... #...# #...# #...# .#.#. ..#..
w ..... ..... #...# #...# #.#.# #.#.# .#.#.
x ..... ..... #...# .#.#. ..#.. .#.#. #...#
y ..... ..... #...# #...# #...# .#### ....# .###.
z ..... ..... ##### ...#. ..#.. .#... #####
{ ...#. ..#.. ..#.. .#... ..#.. ..#.. ...#.
| ..#.. ..#.. ..#.. ..#.. ..#.. ..#.. ..#..
} .#... ..#.. ..#.. ...#. ..#.. ..#.. .#...
~ ..... ..... .#... #.#.# ...#.
"#;

/// Glyph width and height in pixels; characters advance by `ADVANCE`.
pub const GLYPH_H: i32 = 8;
pub const ADVANCE: i32 = 6;

/// Rows of each printable ASCII character (bit 4 = leftmost pixel).
pub struct Font {
    glyphs: [[u8; 8]; 95],
}

impl Font {
    pub fn new() -> Self {
        let mut glyphs = [[0u8; 8]; 95];
        for line in GLYPHS.lines().filter(|l| !l.is_empty()) {
            let c = line.chars().next().expect("non-empty") as usize;
            let glyph = &mut glyphs[c - 32];
            for (row, bits) in line[1..].split_whitespace().enumerate() {
                glyph[row] = bits
                    .bytes()
                    .fold(0, |acc, b| (acc << 1) | u8::from(b == b'#'));
            }
        }
        Self { glyphs }
    }

    /// Rows for `c`; characters outside printable ASCII show as `?`.
    fn glyph(&self, c: char) -> &[u8; 8] {
        let i = match c {
            ' '..='~' => c as usize - 32,
            _ => '?' as usize - 32,
        };
        &self.glyphs[i]
    }
}

/// Width in pixels of `text`.
pub fn text_width(text: &str) -> i32 {
    text.chars().count() as i32 * ADVANCE - 1
}

/// An ARGB pixel buffer.
pub struct Surface {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
}

impl Surface {
    pub fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        }
    }

    /// Resizes and clears to transparent.
    pub fn reset(&mut self, width: i32, height: i32) {
        self.width = width;
        self.height = height;
        self.pixels.clear();
        self.pixels.resize((width * height).max(0) as usize, 0);
    }

    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, argb: u32) {
        for yy in y.max(0)..(y + h).min(self.height) {
            let row = (yy * self.width) as usize;
            for xx in x.max(0)..(x + w).min(self.width) {
                self.pixels[row + xx as usize] = argb;
            }
        }
    }

    /// Draws `text` with its top-left corner at (x, y).
    pub fn text(&mut self, font: &Font, x: i32, y: i32, text: &str, argb: u32) {
        for (n, c) in text.chars().enumerate() {
            let gx = x + n as i32 * ADVANCE;
            for (row, bits) in font.glyph(c).iter().enumerate() {
                for col in 0..5 {
                    if bits & (0x10 >> col) != 0 {
                        self.fill(gx + col, y + row as i32, 1, 1, argb);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_printable_character_has_a_glyph() {
        let font = Font::new();
        for line in GLYPHS.lines().filter(|l| !l.is_empty()) {
            let rows: Vec<_> = line[1..].split_whitespace().collect();
            assert!(rows.len() <= 8, "{line}");
            assert!(rows.iter().all(|r| r.len() == 5), "{line}");
        }
        for c in '!'..='~' {
            assert!(font.glyph(c).iter().any(|&r| r != 0), "{c:?} has no glyph");
        }
        assert!(font.glyph(' ').iter().all(|&r| r == 0));
    }

    #[test]
    fn draws_text_clipped() {
        let font = Font::new();
        let mut s = Surface::new();
        s.reset(8, 8);
        s.text(&font, 4, 0, "I", 0xFFFF_FFFF);
        // "I" row 0 is .###. → pixels 5, 6, 7 (8 is off the edge).
        assert_eq!(&s.pixels[4..8], &[0, 0xFFFF_FFFF, 0xFFFF_FFFF, 0xFFFF_FFFF]);
        assert_eq!(text_width("ab"), 11);
    }
}
