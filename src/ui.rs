use crate::cli::CliOptions;
use crate::compression::{
    format_size, process_files, CompressionSummary, FileResult, ProcessStatus,
};
use crate::filters::{scan_paths, FilterConfig, ScanReport};
use gtk4 as gtk;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const APPLICATION_ID: &str = "io.github.vyrovix.siov";
const ISSUE_URL: &str = "https://github.com/vyrovix/siov/issues/new";
const LICENSE_URL: &str = "https://github.com/vyrovix/siov/blob/main/LICENSE";
const GPL_URL: &str = "https://www.gnu.org/licenses/gpl-3.0.html";

struct FileRow {
    original: gtk::Label,
    result: gtk::Label,
    saved: gtk::Label,
    status: gtk::Label,
    cells: Vec<gtk::Widget>,
}

#[derive(Default)]
struct UiState {
    files: Vec<PathBuf>,
    rows: HashMap<PathBuf, FileRow>,
    scanning: bool,
    processing: bool,
    completed: usize,
}

enum UiMessage {
    FileCompleted(FileResult),
    ProcessCompleted(CompressionSummary),
}

pub fn run(options: CliOptions) {
    let application = gtk::Application::builder()
        .application_id(APPLICATION_ID)
        .build();
    let startup_options = options.clone();
    application.connect_activate(move |application| {
        build_window(application, startup_options.clone());
    });
    application.run();
}

