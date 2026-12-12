use chrono::Local;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::Hasher;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const CACHE_FILE_NAME: &str = "compression-cache-v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProcessStatus {
    Optimized,
    WouldOptimize,
    AlreadyOptimal,
    Cached,
    Larger,
    Failed,
}

impl ProcessStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Optimized => "Optimized",
            Self::WouldOptimize => "Would optimize",
            Self::AlreadyOptimal => "Already optimal",
            Self::Cached => "Already optimized",
            Self::Larger => "No size reduction",
            Self::Failed => "Failed",
        }
    }
}

#[derive(Clone, Debug)]
pub struct FileResult {
    pub path: PathBuf,
    pub original_size: Option<u64>,
    pub final_size: Option<u64>,
    pub status: ProcessStatus,
    pub message: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct CompressionSummary {
    pub total_before: u128,
    pub total_after: u128,
    pub files_total: usize,
    pub files_processed: usize,
    pub optimized_files: usize,
    pub previewed_files: usize,
    pub already_optimal_files: usize,
    pub cached_files: usize,
    pub larger_files: usize,
    pub failed_files: usize,
    pub cache_warning: Option<String>,
}

impl CompressionSummary {
    fn record(&mut self, result: &FileResult) {
        self.files_processed += 1;
        if let Some(before) = result.original_size {
            self.total_before += u128::from(before);
            self.total_after += u128::from(result.final_size.unwrap_or(before));
        }

        match result.status {
            ProcessStatus::Optimized => self.optimized_files += 1,
            ProcessStatus::WouldOptimize => self.previewed_files += 1,
            ProcessStatus::AlreadyOptimal => self.already_optimal_files += 1,
            ProcessStatus::Cached => self.cached_files += 1,
            ProcessStatus::Larger => self.larger_files += 1,
            ProcessStatus::Failed => self.failed_files += 1,
        }
    }

    pub fn saved_bytes(&self) -> u128 {
        self.total_before.saturating_sub(self.total_after)
    }

    pub fn savings_percent(&self) -> f64 {
        if self.total_before == 0 {
            0.0
        } else {
            (self.saved_bytes() as f64 / self.total_before as f64) * 100.0
        }
    }
}

struct ProcessedOutcome {
    result: FileResult,
    cache_hash: Option<String>,
}

pub fn process_files<F>(
    paths: &[PathBuf],
    options: &oxipng::Options,
    dry_run: bool,
    on_file: F,
) -> CompressionSummary
where
    F: Fn(FileResult) + Send + Sync,
{
    let version = oxipng_version();
    let cache_file = cache_path();
    let cached = cache_file.as_deref().map(load_cache).unwrap_or_default();
    let current_version_hashes: HashSet<String> = cached
        .iter()
        .filter(|(_, cached_version)| cached_version.as_str() == version)
        .map(|(hash, _)| hash.clone())
        .collect();

    let resulting_hashes = Mutex::new(HashSet::new());
    let totals = Mutex::new(CompressionSummary {
        files_total: paths.len(),
        ..CompressionSummary::default()
    });

    paths.par_iter().for_each(|path| {
        let outcome = process_file(path, options, dry_run, &current_version_hashes);
        if let Some(hash) = outcome.cache_hash {
            resulting_hashes.lock().unwrap().insert(hash);
        }
        totals.lock().unwrap().record(&outcome.result);
        on_file(outcome.result);
    });

    let mut summary = totals.into_inner().unwrap();
    if !dry_run {
        if let Some(cache_file) = cache_file {
            let hashes = resulting_hashes.into_inner().unwrap();
            if let Err(error) = save_cache(&cache_file, &hashes, version) {
                summary.cache_warning = Some(format!(
                    "Failed to update compression cache {}: {error}",
                    cache_file.display()
                ));
            }
        }
    }
    summary
}

fn process_file(
    path: &Path,
    options: &oxipng::Options,
    dry_run: bool,
    cached_hashes: &HashSet<String>,
) -> ProcessedOutcome {
    let input = match fs::read(path) {
        Ok(data) => data,
        Err(error) => {
            return ProcessedOutcome {
                result: FileResult {
                    path: path.to_path_buf(),
                    original_size: None,
                    final_size: None,
                    status: ProcessStatus::Failed,
                    message: Some(format!("Failed to read file: {error}")),
                },
                cache_hash: None,
            };
        }
    };

    let original_size = input.len() as u64;
    let input_hash = content_hash(&input);
    if cached_hashes.contains(&input_hash) {
        return ProcessedOutcome {
            result: FileResult {
                path: path.to_path_buf(),
                original_size: Some(original_size),
                final_size: Some(original_size),
                status: ProcessStatus::Cached,
                message: None,
            },
            cache_hash: if dry_run { None } else { Some(input_hash) },
        };
    }

    match oxipng::optimize_from_memory(&input, options) {
        Ok(optimized) => {
            let optimized_size = optimized.len() as u64;
            if optimized_size < original_size {
                if dry_run {
                    ProcessedOutcome {
                        result: FileResult {
                            path: path.to_path_buf(),
                            original_size: Some(original_size),
                            final_size: Some(optimized_size),
                            status: ProcessStatus::WouldOptimize,
                            message: None,
                        },
                        // A preview has not put these bytes on disk; never mark the
                        // preview result as cached.
                        cache_hash: None,
                    }
                } else {
                    match write_optimized_file(path, &optimized) {
                        Ok(()) => ProcessedOutcome {
                            result: FileResult {
                                path: path.to_path_buf(),
                                original_size: Some(original_size),
                                final_size: Some(optimized_size),
                                status: ProcessStatus::Optimized,
                                message: None,
                            },
                            cache_hash: Some(content_hash(&optimized)),
                        },
                        Err(error) => ProcessedOutcome {
                            result: FileResult {
                                path: path.to_path_buf(),
                                original_size: Some(original_size),
                                final_size: Some(original_size),
                                status: ProcessStatus::Failed,
                                message: Some(format!(
                                    "Failed to write optimized data or restore the original modification date: {error}"
                                )),
                            },
                            cache_hash: None,
                        },
                    }
                }
            } else if optimized_size > original_size {
                ProcessedOutcome {
                    result: FileResult {
                        path: path.to_path_buf(),
                        original_size: Some(original_size),
                        final_size: Some(original_size),
                        status: ProcessStatus::Larger,
                        message: Some(format!(
                            "Optimized output would be larger ({optimized_size} bytes)"
                        )),
                    },
                    cache_hash: if dry_run { None } else { Some(input_hash) },
                }
            } else {
                ProcessedOutcome {
                    result: FileResult {
                        path: path.to_path_buf(),
                        original_size: Some(original_size),
                        final_size: Some(original_size),
                        status: ProcessStatus::AlreadyOptimal,
                        message: None,
                    },
                    cache_hash: if dry_run { None } else { Some(input_hash) },
                }
            }
        }
        Err(error) => ProcessedOutcome {
            result: FileResult {
                path: path.to_path_buf(),
                original_size: Some(original_size),
                final_size: Some(original_size),
                status: ProcessStatus::Failed,
                message: Some(format!("Failed to optimize image: {error}")),
            },
            cache_hash: None,
        },
    }
}

fn oxipng_version() -> &'static str {
    let lockfile = include_str!("../Cargo.lock");
    lockfile
        .split_once("[[package]]\nname = \"oxipng\"\nversion = \"")
        .and_then(|(_, remainder)| remainder.split_once('"').map(|(version, _)| version))
        .expect("oxipng must be present in Cargo.lock")
}

