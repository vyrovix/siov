mod cli;
mod compression;
mod filters;
mod ui;

use cli::CliOptions;
use compression::{log_file_result, print_summary, process_files};
use filters::{FilterConfig, scan_paths};

fn main() {
    let Some(options) = cli::parse_args() else {
        return;
    };

    if !options.paths.is_empty() && !options.launch_gui {
        run_terminal(options);
    } else {
        ui::run(options);
    }
}

fn run_terminal(options: CliOptions) {
    let filters = FilterConfig::new(
        options.include_patterns.clone(),
        options.exclude_patterns.clone(),
        !options.include_hidden,
    );

    println!("SIOV — finding PNG images...");
    let report = scan_paths(&options.paths, &filters);
    for warning in report.warnings {
        eprintln!("Warning: {warning}");
    }
    println!(
        "Found {} PNG image(s) across {} folder(s).",
        report.files.len(),
        report.directories_scanned
    );

    if report.files.is_empty() {
        println!("No PNG images matched the selected paths and filters.");
        return;
    }

    if options.dry_run {
        println!("Dry-run mode enabled: original files will not be modified.");
    }
    println!("Processing images with Oxipng maximum compression...");

    let oxipng_options = oxipng::Options::max_compression();
    let summary = process_files(&report.files, &oxipng_options, options.dry_run, |result| {
        log_file_result(&result, options.dry_run);
    });
    print_summary(&summary, options.dry_run);

    if summary.failed_files > 0 {
        std::process::exit(1);
    }
}