fn build_window(application: &gtk::Application, options: CliOptions) {
    apply_saved_theme_preference();
    install_css();

    let window = gtk::ApplicationWindow::builder()
        .application(application)
        .title("SIOV")
        .default_width(980)
        .default_height(700)
        .build();
    window.set_size_request(620, 460);

    let state = Rc::new(RefCell::new(UiState::default()));

    let header = gtk::HeaderBar::new();
    let title = gtk::Label::new(Some("SIOV"));
    title.add_css_class("title");
    header.set_title_widget(Some(&title));

    let add_images_button = gtk::Button::from_icon_name("image-x-generic-symbolic");
    add_images_button.set_tooltip_text(Some("Add PNG images"));
    let add_folder_button = gtk::Button::from_icon_name("folder-open-symbolic");
    add_folder_button.set_tooltip_text(Some("Add a folder"));
    let optimize_button = gtk::Button::with_label("Optimize");
    optimize_button.add_css_class("suggested-action");
    optimize_button.set_sensitive(false);

    let menu_button = gtk::MenuButton::new();
    menu_button.set_icon_name("open-menu-symbolic");
    menu_button.set_tooltip_text(Some("Main menu"));
    let menu_popover = gtk::Popover::new();
    let menu_content = gtk::Box::new(gtk::Orientation::Vertical, 4);
    menu_content.set_margin_top(6);
    menu_content.set_margin_bottom(6);
    menu_content.set_margin_start(6);
    menu_content.set_margin_end(6);
    let preferences_button = gtk::Button::with_label("Preferences");
    preferences_button.set_halign(gtk::Align::Fill);
    preferences_button.set_has_frame(false);
    let about_button = gtk::Button::with_label("About SIOV");
    about_button.set_halign(gtk::Align::Fill);
    about_button.set_has_frame(false);
    menu_content.append(&preferences_button);
    menu_content.append(&about_button);
    menu_popover.set_child(Some(&menu_content));
    menu_button.set_popover(Some(&menu_popover));

    {
        let parent = window.downgrade();
        let popover = menu_popover.downgrade();
        preferences_button.connect_clicked(move |_| {
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
            if let Some(parent) = parent.upgrade() {
                show_preferences_dialog(&parent);
            }
        });
    }
    {
        let parent = window.downgrade();
        let popover = menu_popover.downgrade();
        about_button.connect_clicked(move |_| {
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
            if let Some(parent) = parent.upgrade() {
                show_about_dialog(&parent);
            }
        });
    }

    header.pack_start(&add_images_button);
    header.pack_start(&add_folder_button);
    header.pack_end(&optimize_button);
    header.pack_end(&menu_button);
    window.set_titlebar(Some(&header));

    let page = gtk::Box::new(gtk::Orientation::Vertical, 16);
    page.set_margin_top(22);
    page.set_margin_bottom(18);
    page.set_margin_start(24);
    page.set_margin_end(24);
    page.add_css_class("siov-page");

    let filters_expander = gtk::Expander::new(Some("Filtering options"));
    filters_expander.add_css_class("filter-expander");
    let filter_grid = gtk::Grid::builder()
        .column_spacing(12)
        .row_spacing(10)
        .build();
    filter_grid.set_margin_top(12);
    filter_grid.set_margin_bottom(8);
    filter_grid.set_margin_start(8);
    filter_grid.set_margin_end(8);

    let include_label = gtk::Label::new(Some("Include patterns"));
    include_label.set_halign(gtk::Align::Start);
    include_label.add_css_class("dim-label");
    let include_entry = gtk::Entry::new();
    include_entry.set_hexpand(true);
    include_entry.set_placeholder_text(Some("*.png, **/exports/*.png"));
    include_entry.set_text(&options.include_patterns.join(", "));
    include_entry.set_tooltip_text(Some(
        "Optional comma-separated glob patterns. Only matching PNG paths are scanned.",
    ));

    let exclude_label = gtk::Label::new(Some("Exclude patterns"));
    exclude_label.set_halign(gtk::Align::Start);
    exclude_label.add_css_class("dim-label");
    let exclude_entry = gtk::Entry::new();
    exclude_entry.set_hexpand(true);
    exclude_entry.set_placeholder_text(Some("Backups/, **/thumbnails/**"));
    exclude_entry.set_text(&options.exclude_patterns.join(", "));
    exclude_entry.set_tooltip_text(Some(
        "Optional comma-separated glob patterns. Excluded directories are not traversed.",
    ));

    let filter_note = gtk::Label::new(Some("Filters are applied when images or folders are added."));
    filter_note.set_halign(gtk::Align::Start);
    filter_note.add_css_class("dim-label");
    let hidden_check = gtk::CheckButton::with_label("Skip hidden folders");
    hidden_check.set_active(!options.include_hidden);
    hidden_check.set_halign(gtk::Align::Start);
    let dry_run_check = gtk::CheckButton::with_label("Preview only — do not modify files");
    dry_run_check.set_active(options.dry_run);
    dry_run_check.set_halign(gtk::Align::Start);
    optimize_button.set_label(if options.dry_run { "Preview" } else { "Optimize" });
    {
        let optimize_button = optimize_button.clone();
        dry_run_check.connect_toggled(move |check| {
            optimize_button.set_label(if check.is_active() { "Preview" } else { "Optimize" });
        });
    }

    filter_grid.attach(&include_label, 0, 0, 1, 1);
    filter_grid.attach(&include_entry, 1, 0, 1, 1);
    filter_grid.attach(&exclude_label, 0, 1, 1, 1);
    filter_grid.attach(&exclude_entry, 1, 1, 1, 1);
    filter_grid.attach(&hidden_check, 1, 2, 1, 1);
    filter_grid.attach(&dry_run_check, 1, 3, 1, 1);
    filter_grid.attach(&filter_note, 1, 4, 1, 1);
    filters_expander.set_child(Some(&filter_grid));
    page.append(&filters_expander);

    let list_panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
    list_panel.add_css_class("list-panel");
    list_panel.set_vexpand(true);

    // The header and every file row share one GtkGrid. GTK grids calculate
    // column widths across all attached children, so headings and values use
    // exactly the same column boundaries at every window size.
    let list = gtk::Grid::builder()
        .column_spacing(18)
        .row_spacing(0)
        .build();
    list.set_hexpand(true);
    list.set_vexpand(true);
    list.set_margin_start(14);
    list.set_margin_end(14);

    let name_heading = table_heading("image");
    let original_heading = table_heading("original");
    let result_heading = table_heading("result");
    let saved_heading = table_heading("saved");
    let status_heading = table_heading("status");
    name_heading.set_hexpand(true);
    for heading in [&original_heading, &result_heading, &saved_heading] {
        set_numeric_column(heading);
    }
    set_status_column(&status_heading);
    for heading in [
        &name_heading,
        &original_heading,
        &result_heading,
        &saved_heading,
        &status_heading,
    ] {
        heading.set_margin_top(10);
        heading.set_margin_bottom(10);
    }
    list.attach(&name_heading, 0, 0, 1, 1);
    list.attach(&original_heading, 1, 0, 1, 1);
    list.attach(&result_heading, 2, 0, 1, 1);
    list.attach(&saved_heading, 3, 0, 1, 1);
    list.attach(&status_heading, 4, 0, 1, 1);

    let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
    separator.set_hexpand(true);
    list.attach(&separator, 0, 1, 5, 1);
    let empty_state = gtk::Box::new(gtk::Orientation::Vertical, 8);
    empty_state.set_valign(gtk::Align::Center);
    empty_state.set_halign(gtk::Align::Center);
    empty_state.set_margin_top(52);
    empty_state.set_margin_bottom(52);
    let empty_icon = gtk::Image::from_icon_name("image-x-generic-symbolic");
    empty_icon.set_pixel_size(44);
    empty_icon.add_css_class("dim-label");
    let empty_title = gtk::Label::new(Some("No images added"));
    empty_title.add_css_class("empty-title");
    let empty_hint = gtk::Label::new(Some("Add PNG images or choose a folder to get started."));
    empty_hint.add_css_class("dim-label");
    empty_state.append(&empty_icon);
    empty_state.append(&empty_title);
    empty_state.append(&empty_hint);
    list.attach(&empty_state, 0, 2, 5, 1);

    let scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .min_content_height(230)
        .child(&list)
        .build();
    list_panel.append(&scroll);
    page.append(&list_panel);

    let metrics = gtk::Grid::builder()
        .column_spacing(10)
        .column_homogeneous(true)
        .build();
    let (files_card, files_value) = metric_card("FILES", "0");
    let (saved_card, saved_value) = metric_card("SPACE SAVED", "—");
    let (reduction_card, reduction_value) = metric_card("REDUCTION", "—");
    let (mode_card, mode_value) = metric_card("MODE", "Ready");
    metrics.attach(&files_card, 0, 0, 1, 1);
    metrics.attach(&saved_card, 1, 0, 1, 1);
    metrics.attach(&reduction_card, 2, 0, 1, 1);
    metrics.attach(&mode_card, 3, 0, 1, 1);
    page.append(&metrics);

    let progress = gtk::ProgressBar::new();
    progress.set_show_text(true);
    progress.set_text(Some("Ready"));
    page.append(&progress);

    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    footer.set_halign(gtk::Align::Fill);
    let status_label = gtk::Label::new(Some("Choose images or a folder to begin."));
    status_label.set_halign(gtk::Align::Start);
    status_label.set_hexpand(true);
    status_label.add_css_class("dim-label");
    let clear_button = gtk::Button::with_label("Clear list");
    clear_button.set_sensitive(false);
    footer.append(&status_label);
    footer.append(&clear_button);
    page.append(&footer);

    window.set_child(Some(&page));

    // Add image files using the native desktop file chooser.
    {
        let window = window.clone();
        let state = state.clone();
        let list = list.clone();
        let empty_state = empty_state.clone();
        let status_label = status_label.clone();
        let progress = progress.clone();
        let files_value = files_value.clone();
        let optimize_button = optimize_button.clone();
        let clear_button = clear_button.clone();
        let include_entry = include_entry.clone();
        let exclude_entry = exclude_entry.clone();
        let hidden_check = hidden_check.clone();
        add_images_button.connect_clicked(move |_| {
            let chooser = gtk::FileChooserNative::new(
                Some("Add PNG images"),
                Some(&window),
                gtk::FileChooserAction::Open,
                Some("Add"),
                Some("Cancel"),
            );
            chooser.set_select_multiple(true);
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("PNG images"));
            filter.add_mime_type("image/png");
            filter.add_pattern("*.png");
            filter.add_pattern("*.PNG");
            chooser.add_filter(&filter);

            let state = state.clone();
            let list = list.clone();
            let empty_state = empty_state.clone();
            let status_label = status_label.clone();
            let progress = progress.clone();
            let files_value = files_value.clone();
            let optimize_button = optimize_button.clone();
            let clear_button = clear_button.clone();
            let include_entry = include_entry.clone();
            let exclude_entry = exclude_entry.clone();
            let hidden_check = hidden_check.clone();
            let chooser_keepalive = Rc::new(RefCell::new(Some(chooser.clone())));
            let chooser_keepalive_on_response = chooser_keepalive.clone();
            chooser.connect_response(move |dialog, response| {
                if response == gtk::ResponseType::Accept {
                    let selected = selected_paths(dialog);
                    let filters = filters_from_controls(
                        &include_entry,
                        &exclude_entry,
                        &hidden_check,
                    );
                    begin_scan(
                        selected,
                        filters,
                        &state,
                        &list,
                        &empty_state,
                        &status_label,
                        &progress,
                        &files_value,
                        &optimize_button,
                        &clear_button,
                    );
                }
                dialog.hide();
                chooser_keepalive_on_response.borrow_mut().take();
            });
            chooser.show();
        });
    }

    // Add folders; scanning is performed on a worker thread so the window stays responsive.
    {
        let window = window.clone();
        let state = state.clone();
        let list = list.clone();
        let empty_state = empty_state.clone();
        let status_label = status_label.clone();
        let progress = progress.clone();
        let files_value = files_value.clone();
        let optimize_button = optimize_button.clone();
        let clear_button = clear_button.clone();
        let include_entry = include_entry.clone();
        let exclude_entry = exclude_entry.clone();
        let hidden_check = hidden_check.clone();
        add_folder_button.connect_clicked(move |_| {
            let chooser = gtk::FileChooserNative::new(
                Some("Add a folder"),
                Some(&window),
                gtk::FileChooserAction::SelectFolder,
                Some("Add folder"),
                Some("Cancel"),
            );
            chooser.set_select_multiple(false);

            let state = state.clone();
            let list = list.clone();
            let empty_state = empty_state.clone();
            let status_label = status_label.clone();
            let progress = progress.clone();
            let files_value = files_value.clone();
            let optimize_button = optimize_button.clone();
            let clear_button = clear_button.clone();
            let include_entry = include_entry.clone();
            let exclude_entry = exclude_entry.clone();
            let hidden_check = hidden_check.clone();
            let chooser_keepalive = Rc::new(RefCell::new(Some(chooser.clone())));
            let chooser_keepalive_on_response = chooser_keepalive.clone();
            chooser.connect_response(move |dialog, response| {
                if response == gtk::ResponseType::Accept {
                    let selected = selected_paths(dialog);
                    let filters = filters_from_controls(
                        &include_entry,
                        &exclude_entry,
                        &hidden_check,
                    );
                    begin_scan(
                        selected,
                        filters,
                        &state,
                        &list,
                        &empty_state,
                        &status_label,
                        &progress,
                        &files_value,
                        &optimize_button,
                        &clear_button,
                    );
                }
                dialog.hide();
                chooser_keepalive_on_response.borrow_mut().take();
            });
            chooser.show();
        });
    }

    // Clear the current selection and its result rows.
    {
        let state = state.clone();
        let list = list.clone();
        let empty_state = empty_state.clone();
        let files_value = files_value.clone();
        let saved_value = saved_value.clone();
        let reduction_value = reduction_value.clone();
        let mode_value = mode_value.clone();
        let status_label = status_label.clone();
        let progress = progress.clone();
        let optimize_button = optimize_button.clone();
        let clear_button_for_handler = clear_button.clone();
        clear_button.connect_clicked(move |_| {
            let mut state = state.borrow_mut();
            if state.processing || state.scanning {
                return;
            }
            for row in state.rows.values() {
                for cell in &row.cells {
                    list.remove(cell);
                }
            }
            state.files.clear();
            state.rows.clear();
            state.completed = 0;
            if empty_state.parent().is_none() {
                list.attach(&empty_state, 0, 2, 5, 1);
            }
            files_value.set_text("0");
            saved_value.set_text("—");
            reduction_value.set_text("—");
            mode_value.set_text("Ready");
            status_label.set_text("Choose images or a folder to begin.");
            progress.set_fraction(0.0);
            progress.set_text(Some("Ready"));
            optimize_button.set_sensitive(false);
            clear_button_for_handler.set_sensitive(false);
        });
    }

    // Start compression in the background and stream per-file results back to GTK.
    {
        let state = state.clone();
        let progress = progress.clone();
        let status_label = status_label.clone();
        let files_value = files_value.clone();
        let saved_value = saved_value.clone();
        let reduction_value = reduction_value.clone();
        let mode_value = mode_value.clone();
        let optimize_button_signal = optimize_button.clone();
        let optimize_button_for_handler = optimize_button.clone();
        let clear_button_for_handler = clear_button.clone();
        let optimize_button_for_timeout = optimize_button.clone();
        let clear_button_for_timeout = clear_button.clone();
        let dry_run_check = dry_run_check.clone();
        optimize_button_signal.connect_clicked(move |_| {
            let paths = {
                let mut state_ref = state.borrow_mut();
                if state_ref.processing || state_ref.scanning || state_ref.files.is_empty() {
                    return;
                }
                state_ref.processing = true;
                state_ref.completed = 0;
                state_ref.files.clone()
            };
            let dry_run = dry_run_check.is_active();
            let total = paths.len();
            optimize_button_for_handler.set_sensitive(false);
            clear_button_for_handler.set_sensitive(false);
            files_value.set_text(&total.to_string());
            saved_value.set_text("Calculating…");
            reduction_value.set_text("—");
            mode_value.set_text(if dry_run { "Preview" } else { "Optimizing" });
            status_label.set_text(if dry_run {
                "Previewing compression results…"
            } else {
                "Optimizing images…"
            });
            progress.set_fraction(0.0);
            progress.set_text(Some(&format!("0 of {total}")));

            let (sender, receiver) = mpsc::channel();
            thread::spawn(move || {
                let oxipng_options = oxipng::Options::max_compression();
                let summary = process_files(&paths, &oxipng_options, dry_run, |result| {
                    let _ = sender.send(UiMessage::FileCompleted(result));
                });
                let _ = sender.send(UiMessage::ProcessCompleted(summary));
            });

            let state = state.clone();
            let progress = progress.clone();
            let status_label = status_label.clone();
            let saved_value = saved_value.clone();
            let reduction_value = reduction_value.clone();
            let mode_value = mode_value.clone();
            let optimize_button = optimize_button_for_timeout.clone();
            let clear_button = clear_button_for_timeout.clone();
            glib::timeout_add_local(Duration::from_millis(45), move || {
                loop {
                    match receiver.try_recv() {
                        Ok(UiMessage::FileCompleted(result)) => {
                            update_row(&state, &result);
                            let mut state_ref = state.borrow_mut();
                            state_ref.completed += 1;
                            let completed = state_ref.completed;
                            drop(state_ref);
                            progress.set_fraction(completed as f64 / total.max(1) as f64);
                            progress.set_text(Some(&format!("{completed} of {total}")));
                            status_label.set_text(&format!(
                                "Processed {completed} of {total} images…"
                            ));
                        }
                        Ok(UiMessage::ProcessCompleted(summary)) => {
                            saved_value.set_text(&format_size(summary.saved_bytes()));
                            reduction_value.set_text(&format!("{:.1}%", summary.savings_percent()));
                            mode_value.set_text(if dry_run { "Preview complete" } else { "Complete" });
                            progress.set_fraction(1.0);
                            progress.set_text(Some("Complete"));
                            status_label.set_text(&format!(
                                "{} optimized · {} already optimal · {} failed{}",
                                if dry_run { summary.previewed_files } else { summary.optimized_files },
                                summary.already_optimal_files + summary.cached_files,
                                summary.failed_files,
                                if dry_run { " · no files changed" } else { "" }
                            ));
                            if let Some(warning) = summary.cache_warning {
                                status_label.set_text(&warning);
                            }
                            state.borrow_mut().processing = false;
                            let has_files = !state.borrow().files.is_empty();
                            optimize_button.set_sensitive(has_files);
                            clear_button.set_sensitive(has_files);
                            return glib::ControlFlow::Break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            state.borrow_mut().processing = false;
                            status_label.set_text("The compression worker stopped unexpectedly.");
                            optimize_button.set_sensitive(!state.borrow().files.is_empty());
                            clear_button.set_sensitive(!state.borrow().files.is_empty());
                            return glib::ControlFlow::Break;
                        }
                    }
                }
                glib::ControlFlow::Continue
            });
        });
    }

    window.present();

    // `--gui PATH...` opens the window with the supplied files or folders preloaded.
    if !options.paths.is_empty() {
        let filters = FilterConfig::new(
            options.include_patterns,
            options.exclude_patterns,
            !options.include_hidden,
        );
        begin_scan(
            options.paths,
            filters,
            &state,
            &list,
            &empty_state,
            &status_label,
            &progress,
            &files_value,
            &optimize_button,
            &clear_button,
        );
    }
}

