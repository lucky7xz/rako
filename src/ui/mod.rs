//! The rako TUI: a mutable App stepped by a crossterm event loop and drawn
//! immediate-mode with ratatui. State shape mirrors drako's ui.Model; the
//! Elm loop becomes handle_key(&mut self) + draw(&self).

pub mod batch;
pub mod clipboard;
pub mod compose;
pub mod dropdown;
pub mod glassroot;
pub mod grid;
pub mod info;
pub mod inventory;
pub mod layout;
pub mod locked;
pub mod nav;
pub mod path;
pub mod styles;

use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::config::load::{load_config, reload_config};
use crate::config::pivot::{delete_pivot, write_pivot_locked};
use crate::config::rescue::rescue_config;
use crate::config::{CommandItem, Config, ConfigBundle, ProfileInfo, ProfileParseError, grid::build_grid};
use crate::profiles::normalize_name;

pub const PROFILE_STATUS_DURATION: Duration = Duration::from_secs(3);
pub const QUICKNAV_WINDOW: Duration = Duration::from_millis(500);
pub const LEADER_WINDOW: Duration = Duration::from_millis(500);
const DEFAULT_LOCK_TIMEOUT_MINUTES: u64 = 5;
const DEFAULT_LOCK_PUMP_GOAL: i64 = 6;
const SPINNER_FRAMES: [&str; 4] = ["|", "/", "-", "\\"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Grid,
    Path,
    Child,
    Inventory,
    Dropdown,
    Info,
    Locked,
    Batch,
}

/// What the TUI session ended with; the outer loop dispatches it. Launches
/// carry the effective config and active profile they were made under.
#[derive(Debug)]
pub enum Outcome {
    Quit(i32),
    Selected { name: String, config: Box<Config>, active_profile: String },
    Batch { names: Vec<String>, config: Box<Config>, active_profile: String },
}

/// Content of the info/error popup.
#[derive(Debug, Clone, Default)]
pub struct DetailState {
    pub title: String,
    pub key_label: String,
    pub value: String,
    pub description: String,
    pub meta: Vec<(String, String)>,
}

/// An open dropdown: the owning grid cell, its items, and the selection.
#[derive(Debug, Default)]
pub struct DropdownState {
    pub row: usize,
    pub col: usize,
    pub selected_idx: usize,
    pub items: Vec<CommandItem>,
}

/// Idle auto-lock plus the pump-to-unlock slider.
#[derive(Debug)]
pub struct LockState {
    pub last_activity: Instant,
    pub timeout_mins: u64,
    pub mode_before: Mode,
    pub progress: i64,
    pub pump_goal: i64,
    pub last_direction: i64,
}

/// Profile lifecycle: discovered profiles, the active one, pivot pinning,
/// the transient status message, and the broken-profile error queue.
#[derive(Debug, Default)]
pub struct ProfileState {
    pub base: Config,
    pub profiles: Vec<ProfileInfo>,
    pub active_index: usize,
    pub config_dir: std::path::PathBuf,
    pub pivot_name: String,
    pub locked: bool,
    pub status_message: String,
    pub status_positive: bool,
    pub status_deadline: Option<Instant>,
    pub pending_errors: Vec<ProfileParseError>,
    pub error_queue_active: bool,
    pub acknowledged: Vec<String>,
    /// The profile the user explicitly switched to this session; reloads
    /// re-select it (unless a pivot lock wins).
    pub session_profile: String,
}

pub struct App {
    pub selected: Option<String>,
    pub selected_batch: Vec<String>,
    pub quitting: bool,
    pub exit_code: i32,
    pub glassroot: bool,
    pub config: Config,

    pub mode: Mode,
    pub previous_mode: Mode,
    pub term_w: u16,
    pub term_h: u16,

    pub styles: styles::Styles,
    pub spinner_frame: usize,
    spinner_last: Instant,

    pub grid: Vec<Vec<String>>,
    pub cursor_row: usize,
    pub cursor_col: usize,
    pub quicknav_deadline: Option<Instant>,
    pub leader_deadline: Option<Instant>,

    pub dropdown: DropdownState,
    pub lock: LockState,
    pub net: batch::NetStatus,
    pub profile: ProfileState,
    pub path: path::PathModel,
    pub inventory: inventory::InventoryModel,
    pub batch: batch::BatchState,

