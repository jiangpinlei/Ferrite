# Third-Party Notices

Ferrite itself is licensed under the [MIT License](LICENSE). This file lists the
licenses of third-party open-source components used by Ferrite and reproduces
notices that must accompany binary distributions.

Ferrite 本身以 [MIT 许可证](LICENSE) 发布。本文件列出 Ferrite 使用的第三方开源组件许可证，
并转载二进制分发时需要随附的版权声明。

## Vendored code

- `vendor/webbrowser` is an independent, std-only implementation of the single
  `open()` API used by `egui-winit`. It is part of this repository and is licensed
  under the [MIT License](LICENSE). It is wired in via `[patch.crates-io]` to avoid
  the `raw-dylib` linker requirement of upstream `webbrowser 1.2` on minimal
  `windows-gnu` toolchains.

## Rust crate dependencies

Ferrite uses the following direct Rust dependencies (see `Cargo.lock` for exact
resolved versions and their transitive dependencies). All of them are permissive
licenses compatible with MIT:

| Crate | Purpose | License |
|-------|---------|---------|
| `eframe` / `egui` / `egui-winit` / `egui_glow` | Immediate-mode GUI and OpenGL rendering | MIT OR Apache-2.0 |
| `rfd` | Native file/folder dialogs | MIT |
| `memmap2` | Memory-mapped file I/O | MIT OR Apache-2.0 |
| `memchr` | SIMD byte substring / line-break scanning | Unlicense OR MIT |
| `regex` | Regular expression search | MIT OR Apache-2.0 |
| `encoding_rs` | Legacy character encoding decoding/encoding | (Apache-2.0 OR MIT) AND BSD-3-Clause |
| `chardetng` | Charset detection | Apache-2.0 OR MIT |
| `unicode-segmentation` | Unicode grapheme/word segmentation | MIT OR Apache-2.0 |
| `unicode-width` | Terminal/display column width of characters | MIT OR Apache-2.0 |
| `simdutf8` | Fast UTF-8 validation | MIT OR Apache-2.0 |
| `serde` / `serde_json` | Serialization for config and JSON language packs | MIT OR Apache-2.0 |
| `log` | Logging facade | MIT OR Apache-2.0 |
| `thiserror` | Derive macro for error types | MIT OR Apache-2.0 |

Full license texts for these crates are available in their respective source
repositories and Cargo registry packages.

## BSD-3-Clause notice for `encoding_rs` (WHATWG Encoding Standard tables)

`encoding_rs` is licensed under `(Apache-2.0 OR MIT) AND BSD-3-Clause`. The
BSD-3-Clause portion covers data derived from the WHATWG Encoding Standard and
must be reproduced in documentation or other materials accompanying binary
distributions:

> Copyright © WHATWG (Apple, Google, Mozilla, Microsoft).
>
> Redistribution and use in source and binary forms, with or without
> modification, are permitted provided that the following conditions are met:
>
> 1. Redistributions of source code must retain the above copyright notice, this
>    list of conditions and the following disclaimer.
>
> 2. Redistributions in binary form must reproduce the above copyright notice,
>    this list of conditions and the following disclaimer in the documentation
>    and/or other materials provided with the distribution.
>
> 3. Neither the name of the copyright holder nor the names of its
>    contributors may be used to endorse or promote products derived from
>    this software without specific prior written permission.
>
> THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
> AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
> IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
> DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
> FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
> DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
> SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
> CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
> OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
> OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

## Fonts and icons

- UI fonts are loaded from the operating system at runtime (and `eframe`'s bundled
  `default_fonts`); no proprietary font files are redistributed in this repository.
- The application icon (`assets/icon.ico`, `assets/icon.png`, `docs/images/icon.png`)
  and `scripts/generate_icon.py` are original to Ferrite and released under MIT.