fn show_preferences_dialog(parent: &gtk::ApplicationWindow) {
    let dialog = gtk::Dialog::builder()
        .transient_for(parent)
        .modal(true)
        .title("Preferences")
        .default_width(420)
        .build();
    dialog.add_button("Done", gtk::ResponseType::Close);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 14);
    content.set_margin_top(18);
    content.set_margin_bottom(18);
    content.set_margin_start(20);
    content.set_margin_end(20);

    let appearance_title = gtk::Label::new(Some("Appearance"));
    appearance_title.set_halign(gtk::Align::Start);
    appearance_title.add_css_class("heading");

    let appearance_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let appearance_text = gtk::Box::new(gtk::Orientation::Vertical, 3);
    appearance_text.set_hexpand(true);
    let dark_mode_title = gtk::Label::new(Some("Dark mode"));
    dark_mode_title.set_halign(gtk::Align::Start);
    let dark_mode_description = gtk::Label::new(Some(
        "Use a dark appearance for the SIOV interface.",
    ));
    dark_mode_description.set_halign(gtk::Align::Start);
    dark_mode_description.add_css_class("dim-label");
    dark_mode_description.set_wrap(true);
    appearance_text.append(&dark_mode_title);
    appearance_text.append(&dark_mode_description);

    let dark_mode_switch = gtk::Switch::new();
    dark_mode_switch.set_valign(gtk::Align::Center);
    if let Some(settings) = gtk::Settings::default() {
        let initial_value = load_theme_preference().unwrap_or_else(|| {
            settings.property::<bool>("gtk-application-prefer-dark-theme")
        });
        dark_mode_switch.set_active(initial_value);
        let settings_for_switch = settings.clone();
        dark_mode_switch.connect_active_notify(move |switch| {
            let dark_mode = switch.is_active();
            settings_for_switch.set_property("gtk-application-prefer-dark-theme", dark_mode);
            save_theme_preference(dark_mode);
        });
    } else {
        dark_mode_switch.set_sensitive(false);
        dark_mode_description.set_text("Appearance preferences are unavailable on this display.");
    }

    appearance_row.append(&appearance_text);
    appearance_row.append(&dark_mode_switch);
    content.append(&appearance_title);
    content.append(&appearance_row);
    dialog.content_area().append(&content);
    dialog.connect_response(|dialog, _| dialog.close());
    dialog.present();
}

