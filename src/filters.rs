use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct FilterConfig {
    pub include_patterns: Vec<String>,
    pub exclude_patterns: Vec<String>,
    pub skip_hidden_dirs: bool,
}

impl Default for FilterConfig {
    fn default() -> Self {
        Self {
            include_patterns: Vec::new(),
            exclude_patterns: Vec::new(),
            skip_hidden_dirs: true,
        }
    }
}

impl FilterConfig {
    pub fn new(
        include_patterns: Vec<String>,
        exclude_patterns: Vec<String>,
        skip_hidden_dirs: bool,
    ) -> Self {
        Self {
            include_patterns: clean_patterns(include_patterns),
            exclude_patterns: clean_patterns(exclude_patterns),
            skip_hidden_dirs,
        }
    }

    fn excludes(&self, relative: &Path) -> bool {
        pattern_list_matches(&self.exclude_patterns, relative)
    }

    fn includes(&self, relative: &Path) -> bool {
        self.include_patterns.is_empty()
            || pattern_list_matches(&self.include_patterns, relative)
    }
}

#[derive(Default, Debug)]
pub struct ScanReport {
    pub files: Vec<PathBuf>,
    pub directories_scanned: usize,
    pub ignored_items: usize,
    pub warnings: Vec<String>,
}

fn clean_patterns(patterns: Vec<String>) -> Vec<String> {
    patterns
        .into_iter()
        .map(|pattern| pattern.trim().trim_end_matches('/').to_owned())
        .filter(|pattern| !pattern.is_empty())
        .collect()
}

/// Recursively collect PNG paths. Symbolic links found inside scanned folders
/// are intentionally not followed, preventing loops and surprising traversal.
pub fn scan_paths(roots: &[PathBuf], filters: &FilterConfig) -> ScanReport {
    let mut report = ScanReport::default();
    let mut pending: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut found = HashSet::new();

    for root in roots {
        if root.is_file() {
            let relative = root
                .file_name()
                .map(PathBuf::from)
                .unwrap_or_else(|| root.clone());
            if has_png_extension(root)
                && filters.includes(&relative)
                && !is_excluded(filters, &relative, root)
            {
                found.insert(root.clone());
            } else {
                report.ignored_items += 1;
            }
        } else if root.is_dir() {
            // Treat the selected root folder like any other directory so a
            // rule added from the GUI can exclude that folder itself too.
            let relative = root
                .file_name()
                .map(PathBuf::from)
                .unwrap_or_default();
            if is_excluded(filters, &relative, root) {
                report.ignored_items += 1;
            } else {
                pending.push((root.clone(), PathBuf::new()));
            }
        } else {
            report
                .warnings
                .push(format!("Cannot access path: {}", root.display()));
        }
    }

    while let Some((directory, relative_directory)) = pending.pop() {
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) => {
                report.warnings.push(format!(
                    "Cannot read directory {}: {error}",
                    directory.display()
                ));
                continue;
            }
        };
        report.directories_scanned += 1;

        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());

        for entry in entries {
            let name = entry.file_name();
            let relative = relative_directory.join(&name);
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(error) => {
                    report.warnings.push(format!(
                        "Cannot inspect {}: {error}",
                        entry.path().display()
                    ));
                    continue;
                }
            };

            if file_type.is_dir() {
                if filters.skip_hidden_dirs && is_hidden_name(&name) {
                    report.ignored_items += 1;
                    continue;
                }
                let entry_path = entry.path();
                if is_excluded(filters, &relative, &entry_path) {
                    report.ignored_items += 1;
                    continue;
                }
                pending.push((entry_path, relative));
            } else if file_type.is_file() {
                let entry_path = entry.path();
                if has_png_extension(Path::new(&name))
                    && filters.includes(&relative)
                    && !is_excluded(filters, &relative, &entry_path)
                {
                    found.insert(entry_path);
                } else {
                    report.ignored_items += 1;
                }
            } else {
                // Do not follow symbolic links or special files found during a scan.
                report.ignored_items += 1;
            }
        }
    }

    report.files = found.into_iter().collect();
    report.files.sort();
    report
}

fn is_excluded(filters: &FilterConfig, relative: &Path, absolute: &Path) -> bool {
    filters.excludes(relative) || filters.excludes(absolute)
}

fn is_hidden_name(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}

fn pattern_list_matches(patterns: &[String], path: &Path) -> bool {
    if patterns.is_empty() {
        return false;
    }

    let path_text = normalized_path(path);
    let basename = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();

    let directory_path = format!("{path_text}/");
    patterns.iter().any(|pattern| {
        glob_matches(pattern, &path_text)
            || glob_matches(pattern, &directory_path)
            || (!basename.is_empty() && glob_matches(pattern, &basename))
    })
}

