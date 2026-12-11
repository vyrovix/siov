# SIOV

A lightweight Rust PNG optimizer that recursively scans directories and processes images in parallel using Oxipng, replacing originals only when the optimized files are smaller.

> **Development status:** SIOV is an early-stage project. Its scan directory is currently configured directly in `src/main.rs`; it does not yet provide command-line arguments or a graphical interface.

## What it does

- Recursively searches the configured directory and its subdirectories for PNG files.
- Processes discovered files concurrently using Rayon. Reads and writes from a cache located in `~/.cache/siov/`; if a file has already been optimized with the must recent oxipng version it is skipped.
- Optimizes images with Oxipng's maximum-compression options.
- Writes an optimized image over the original only if the optimized PNG is smaller.

## Requirements

- A Rust toolchain that supports the Rust 2024 edition.
- GTK 4 development files: `gtk4` is listed as a Cargo dependency in the current project manifest, even though the current `main.rs` does not yet use it. It may be used later for adding a graphical interface; remove if it causes issues for you.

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
