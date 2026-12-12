# SIOV

**SIOV**, aka **Stupid Image Optimization** by **Vyrovix**, is a lightweight Rust PNG optimizer that recursively scans directories and processes images in parallel using Oxipng, replacing originals only when the optimized files are smaller.

> **Development status:** SIOV is an early-stage project. Its scan directory is currently configured directly in `src/main.rs`; it does not yet provide command-line arguments or a graphical interface.

## What It Does

- Recursively searches the configured directory and its subdirectories for PNG files.
- Processes discovered files concurrently using Rayon. Reads and writes from a cache located in `~/.cache/siov/`; if a file has already been optimized with the must recent oxipng version it is skipped.
- Optimizes images with Oxipng's maximum-compression options.
- Writes an optimized image over the original only if the optimized PNG is smaller.

## What Should You Use This Image Optimizer?

**Upsides**
- It updates the file(s) you picked without overwriting important data (Last Access Time, Last Modification Time, Creation Time). The modification & creation time is kept, so optimizing a folder/image does not reshuffle a photo library sorted by date. Nothing extra is added; no copy next to it, no "-optimized" or similar suffix.
- Images stay local on your machine. They aren't sent anywhere.
- You can optimize specific PNGs, a folder of them, or every PNG on your device each PNG compression job receives its own thread.
- SIOV tells you exactly how many bytes were saved per PNG and overall, along with percentages.

**Downsides**
- The only image format currently supported is PNG.
- It takes a **long** time to optimize PNGs, especially large-complicated PNGs.
- This project is still in its early stages; things may change and bugs will happen.

## Requirements

- A Rust toolchain version 1.85 or newer for Rust 2024 edition support.
- GTK 4 development files: `gtk4` is listed as a Cargo dependency in the project manifest, even though it's currently not used. It may be used later for adding a graphical interface; remove if it causes issues for you.
- `Libadwaita 1.5 or newer is required.
- `pkg-config` (or other compatible implementation such as `pkgconf`) so Cargo's native-library build scripts can locate GTK and libadwaita.

## Build and run

Debug build:
```sh
cargo build --profile debug
cargo run --profile debug
```

General release build:
```sh
cargo build --release
cargo run --release
```

Device-specific optimized build:
```sh
cargo build --profile fullnative
cargo run --profile fullnative
```

## Configure the scan directory

Edit the `paths` vector near the beginning of `src/main.rs` and replace its current hardcoded directory with the directory or directories you want SIOV to scan. The program currently has no command-line option or configuration file for this setting.

## Important notes

- **Back up important images before running SIOV.** When an optimized result is smaller, the program overwrites the original file in place.
- There is currently **no dry-run mode or backup creation**. There is also no configurable compression level, or command-line interface.
- Files that cannot be read or optimized are reported and skipped; directory traversal errors are skipped.

## License

This project is licensed under the GNU General Public License v3.0 only. See [LICENSE](LICENSE) for the full license text.