fn normalized_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// A small dependency-free glob matcher. `*` matches any number of characters
/// (including `/`), `?` matches one character, and `**/` matches zero or more
/// directory levels. This supports common recursive patterns such as
/// `**/thumbnails/**` without requiring another crate.
pub fn glob_matches(pattern: &str, value: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let value: Vec<char> = value.chars().collect();
    let columns = value.len() + 1;
    let mut memo = vec![None; (pattern.len() + 1) * columns];

    fn matches_from(
        pattern: &[char],
        value: &[char],
        pattern_index: usize,
        value_index: usize,
        columns: usize,
        memo: &mut [Option<bool>],
    ) -> bool {
        let memo_index = pattern_index * columns + value_index;
        if let Some(result) = memo[memo_index] {
            return result;
        }

        let result = if pattern_index == pattern.len() {
            value_index == value.len()
        } else if pattern[pattern_index] == '*' {
            let is_double_star = pattern.get(pattern_index + 1) == Some(&'*');
            let has_directory_separator = is_double_star
                && pattern.get(pattern_index + 2) == Some(&'/');

            if has_directory_separator {
                // `**/` may match no directory levels, or any prefix ending
                // at a path separator.
                matches_from(
                    pattern,
                    value,
                    pattern_index + 3,
                    value_index,
                    columns,
                    memo,
                ) || (value_index..value.len()).any(|index| {
                    value[index] == '/'
                        && matches_from(
                            pattern,
                            value,
                            pattern_index + 3,
                            index + 1,
                            columns,
                            memo,
                        )
                })
            } else {
                let next_pattern_index = pattern_index + if is_double_star { 2 } else { 1 };
                matches_from(
                    pattern,
                    value,
                    next_pattern_index,
                    value_index,
                    columns,
                    memo,
                ) || (value_index < value.len()
                    && matches_from(
                        pattern,
                        value,
                        pattern_index,
                        value_index + 1,
                        columns,
                        memo,
                    ))
            }
        } else if pattern[pattern_index] == '?' {
            value_index < value.len()
                && matches_from(
                    pattern,
                    value,
                    pattern_index + 1,
                    value_index + 1,
                    columns,
                    memo,
                )
        } else {
            value.get(value_index) == pattern.get(pattern_index)
                && matches_from(
                    pattern,
                    value,
                    pattern_index + 1,
                    value_index + 1,
                    columns,
                    memo,
                )
        };

        memo[memo_index] = Some(result);
        result
    }

    matches_from(&pattern, &value, 0, 0, columns, &mut memo)
}

fn has_png_extension(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.as_encoded_bytes().eq_ignore_ascii_case(b"png"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temporary_directory() -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("siov-filter-test-{unique}"));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn glob_matching_supports_wildcards_and_recursive_patterns() {
        assert!(glob_matches("*.png", "screenshots/home.png"));
        assert!(glob_matches("**/Backups/**", "Pictures/Backups/old.png"));
        assert!(glob_matches("**/Backups/**", "Backups/"));
        assert!(glob_matches("exports/**/final.png", "exports/final.png"));
        assert!(glob_matches("exports/**/final.png", "exports/2026/final.png"));
        assert!(glob_matches("image?.png", "image1.png"));
        assert!(!glob_matches("image?.png", "image12.png"));
    }

    #[test]
    fn scanning_applies_include_exclude_and_hidden_directory_filters() {
        let root = temporary_directory();
        fs::create_dir_all(root.join("Backups")).unwrap();
        fs::create_dir_all(root.join(".private")).unwrap();
        fs::write(root.join("keep.png"), b"png").unwrap();
        fs::write(root.join("Backups/old.png"), b"png").unwrap();
        fs::write(root.join(".private/hidden.png"), b"png").unwrap();
        fs::write(root.join("notes.txt"), b"text").unwrap();

        let filters = FilterConfig::new(
            vec!["*.png".to_owned()],
            vec!["Backups/".to_owned()],
            true,
        );
        let report = scan_paths(&[root.clone()], &filters);

        assert_eq!(report.files, vec![root.join("keep.png")]);
        assert!(report.ignored_items >= 3);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recursive_exclusion_prunes_matching_directories() {
        let root = temporary_directory();
        fs::create_dir_all(root.join("album/thumbnails/nested")).unwrap();
        fs::write(root.join("album/photo.png"), b"png").unwrap();
        fs::write(root.join("album/thumbnails/preview.png"), b"png").unwrap();
        fs::write(
            root.join("album/thumbnails/nested/deep-preview.png"),
            b"png",
        )
        .unwrap();

        let filters = FilterConfig::new(
            Vec::new(),
            vec!["**/thumbnails/**".to_owned()],
            true,
        );
        let report = scan_paths(&[root.clone()], &filters);

        assert_eq!(report.files, vec![root.join("album/photo.png")]);
        assert_eq!(report.directories_scanned, 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn absolute_exclusions_target_selected_files_and_folders() {
        let root = temporary_directory();
        let excluded_folder = root.join("Skip");
        fs::create_dir_all(root.join("Keep")).unwrap();
        fs::create_dir_all(&excluded_folder).unwrap();
        fs::write(root.join("Keep/keep.png"), b"png").unwrap();
        fs::write(excluded_folder.join("folder-image.png"), b"png").unwrap();
        fs::write(root.join("exclude.png"), b"png").unwrap();
        fs::write(root.join("other.png"), b"png").unwrap();

        let folder_pattern = format!("{}/**", excluded_folder.display());
        let file_pattern = root.join("exclude.png").to_string_lossy().into_owned();
        let filters = FilterConfig::new(
            Vec::new(),
            vec![folder_pattern, file_pattern],
            true,
        );
        let report = scan_paths(&[root.clone()], &filters);

        assert_eq!(report.files, vec![root.join("Keep/keep.png"), root.join("other.png")]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn selected_root_directory_can_be_excluded() {
        let parent = temporary_directory();
        let root = parent.join("Backups");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("old.png"), b"png").unwrap();

        let filters = FilterConfig::new(
            Vec::new(),
            vec!["**/Backups/**".to_owned()],
            true,
        );
        let report = scan_paths(&[root.clone()], &filters);

        assert!(report.files.is_empty());
        assert_eq!(report.directories_scanned, 0);
        assert_eq!(report.ignored_items, 1);

        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn hidden_directories_can_be_included() {
        let root = temporary_directory();
        fs::create_dir_all(root.join(".private")).unwrap();
        fs::write(root.join(".private/hidden.png"), b"png").unwrap();

        let filters = FilterConfig::new(Vec::new(), Vec::new(), false);
        let report = scan_paths(&[root.clone()], &filters);
        assert_eq!(report.files, vec![root.join(".private/hidden.png")]);

        fs::remove_dir_all(root).unwrap();
    }
}
