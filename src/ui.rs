use crate::cli::CliOptions;
use crate::compression::{
    format_size, process_files, CompressionSummary, FileResult, ProcessStatus,
};
use crate::filters::{scan_paths, FilterConfig, ScanReport};
use adw::prelude::*;
use gtk4 as gtk;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use std::cell::{Cell, RefCell};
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

#[derive(Clone)]
struct GuiPreferences {
    include_patterns: Rc<RefCell<String>>,
    exclude_patterns: Rc<RefCell<String>>,
    include_hidden: Rc<Cell<bool>>,
    dry_run: Rc<Cell<bool>>,
}

impl GuiPreferences {
    fn from_options(options: &CliOptions) -> Self {
        Self {
            include_patterns: Rc::new(RefCell::new(options.include_patterns.join(", "))),
            exclude_patterns: Rc::new(RefCell::new(options.exclude_patterns.join(", "))),
            include_hidden: Rc::new(Cell::new(options.include_hidden)),
            dry_run: Rc::new(Cell::new(options.dry_run)),
        }
    }

    fn filter_config(&self) -> FilterConfig {
        FilterConfig::new(
            split_patterns(&self.include_patterns.borrow()),
            split_patterns(&self.exclude_patterns.borrow()),
            !self.include_hidden.get(),
        )
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

enum UiMessage {
    FileCompleted(FileResult),
    ProcessCompleted(CompressionSummary),
}

pub fn run(options: CliOptions) {
    let application = adw::Application::builder()
        .application_id(APPLICATION_ID)
        .build();
    let startup_options = options.clone();
    application.connect_activate(move |application| {
        build_window(application, startup_options.clone());
    });
    application.run();
}

fn build_window(application: &adw::Application, options: CliOptions) {
    apply_saved_theme_preference();
    install_css();

    let window = adw::ApplicationWindow::builder()
        .application(application)
        .title("SIOV")
        .default_width(1080)
        .default_height(740)
        .build();
    window.set_size_request(720, 520);

    let state = Rc::new(RefCell::new(UiState::default()));
    let preferences = GuiPreferences::from_options(&options);

    // Keep the main workspace focused, with global actions in the GNOME
    // application menu just as Butter does.
    let toolbar = adw::ToolbarView::new();
    toolbar.set_top_bar_style(adw::ToolbarStyle::Flat);
    let header = adw::HeaderBar::new();
    let title = adw::WindowTitle::new("SIOV", "");
    header.set_title_widget(Some(&title));

    let add_images_button = gtk::Button::from_icon_name("list-add-symbolic");
    add_images_button.set_tooltip_text(Some("Add PNG images (Ctrl+O)"));
    add_images_button.add_css_class("flat");
    let add_folder_button = gtk::Button::from_icon_name("folder-open-symbolic");
    add_folder_button.set_tooltip_text(Some("Add a folder (Ctrl+Shift+O)"));
    add_folder_button.add_css_class("flat");
    let optimize_button = gtk::Button::with_label(if preferences.dry_run.get() {
        "Preview"
    } else {
        "Optimize"
    });
    optimize_button.add_css_class("suggested-action");
    optimize_button.set_sensitive(false);

    let menu_model = gio::Menu::new();
    menu_model.append(Some("Preferences"), Some("app.preferences"));
    menu_model.append(Some("Keyboard Shortcuts"), Some("app.shortcuts"));
    menu_model.append(Some("Getting Started"), Some("app.getting-started"));
    menu_model.append(Some("About SIOV"), Some("app.about"));

    let menu_button = gtk::MenuButton::new();
    menu_button.set_icon_name("open-menu-symbolic");
    menu_button.set_tooltip_text(Some("Main menu"));
    menu_button.set_menu_model(Some(&menu_model));
    menu_button.add_css_class("flat");

    let preferences_action = gio::SimpleAction::new("preferences", None);
    {
        let parent = window.downgrade();
        let preferences = preferences.clone();
        let optimize_button = optimize_button.clone();
        preferences_action.connect_activate(move |_, _| {
            if let Some(parent) = parent.upgrade() {
                show_preferences_dialog(&parent, &preferences, &optimize_button);
            }
        });
    }
    application.add_action(&preferences_action);
    application.set_accels_for_action("app.preferences", &["<Primary>comma"]);

    let shortcuts_action = gio::SimpleAction::new("shortcuts", None);
    {
        let parent = window.downgrade();
        shortcuts_action.connect_activate(move |_, _| {
            if let Some(parent) = parent.upgrade() {
                show_shortcuts_dialog(&parent);
            }
        });
    }
    application.add_action(&shortcuts_action);
    application.set_accels_for_action("app.shortcuts", &["<Primary>question"]);

    let getting_started_action = gio::SimpleAction::new("getting-started", None);
    {
        let parent = window.downgrade();
        getting_started_action.connect_activate(move |_, _| {
            if let Some(parent) = parent.upgrade() {
                show_getting_started_dialog(&parent);
            }
        });
    }
    application.add_action(&getting_started_action);

    let about_action = gio::SimpleAction::new("about", None);
    {
        let parent = window.downgrade();
        about_action.connect_activate(move |_, _| {
            if let Some(parent) = parent.upgrade() {
                show_about_dialog(&parent);
            }
        });
    }
    application.add_action(&about_action);

    header.pack_start(&add_images_button);
    header.pack_start(&add_folder_button);
    header.pack_end(&optimize_button);
    header.pack_end(&menu_button);
    toolbar.add_top_bar(&header);

    let page = gtk::Box::new(gtk::Orientation::Vertical, 16);
    page.set_margin_top(22);
    page.set_margin_bottom(18);
    page.set_margin_start(24);
    page.set_margin_end(24);
    page.add_css_class("siov-page");

    let workspace_heading = gtk::Label::new(Some("Images"));
    workspace_heading.set_halign(gtk::Align::Start);
    workspace_heading.add_css_class("title-2");
    page.append(&workspace_heading);

    let list_panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
    list_panel.add_css_class("card");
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
    let empty_state = adw::StatusPage::builder()
        .icon_name("image-x-generic-symbolic")
        .title("No images added")
        .description("Add PNG images or choose a folder to get started.")
        .build();
    empty_state.set_margin_top(28);
    empty_state.set_margin_bottom(28);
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

    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(1120);
    clamp.set_child(Some(&page));
    toolbar.set_content(Some(&clamp));
    window.set_content(Some(&toolbar));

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
        let preferences = preferences.clone();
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
            let preferences = preferences.clone();
            let chooser_keepalive = Rc::new(RefCell::new(Some(chooser.clone())));
            let chooser_keepalive_on_response = chooser_keepalive.clone();
            chooser.connect_response(move |dialog, response| {
                if response == gtk::ResponseType::Accept {
                    let selected = selected_paths(dialog);
                    let filters = preferences.filter_config();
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
        let preferences = preferences.clone();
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
            let preferences = preferences.clone();
            let chooser_keepalive = Rc::new(RefCell::new(Some(chooser.clone())));
            let chooser_keepalive_on_response = chooser_keepalive.clone();
            chooser.connect_response(move |dialog, response| {
                if response == gtk::ResponseType::Accept {
                    let selected = selected_paths(dialog);
                    let filters = preferences.filter_config();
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
        let preferences = preferences.clone();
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
            let dry_run = preferences.dry_run.get();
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

    register_button_action(application, "add-images", &add_images_button, &["<Primary>o"]);
    register_button_action(
        application,
        "add-folder",
        &add_folder_button,
        &["<Primary><Shift>o"],
    );
    register_button_action(application, "optimize", &optimize_button, &["<Primary>Return"]);

    window.present();

    // `--gui PATH...` opens the window with the supplied files or folders preloaded.
    if !options.paths.is_empty() {
        let filters = preferences.filter_config();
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

fn show_preferences_dialog(
    parent: &adw::ApplicationWindow,
    preferences: &GuiPreferences,
    optimize_button: &gtk::Button,
) {
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title("Preferences");
    dialog.set_search_enabled(false);

    let page = adw::PreferencesPage::builder()
        .title("General")
        .icon_name("preferences-system-symbolic")
        .build();

    let appearance_group = adw::PreferencesGroup::builder()
        .title("Appearance")
        .description("Choose how SIOV looks.")
        .build();
    let theme_model = gtk::StringList::new(&["Follow System", "Light", "Dark"]);
    let theme_row = adw::ComboRow::new();
    theme_row.set_title("Color Scheme");
    theme_row.set_subtitle("Follow the desktop appearance or choose a theme");
    theme_row.set_model(Some(&theme_model));
    theme_row.set_selected(theme_preference_index(load_theme_preference().unwrap_or_default()));
    theme_row.connect_selected_notify(|row| {
        let preference = theme_preference_from_index(row.selected());
        set_theme_preference(preference);
        save_theme_preference(preference);
    });
    appearance_group.add(&theme_row);
    page.add(&appearance_group);

    let scanning_group = adw::PreferencesGroup::builder()
        .title("Scanning")
        .description("These rules are applied whenever you add images or folders.")
        .build();

    let include_entry = gtk::Entry::new();
    include_entry.set_hexpand(true);
    include_entry.set_width_chars(24);
    include_entry.set_placeholder_text(Some("*.png, **/exports/*.png"));
    include_entry.set_text(&preferences.include_patterns.borrow());
    include_entry.set_tooltip_text(Some(
        "Comma-separated glob patterns. Only matching PNG paths are scanned.",
    ));
    let include_row = adw::ActionRow::builder()
        .title("Include patterns")
        .subtitle("Only scan matching PNG paths")
        .build();
    include_row.add_suffix(&include_entry);
    scanning_group.add(&include_row);
    {
        let stored_patterns = preferences.include_patterns.clone();
        include_entry.connect_changed(move |entry| {
            *stored_patterns.borrow_mut() = entry.text().to_string();
        });
    }

    let exclude_entry = gtk::Entry::new();
    exclude_entry.set_hexpand(true);
    exclude_entry.set_width_chars(24);
    exclude_entry.set_placeholder_text(Some("Backups/, **/thumbnails/**"));
    exclude_entry.set_text(&preferences.exclude_patterns.borrow());
    exclude_entry.set_tooltip_text(Some(
        "Comma-separated glob patterns. Matching directories are not traversed.",
    ));
    let exclude_row = adw::ActionRow::builder()
        .title("Exclude patterns")
        .subtitle("Skip matching files and directories")
        .build();
    exclude_row.add_suffix(&exclude_entry);
    scanning_group.add(&exclude_row);
    {
        let stored_patterns = preferences.exclude_patterns.clone();
        exclude_entry.connect_changed(move |entry| {
            *stored_patterns.borrow_mut() = entry.text().to_string();
        });
    }

    let hidden_switch = gtk::Switch::new();
    hidden_switch.set_active(!preferences.include_hidden.get());
    hidden_switch.set_valign(gtk::Align::Center);
    let hidden_row = adw::ActionRow::builder()
        .title("Skip hidden folders")
        .subtitle("Do not scan folders whose names begin with a dot")
        .build();
    hidden_row.add_suffix(&hidden_switch);
    hidden_row.set_activatable_widget(Some(&hidden_switch));
    scanning_group.add(&hidden_row);
    {
        let include_hidden = preferences.include_hidden.clone();
        hidden_switch.connect_active_notify(move |switch| {
            include_hidden.set(!switch.is_active());
        });
    }
    page.add(&scanning_group);

    let processing_group = adw::PreferencesGroup::builder()
        .title("Processing")
        .description("Choose whether SIOV should write optimized images.")
        .build();
    let preview_switch = gtk::Switch::new();
    preview_switch.set_active(preferences.dry_run.get());
    preview_switch.set_valign(gtk::Align::Center);
    let preview_row = adw::ActionRow::builder()
        .title("Preview only")
        .subtitle("Calculate savings without modifying files")
        .build();
    preview_row.add_suffix(&preview_switch);
    preview_row.set_activatable_widget(Some(&preview_switch));
    processing_group.add(&preview_row);
    {
        let dry_run = preferences.dry_run.clone();
        let optimize_button = optimize_button.clone();
        preview_switch.connect_active_notify(move |switch| {
            let preview_only = switch.is_active();
            dry_run.set(preview_only);
            optimize_button.set_label(if preview_only { "Preview" } else { "Optimize" });
        });
    }
    page.add(&processing_group);

    dialog.add(&page);
    dialog.present(Some(parent));
}

fn show_shortcuts_dialog(parent: &adw::ApplicationWindow) {
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title("Keyboard Shortcuts");
    dialog.set_search_enabled(false);

    let page = adw::PreferencesPage::builder()
        .title("Shortcuts")
        .icon_name("preferences-desktop-keyboard-shortcuts-symbolic")
        .build();
    let group = adw::PreferencesGroup::builder()
        .title("General")
        .description("Keyboard shortcuts for common actions.")
        .build();

    for (title, accelerator) in [
        ("Add images", "Ctrl+O"),
        ("Add a folder", "Ctrl+Shift+O"),
        ("Optimize / Preview", "Ctrl+Enter"),
        ("Preferences", "Ctrl+,"),
        ("Keyboard shortcuts", "Ctrl+?"),
    ] {
        let row = adw::ActionRow::builder().title(title).build();
        let shortcut = gtk::Label::new(Some(accelerator));
        shortcut.add_css_class("dim-label");
        shortcut.add_css_class("numeric");
        row.add_suffix(&shortcut);
        group.add(&row);
    }

    page.add(&group);
    dialog.add(&page);
    dialog.present(Some(parent));
}

fn show_getting_started_dialog(parent: &adw::ApplicationWindow) {
    // Butter's release notes call out guided onboarding; use an Adwaita
    // carousel so SIOV's quick start feels like a short, native walkthrough.
    let dialog = adw::Dialog::new();
    dialog.set_title("Getting Started");
    dialog.set_content_width(560);
    dialog.set_content_height(500);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 14);
    content.set_margin_top(20);
    content.set_margin_bottom(20);
    content.set_margin_start(24);
    content.set_margin_end(24);

    let carousel = adw::Carousel::new();
    carousel.set_hexpand(true);
    carousel.set_vexpand(true);
    for (icon, title, description) in [
        (
            "image-x-generic-symbolic",
            "Add images",
            "Choose individual PNG images with the plus button in the header bar.",
        ),
        (
            "folder-open-symbolic",
            "Scan a folder",
            "Choose a folder to recursively discover PNG images. Hidden folders are skipped by default.",
        ),
        (
            "edit-find-symbolic",
            "Filter your scan",
            "Use Preferences to include matching paths or exclude folders such as backups and thumbnails.",
        ),
        (
            "emblem-ok-symbolic",
            "Preview or optimize",
            "Preview estimates savings without changing files. Optimize writes an image only when the result is smaller.",
        ),
    ] {
        let page = adw::StatusPage::builder()
            .icon_name(icon)
            .title(title)
            .description(description)
            .build();
        page.set_margin_top(18);
        page.set_margin_bottom(18);
        carousel.append(&page);
    }

    let indicators = adw::CarouselIndicatorDots::new();
    indicators.set_carousel(Some(&carousel));
    indicators.set_halign(gtk::Align::Center);

    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    footer.set_hexpand(true);
    let back_button = gtk::Button::with_label("Back");
    back_button.add_css_class("flat");
    back_button.set_sensitive(false);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let next_button = gtk::Button::with_label("Next");
    next_button.add_css_class("suggested-action");
    footer.append(&back_button);
    footer.append(&spacer);
    footer.append(&next_button);

    let current_page = Rc::new(Cell::new(0_u32));
    {
        let current_page = current_page.clone();
        let back_button = back_button.clone();
        let next_button = next_button.clone();
        carousel.connect_page_changed(move |carousel, index| {
            current_page.set(index);
            back_button.set_sensitive(index > 0);
            next_button.set_label(if index + 1 >= carousel.n_pages() {
                "Done"
            } else {
                "Next"
            });
        });
    }
    {
        let carousel = carousel.clone();
        let current_page = current_page.clone();
        back_button.connect_clicked(move |_| {
            let index = current_page.get();
            if index > 0 {
                let page = carousel.nth_page(index - 1);
                carousel.scroll_to(&page, true);
            }
        });
    }
    {
        let carousel = carousel.clone();
        let current_page = current_page.clone();
        let dialog = dialog.clone();
        next_button.connect_clicked(move |_| {
            let index = current_page.get();
            if index + 1 >= carousel.n_pages() {
                dialog.close();
            } else {
                let page = carousel.nth_page(index + 1);
                carousel.scroll_to(&page, true);
            }
        });
    }

    content.append(&carousel);
    content.append(&indicators);
    content.append(&footer);
    dialog.set_child(Some(&content));
    dialog.present(Some(parent));
}

fn show_about_dialog(parent: &adw::ApplicationWindow) {
    let dialog = adw::AboutDialog::builder()
        .application_name("SIOV")
        .application_icon("image-x-generic-symbolic")
        .developer_name("SIOV Contributors")
        .version(env!("CARGO_PKG_VERSION"))
        .comments("A fast, Rust-native PNG optimizer powered by Oxipng. Images are processed locally, and originals are only replaced when the optimized result is smaller.")
        .website("https://github.com/vyrovix/siov")
        .issue_url(ISSUE_URL)
        .build();
    dialog.set_license_type(gtk::License::Gpl30Only);
    dialog.present(Some(parent));
}

fn register_button_action(
    application: &adw::Application,
    name: &str,
    button: &gtk::Button,
    accelerators: &[&str],
) {
    let action = gio::SimpleAction::new(name, None);
    let button = button.downgrade();
    action.connect_activate(move |_, _| {
        if let Some(button) = button.upgrade() {
            button.emit_clicked();
        }
    });
    application.add_action(&action);
    application.set_accels_for_action(&format!("app.{name}"), accelerators);
}

fn theme_preference_index(preference: ThemePreference) -> u32 {
    match preference {
        ThemePreference::System => 0,
        ThemePreference::Light => 1,
        ThemePreference::Dark => 2,
    }
}

fn theme_preference_from_index(index: u32) -> ThemePreference {
    match index {
        1 => ThemePreference::Light,
        2 => ThemePreference::Dark,
        _ => ThemePreference::System,
    }
}

fn set_theme_preference(preference: ThemePreference) {
    let color_scheme = match preference {
        ThemePreference::System => adw::ColorScheme::PreferLight,
        ThemePreference::Light => adw::ColorScheme::ForceLight,
        ThemePreference::Dark => adw::ColorScheme::ForceDark,
    };
    adw::StyleManager::default().set_color_scheme(color_scheme);
}

fn theme_preference_path() -> Option<std::path::PathBuf> {
    let config_dir = env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config")))?;
    Some(config_dir.join("siov").join("appearance"))
}

fn load_theme_preference() -> Option<ThemePreference> {
    let preference = fs::read_to_string(theme_preference_path()?).ok()?;
    match preference.trim() {
        "system" => Some(ThemePreference::System),
        "light" => Some(ThemePreference::Light),
        "dark" => Some(ThemePreference::Dark),
        _ => None,
    }
}

fn save_theme_preference(preference: ThemePreference) {
    let Some(path) = theme_preference_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let value = match preference {
        ThemePreference::System => "system\n",
        ThemePreference::Light => "light\n",
        ThemePreference::Dark => "dark\n",
    };
    let _ = fs::write(path, value);
}

fn apply_saved_theme_preference() {
    set_theme_preference(load_theme_preference().unwrap_or_default());
}

fn install_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_data(
        ".siov-page { background: transparent; }\
         .list-panel { border-radius: 12px; }\
         .table-heading { font-size: 9pt; font-weight: 700; }\
         .file-row-cell { padding-top: 11px; padding-bottom: 11px; border-bottom: 1px solid alpha(@borders, 0.55); }\
         .file-name { font-weight: 600; }\
         .file-path { font-size: 9pt; }\
         .metric-card { padding: 11px 13px; }\
         .metric-label { font-size: 8pt; font-weight: 700; }\
         .metric-value { font-size: 14pt; font-weight: 650; }\
         .status-label { font-weight: 600; }",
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
    label.add_css_class("dim-label");
    label
}

fn metric_card(title: &str, initial_value: &str) -> (gtk::Box, gtk::Label) {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.add_css_class("card");
    card.add_css_class("metric-card");
    let heading = gtk::Label::new(Some(title));
    heading.set_halign(gtk::Align::Start);
    heading.add_css_class("metric-label");
    heading.add_css_class("dim-label");
    let value = gtk::Label::new(Some(initial_value));
    value.set_halign(gtk::Align::Start);
    value.add_css_class("metric-value");
    card.append(&heading);
    card.append(&value);
    (card, value)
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
    empty_state: &adw::StatusPage,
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
    empty_state: &adw::StatusPage,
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
    file_path.add_css_class("dim-label");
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