fn show_about_dialog(parent: &gtk::ApplicationWindow) {
    let dialog = gtk::Dialog::builder()
        .transient_for(parent)
        .modal(true)
        .title("About SIOV")
        .default_width(440)
        .build();
    dialog.add_button("Close", gtk::ResponseType::Close);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(20);
    content.set_margin_bottom(20);
    content.set_margin_start(22);
    content.set_margin_end(22);

    let name = gtk::Label::new(Some("SIOV"));
    name.add_css_class("title-1");
    let version = gtk::Label::new(Some(&format!("Version {}", env!("CARGO_PKG_VERSION"))));
    version.add_css_class("dim-label");
    let details = gtk::Label::new(Some(
        "A fast, Rust-native PNG optimizer powered by Oxipng. Images are processed locally, and an original is only replaced when the optimized result is smaller.",
    ));
    details.set_halign(gtk::Align::Start);
    details.set_xalign(0.0);
    details.set_wrap(true);

    let issue_link = gtk::LinkButton::with_label(ISSUE_URL, "Report an issue");
    issue_link.set_halign(gtk::Align::Start);

    let legal_heading = gtk::Label::new(Some("Legal"));
    legal_heading.set_halign(gtk::Align::Start);
    legal_heading.add_css_class("heading");
    let legal_text = gtk::Label::new(Some(
        "SIOV is distributed under the GNU General Public License, version 3 only.",
    ));
    legal_text.set_halign(gtk::Align::Start);
    legal_text.set_xalign(0.0);
    legal_text.set_wrap(true);
    let license_link = gtk::LinkButton::with_label(LICENSE_URL, "View SIOV license");
    license_link.set_halign(gtk::Align::Start);
    let gpl_link = gtk::LinkButton::with_label(GPL_URL, "GNU GPL version 3.0");
    gpl_link.set_halign(gtk::Align::Start);

    content.append(&name);
    content.append(&version);
    content.append(&details);
    content.append(&issue_link);
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    content.append(&legal_heading);
    content.append(&legal_text);
    content.append(&license_link);
    content.append(&gpl_link);
    dialog.content_area().append(&content);
    dialog.connect_response(|dialog, _| dialog.close());
    dialog.present();
}

