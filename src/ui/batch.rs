//! Batch mode: mark several cells, launch them together in tmux. Also the
//! NET/STATUS meter shown in the footer.
//! Mirrors drako's ui/batch_mode.go, ui/batch_view.go, app.go runBatch.

use ratatui::style::Style;

use super::compose::{Block, styled};
use super::styles::Styles;
use super::{App, Mode};
use crate::config::{CommandItem, Config};
use crate::core::exec::find_command_by_name;
use crate::core::net::{TrafficMeter, check_network_status, format_traffic};
use crate::multiplex::{self, MAX_COMMANDS};

#[derive(Debug, Default)]
pub struct BatchState {
    pub marked: Vec<String>, // cell/item names
    /// Scopes the mark set to the open folder's items: an inside batch never
    /// mixes with grid cells, and vice versa.
    pub dropdown: bool,
}

/// The rendered NET/STATUS strings, fed by the traffic meter.
pub struct NetStatus {
    pub online: String,
    pub traffic: String,
    online_ok: bool,
    meter: TrafficMeter,
    networks: sysinfo::Networks,
}

impl NetStatus {
    pub fn new() -> NetStatus {
        NetStatus {
            online: "checking...".into(),
            traffic: "calculating...".into(),
            online_ok: false,
            meter: TrafficMeter::new(7.5),
            networks: sysinfo::Networks::new(),
        }
    }

    /// One 2500ms tick: sample counters, derive rate + online strings.
    pub fn sample(&mut self, _styles: &Styles) {
        let status = check_network_status(&mut self.networks);
        self.meter.sample(status.bytes_sent, status.bytes_recv, status.time);

        let mut is_active = false;
        self.traffic = if self.meter.samples() <= 1 {
            "calculating...".into()
        } else {
            match self.meter.rates() {
                None => "---".into(),
                Some((sent_bps, recv_bps)) => {
                    if sent_bps > 2.0 * 1024.0 || recv_bps > 2.0 * 1024.0 {
                        is_active = true;
                    }
                    format!("↓ {} ↑ {}", format_traffic(recv_bps), format_traffic(sent_bps))
                }
            }
        };
        self.online_ok = status.online;
        self.online = if status.online {
            if is_active { "online (active)".into() } else { "online (idle)".into() }
        } else {
            "offline".into()
        };
    }

    pub fn online_style(&self, styles: &Styles) -> Style {
        if self.online_ok { styles.online } else { styles.offline }
    }

    pub fn traffic_style(&self, styles: &Styles) -> Style {
        styles.theme_name
    }
}

impl Default for NetStatus {
    fn default() -> Self {
        Self::new()
    }
}

/// The single availability check for every batch entry point. Glassroot
/// never offers batch: a batch hands the guest a full tmux session.
fn batch_gate(app: &mut App) -> bool {
    if app.glassroot {
        app.set_profile_status("Batch unavailable here", false);
        return false;
    }
    if crate::core::exec::look_path("tmux").is_none() {
        app.set_profile_status("Batch needs tmux installed", false);
        return false;
    }
    true
}

/// Gate and switch into batch mode with an empty mark set.
pub fn enter_batch_mode(app: &mut App) {
    if !batch_gate(app) {
        return;
    }
    app.batch = BatchState::default();
    app.mode = Mode::Batch;
}

/// Start marking the open folder's items; the mode stays Dropdown — marking
/// is a property of the mark set, not a new mode.
pub fn enter_dropdown_batch(app: &mut App) {
    if !batch_gate(app) {
        return;
    }
    app.batch = BatchState { dropdown: true, ..Default::default() };
}

/// Whether a grid cell can join a batch: a direct, non-empty command.
/// Folder cells and platform-empty cells stay out.
fn markable(config: &Config, name: &str) -> bool {
    matches!(find_command_by_name(config, name), Some((parent, None)) if !parent.command.is_empty())
}

fn toggle_mark(app: &mut App, name: String) {
    if let Some(pos) = app.batch.marked.iter().position(|m| *m == name) {
        app.batch.marked.remove(pos);
        return;
    }
    if app.batch.marked.len() >= MAX_COMMANDS {
        app.set_profile_status("Batch is full (9 max)", false);
        return;
    }
    app.batch.marked.push(name);
}

/// Consume a key while a dropdown batch is active; false hands the key back
/// for the dropdown's normal behavior (navigation, digit jumps, explain).
pub fn update_dropdown_marking(app: &mut App, key: &str) -> bool {
    match key {
        " " => {
            let Some(item) = app.dropdown.items.get(app.dropdown.selected_idx).cloned() else {
                return true;
            };
            if item.command.is_empty() {
                app.set_profile_status("Item not batchable", false);
                return true;
            }
            toggle_mark(app, item.name);
            true
        }
        "enter" => {
            let names: Vec<String> = app
                .dropdown
                .items
                .iter()
                .filter(|i| app.batch.marked.contains(&i.name))
                .map(|i| i.name.clone())
                .collect();
            if names.is_empty() {
                app.set_profile_status("Nothing marked", false);
                return true;
            }
            app.selected_batch = names;
            true
        }
        "esc" => {
            // End marking, keep the dropdown open; the next esc closes it.
            app.batch = BatchState::default();
            true
        }
        _ => false,
    }
}

