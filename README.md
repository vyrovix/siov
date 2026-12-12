# SIOV

**Stupid Image Optimization by Vyrovix** is a lightweight PNG optimizer written entirely in Rust. It uses [Oxipng](https://github.com/oxipng/oxipng) to optimize PNG images and [Rayon](https://github.com/rayon-rs/rayon) to process multiple files concurrently. SIOV includes both a GTK 4 / libadwaita graphical interface and a command-line interface.

SIOV scans selected PNG files and folders, reports per-image and total storage savings, and replaces an original image only when the optimized result is smaller.

> **Development status:** SIOV is an early-stage project. Behavior, interfaces, and internal details may change between releases. Back up important files before running a normal (non-preview) optimization.

## Features / What It Does

- **PNG optimization:** Uses Oxipng's maximum-compression options on every PNG.
- **Parallel processing:** Processes independent image files concurrently with Rayon.
- **Graphical interface:** A GNOME-style GTK 4 and libadwaita interface for adding PNG files and folders, viewing results, and starting optimization.
- **Command-line interface:** Process one or more files and directories directly from a terminal.
- **Preview / dry-run:** Calculate potential savings without writing optimized image data or updating the compression cache.
- **Include and exclude filters:** Select files with include patterns and skip specific files or directories with exclusion patterns. Patterns support `*`, `?`, and recursive `**/` segments.
- **Hidden-directory control:** Hidden directories are skipped by default; use `--include-hidden` to scan them.
- **Compression cache:** Uses file-content hashes and the Oxipng version to skip unchanged content that has already been processed with that optimizer version.
- **Storage statistics:** Reports original size, resulting size, bytes saved, and percentage reduction.
- **Local processing:** Images are processed on your machine; SIOV does not upload image contents.
- **Timestamp handling:** SIOV writes optimized bytes through the existing file instead of replacing the file, and restores its original last-modified timestamp. Keeping the same file/inode also retains its creation (birth) time on filesystems that expose one. Access time is not explicitly restored and may be affected by filesystem mount settings.

## Why Should You Use This Image Optimizer?

**Upsides**
- It updates the file(s) you picked without overwriting important data (Last Access Time, Last Modification Time, Creation Time). The modification & creation time is kept, so optimizing a folder/image does not reshuffle a photo library sorted by date. Nothing extra is added; no copy next to it, no "-optimized" or similar suffix.
- Images stay local on your machine. They aren't sent anywhere.
- You can optimize specific PNGs, a folder of them, or every PNG on your device each PNG compression job receives its own thread.
- SIOV tells you exactly how many bytes were saved per PNG and overall, along with percentages.
- SIOV has both a command-line tool and a graphical interface.

**Downsides**
- The only image format currently supported is PNG.
- It takes a long time to optimize PNGs, especially large-complicated PNGs.
- This project is still in its early stages; things may change and bugs will happen.


## Graphical Interface

Launch SIOV without path arguments to open the GUI:

```sh
siov
```

From the main window you can add individual PNG images or folders, review the image list and compression results, and choose **Optimize** or **Preview**. The Preferences screen provides:

- **Appearance:** Follow the system color scheme, or force Light or Dark mode. The appearance choice is saved between launches.
- **Scanning:** Add include patterns, manage excluded PNG files and folders, and choose whether hidden folders are scanned.
- **Processing:** Enable **Preview only** to calculate savings without modifying files.

Include and exclude rules configured in Preferences apply to the current application session. The color-scheme choice is persisted in the user's SIOV configuration directory.

## Command-line Usage

When one or more paths are supplied, SIOV runs in the terminal by default. Paths can be individual PNG files or directories. Directories are scanned recursively.

```sh
# Open the graphical interface
siov

# Optimize one folder
siov ~/Pictures

# Optimize multiple paths
siov ~/Pictures ~/Downloads/wallpapers ~/Pictures/favorite.png

# Preview the potential savings without changing files
siov ~/Pictures --dry-run

# Only consider PNGs matching an include pattern
siov ~/Pictures --include 'Wallpapers/**'

# Exclude a folder and all nested thumbnail folders
siov ~/Pictures --exclude 'Backups/' --exclude '**/thumbnails/**'

# Include hidden directories in scans
siov ~/Pictures --include-hidden

# Open the GUI with paths preloaded
siov --gui ~/Pictures

# Show help or version information
siov --help
siov --version
```

### Options

| Option | Description |
| --- | --- |
| `PATH ...` | One or more PNG files or directories to scan. Directories are scanned recursively. |
| `--dry-run` | Calculate compression results without modifying original files or updating the compression cache. |
| `-i`, `--include GLOB` | Only include paths matching the given pattern. Repeatable. If no include patterns are active, all discovered PNG files are eligible. |
| `-e`, `--exclude GLOB` | Exclude matching files or directories. Repeatable. Exclusions take precedence over include patterns. |
| `--include-hidden` | Include hidden directories (names beginning with `.`) during scans. |
| `--gui` | Open the graphical interface, optionally preloading supplied paths. |
| `-h`, `--help` | Print usage information. |
| `-V`, `--version` | Print the application version. |

SIOV's glob matcher supports `*` (any number of characters), `?` (one character), and `**/` (zero or more directory levels). Quote patterns in the shell so the shell does not expand them before SIOV receives them. Symbolic links and special files encountered during directory scans are not followed.

## Requirements

SIOV uses Rust 2024 and native GNOME libraries through their Rust bindings. These are available on almost every linux distribution, ussualy coming pre-installed or with minimum setup.

- **Rust toolchain:** Rust 1.85 or newer for Rust 2024 edition support. The effective minimum may be higher if a locked dependency requires a newer compiler.
- **GTK 4 development files:** GTK 4 headers and libraries are required to build and run the graphical interface.
- **libadwaita development files:** libadwaita 1.5 or newer is required. SIOV enables the `v1_5` API feature in its Rust bindings.
- **pkg-config:** `pkg-config` (or a compatible implementation such as `pkgconf`) must be available so Cargo's native-library build scripts can locate GTK and libadwaita.

The Cargo dependencies include `gtk4`, `libadwaita` (imported in Rust as `adw`), `oxipng`, `rayon`, and `chrono`. GTK and libadwaita are native system libraries; adding the Rust crates to `Cargo.toml` does not bundle those libraries for you.

## Build and run

Run these commands from the repository root.

**Debug profile**

```sh
cargo build --profile debug
cargo run --profile debug
```

**General release profile**

```sh
cargo build --release
cargo run --release
```

**Fullnative profile (device-specific optimized build)**

The custom `fullnative` profile inherits from `release` and enables link-time optimization, a single code-generation unit, abort-on-panic, and symbol stripping:

```sh
cargo build --profile fullnative
cargo run --profile fullnative
```

To pass arguments to SIOV through Cargo, place them after `--`:

```sh
cargo run --release -- ~/Pictures --dry-run
cargo run --release -- --help
```

## Compression behavior and important notes

- **Only PNG is supported.** JPEG, WebP, AVIF, GIF, and other formats are currently not supported.
- **Maximum compression is used.** SIOV currently does not yet expose a compression-level or speed preset. Maximum compression can take a while, particularly for large or complex PNG images.
- **Original files are modified in place.** During normal optimization, when Oxipng produces a smaller result, SIOV writes the optimized bytes into the original file. It does not create a separate `-optimized` copy.
- **There is no automatic backup or restore feature.** Back up important images before normal optimization. Use `--dry-run` or the GUI's **Preview only** option to inspect potential savings first.
- **Timestamps:** The original last-modified timestamp is restored after a successful write. The file is written in place, so its inode is not replaced; this preserves creation/birth time where the filesystem supports it. SIOV does not explicitly restore last-access time.
- **Cache location:** SIOV stores its compression cache at `$XDG_CACHE_HOME/siov/compression-cache-v1`, or `~/.cache/siov/compression-cache-v1` when `XDG_CACHE_HOME` is not set. The cache associates content hashes with the Oxipng version.
- **Error handling:** Unreadable files, optimization failures, and inaccessible directories are reported and skipped where possible; one failed image does not normally stop the whole batch.

## License

SIOV is licensed under the **GNU General Public License v3.0 only**. See [LICENSE](LICENSE) for the complete license text.

## Contributing and reporting issues

Bug reports and feature requests are welcome through the [GitHub issue tracker](https://github.com/vyrovix/siov/issues). Please include your SIOV version, operating system, relevant command or steps to reproduce, and any error output. Avoid attaching private images unless they are necessary to demonstrate the issue.