// A stable, path-independent 128-bit content fingerprint. Two independently
// seeded FNV-1a streams reduce accidental collisions without another dependency.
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

pub fn format_size(bytes: u128) -> String {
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
        format!("{size:.2} {}", UNITS[unit])
    }
}

pub fn log_file_result(result: &FileResult, dry_run: bool) {
    let timestamp = Local::now().format("%H:%M:%S");
    let path = result.path.display();
    let before = result.original_size.unwrap_or(0);
    let after = result.final_size.unwrap_or(before);

    match result.status {
        ProcessStatus::Optimized => println!(
            "[{timestamp}] Optimized: \"{path}\" {} -> {}",
            format_size(u128::from(before)),
            format_size(u128::from(after))
        ),
        ProcessStatus::WouldOptimize => println!(
            "[{timestamp}] Would optimize: \"{path}\" {} -> {}",
            format_size(u128::from(before)),
            format_size(u128::from(after))
        ),
        ProcessStatus::AlreadyOptimal => println!(
            "[{timestamp}] Already optimal: \"{path}\" ({})",
            format_size(u128::from(before))
        ),
        ProcessStatus::Cached => println!("[{timestamp}] Skipped (already optimized): \"{path}\""),
        ProcessStatus::Larger => println!(
            "[{timestamp}] No size reduction: \"{path}\" ({})",
            format_size(u128::from(before))
        ),
        ProcessStatus::Failed => eprintln!(
            "[{timestamp}] Failed: \"{path}\": {}",
            result.message.as_deref().unwrap_or("unknown error")
        ),
    }

    if dry_run && result.status == ProcessStatus::WouldOptimize {
        println!("             Preview only; original file was not changed.");
    }
}

pub fn print_summary(summary: &CompressionSummary, dry_run: bool) {
    println!();
    if dry_run {
        println!("Dry-run results (no files were modified)");
    } else {
        println!("Compression results");
    }
    println!("-------------------");
    println!("Files processed:       {}", summary.files_processed);
    println!("Files optimized:       {}", summary.optimized_files);
    if dry_run {
        println!("Files that would save: {}", summary.previewed_files);
    }
    println!("Already optimal:       {}", summary.already_optimal_files);
    println!("Already cached:        {}", summary.cached_files);
    println!("No size reduction:     {}", summary.larger_files);
    println!("Failed:                {}", summary.failed_files);
    println!(
        "Total before:          {}",
        format_size(summary.total_before)
    );
    println!(
        "Total after:           {}",
        format_size(summary.total_after)
    );
    println!(
        "Storage saved:         {} ({:.2}%)",
        format_size(summary.saved_bytes()),
        summary.savings_percent()
    );
    if let Some(warning) = &summary.cache_warning {
        eprintln!("Warning: {warning}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn temporary_file() -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "siov-compression-test-{}-{unique}.png",
            std::process::id()
        ))
    }

    #[test]
    fn optimized_write_preserves_file_timestamps() {
        let path = temporary_file();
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

    #[test]
    fn dry_run_does_not_change_image_bytes_or_modified_time() {
        const TINY_PNG: &[u8] = &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9c, 0x63, 0x60, 0x00, 0x02, 0x00, 0x00, 0x05, 0x00, 0x01, 0xa5, 0xf6, 0x45, 0x40,
            0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        let path = temporary_file();
        fs::write(&path, TINY_PNG).unwrap();
        let before_bytes = fs::read(&path).unwrap();
        let before_modified = fs::metadata(&path).unwrap().modified().unwrap();
        let options = oxipng::Options::max_compression();
        let outcome = process_file(&path, &options, true, &HashSet::new());

        assert_ne!(outcome.result.status, ProcessStatus::Failed);
        assert_eq!(fs::read(&path).unwrap(), before_bytes);
        assert_eq!(
            fs::metadata(&path).unwrap().modified().unwrap(),
            before_modified
        );
        assert!(outcome.cache_hash.is_none());
        fs::remove_file(path).unwrap();
    }
}