fn theme_preference_path() -> Option<std::path::PathBuf> {
    let config_dir = env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config")))?;
    Some(config_dir.join("siov").join("appearance"))
}

fn load_theme_preference() -> Option<bool> {
    let preference = fs::read_to_string(theme_preference_path()?).ok()?;
    match preference.trim() {
        "dark" => Some(true),
        "light" => Some(false),
        _ => None,
    }
}

fn save_theme_preference(dark_mode: bool) {
    let Some(path) = theme_preference_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let value = if dark_mode { "dark\n" } else { "light\n" };
    let _ = fs::write(path, value);
}

fn apply_saved_theme_preference() {
    let (Some(dark_mode), Some(settings)) = (load_theme_preference(), gtk::Settings::default()) else {
        return;
    };
    settings.set_property("gtk-application-prefer-dark-theme", dark_mode);
}

fn install_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_data(
        ".siov-page { background: @theme_bg_color; }\
         .dim-label { color: alpha(@theme_fg_color, 0.66); }\
         .filter-expander { padding: 8px 12px; border: 1px solid alpha(@theme_fg_color, 0.12); border-radius: 12px; }\
         .list-panel { background: alpha(@theme_fg_color, 0.035); border: 1px solid alpha(@theme_fg_color, 0.12); border-radius: 12px; }\
         .table-heading { color: alpha(@theme_fg_color, 0.58); font-size: 9pt; font-weight: 700; }\
         .file-row-cell { padding-top: 11px; padding-bottom: 11px; border-bottom: 1px solid alpha(@theme_fg_color, 0.08); }\
         .file-name { font-weight: 600; }\
         .file-path { color: alpha(@theme_fg_color, 0.58); font-size: 9pt; }\
         .empty-title { font-size: 13pt; font-weight: 650; }\
         .metric-card { background: alpha(@theme_fg_color, 0.045); border: 1px solid alpha(@theme_fg_color, 0.10); border-radius: 10px; padding: 11px 13px; }\
         .metric-label { color: alpha(@theme_fg_color, 0.58); font-size: 8pt; font-weight: 700; }\
         .metric-value { font-size: 14pt; font-weight: 650; }\
         .status-label { font-weight: 600; }\
         .status-label.success { color: #2ec27e; }\
         .status-label.accent { color: @accent_color; }\
         .status-label.error { color: #e01b24; }",
    );
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

