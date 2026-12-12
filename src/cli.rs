use std::env;
use std::path::PathBuf;

#[derive(Clone, Debug, Default)]
pub struct CliOptions {
    pub paths: Vec<PathBuf>,
    pub dry_run: bool,
    pub include_patterns: Vec<String>,
    pub exclude_patterns: Vec<String>,
    pub include_hidden: bool,
    pub launch_gui: bool,
}

pub fn parse_args() -> Option<CliOptions> {
    let mut options = CliOptions::default();
    let mut args = env::args_os().skip(1);
    let mut positional_only = false;

    while let Some(argument) = args.next() {
        let value = argument.to_string_lossy().into_owned();

        if positional_only {
            options.paths.push(PathBuf::from(argument));
            continue;
        }

        match value.as_str() {
            "--" => positional_only = true,
            "-h" | "--help" => {
                print_help();
                return None;
            }
            "-V" | "--version" => {
                println!("siov {}", env!("CARGO_PKG_VERSION"));
                return None;
            }
            "--dry-run" => options.dry_run = true,
            "--include-hidden" => options.include_hidden = true,
            "--gui" => options.launch_gui = true,
            "-i" | "--include" => {
                let Some(pattern) = args.next() else {
                    report_argument_error("--include requires a glob pattern");
                };
                options
                    .include_patterns
                    .push(pattern.to_string_lossy().into_owned());
            }
            "-e" | "--exclude" => {
                let Some(pattern) = args.next() else {
                    report_argument_error("--exclude requires a glob pattern");
                };
                options
                    .exclude_patterns
                    .push(pattern.to_string_lossy().into_owned());
            }
            _ if value.starts_with("--include=") => {
                options
                    .include_patterns
                    .push(value["--include=".len()..].to_owned());
            }
            _ if value.starts_with("--exclude=") => {
                options
                    .exclude_patterns
                    .push(value["--exclude=".len()..].to_owned());
            }
            _ if value.starts_with('-') => {
                report_argument_error(&format!("unknown option: {value}"));
            }
            _ => options.paths.push(PathBuf::from(argument)),
        }
    }

    Some(options)
}

fn report_argument_error(message: &str) -> ! {
    eprintln!("Error: {message}\n");
    print_help();
    std::process::exit(2);
}

fn print_help() {
    println!(
        r#"SIOV — lossless PNG optimization

USAGE:
    siov [OPTIONS] [PATH ...]

With no PATH arguments, SIOV opens its graphical interface. When one or
more paths are supplied, it processes them in the terminal unless --gui
is specified. Paths can be individual PNG files or directories.

OPTIONS:
    --dry-run             Calculate savings without changing files
    -i, --include GLOB    Only include PNG paths matching GLOB (repeatable)
    -e, --exclude GLOB    Exclude matching files or directories (repeatable)
    --include-hidden      Include hidden directories during directory scans
    --gui                 Open the GUI, optionally preloading supplied paths
    -h, --help            Print this help message
    -V, --version         Print version information

EXAMPLES:
    siov                         # Open the GUI
    siov ~/Pictures              # Optimize a directory in the terminal
    siov ~/Pictures --dry-run    # Preview without writing files
    siov ~/Pictures -e 'Backups/' -e '**/thumbnails/**'
    siov --gui ~/Pictures       # Open the GUI with a directory selected
"#
    );
}
