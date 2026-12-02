# Third-party material

PostHu-SGX is BSD 3-Clause licensed (see [LICENSE](LICENSE)). It includes
the following material from other projects, under their own licences.

## Japanese phosphor chromaticities

`crates/core/src/colours.rs` uses the chromaticities of the Japanese P22
phosphors given in ARIB TR-B9 (six numbers, measured facts), as collected in
Dogway's grade shader. No code from the shader is included.

## Composite colour table

`crates/core/src/colours.rs` contains the colour table written by Kitrinx's
TG16 palette generator (<https://github.com/Kitrinx/TG16_Palette>), run
unchanged, together with a grayscale table from the same generator's colour
conversion. The generator models the console's composite encoder from the
lookup table furrtek read from the decapped chip, fitted to Artemio Urbina's
vectorscope measurements. The generator is under the MIT licence:

```
MIT License

Copyright (c) 2020 Jamie Blanks aka Kitrinx

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Libraries

PostHu-SGX is built with these libraries, fetched by Cargo at build time
and not included in this repository. All are under permissive licences
compatible with BSD 3-Clause. Anyone distributing a built binary must
include their licence notices.

| Library | Used for | Licence |
|---|---|---|
| [SDL3](https://libsdl.org) (through the `sdl3` and `sdl3-sys` crates) | Window, graphics, sound and input | Zlib (SDL3, `sdl3-sys`), MIT (`sdl3`) |
| [`chd`](https://crates.io/crates/chd) and its decompressors (`claxon`, `lzma-rust2`, `flate2`, `zlib-rs` and others) | Reading `.chd` CD images | BSD-3-Clause (`chd`), Apache-2.0, MIT, Zlib |
| [`serde`](https://serde.rs) and `bincode` | Save states | MIT / Apache-2.0 |

The full list, with versions, is in `Cargo.lock`; `cargo metadata` shows
each crate's licence. Every crate is under MIT, Apache-2.0, BSD-2-Clause,
BSD-3-Clause, Zlib, Unicode-3.0 or the Unlicense (some offer a choice).