    pub active_detail: Option<DetailState>,

    net_last: Instant,
    lock_last_check: Instant,
    watcher: Option<path::ConfigWatcher>,
}

impl App {
    /// A bare App for unit tests: no config dir, no terminal, no watcher.
    #[cfg(test)]
    pub fn new_for_tests() -> App {
        let now = Instant::now();
        App {
            selected: None,
            selected_batch: Vec::new(),
            quitting: false,
            exit_code: 0,
            glassroot: false,
            config: Config::default(),
            mode: Mode::Grid,
            previous_mode: Mode::Grid,
            term_w: 0,
            term_h: 0,
            styles: styles::Styles::default(),
            spinner_frame: 0,
            spinner_last: now,
            grid: Vec::new(),
            cursor_row: 0,
            cursor_col: 0,
            quicknav_deadline: None,
            leader_deadline: None,
            dropdown: DropdownState::default(),
            lock: LockState {
                last_activity: now,
                timeout_mins: DEFAULT_LOCK_TIMEOUT_MINUTES,
                mode_before: Mode::Grid,
                progress: 0,
                pump_goal: DEFAULT_LOCK_PUMP_GOAL,
                last_direction: 0,
            },
            net: batch::NetStatus::new(),
            profile: ProfileState::default(),
            path: path::PathModel::new("/tmp".into()),
            inventory: inventory::InventoryModel::default(),
            batch: batch::BatchState::default(),
            active_detail: None,
            net_last: now,
            lock_last_check: now,
            watcher: None,
        }
    }

    fn new(glassroot: bool) -> Result<App, i32> {
        let cwd = std::env::current_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "could not get path".into());

