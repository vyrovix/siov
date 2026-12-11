use chrono::Local;
use colored::Colorize;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::Hasher;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const CACHE_FILE_NAME: &str = "compression-cache-v1";

fn oxipng_version() -> &'static str {
    let lockfile = include_str!("../Cargo.lock");
    lockfile
        .split_once("[[package]]\nname = \"oxipng\"\nversion = \"")
        .and_then(|(_, remainder)| remainder.split_once('"').map(|(version, _)| version))
        .expect("oxipng must be present in Cargo.lock")
}

fn main() {
    let oxipng_options = oxipng::Options::max_compression();

    let paths: Vec<PathBuf> = vec![
        "/home/YOUR_USER_HERE",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect();

    println!("finding images...");
    let pngs = collect_pngs(paths);

    println!("processing images...");
    process_files(pngs, &oxipng_options);
}

fn process_files(paths: Vec<PathBuf>, options: &oxipng::Options) {
    let total = paths.len();
    let version = oxipng_version();
    let starting = AtomicUsize::new(0);
    println!("Total: {total}");

    let cache_path = cache_path();
    let cached = cache_path
        .as_deref()
        .map(load_cache)
        .unwrap_or_default();
    let current_version_hashes: HashSet<String> = cached
        .iter()
        .filter(|(_, cached_version)| cached_version.as_str() == version)
        .map(|(hash, _)| hash.clone())
        .collect();

    let resulting_hashes = Mutex::new(HashSet::new());
    let totals = Mutex::new(CompressionTotals::default());

    paths.into_par_iter().for_each(|path| {
        let n = starting.fetch_add(1, Ordering::Relaxed) + 1;
        println!(
            "[{}] [{}/{}] Starting ({})",
            Local::now().format("%H:%M:%S"),
            n,
            total,
            path.display()
        );

        if let Some(result) = process_file(&path, options, &current_version_hashes) {
            resulting_hashes.lock().unwrap().insert(result.hash);
            totals.lock().unwrap().record(result.original_size, result.final_size);
        }
    });

    if let Some(cache_path) = cache_path {
        let hashes = resulting_hashes.into_inner().unwrap();
        if let Err(error) = save_cache(&cache_path, &hashes, version) {
            eprintln!(
                "[{}] Failed to update compression cache \"{}\": {error}",
                Local::now().format("%H:%M:%S"),
                cache_path.display()
            );
        }
    }

    let totals = totals.into_inner().unwrap();
    println!();
    println!("{}", "Compression Results".bright_green().bold());
    println!("Total Size Before Compression: {}", format_size(totals.total_before));
    println!("Total Size After Compression:  {}", format_size(totals.total_after));
    println!("Amount Saved:                  {}", format_size(totals.total_before.saturating_sub(totals.total_after)));
    if totals.changed_files_before > 0 {
        let saved = totals.changed_files_before.saturating_sub(totals.changed_files_after);
        let percent_saved = (saved as f64 / totals.changed_files_before as f64) * 100.0;
        println!("Percentage Saved (files whose size changed): {:.2}%", percent_saved);
    } else {
        println!("Percentage Saved (files whose size changed): N/A (no files changed size)");
    }

    println!(
        "[{}] {}",
        Local::now().format("%H:%M:%S"),
        "Finished All!".bright_green()
    );
}

#[derive(Default)]
struct CompressionTotals {
    total_before: u128,
    total_after: u128,
    changed_files_before: u128,
    changed_files_after: u128,
}

impl CompressionTotals {
    fn record(&mut self, before: usize, after: usize) {
        self.total_before += before as u128;
        self.total_after += after as u128;
        // Only files whose on-disk size changed contribute to the percentage.
        if before != after {
            self.changed_files_before += before as u128;
            self.changed_files_after += after as u128;
        }
    }
}

fn format_size(bytes: u128) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{size:.2} {} ({bytes} B)", UNITS[unit])
    }
}

struct ProcessedFile {
    hash: String,
    original_size: usize,
    final_size: usize,
}

fn cache_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".cache"))
        })?;

    Some(base.join("siov").join(CACHE_FILE_NAME))
}

fn load_cache(path: &Path) -> HashMap<String, String> {
    let Ok(contents) = fs::read_to_string(path) else {
        return HashMap::new();
    };

    contents
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let hash = fields.next()?;
            let version = fields.next()?;
            if fields.next().is_some() || hash.is_empty() || version.is_empty() {
                return None;
            }
            Some((hash.to_owned(), version.to_owned()))
        })
        .collect()
}

fn save_cache(path: &Path, hashes: &HashSet<String>, version: &str) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "cache has no parent"))?;
    fs::create_dir_all(parent)?;

    let temporary_path = path.with_extension("tmp");
    let mut output = fs::File::create(&temporary_path)?;
    let mut sorted_hashes: Vec<_> = hashes.iter().collect();
    sorted_hashes.sort_unstable();

    for hash in sorted_hashes {
        writeln!(output, "{hash}\t{version}")?;
    }
    output.flush()?;
    output.sync_all()?;
    fs::rename(temporary_path, path)
}

