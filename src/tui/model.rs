//! The state of the screen, the messages that change it, and what the TUI
//! says to its host: Setup in, Outcome out, the Session between laps.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::batch::BatchState;
use super::inventory::InventoryModel;
use super::key::Key;
use super::key_sheet::SheetState;
use super::paint::Line;
use super::path::PathModel;
use super::styles::{Styles, build_styles};
use crate::host::TrafficMeter;
use crate::lair::{ProfileInfo, ProfileParseError};
use crate::launch::{self, Plan, Selection};
use crate::profile::{self, CommandItem};
use crate::settings::Config;

pub(super) const PROFILE_STATUS_DURATION: Duration = Duration::from_secs(3);
const DEFAULT_LOCK_TIMEOUT_MINUTES: i64 = 5;
pub(super) const DEFAULT_LOCK_PUMP_GOAL: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Grid,
    Path,
    Child,
    Inventory,
    Dropdown,
    Info,
    Locked,
    Batch,
}

/// Everything that can happen to the model.
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    Key(Key),
    Resize(usize, usize),
    /// A config file changed on disk.
    ConfigChanged(PathBuf),
    /// Load the configuration again: Apply's reload, or Exit Rescue Mode.
    ReloadProfiles,
    InventoryError(String),
    /// The external editor exited.
    EditorFinished { err: Option<String>, path: PathBuf },
    SpinnerTick,
    Network { online: bool, sent: u64, recv: u64, at: Instant },
    NavTimeout(u64),
    RowFlashTimeout(u64),
    ProfileStatusClear(u64),
    LeaderTimeout(u64),
    LockCheck,
}

/// What the model asks the loop that runs it to do. The model itself starts
/// nothing.
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// Leave the screen; the host reads the Outcome.
    Quit,
    /// Hand msg back after the wait.
    After(Duration, Msg),
    /// Hand msg back at once.
    Send(Msg),
    /// Read the network counters and hand back Msg::Network.
    CheckNetwork,
    /// The same, after the wait.
    CheckNetworkAfter(Duration),
    Copy(String),
    /// Lend the terminal to the user's editor on this file, then hand back
    /// Msg::EditorFinished.
    Edit(PathBuf),
}

/// The content of the info/error popup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DetailState {
    pub title: String,
    /// Label for the main value (e.g. "Command", "Error").
    pub key_label: String,
    /// The main content (command string or error message).
    pub value: String,
    pub description: String,
    /// Extra fields like "CWD", as label and value.
    pub meta: Vec<(String, String)>,
    /// The popup explains a cell. A reload replaces the grid, so it closes
    /// such a popup; a note about what happened stays until its key.
    pub of_cell: bool,
    /// The first visible row of the popup's body when it is taller than the
    /// terminal.
    pub scroll_offset: usize,
}

/// The command grid plus the cursor moving over it, including the quicknav
/// two-step (column-then-row) jump window.
#[derive(Debug, Clone, Default)]
pub(super) struct GridNav {
    pub grid: Vec<Vec<String>>,
    pub cursor_row: usize,
    pub cursor_col: usize,
    /// A column was picked and the row digit is awaited.
    pub nav_pending: bool,
    /// Tags each arming's timeout, so one from an older arming is ignored.
    pub nav_seq: u64,
    /// The row just landed on is highlighted (always cursor_row).
    pub flash_active: bool,
    pub flash_seq: u64,
}

/// An open dropdown: the grid cell that owns it, its items, and the current
/// selection.
#[derive(Debug, Clone, Default)]
pub(super) struct DropdownState {
    pub row: usize,
    pub col: usize,
    pub selected_idx: usize,
    pub items: Vec<CommandItem>,
}

/// The idle auto-lock plus the pump-to-unlock slider.
#[derive(Debug, Clone)]
pub(super) struct LockState {
    pub last_activity: Instant,
    pub timeout_mins: i64,
    pub mode_before: Mode,
    pub progress: usize,
    pub pump_goal: usize,
    pub last_direction: i8,
}