/// Batch-mode keys: navigation as usual; Space toggles the cursor cell's
/// mark, Enter launches everything marked, Esc cancels.
pub fn update(app: &mut App, key: &str) {
    // Quick navigation works exactly like grid mode: digits jump the cursor.
    if let Some(digit) = key.chars().next().filter(|c| ('1'..='9').contains(c))
        && key.len() == 1
    {
        super::grid::quick_nav(app, digit as usize - '1' as usize);
        return;
    }
    app.quicknav_deadline = None;

    let keys = app.config.keys.clone();
    match key {
        "esc" => {
            app.batch = BatchState::default();
            app.mode = Mode::Grid;
        }
        "ctrl+c" => app.quitting = true,
        " " => {
            let name = app
                .grid
                .get(app.cursor_row)
                .and_then(|r| r.get(app.cursor_col))
                .cloned()
                .unwrap_or_default();
            if name.is_empty() || !markable(&app.config, &name) {
                app.set_profile_status("Cell not batchable", false);
                return;
            }
            toggle_mark(app, name);
        }
        "enter" => {
            let names = marked_in_grid_order(app);
            if names.is_empty() {
                app.set_profile_status("Nothing marked", false);
                return;
            }
            app.selected_batch = names;
        }
        k if keys.nav_up.iter().any(|n| n == k) => cursor(app, -1, 0),
        k if keys.nav_down.iter().any(|n| n == k) => cursor(app, 1, 0),
        k if keys.nav_left.iter().any(|n| n == k) => cursor(app, 0, -1),
        k if keys.nav_right.iter().any(|n| n == k) => cursor(app, 0, 1),
        _ => {}
    }
}

fn cursor(app: &mut App, row_dir: i64, col_dir: i64) {
    let (r, c) = super::nav::move_cursor(&app.grid, app.cursor_row, app.cursor_col, row_dir, col_dir);
    app.cursor_row = r;
    app.cursor_col = c;
}

/// The marked cells in row-major grid order, so the launch layout matches
/// what the user sees, not the order they marked in.
fn marked_in_grid_order(app: &App) -> Vec<String> {
    let mut names = Vec::new();
    for row in &app.grid {
        for name in row {
            if !name.is_empty() && app.batch.marked.contains(name) {
                names.push(name.clone());
            }
        }
    }
    names
}

/// The mark glyph for a grid cell: ◉ marked, ○ markable, nothing for cells
/// a batch can't include.
pub fn cell_prefix(app: &App, name: &str) -> String {
    if app.mode != Mode::Batch || name.is_empty() || !markable(&app.config, name) {
        return String::new();
    }
    if app.batch.marked.iter().any(|m| m == name) { "◉ ".into() } else { "○ ".into() }
}

/// cell_prefix's dropdown twin: mark glyphs for the folder's items while a
/// dropdown batch is active, nothing otherwise.
pub fn item_mark_prefix(app: &App, item: &CommandItem) -> String {
    if !app.batch.dropdown || item.command.is_empty() {
        return String::new();
    }
    if app.batch.marked.contains(&item.name) { "◉ ".into() } else { "○ ".into() }
}

/// Replaces the profile counter while marking.
pub fn render_batch_counter(app: &App) -> Block {
    vec![styled(format!("[ BATCH {}/{MAX_COMMANDS} ]", app.batch.marked.len()), app.styles.title)]
}

pub fn batch_help_text(app: &App) -> String {
    format!("Batch | Space: Mark, Enter: Launch {}, Esc: Cancel", app.batch.marked.len())
}

/// Hand the terminal to one tmux session running every marked cell
/// (drako's app.go runBatch).
pub fn run_batch_launch(names: &[String], config: &Config, active_profile: &str) {
    // Batch mode drives tmux, which has no Windows build.
    if cfg!(windows) {
        println!("Batch launch needs tmux and is not available on Windows yet.");
        crate::core::exec::pause("\nPress any key to return to the application.");
        return;
    }

    let mut cmds = Vec::new();
    for name in names {
        let Some((parent, item)) = find_command_by_name(config, name) else {
            log::info!("batch: skipping {name:?} (not found)");
            continue;
        };
        // A name resolves to either a grid cell or a dropdown item; both
        // launch the same way, from their own command string and flags.
        let (command, auto_close) = match item {
            Some(item) => (&item.command, item.auto_close_execution),
            None => (&parent.command, parent.auto_close_execution),
        };
        if command.is_empty() {
            log::info!("batch: skipping {name:?} (no command)");
            continue;
        }
        cmds.push(multiplex::Command {
            name: name.clone(),
            script: command.clone(),
            shell: config.default_shell.clone(),
            keep_open: auto_close == Some(false),
        });
    }
    if cmds.is_empty() {
        return;
    }

    let script_dir = std::env::temp_dir().join(format!("rako-batch-{}", std::process::id()));
    let session = format!(
        "rako-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    );
    let inside_tmux = std::env::var("TMUX").map(|v| !v.is_empty()).unwrap_or(false);
    let plan = match multiplex::plan(&session, &cmds, inside_tmux, &script_dir) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("batch launch failed: {e}");
            return;
        }
    };

    for c in &cmds {
        crate::core::history::log_execution(&c.name, &format!("batch: {}", c.script));
    }

    let base: Vec<(String, String)> = std::env::vars().collect();
    let env = crate::core::env::command_env(&base, &config.env_whitelist, active_profile);
    if let Err(e) = multiplex::run(&plan, &script_dir, &env) {
        eprintln!("batch launch failed: {e}");
        crate::core::exec::pause("\nPress any key to return to the application.");
        return;
    }

    // A detached session is still alive — tell the user how to get back in.
    let session_alive = std::process::Command::new("tmux")
        .args(["has-session", "-t", &session])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if plan.attach && session_alive {
        crate::core::exec::pause(&format!(
            "\nBatch session still running: tmux attach -t {session}\nPress any key to return to rako."
        ));
    }
}