        let bundle = match load_config(None) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("rako: {e}");
                return Err(1);
            }
        };
        if glassroot && glassroot::rejects_bundle(&bundle) {
            // Glassroot never exposes TOML contents or Rescue Mode.
            return Err(1);
        }

        let now = Instant::now();
        let mut app = App {
            selected: None,
            selected_batch: Vec::new(),
            quitting: false,
            exit_code: 0,
            glassroot,
            config: Config::default(),
            mode: Mode::Grid,
            previous_mode: Mode::Grid,
            term_w: 0,
            term_h: 0,
            styles: styles::Styles::default(),
            spinner_frame: 0,
            spinner_last: now,
            grid: Vec::new(),
            cursor_row: 0,
            cursor_col: 0,
            quicknav_deadline: None,
            leader_deadline: None,
            dropdown: DropdownState::default(),
            lock: LockState {
                last_activity: now,
                timeout_mins: DEFAULT_LOCK_TIMEOUT_MINUTES,
                mode_before: Mode::Grid,
                progress: 0,
                pump_goal: DEFAULT_LOCK_PUMP_GOAL,
                last_direction: 0,
            },
            net: batch::NetStatus::new(),
            profile: ProfileState::default(),
            path: path::PathModel::new(cwd),
            inventory: inventory::InventoryModel::default(),
            batch: batch::BatchState::default(),
            active_detail: None,
            net_last: now - Duration::from_secs(10),
            lock_last_check: now,
            watcher: path::ConfigWatcher::start(),
        };
        app.apply_bundle(bundle.clone());
        if !bundle.broken.is_empty() {
            app.profile.pending_errors.extend(bundle.broken);
            app.profile.error_queue_active = true;
            app.present_next_broken_profile();
        } else if !bundle.dropped_profile.is_empty() {
            app.present_dropped_profile_note(&bundle.dropped_profile);
        }
        Ok(app)
    }

    pub fn apply_config(&mut self, cfg: Config) {
        self.styles = styles::build_styles(&cfg);
        self.grid = build_grid(&cfg);
        self.clamp_cursor();
        self.lock.timeout_mins = match cfg.lock_timeout_minutes {
            Some(mins) if mins > 0 => mins as u64,
            _ => DEFAULT_LOCK_TIMEOUT_MINUTES,
        };
        if self.lock.pump_goal <= 0 {
            self.lock.pump_goal = DEFAULT_LOCK_PUMP_GOAL;
        }
        self.config = cfg;
    }

    pub fn apply_bundle(&mut self, bundle: ConfigBundle) {
        self.profile.base = bundle.base;
        self.profile.active_index =
            if bundle.active_index < bundle.profiles.len() { bundle.active_index } else { 0 };
        self.profile.profiles = bundle.profiles;
        self.apply_config(bundle.config);
        self.profile.config_dir = bundle.config_dir;
        self.profile.locked = !bundle.locked_name.trim().is_empty();
        self.profile.pivot_name = bundle.locked_name;
    }

    /// Pull the cursor back inside the grid after a shape change.
    fn clamp_cursor(&mut self) {
        if self.grid.is_empty() {
            return;
        }
        self.cursor_row = self.cursor_row.min(self.grid.len() - 1);
        if !self.grid[0].is_empty() {
            self.cursor_col = self.cursor_col.min(self.grid[0].len() - 1);
        }
    }

    /// Display name of the active profile ("Rescue" when none).
    pub fn active_name(&self) -> String {
        if self.profile.profiles.is_empty() {
            return "Rescue".into();
        }
        let idx = self.profile.active_index.min(self.profile.profiles.len() - 1);
        let name = self.profile.profiles[idx].name.trim();
        if name.is_empty() { "Rescue".into() } else { name.to_string() }
    }

    /// Name exported to spawned commands as RAKO_PROFILE ("" when no
    /// profiles are loaded).
    pub fn active_profile_name(&self) -> String {
        if self.profile.active_index < self.profile.profiles.len() {
            self.profile.profiles[self.profile.active_index].name.clone()
        } else {
            String::new()
        }
    }

    pub fn set_profile_status(&mut self, message: &str, positive: bool) {
        self.profile.status_message = message.to_string();
        self.profile.status_positive = positive;
        self.profile.status_deadline = if message.trim().is_empty() {
            None
        } else {
            Some(Instant::now() + PROFILE_STATUS_DURATION)
        };
    }

    /// Pop the next pending broken-profile error into the info popup; when
    /// the queue is exhausted after being active, drop into Rescue Mode.
    pub fn present_next_broken_profile(&mut self) {
        while let Some(e) = self.profile.pending_errors.first() {
            if self.profile.acknowledged.contains(&e.path) {
                self.profile.pending_errors.remove(0);
            } else {
                break;
            }
        }

        if self.profile.pending_errors.is_empty() {
            if self.profile.error_queue_active {
                let mut cfg = rescue_config();
                cfg.apply_defaults();
                self.apply_config(cfg);
            }
            self.mode = Mode::Grid;
            self.active_detail = None;
            self.profile.error_queue_active = false;
            return;
        }

        let e = self.profile.pending_errors.remove(0);
        self.profile.acknowledged.push(e.path.clone());
        if self.mode != Mode::Info {
            self.previous_mode = self.mode;
        }

        let mut desc = String::from("This profile has an error and was hidden from selection.\n\n");
        if e.name == crate::paths::CONFIG_FILE_NAME || e.path.ends_with(crate::paths::CONFIG_FILE_NAME) {
            desc = "If your config.toml is invalid, **Rescue Mode** can be helpful.\n\
                    **Warning:** Default keybindings are in effect. Your custom keys may not work (since the config.toml which stores them is invalid).\n\n\
                    Available Actions:\n\
                    • **Edit Config**: Open the config.toml in your default editor and fix the syntax error.\n\
                    • **Reset Config**: The command `rako purge --config` will delete the config.toml. Rako reinstantiates it with default settings.\n\
                    • **Documentation**: View default controls on Documentation website.\n\n\
                    • **Exit Rescue Mode**: You can still keep using rako by exiting rescue mode (the button on the bottom, the error will keep showing up though)."
                .to_string();
        } else {
            desc.push_str("The file has a TOML syntax error. Either fix the syntax error or move/delete the file via Inventory (i).\n\n");
        }
        desc.push_str("Press any key to continue to the next error, or 'y' to copy error details to clipboard.");

        self.active_detail = Some(DetailState {
            title: format!("Profile error: {}", e.name),
            key_label: "Error".into(),
            value: format!("Path: {}\nError: {}", e.path, e.err.trim()),
            description: desc,
            meta: vec![("CWD".into(), self.profile.config_dir.to_string_lossy().into_owned())],
        });
        self.mode = Mode::Info;
    }

    /// One-time overlay explaining that the active profile vanished, which
    /// is why rako just dropped into Rescue Mode.
    pub fn present_dropped_profile_note(&mut self, name: &str) {
        self.previous_mode = Mode::Grid;
        self.profile.error_queue_active = false;
        self.active_detail = Some(DetailState {
            title: "Profile no longer available".into(),
            key_label: "Profile".into(),
            value: name.to_string(),
            description: "This profile is no longer available — it was deleted or moved to \
                          the inventory. rako has dropped into Rescue Mode (any lock on it has been \
                          cleared).\n\n\
                          To get back to work:\n\
                          • Inventory (i): equip a profile.\n\
                          • Cycle (o / p): jump to a still-equipped profile.\n\
                          • Exit Rescue Mode: the button at the bottom of the grid.\n\n\
                          Press any key to dismiss."
                .into(),
            meta: vec![("CWD".into(), self.profile.config_dir.to_string_lossy().into_owned())],
        });
        self.mode = Mode::Info;
    }

    pub fn toggle_profile_lock(&mut self) {
        if self.profile.config_dir.as_os_str().is_empty() {
            self.set_profile_status("Pivot unavailable", false);
            return;
        }
        let current = self.active_name();
        let same = self.profile.locked
            && normalize_name(&self.profile.pivot_name) == normalize_name(&current)
            && !self.profile.pivot_name.is_empty();

        let result = if same {
            delete_pivot(&self.profile.config_dir).map(|()| {
                self.profile.locked = false;
                self.profile.pivot_name.clear();
                ("Pivot cleared".to_string(), false)
            })
        } else {
            write_pivot_locked(&self.profile.config_dir, &current).map(|()| {
                self.profile.locked = true;
                self.profile.pivot_name = current.clone();
                (format!("Pinned {current}"), true)
            })
        };
        match result {
            Ok((msg, positive)) => self.set_profile_status(&msg, positive),
            Err(e) => {
                log::warn!("pivot update failed: {e}");
                self.set_profile_status("Pivot error", false);
            }
        }
    }

    pub fn switch_to_profile_index(&mut self, target: usize) -> bool {
        if self.profile.profiles.is_empty() {
            return false;
        }
        let target = target % self.profile.profiles.len();
        let selected = self.profile.profiles[target].clone();
        if !std::path::Path::new(&selected.path).exists() {
            log::info!("skipping missing profile: {}", selected.path);
            return false;
        }
        self.profile.active_index = target;
        self.profile.session_profile = selected.name.clone();
        let cfg = crate::config::discover::apply_profile_overlay(&self.profile.base, &selected.profile);
        self.apply_config(cfg);
        true
    }

    pub fn handle_profile_cycle(&mut self, direction: i64) {
        let total = self.profile.profiles.len() as i64;
        if total <= 1 {
            return;
        }
        let current = self.profile.active_index as i64;
        for i in 1..=total {
            let target = nav::next_profile_index(current, direction * i, total);
            if self.switch_to_profile_index(target) {
                return;
            }
        }
    }

    pub fn enter_locked_mode(&mut self) {
        if self.mode != Mode::Locked {
            self.lock.mode_before = self.mode;
        }
        self.mode = Mode::Locked;
        self.lock.progress = 0;
        self.lock.last_direction = 0;
    }

    pub fn exit_locked_mode(&mut self) {
        if self.mode == Mode::Locked {
            self.mode = self.lock.mode_before;
        }
        self.lock.last_activity = Instant::now();
        self.lock.progress = 0;
        self.lock.last_direction = 0;
    }

    /// Advance the unlock slider for one keypress: alternating directions
    /// fill it, repeating a direction drains it. True when the goal is hit.
    pub fn pump(&mut self, dir: i64) -> bool {
        if self.lock.last_direction == dir {
            if self.lock.progress > 0 {
                self.lock.progress -= 1;
            }
            return false;
        }
        self.lock.last_direction = dir;
        if self.lock.progress < self.lock.pump_goal {
            self.lock.progress += 1;
        }
        self.lock.progress >= self.lock.pump_goal
    }

    /// Reload the bundle (config edit, inventory change, rescue exit).
    pub fn reload_bundle(&mut self) {
        match reload_config(&self.profile.session_profile) {
            Err(e) => {
                log::warn!("config reload failed: {e}");
                self.set_profile_status("Config reload failed", false);
            }
            Ok(bundle) => {
                if self.glassroot && glassroot::rejects_bundle(&bundle) {
                    self.fail_glassroot();
                    return;
                }
                self.apply_bundle(bundle.clone());
                if !bundle.broken.is_empty() {
                    self.profile.pending_errors.extend(bundle.broken);
                    self.profile.error_queue_active = true;
                    self.present_next_broken_profile();
                } else if !bundle.dropped_profile.is_empty() {
                    self.present_dropped_profile_note(&bundle.dropped_profile);
                } else {
                    self.mode = Mode::Grid;
                }
            }
        }
    }

    /// Glassroot policy: end the session quietly instead of exposing rescue.
    pub fn fail_glassroot(&mut self) {
        self.quitting = true;
        self.exit_code = 1;
    }

    fn done(&self) -> bool {
        self.quitting || self.selected.is_some() || !self.selected_batch.is_empty()
    }

    /// Per-loop timer maintenance (the tea.Tick equivalents).
    fn tick(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.spinner_last) >= Duration::from_millis(100) {
            self.spinner_frame = (self.spinner_frame + 1) % SPINNER_FRAMES.len();
            self.spinner_last = now;
        }
        if self.quicknav_deadline.is_some_and(|d| now >= d) {
            self.quicknav_deadline = None;
        }
        if self.leader_deadline.is_some_and(|d| now >= d) {
            self.leader_deadline = None;
        }
        if self.profile.status_deadline.is_some_and(|d| now >= d) {
            self.profile.status_deadline = None;
            self.profile.status_message.clear();
        }
        if now.duration_since(self.net_last) >= Duration::from_millis(2500) {
            self.net.sample(&self.styles);
            self.net_last = now;
        }
        if now.duration_since(self.lock_last_check) >= Duration::from_secs(30) {
            self.lock_last_check = now;
            let auto = self.config.auto_lock_enabled.unwrap_or(true);
            if auto && self.mode != Mode::Locked && self.lock.timeout_mins > 0 {
                let elapsed = now.duration_since(self.lock.last_activity);
                if elapsed >= Duration::from_secs(self.lock.timeout_mins * 60) {
                    log::info!("auto-locking after {elapsed:?} of inactivity");
                    self.enter_locked_mode();
                }
            }
        }
        // Config-dir watcher: any *.toml change reloads the bundle.
        if let Some(w) = &self.watcher
            && w.changed()
        {
            self.reload_bundle();
        }
    }

    pub fn spinner_view(&self) -> &'static str {
        SPINNER_FRAMES[self.spinner_frame]
    }

    /// The main key dispatch (the tea.KeyMsg switch).
    fn handle_key(&mut self, key: &str) {
        log::info!("key pressed: {key:?}");

        // Global emergency exit (works even in locked mode).
        if key == "ctrl+c" {
            self.quitting = true;
            return;
        }
        if self.mode != Mode::Locked {
            self.lock.last_activity = Instant::now();
        }
        if self.mode == Mode::Locked {
            locked::update(self, key);
            return;
        }
        // Glassroot gatekeeper: restricted keys are no-ops.
        if glassroot::blocks_key(self, key) {
            return;
        }
        if key == self.config.keys.lock {
            self.toggle_profile_lock();
            return;
        }
        if matches!(self.mode, Mode::Grid | Mode::Child) {
            if let Some(target) = profile_switch_target(key, &self.config.numb_modifier) {
                if target < self.profile.profiles.len() {
                    self.switch_to_profile_index(target);
                }
                return;
            }
            if key == self.config.keys.profile_prev {
                self.handle_profile_cycle(-1);
                return;
            }
            if key == self.config.keys.profile_next {
                self.handle_profile_cycle(1);
                return;
            }
        }
        match self.mode {
            Mode::Grid => grid::update(self, key),
            Mode::Path => path::update_path_mode(self, key),
            Mode::Child => path::update_child_mode(self, key),
            Mode::Inventory => inventory::update(self, key),
            Mode::Dropdown => dropdown::update(self, key),
            Mode::Info => info::update(self, key),
            Mode::Batch => batch::update(self, key),
            Mode::Locked => unreachable!(),
        }
    }

    fn draw_frame(&self, frame: &mut ratatui::Frame) {
        render_centered(frame, self.view());

        // True overlays paint on top of the base view after it is rendered.
        if self.mode == Mode::Dropdown {
            let popup = dropdown::render_dropdown_popup(self);
            let rect = centered_rect(frame.area(), &popup);
            frame.render_widget(ratatui::widgets::Clear, rect);
            frame.render_widget(
                ratatui::widgets::Paragraph::new(ratatui::text::Text::from(popup)),
                rect,
            );
        }
    }

    /// The full-screen view for the current mode (the tea View dispatch).
    fn view(&self) -> compose::Block {
        if self.term_w == 0 {
            return vec![compose::plain("Initializing...")];
        }
        let (too_small, req_w, req_h) = grid::below_minimum(self);
        if too_small {
            return grid::render_size_overlay(self, req_w, req_h);
        }
        match self.mode {
            Mode::Locked => locked::view(self),
            Mode::Inventory => inventory::view(self),
            Mode::Info => info::view(self),
            // Dropdown renders the grid as its base; draw_frame paints the
            // popup over it.
            _ => grid::view_main(self),
        }
    }
}