fn table_heading(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_halign(gtk::Align::Start);
    label.add_css_class("table-heading");
    label
}

fn metric_card(title: &str, initial_value: &str) -> (gtk::Box, gtk::Label) {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.add_css_class("metric-card");
    let heading = gtk::Label::new(Some(title));
    heading.set_halign(gtk::Align::Start);
    heading.add_css_class("metric-label");
    let value = gtk::Label::new(Some(initial_value));
    value.set_halign(gtk::Align::Start);
    value.add_css_class("metric-value");
    card.append(&heading);
    card.append(&value);
    (card, value)
}

fn filters_from_controls(
    include_entry: &gtk::Entry,
    exclude_entry: &gtk::Entry,
    hidden_check: &gtk::CheckButton,
) -> FilterConfig {
    FilterConfig::new(
        split_patterns(&include_entry.text()),
        split_patterns(&exclude_entry.text()),
        hidden_check.is_active(),
    )
}

fn split_patterns(value: &str) -> Vec<String> {
    value
        .split([',', '\n'])
        .map(str::trim)
        .filter(|pattern| !pattern.is_empty())
        .map(str::to_owned)
        .collect()
}

fn selected_paths(dialog: &gtk::FileChooserNative) -> Vec<PathBuf> {
    let model = dialog.files();
    let mut paths = Vec::new();
    for index in 0..model.n_items() {
        let Some(item) = model.item(index) else {
            continue;
        };
        if let Ok(file) = item.downcast::<gio::File>() {
            if let Some(path) = file.path() {
                paths.push(path);
            }
        }
    }
    paths
}