/// The online/traffic status lines and the meter that feeds them.
#[derive(Debug, Default)]
pub(super) struct NetStatus {
    pub online: Line,
    pub traffic: Line,
    pub meter: TrafficMeter,
}

/// The profile lifecycle: the discovered profiles, the active one, the
/// anchor, the transient status message, and the broken-profile error queue.
#[derive(Debug, Default)]
pub(super) struct ProfileState {
    pub base: Config,
    pub profiles: Vec<ProfileInfo>,
    pub active_index: usize,
    /// The rescue grid is showing; active_index is the deck to go back to.
    pub rescue: bool,
    pub config_dir: PathBuf,
    pub pivot_name: String,
    pub locked: bool,
    pub status_message: String,
    pub status_positive: bool,
    pub next_timer_id: u64,
    pub status_clear_timer_id: u64,
    pub pending_errors: Vec<ProfileParseError>,
    pub error_queue_active: bool,
    /// Paths of broken files whose notice has been shown.
    pub acknowledged: HashSet<PathBuf>,
    /// The profile the user explicitly switched to this session; config
    /// reloads re-select it (unless an anchor wins).
    pub session_profile: String,
}

/// The leader key arms a short two-key sequence.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct LeaderState {
    pub pending: bool,
    /// Tags each arming's timeout; a stale one is ignored.
    pub seq: u64,
}

/// What the host tells the TUI when it creates it. The TUI looks none of
/// this up for itself.
#[derive(Debug, Clone, Default)]
pub struct Setup {
    /// rako's config directory.
    pub config_dir: PathBuf,
    /// The platform's variant keys, most specific first (host::targets).
    pub targets: Vec<String>,
    /// The profile asked for from outside (RAKO_PROFILE); "" for none.
    pub profile: String,
    /// Serve the sealed surface.
    pub glassroot: bool,
}

/// What the TUI asks its host to do once it is off the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Action {
    /// Nothing asked: show the TUI again.
    #[default]
    Resume,
    /// End rako with exit_code.
    Quit,
    /// Run plans[0] in the terminal.
    Run,
    /// Launch plans together, split into tabs.
    Batch,
}

/// The TUI's whole message to its host: one action and what that action
/// needs. The host never looks inside the model for anything else.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    pub action: Action,
    /// Quit.
    pub exit_code: i32,
    /// Quit: why, for the host to print; usually empty.
    pub message: String,
    /// Run: exactly one. Batch: one per mark, runnable or not.
    pub plans: Vec<Plan>,
    /// Batch: the layout chosen in the dialog; empty for the default.
    pub tabs: Vec<usize>,
    /// Batch: the batch_force_tmux setting.
    pub force_tmux: bool,
}

/// Where a run left off, handed to the next one. rako quits the TUI so a
/// launched command gets a clean terminal, which means the model that knew
/// your position is thrown away and rebuilt: this is the value that survives
/// that gap. It lives for the process and is never written down.
///
/// The square first, then the name. The config is re-read every lap, so by
/// the time you return the deck may have changed. If the square still holds a
/// cell of that name, that is the cell you ran. If not, the cell moved and
/// its name is followed. The name alone would not do: two cells may share one.
#[derive(Debug, Clone, Default)]
pub struct Session {
    pub cell: String,
    /// The square cell stood on.
    pub row: usize,
    pub col: usize,
    pub profile: String,
    /// Things the host wants the user told once, oldest first: each is shown
    /// as a popup and then forgotten.
    pub notices: Vec<DetailState>,
    /// Broken-profile errors already shown.
    pub(super) acknowledged: HashSet<PathBuf>,
}

pub struct Model {
    // What the host is asked to do once the TUI quits; read through outcome.
    pub(super) selected: Selection,
    pub(super) selected_batch: Vec<Selection>,
    /// How those entries split into tabs, chosen in the dialog (empty: default).
    pub(super) selected_tabs: Vec<usize>,
    pub(super) quitting: bool,
    pub(super) exit_code: i32,
    /// Why it is quitting, when the host should say so.
    pub(super) exit_message: String,