/// Center a composed block inside the terminal (lipgloss.Place).
fn render_centered(frame: &mut ratatui::Frame, block: compose::Block) {
    let rect = centered_rect(frame.area(), &block);
    frame.render_widget(ratatui::widgets::Paragraph::new(ratatui::text::Text::from(block)), rect);
}

fn centered_rect(area: ratatui::layout::Rect, block: &compose::Block) -> ratatui::layout::Rect {
    let w = compose::block_width(block) as u16;
    let h = block.len() as u16;
    ratatui::layout::Rect {
        x: area.x + area.width.saturating_sub(w) / 2,
        y: area.y + area.height.saturating_sub(h) / 2,
        width: w.min(area.width),
        height: h.min(area.height),
    }
}

/// The bubbletea-style string for a crossterm key event ("a", "ctrl+c",
/// "alt+1", "tab", "esc", "enter", " ", "up"...).
pub fn key_string(ev: &KeyEvent) -> Option<String> {
    if ev.kind == KeyEventKind::Release {
        return None;
    }
    let base = match ev.code {
        KeyCode::Char(' ') => " ".to_string(),
        KeyCode::Char(c) => c.to_string(),
        KeyCode::Up => "up".into(),
        KeyCode::Down => "down".into(),
        KeyCode::Left => "left".into(),
        KeyCode::Right => "right".into(),
        KeyCode::Enter => "enter".into(),
        KeyCode::Esc => "esc".into(),
        KeyCode::Tab => "tab".into(),
        KeyCode::Backspace => "backspace".into(),
        KeyCode::Delete => "delete".into(),
        KeyCode::Home => "home".into(),
        KeyCode::End => "end".into(),
        _ => return None,
    };
    let mut out = String::new();
    if ev.modifiers.contains(KeyModifiers::CONTROL) {
        out.push_str("ctrl+");
    }
    if ev.modifiers.contains(KeyModifiers::ALT) {
        out.push_str("alt+");
    }
    out.push_str(&base);
    Some(out)
}