#[allow(clippy::too_many_arguments)]
fn begin_scan(
    roots: Vec<PathBuf>,
    filters: FilterConfig,
    state: &Rc<RefCell<UiState>>,
    list: &gtk::Grid,
    empty_state: &gtk::Box,
    status_label: &gtk::Label,
    progress: &gtk::ProgressBar,
    files_value: &gtk::Label,
    optimize_button: &gtk::Button,
    clear_button: &gtk::Button,
) {
    if roots.is_empty() {
        return;
    }
    {
        let mut state_ref = state.borrow_mut();
        if state_ref.processing || state_ref.scanning {
            return;
        }
        state_ref.scanning = true;
    }

    status_label.set_text("Scanning folders for PNG images…");
    progress.set_fraction(0.0);
    progress.set_text(Some("Scanning"));
    optimize_button.set_sensitive(false);
    clear_button.set_sensitive(false);

    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let report = scan_paths(&roots, &filters);
        let _ = sender.send(report);
    });

    let state = state.clone();
    let list = list.clone();
    let empty_state = empty_state.clone();
    let status_label = status_label.clone();
    let progress = progress.clone();
    let files_value = files_value.clone();
    let optimize_button = optimize_button.clone();
    let clear_button = clear_button.clone();
    glib::timeout_add_local(Duration::from_millis(55), move || match receiver.try_recv() {
        Ok(report) => {
            let added = add_scan_report(&report, &state, &list, &empty_state);
            let count = state.borrow().files.len();
            files_value.set_text(&count.to_string());
            progress.set_fraction(1.0);
            progress.set_text(Some("Scan complete"));
            if report.warnings.is_empty() {
                status_label.set_text(&format!(
                    "Found {} PNG image(s) across {} folder(s); added {} new image(s).",
                    report.files.len(), report.directories_scanned, added
                ));
            } else {
                status_label.set_text(&format!(
                    "Found {} PNG image(s); {} path warning(s).",
                    report.files.len(), report.warnings.len()
                ));
                for warning in report.warnings {
                    eprintln!("SIOV: {warning}");
                }
            }
            state.borrow_mut().scanning = false;
            let has_files = !state.borrow().files.is_empty();
            optimize_button.set_sensitive(has_files);
            clear_button.set_sensitive(has_files);
            glib::ControlFlow::Break
        }
        Err(mpsc::TryRecvError::Empty) => {
            progress.pulse();
            glib::ControlFlow::Continue
        }
        Err(mpsc::TryRecvError::Disconnected) => {
            state.borrow_mut().scanning = false;
            status_label.set_text("The folder scanner stopped unexpectedly.");
            let has_files = !state.borrow().files.is_empty();
            optimize_button.set_sensitive(has_files);
            clear_button.set_sensitive(has_files);
            glib::ControlFlow::Break
        }
    });
}