    pub glassroot_mode: bool,
    /// The effective config.
    pub config: Config,

    pub(super) mode: Mode,
    pub(super) previous_mode: Mode,
    pub(super) term_width: usize,
    pub(super) term_height: usize,

    pub(super) styles: Styles,
    /// How many colours the terminal shows; the NET line says so when not all.
    pub(super) colors: crate::host::ColorProfile,
    pub(super) spinner_frame: usize,

    pub(super) grid_nav: GridNav,
    pub(super) dropdown: DropdownState,
    pub(super) lock: LockState,
    pub(super) net: NetStatus,
    pub(super) profile: ProfileState,
    pub(super) path: PathModel,
    pub(super) inventory: InventoryModel,
    pub(super) leader: LeaderState,
    pub(super) batch: BatchState,
    /// The key sheet; None while closed.
    pub(super) sheet: Option<SheetState>,

    /// The one popup's content.
    pub(super) active_detail: Option<DetailState>,
    /// From the host, each shown once (see Session::notices).
    pub(super) notices: Vec<DetailState>,
    /// What the host told the TUI at its creation.
    pub(super) setup: Setup,
    /// Says whether a multiplexer for a batch can be reached, or why not.
    pub(super) batch_backend: fn(bool) -> Result<(), String>,
}

/// The frames of the small header spinner.
pub(super) const SPINNER_FRAMES: [&str; 4] = ["|", "/", "-", "\\"];
pub(super) const SPINNER_EVERY: Duration = Duration::from_millis(100);

impl Model {
    /// A model with nothing loaded: the starting point initial_model fills.
    pub(super) fn empty(setup: Setup) -> Model {
        Model {
            selected: Selection::default(),
            selected_batch: Vec::new(),
            selected_tabs: Vec::new(),
            quitting: false,
            exit_code: 0,
            exit_message: String::new(),
            glassroot_mode: setup.glassroot,
            config: Config::default(),
            mode: Mode::Grid,
            previous_mode: Mode::Grid,
            term_width: 0,
            term_height: 0,
            styles: Styles::default(),
            colors: crate::host::color_profile(),
            spinner_frame: 0,
            grid_nav: GridNav::default(),
            dropdown: DropdownState::default(),
            lock: LockState {
                last_activity: Instant::now(),
                timeout_mins: DEFAULT_LOCK_TIMEOUT_MINUTES,
                mode_before: Mode::Grid,
                progress: 0,
                pump_goal: DEFAULT_LOCK_PUMP_GOAL,
                last_direction: 0,
            },
            net: NetStatus::default(),
            profile: ProfileState::default(),
            path: PathModel::default(),
            inventory: InventoryModel::default(),
            leader: LeaderState::default(),
            batch: BatchState::default(),
            sheet: None,
            active_detail: None,
            notices: Vec::new(),
            setup,
            batch_backend: |force_tmux| {
                crate::multiplex::resolve(force_tmux, &crate::multiplex::os_env()).map(|_| ())
            },
        }
    }

    pub(super) fn apply_config(&mut self, cfg: Config) {
        self.styles = build_styles(&cfg, Some(&self.setup.config_dir));
        self.grid_nav.grid = profile::build_grid(cfg.x, cfg.y, &cfg.commands);
        self.grid_nav.clamp_cursor();
        // The lock timeout: the default when not set.
        self.lock.timeout_mins = cfg.lock_timeout_minutes.filter(|m| *m > 0).unwrap_or(DEFAULT_LOCK_TIMEOUT_MINUTES);
        if self.lock.pump_goal == 0 {
            self.lock.pump_goal = DEFAULT_LOCK_PUMP_GOAL;
        }
        self.config = cfg;
    }

    /// Reports whether the current mode must not be silently changed by a
    /// background event: the security lock, or a field mid-capturing typed
    /// characters (capturing_text).
    pub(super) fn protects_mode(&self) -> bool {
        self.mode == Mode::Locked || self.capturing_text()
    }