/// Modifier + 1-9 profile switch: the 0-based index when matched.
pub fn profile_switch_target(key: &str, modifier: &str) -> Option<usize> {
    let rest = key.strip_prefix(&format!("{modifier}+"))?;
    let digit = rest.chars().next().filter(|c| ('1'..='9').contains(c))?;
    (rest.len() == 1).then(|| digit as usize - '1' as usize)
}

/// Run one TUI session: set up the terminal, drive the loop until the app
/// is done, restore the terminal, and report the outcome.
pub fn run_tui(glassroot: bool) -> std::io::Result<Outcome> {
    let mut app = match App::new(glassroot) {
        Ok(app) => app,
        Err(code) => return Ok(Outcome::Quit(code)),
    };

    crossterm::terminal::enable_raw_mode()?;
    crossterm::execute!(std::io::stdout(), crossterm::terminal::EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(std::io::stdout()))?;

    let result = run_loop(&mut app, &mut terminal);

    crossterm::execute!(std::io::stdout(), crossterm::terminal::LeaveAlternateScreen)?;
    crossterm::terminal::disable_raw_mode()?;
    result?;

    Ok(if let Some(name) = app.selected.take() {
        Outcome::Selected {
            name,
            config: Box::new(app.config.clone()),
            active_profile: app.active_profile_name(),
        }
    } else if !app.selected_batch.is_empty() {
        Outcome::Batch {
            names: std::mem::take(&mut app.selected_batch),
            config: Box::new(app.config.clone()),
            active_profile: app.active_profile_name(),
        }
    } else {
        Outcome::Quit(app.exit_code)
    })
}

