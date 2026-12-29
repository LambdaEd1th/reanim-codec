# reanim-codec

Read and write PopCap REANIM binary files, rootless `.reanim` XML sources and
Adobe XFL directories from Rust.

The binary reader detects PC, 32-bit and 64-bit mobile layouts, and the
big-endian layout shared by PS3 and Xbox 360. All layouts support raw and
PopCap zlib-wrapped payloads. Keep the detected format when editing to retain
the wrapper and opaque console record fields.

```rust
use reanim_codec::{decode_with_format, encode_with_format};

let (mut animation, format) = decode_with_format(&bytes)?;
animation.fps = 24.0;
let rebuilt = encode_with_format(&animation, &format)?;
```

Use `encode(&animation, ReanimVersion::Console)` for a new uncompressed console
file. For compressed output use `ReanimFormat::new(ReanimVersion::Console)
.with_compression(true)` with `encode_with_format`.

Use `decode_xml` and `encode_xml` for PopCap source text, including sparse
frames and localized captions. The binary layout stores one image, font and
text per frame. XML-only fields such as `doScale` are omitted in binary.
Use `decode_xfl` and `encode_xfl` for XFL directories.

Licensed under `AGPL-3.0-or-later`.