fn collect_pngs(mut pending: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut pngs = Vec::new();

    while let Some(path) = pending.pop() {
        if path.is_file() {
            if has_png_extension(&path) {
                pngs.push(path);
            }
            continue;
        }

        let Ok(entries) = fs::read_dir(&path) else {
            continue;
        };

        for entry in entries.flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_file() => {
                    if has_png_extension(Path::new(&entry.file_name())) {
                        pngs.push(entry.path());
                    }
                }
                Ok(kind) if kind.is_dir() => pending.push(entry.path()),
                Err(_) => pending.push(entry.path()),
                _ => {}
            }
        }
    }

    pngs
}

fn has_png_extension(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.as_encoded_bytes().eq_ignore_ascii_case(b"png"))
}

// A stable, path-independent 128-bit content fingerprint. Two independently
// seeded FNV-1a streams make accidental collisions substantially less likely
// than a single 64-bit hash while keeping the cache dependency-free.
fn content_hash(data: &[u8]) -> String {
    fn fnv1a(data: &[u8], offset: u64) -> u64 {
        let mut hasher = StableFnv64(offset);
        hasher.write(data);
        hasher.finish()
    }

    format!(
        "{:016x}{:016x}",
        fnv1a(data, 0xcbf29ce484222325),
        fnv1a(data, 0x84222325cbf29ce4)
    )
}

struct StableFnv64(u64);

impl Hasher for StableFnv64 {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
}

// Write through the existing file instead of replacing it so its creation
// time (the inode birth time on filesystems that expose one) is preserved.
// Truncating/writing updates the modification time, so restore that timestamp
// after the optimized bytes have been written.
fn write_optimized_file(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = fs::OpenOptions::new().write(true).open(path)?;
    let original_modified = file.metadata()?.modified()?;

    // Attempt to restore the timestamp even if writing fails after truncation.
    let write_result = (|| {
        file.set_len(0)?;
        file.write_all(data)
    })();
    let timestamp_result = file.set_times(fs::FileTimes::new().set_modified(original_modified));

    write_result?;
    timestamp_result
}

fn process_file(
    path: &Path,
    options: &oxipng::Options,
    cached_hashes: &HashSet<String>,
) -> Option<ProcessedFile> {
    let input = match fs::read(path) {
        Ok(data) => data,
        Err(error) => {
            eprintln!(
                "[{}] Failed to read \"{}\": {error}",
                Local::now().format("%H:%M:%S"),
                path.display()
            );
            return None;
        }
    };

    let input_hash = content_hash(&input);
    if cached_hashes.contains(&input_hash) {
        println!(
            "[{}] {}",
            Local::now().format("%H:%M:%S"),
            format!("Skipped (already compressed with oxipng {}): \"{}\"", oxipng_version(), path.display()).bright_cyan()
        );
        return Some(ProcessedFile {
            hash: input_hash,
            original_size: input.len(),
            final_size: input.len(),
        });
    }

    let original_size = input.len();

    match oxipng::optimize_from_memory(&input, options) {
        Ok(optimized) => {
            let optimized_size = optimized.len();
            let final_data = if optimized_size < original_size {
                match write_optimized_file(path, &optimized) {
                    Ok(()) => {
                        println!(
                            "[{}] {}",
                            Local::now().format("%H:%M:%S"),
                            format!("Optimized! \"{}\" {original_size} -> {optimized_size} bytes", path.display()).bright_green()
                        );
                        optimized
                    }
                    Err(error) => {
                        eprintln!(
                            "Failed to write optimized data or restore the original modification date for \"{}\": {error}",
                            path.display()
                        );
                        return None;
                    }
                }
            } else if optimized_size > original_size {
                println!(
                    "[{}] {}",
                    Local::now().format("%H:%M:%S"),
                    format!("File got bigger, not writing output: \"{}\" {original_size} -> {optimized_size} bytes", path.display()).bright_yellow()
                );
                input
            } else {
                println!(
                    "[{}] Already optimal: \"{}\" ({original_size} bytes)",
                    Local::now().format("%H:%M:%S"),
                    path.display()
                );
                input
            };

            Some(ProcessedFile {
                hash: content_hash(&final_data),
                original_size,
                final_size: final_data.len(),
            })
        }
        Err(error) => {
            eprintln!(
                "[{}] {}",
                Local::now().format("%H:%M:%S"),
                format!("Failed to process \"{}\": {error}", path.display()).bright_red()
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[test]
    fn optimized_write_preserves_file_timestamps() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "siov-timestamp-test-{}-{unique}.png",
            std::process::id()
        ));

        fs::write(&path, b"original image data").unwrap();
        let old_modified = SystemTime::now() - Duration::from_secs(60 * 60);
        fs::File::open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(old_modified))
            .unwrap();

        let original_metadata = fs::metadata(&path).unwrap();
        let original_modified = original_metadata.modified().unwrap();
        let original_created = original_metadata.created().ok();
        #[cfg(unix)]
        let original_inode = {
            use std::os::unix::fs::MetadataExt;
            original_metadata.ino()
        };

        write_optimized_file(&path, b"optimized image data").unwrap();

        let optimized_metadata = fs::metadata(&path).unwrap();
        assert_eq!(optimized_metadata.modified().unwrap(), original_modified);
        if let Some(original_created) = original_created {
            assert_eq!(optimized_metadata.created().ok(), Some(original_created));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(optimized_metadata.ino(), original_inode);
        }
        assert_eq!(fs::read(&path).unwrap(), b"optimized image data");

        fs::remove_file(path).unwrap();
    }
}