fn run_loop(
    app: &mut App,
    terminal: &mut Terminal<CrosstermBackend<std::io::Stdout>>,
) -> std::io::Result<()> {
    while !app.done() {
        let size = terminal.size()?;
        app.term_w = size.width;
        app.term_h = size.height;

        terminal.draw(|f| app.draw_frame(f))?;

        if crossterm::event::poll(Duration::from_millis(100))? {
            match crossterm::event::read()? {
                Event::Key(ev) => {
                    if let Some(key) = key_string(&ev) {
                        app.handle_key(&key);
                    }
                }
                Event::Resize(w, h) => {
                    app.term_w = w;
                    app.term_h = h;
                }
                _ => {}
            }
        }
        app.tick();

        // Editor suspension is requested from inventory mode and executed
        // here, where the terminal handle lives.
        if let Some(path) = app.inventory.pending_edit.take() {
            inventory::run_editor(app, terminal, &path)?;
        }
    }
    Ok(())
}

/// The app-level outcome dispatch: run the TUI in a loop, executing what it
/// selects between sessions (drako's app.Run for-loop).
pub fn run_app(glassroot: bool) -> i32 {
    loop {
        let outcome = match run_tui(glassroot) {
            Ok(o) => o,
            Err(e) => {
                eprintln!("Alas, there's been an error: {e}");
                return 1;
            }
        };
        match outcome {
            Outcome::Quit(code) => return code,
            Outcome::Batch { names, config, active_profile } => {
                batch::run_batch_launch(&names, &config, &active_profile);
                clear_screen();
            }
            Outcome::Selected { name, config, active_profile } => {
                // Internal "rako …" cells are dispatched here; everything
                // else runs via core.
                if name.starts_with("rako purge") {
                    if run_internal_purge(&name) {
                        return 0; // successful purge ends the session
                    }
                } else if name.starts_with("rako open") {
                    crate::cli::open::handle_open_command(&name);
                } else {
                    crate::core::exec::run_command(&config, &name, &active_profile);
                }
                clear_screen();
            }
        }
    }
}

