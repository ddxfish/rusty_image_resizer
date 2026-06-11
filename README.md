# Rusty Image Resizer

Fast, simple, cross-platform batch image resizer. One window, one job: point it
at a folder of images, set your limits, hit Start.

Built in Rust with [egui](https://github.com/emilk/egui) — single binary, no
runtime dependencies, no ImageMagick.

## Features

- **Batch resize** an entire folder, optionally recursive
- **Max width / height limits** — images fit within the box, aspect preserved, **never upscaled**
- **Output formats:** keep original, JPEG (with quality), PNG, WebP (with quality)
- **Renaming:** keep original names, or rename by word with numbering (`sailing_001.jpg`)
- **Folder structure:** mirror the source tree or collapse everything into one folder (name collisions handled automatically)
- **Metadata stripped** — EXIF removed, but orientation is baked into the pixels first (no sideways photos) and ICC color profiles are preserved
- **Parallel + SIMD** — uses every core via rayon and SIMD-accelerated Lanczos3 resizing via fast_image_resize
- **Live terminal feed** — watch every file as it's processed, with dimensions and size savings, plus a summary at the end
- One corrupt file won't kill the batch — it's logged and the run continues

## Formats

Reads: JPEG, PNG, WebP, BMP, TIFF. Writes: JPEG, PNG, WebP (lossy), BMP, TIFF.

## Building

```sh
cargo build --release
```

The binary lands in `target/release/`. Builds on Linux, Windows, and macOS.

Cross-compiling the Windows .exe from Linux (needs mingw-w64 and the target):

```sh
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

## Tests

```sh
cargo test
```

## License

MIT — see [LICENSE](LICENSE).