fn add_scan_report(
    report: &ScanReport,
    state: &Rc<RefCell<UiState>>,
    list: &gtk::Grid,
    empty_state: &gtk::Box,
) -> usize {
    if !report.files.is_empty() && empty_state.parent().is_some() {
        list.remove(empty_state);
    }

    let mut added = 0;
    for path in &report.files {
        let mut state_ref = state.borrow_mut();
        if state_ref.rows.contains_key(path) {
            continue;
        }

        let row = create_file_row(path);
        // Row 0 contains headings and row 1 contains the heading separator.
        let grid_row = state_ref.files.len() as i32 + 2;
        for (column, cell) in row.cells.iter().enumerate() {
            list.attach(cell, column as i32, grid_row, 1, 1);
        }
        state_ref.files.push(path.clone());
        state_ref.rows.insert(path.clone(), row);
        added += 1;
    }
    state.borrow_mut().files.sort();
    added
}

fn create_file_row(path: &PathBuf) -> FileRow {
    let file_column = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let icon = gtk::Image::from_icon_name("image-x-generic-symbolic");
    icon.set_pixel_size(24);
    let text_column = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let file_name = gtk::Label::new(Some(&name));
    file_name.set_halign(gtk::Align::Start);
    file_name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    file_name.add_css_class("file-name");
    let parent = path
        .parent()
        .map(|parent| parent.display().to_string())
        .unwrap_or_default();
    let file_path = gtk::Label::new(Some(&parent));
    file_path.set_halign(gtk::Align::Start);
    file_path.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    file_path.add_css_class("file-path");
    file_name.set_hexpand(true);
    file_path.set_hexpand(true);
    text_column.set_hexpand(true);
    text_column.append(&file_name);
    text_column.append(&file_path);
    file_column.append(&icon);
    file_column.append(&text_column);
    file_column.set_hexpand(true);
    file_column.add_css_class("file-row-cell");

    let original = numeric_label("—");
    let result = numeric_label("—");
    let saved = numeric_label("—");
    let status = gtk::Label::new(Some("Ready"));
    set_status_column(&status);
    status.add_css_class("status-label");

    for cell in [&original, &result, &saved, &status] {
        cell.add_css_class("file-row-cell");
    }

    let cells: Vec<gtk::Widget> = vec![
        file_column.clone().upcast(),
        original.clone().upcast(),
        result.clone().upcast(),
        saved.clone().upcast(),
        status.clone().upcast(),
    ];

    FileRow {
        original,
        result,
        saved,
        status,
        cells,
    }
}

fn numeric_label(value: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(value));
    set_numeric_column(&label);
    label.add_css_class("numeric");
    label
}

fn set_numeric_column(label: &gtk::Label) {
    label.set_width_chars(10);
    label.set_size_request(92, -1);
    label.set_halign(gtk::Align::End);
    label.set_xalign(1.0);
}

fn set_status_column(label: &gtk::Label) {
    label.set_width_chars(16);
    label.set_size_request(112, -1);
    label.set_halign(gtk::Align::Start);
    label.set_xalign(0.0);
}

fn update_row(state: &Rc<RefCell<UiState>>, result: &FileResult) {
    let state_ref = state.borrow();
    let Some(row) = state_ref.rows.get(&result.path) else {
        return;
    };
    let before = result.original_size.unwrap_or(0);
    let after = result.final_size.unwrap_or(before);
    row.original.set_text(&result.original_size.map(|size| format_size(u128::from(size))).unwrap_or_else(|| "—".to_owned()));
    row.result.set_text(&result.final_size.map(|size| format_size(u128::from(size))).unwrap_or_else(|| "—".to_owned()));
    let saved = before.saturating_sub(after);
    let saved_text = if saved > 0 {
        format_size(u128::from(saved))
    } else {
        "—".to_owned()
    };
    row.saved.set_text(&saved_text);
    row.status.set_text(result.status.label());
    row.status.set_tooltip_text(result.message.as_deref());
    row.status.remove_css_class("success");
    row.status.remove_css_class("accent");
    row.status.remove_css_class("error");
    match result.status {
        ProcessStatus::Optimized => row.status.add_css_class("success"),
        ProcessStatus::WouldOptimize => row.status.add_css_class("accent"),
        ProcessStatus::Failed => row.status.add_css_class("error"),
        _ => {}
    }
}