fn clear_screen() {
    let program = if cfg!(windows) { ("cmd", vec!["/c", "cls"]) } else { ("clear", vec![]) };
    let _ = std::process::Command::new(program.0).args(program.1).status();
}

/// Run a "rako purge …" cell in-process; true when the purge succeeded (the
/// app should exit rather than relaunch on a config that may be gone).
fn run_internal_purge(command: &str) -> bool {
    let parts: Vec<String> = command.split_whitespace().map(String::from).collect();
    if parts.len() < 2 {
        log::warn!("invalid purge command: {command}");
        return false;
    }
    if let Err(e) = crate::cli::purge::execute_purge(&parts[2..]) {
        println!("\nInternal Purge Error: {e}");
        crate::core::exec::pause("\nPress any key...");
        return false;
    }
    print!("\npress any key to exit...");
    crate::core::exec::pause("");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_switch_parsing() {
        assert_eq!(profile_switch_target("alt+1", "alt"), Some(0));
        assert_eq!(profile_switch_target("alt+9", "alt"), Some(8));
        assert_eq!(profile_switch_target("ctrl+2", "ctrl"), Some(1));
        assert_eq!(profile_switch_target("alt+0", "alt"), None);
        assert_eq!(profile_switch_target("alt+12", "alt"), None);
        assert_eq!(profile_switch_target("1", "alt"), None);
    }

    #[test]
    fn key_strings() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let k = |code, mods| key_string(&KeyEvent::new(code, mods));
        assert_eq!(k(KeyCode::Char('a'), KeyModifiers::NONE), Some("a".into()));
        assert_eq!(k(KeyCode::Char('c'), KeyModifiers::CONTROL), Some("ctrl+c".into()));
        assert_eq!(k(KeyCode::Char('1'), KeyModifiers::ALT), Some("alt+1".into()));
        assert_eq!(k(KeyCode::Char(' '), KeyModifiers::NONE), Some(" ".into()));
        assert_eq!(k(KeyCode::Tab, KeyModifiers::NONE), Some("tab".into()));
        assert_eq!(k(KeyCode::Esc, KeyModifiers::NONE), Some("esc".into()));
    }
}