    /// Reports whether mode displays cells of the grid, which a reload
    /// replaces; inventory, path, the lock screen and a note stay put.
    pub(super) fn shows_grid_cells(&self, mode: Mode) -> bool {
        let explains = mode == Mode::Info && self.active_detail.as_ref().is_some_and(|d| d.of_cell);
        mode == Mode::Dropdown || mode == Mode::Batch || explains
    }

    /// Reads the finished model. Quitting outranks a batch, which outranks a
    /// single run.
    pub fn outcome(&self) -> Outcome {
        let profile = self.active_profile_name();
        let plan = |sel: &Selection| launch::plan_for(&self.config.default_shell, &self.config.commands, *sel, &profile);
        if self.quitting {
            return Outcome {
                action: Action::Quit,
                exit_code: self.exit_code,
                message: self.exit_message.clone(),
                ..Outcome::default()
            };
        }
        if !self.selected_batch.is_empty() {
            return Outcome {
                action: Action::Batch,
                plans: self.selected_batch.iter().map(plan).collect(),
                tabs: self.selected_tabs.clone(),
                force_tmux: self.config.batch_force_tmux,
                ..Outcome::default()
            };
        }
        if self.selected.picked() {
            return Outcome { action: Action::Run, plans: vec![plan(&self.selected)], ..Outcome::default() };
        }
        Outcome::default()
    }

    /// Snapshots the position for restore to re-establish once the config has
    /// been re-read.
    pub fn session(&self) -> Session {
        let mut s = Session {
            profile: self.profile.deck_name().to_string(),
            acknowledged: self.profile.acknowledged.clone(),
            notices: self.notices.clone(), // not shown yet: carried to the next lap
            ..Session::default()
        };
        let (row, col) = (self.grid_nav.cursor_row, self.grid_nav.cursor_col);
        if let Some(name) = self.grid_nav.grid.get(row).and_then(|r| r.get(col)) {
            (s.cell, s.row, s.col) = (name.clone(), row, col);
        }
        s
    }

    /// Puts the cursor back. The grid has been rebuilt from a config that may
    /// have changed since, so nothing carried over is trusted: both names are
    /// looked up afresh and anything missing is simply left alone.
    ///
    /// The profile goes first. Switching one replaces the grid, so a cursor
    /// set before the switch would index into a grid that no longer exists.
    ///
    /// restore never touches quitting or exit_code: a session glassroot
    /// decided to end cannot be revived by a carried value.
    ///
    /// A carried profile outranks the anchor. The anchor answers "which
    /// profile does a fresh process start on", and it still does; a lap of
    /// the launch loop is not a fresh start, and an explicit mid-session
    /// switch is the more recent statement of intent. Nothing is granted by
    /// this: the anchor is a starting point, not an access control.
    pub(super) fn restore(&mut self, s: &Session) {
        // deck_name, not active_profile_name: a rescue load already rejected that deck.
        if !s.profile.is_empty()
            && s.profile != self.profile.deck_name()
            && let Some(i) = self.profile.profiles.iter().position(|p| p.name == s.profile)
        {
            self.switch_to_profile_index(i);
        }
        if s.cell.is_empty() {
            return;
        }
        // The same square first: a second cell of that name elsewhere is another cell.
        let g = &self.grid_nav.grid;
        if g.get(s.row).and_then(|r| r.get(s.col)) == Some(&s.cell) {
            (self.grid_nav.cursor_row, self.grid_nav.cursor_col) = (s.row, s.col);
            return;
        }
        for (row, cells) in g.iter().enumerate() {
            if let Some(col) = cells.iter().position(|name| *name == s.cell) {
                (self.grid_nav.cursor_row, self.grid_nav.cursor_col) = (row, col);
                return;
            }
        }
    }

    /// Ends the session with code: rako itself was told to end.
    pub fn end(&mut self, code: i32) {
        self.quitting = true;
        self.exit_code = code;
    }

    /// The spinner's current frame.
    pub(super) fn spinner_view(&self) -> &'static str {
        SPINNER_FRAMES[self.spinner_frame % SPINNER_FRAMES.len()]
    }
}
