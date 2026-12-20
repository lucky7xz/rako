//! Turning messages into new state: the dispatch, applying a loaded
//! configuration, the popups rako raises itself, the keys every screen
//! shares, the active profile, the lock and glassroot.

use std::time::{Duration, Instant};

use super::batch::BatchState;
use super::inventory::InventoryModel;
use super::key::Key;
use super::key_sheet::SheetState;
use super::model::{
    Cmd, DEFAULT_LOCK_PUMP_GOAL, DetailState, Mode, Model, Msg, PROFILE_STATUS_DURATION, SPINNER_EVERY,
    SPINNER_FRAMES, Session, Setup,
};
use super::paint::Line;
use super::path::PathModel;
use crate::equip::normalize_name;
use crate::host::{self, TrafficMeter};
use crate::lair::{self, CONFIG_FILE_NAME, ConfigBundle, ProfileParseError};
use crate::launch::Selection;
use crate::profile::{self, Command};
use crate::settings::{self, Action, InputConfig, ScreenId};
use crate::{equip, glyph};

/// The leader's window: same feel as quick-nav.
const LEADER_WINDOW: Duration = Duration::from_millis(500);

/// Builds one lap's model from the config on disk, then applies what the
/// previous lap carried over (the default Session on the first lap).
pub fn initial_model(setup: Setup, carried: Session) -> Model {
    let glassroot = setup.glassroot;
    let path = host::work_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or("could not get path".into());

    let bundle = match lair::load_config(&setup.config_dir, &setup.targets, &setup.profile) {
        Ok(bundle) => bundle,
        Err(e) => {
            // No config directory means nothing to run from; hand the host a
            // model that is already done and let it exit with the code.
            let mut m = Model::empty(setup);
            (m.quitting, m.exit_code, m.exit_message) = (true, 1, format!("rako: {e}"));
            return m;
        }
    };
    let mut m = Model::empty(setup);
    if glassroot && glassroot_rejects_bundle(&bundle) {
        // Glassroot never exposes TOML contents or Rescue Mode. Hand the host
        // a model that is already done; it exits before starting the TUI.
        (m.quitting, m.exit_code) = (true, 1);
        return m;
    }

    m.net.meter = TrafficMeter::new(7.5);
    m.net.online = Line::plain("checking...");
    m.net.traffic = Line::plain("calculating...");
    m.path = PathModel::init(&path);
    m.profile.base = bundle.base.clone();

    m.apply_bundle(&bundle);
    m.profile.acknowledged.extend(carried.acknowledged.iter().cloned());
    m.prune_acknowledged(&bundle.broken); // an error dismissed last lap stays dismissed while still broken
    m.restore(&carried);

    // The deck the last lap was on is gone; or, on a fresh start, the anchor,
    // RAKO_PROFILE or config.toml asks for one that is not equipped. init
    // starts the timer that clears the line.
    let mut note = gone_note(&carried.profile, "", &bundle);
    if carried.profile.is_empty() && !bundle.dropped_profile.is_empty() {
        note = format!("{} is not equipped · {}", bundle.dropped_profile, now_on(&bundle));
    }
    if !note.is_empty() {
        m.profile.status_message = note;
        m.profile.next_timer_id += 1;
        m.profile.status_clear_timer_id = m.profile.next_timer_id;
    }

    if !glassroot {
        // A glassroot visitor is told nothing about the host.
        m.notices = carried.notices.clone();
    }
    if bundle.broken.is_empty() {
        m.present_next_notice();
    } else {
        m.profile.pending_errors.extend(bundle.broken.iter().cloned());
        m.profile.error_queue_active = true;
        m.present_next_broken_profile();
    }
    m
}

impl Model {
    /// What the loop starts a lap with.
    pub fn init(&self) -> Vec<Cmd> {
        let mut cmds = Vec::new();
        if !self.profile.status_message.is_empty() {
            // A line the model started with.
            cmds.push(status_clear_tick(self.profile.status_clear_timer_id));
        }
        cmds.push(Cmd::CheckNetwork);
        cmds.push(Cmd::After(SPINNER_EVERY, Msg::SpinnerTick));
        cmds.push(lock_check_tick());
        cmds
    }

    /// Handles a message, then gives any queued broken-profile notice a
    /// chance to surface: the single point where a protected mode (locked, or
    /// mid-capturing text) ending reconnects with data that arrived while it
    /// was up. See present_deferred_if_safe.
    pub fn update(&mut self, msg: Msg) -> Vec<Cmd> {
        let cmds = self.handle_msg(msg);
        self.present_deferred_if_safe();
        cmds
    }

    fn handle_msg(&mut self, msg: Msg) -> Vec<Cmd> {
        match msg {
            Msg::Resize(w, h) => {
                (self.term_width, self.term_height) = (w, h);
                Vec::new()
            }
            Msg::ReloadProfiles => {
                let (cmds, applied) = self.reload_and_apply();
                // From the inventory this is Apply's reload, and Apply means
                // done. A watcher reload leaves the inventory open instead.
                if applied && self.mode == Mode::Inventory {
                    self.mode = Mode::Grid;
                }
                cmds
            }
            Msg::ConfigChanged(path) => {
                log::info!("Config file change detected: {}", path.display());
                let was_inventory = self.mode == Mode::Inventory;
                let (cmds, applied) = self.reload_and_apply();
                if applied && was_inventory {
                    self.refresh_inventory();
                }
                cmds
            }
            Msg::InventoryError(err) => {
                self.inventory.err = Some(err);
                Vec::new()
            }
            Msg::EditorFinished { err, path } => self.after_edit(err, &path),
            Msg::SpinnerTick => {
                self.spinner_frame = (self.spinner_frame + 1) % SPINNER_FRAMES.len();
                vec![Cmd::After(SPINNER_EVERY, Msg::SpinnerTick)]
            }
            Msg::Key(key) => self.handle_key(&key),
            Msg::Network { online, sent, recv, at } => {
                self.net.meter.sample(sent, recv, at);
                let theme = self.styles.theme_name;
                let mut active = false;
                self.net.traffic = match self.net.meter.rates() {
                    _ if self.net.meter.samples() <= 1 => Line::styled("calculating...", theme),
                    None => Line::styled("---", theme),
                    Some((sent_bps, recv_bps)) => {
                        active = sent_bps > 2048.0 || recv_bps > 2048.0;
                        Line::styled(
                            format!("↓ {} ↑ {}", host::format_traffic(recv_bps), host::format_traffic(sent_bps)),
                            theme,
                        )
                    }
                };
                self.net.online = match (online, active) {
                    (true, true) => Line::styled("online (active)", self.styles.online),
                    (true, false) => Line::styled("online (idle)", self.styles.online),
                    (false, _) => Line::styled("offline", self.styles.offline),
                };
                vec![network_tick()]
            }
            Msg::NavTimeout(seq) => {
                if seq == self.grid_nav.nav_seq {
                    self.grid_nav.nav_pending = false;
                }
                Vec::new()
            }
            Msg::RowFlashTimeout(seq) => {
                if seq == self.grid_nav.flash_seq {
                    self.grid_nav.flash_active = false;
                }
                Vec::new()
            }
            Msg::ProfileStatusClear(id) => {
                if id == self.profile.status_clear_timer_id {
                    self.profile.status_clear_timer_id = 0;
                    self.profile.status_message.clear();
                }
                Vec::new()
            }
            Msg::LeaderTimeout(seq) => {
                if seq == self.leader.seq {
                    self.leader.pending = false;
                }
                Vec::new()
            }
            Msg::LockCheck => {
                let enabled = self.config.auto_lock_enabled.unwrap_or(true);
                if enabled && self.mode != Mode::Locked && self.lock.timeout_mins > 0 {
                    let elapsed = self.lock.last_activity.elapsed();
                    if elapsed >= Duration::from_secs(self.lock.timeout_mins as u64 * 60) {
                        log::info!("Auto-locking after {elapsed:?} of inactivity");
                        self.enter_locked_mode();
                    }
                }
                vec![lock_check_tick()]
            }
        }
    }

    /// Fixed order, each step can fully short-circuit the ones below it:
    /// 1. ctrl+c always quits, even locked.
    /// 2. touch the idle timer (skipped while already locked).
    /// 3. locked mode owns every other key.
    /// 4. the session-lock chord works everywhere: mid-search, in glassroot.
    /// 5. the key sheet: open, it owns every key; the help key opens it.
    /// 6. glassroot vetoes its restricted keys before anything below acts.
    /// 7. the deck keys (anchor, switch), on the screens that have them.
    /// 8. the mode-specific handler.
    ///
    /// What each key means is the key table's to say (settings/keymap.rs);
    /// this order is the table's order too.
    fn handle_key(&mut self, key: &Key) -> Vec<Cmd> {
        let act = self.act(key);
        if act == Action::Quit {
            self.quitting = true;
            return vec![Cmd::Quit];
        }
        if self.mode == Mode::Locked {
            return self.update_locked_mode(key);
        }
        self.lock.last_activity = Instant::now();

        // Locking on purpose has to work from wherever you are when you get
        // up, including a mode with a search field open. It is a chord, so
        // nothing was typing it. Glassroot keeps it too: it hides the screen
        // rather than exposing anything, and the guest pumps straight back in.
        if act == Action::LockSession {
            self.enter_locked_mode();
            return Vec::new();
        }
        // The sheet floats over the screen it lists, so while it is open the
        // screen underneath gets no keys at all.
        if self.sheet.is_some() {
            self.update_key_sheet(key);
            return Vec::new();
        }
        if act == Action::Help {
            self.sheet = Some(SheetState::default());
            return Vec::new();
        }
        // Glassroot gatekeeper: restricted keys are no-ops.
        if self.glassroot_blocks_key(key) {
            return Vec::new();
        }
        if let Some(cmds) = self.handle_deck_keys(key) {
            return cmds;
        }
        match self.mode {
            Mode::Grid => self.update_grid_mode(key),
            Mode::Path => {
                self.mode = self.path.update_path_mode(key, &self.config);
                Vec::new()
            }
            Mode::Child => {
                self.mode = self.path.update_child_mode(key, &self.config);
                Vec::new()
            }
            Mode::Inventory => self.update_inventory_mode(key),
            Mode::Dropdown => self.update_dropdown_mode(key),
            Mode::Info => self.update_info_mode(key),
            Mode::Batch => self.update_batch_mode(key),
            Mode::Locked => Vec::new(),
        }
    }

    /// Reports whether a mode is collecting typed characters right now: the
    /// delete confirmation, or a path search filter. Such a field owns the
    /// keyboard: profile names and directory names can contain any character,
    /// so no binding may claim one out from under it.
    pub(super) fn capturing_text(&self) -> bool {
        match self.mode {
            Mode::Inventory => self.inventory.pending.is_some(),
            Mode::Path | Mode::Child => self.path.searching,
            _ => false,
        }
    }

    // ── Applying a loaded configuration ──────────────────────────────

    /// Swaps in the rescue grid without forgetting which deck it replaced.
    pub(super) fn enter_rescue(&mut self) {
        let mut cfg = settings::rescue_config(&self.setup.config_dir);
        cfg.apply_defaults();
        self.apply_config(cfg);
        self.profile.rescue = true;
    }

    pub(super) fn apply_bundle(&mut self, bundle: &ConfigBundle) {
        self.profile.base = bundle.base.clone();
        self.profile.profiles = bundle.profiles.clone();
        self.profile.active_index = if bundle.active_index < bundle.profiles.len() { bundle.active_index } else { 0 };
        self.apply_config(bundle.config.clone());
        self.profile.rescue = bundle.rescue;
        self.batch = BatchState::default(); // marks name cells of the grid being replaced
        if self.shows_grid_cells(self.lock.mode_before) {
            self.lock.mode_before = Mode::Grid; // and so would the mode unlocking returns to
        }
        self.profile.config_dir = bundle.config_dir.clone();
        self.profile.pivot_name = bundle.locked_name.clone();
        self.profile.locked = !bundle.locked_name.trim().is_empty();
        if !loads(bundle, &self.profile.session_profile) {
            self.profile.session_profile.clear(); // the deck switched to is gone; stop requesting it
        }
        self.prune_acknowledged(&bundle.broken);
    }

    /// Forgets an acknowledgment once its file is no longer reported broken,
    /// so a later re-break is shown again instead of being mistaken for the
    /// same still-open error.
    fn prune_acknowledged(&mut self, broken: &[ProfileParseError]) {
        self.profile.acknowledged.retain(|path| broken.iter().any(|e| &e.path == path));
    }

    /// Applies a reload and shows any broken-profile notice.
    pub(super) fn apply_reloaded_bundle(&mut self, bundle: &ConfigBundle) {
        self.apply_bundle(bundle);
        if !bundle.broken.is_empty() {
            if self.showing_queue() {
                // A notice waits for its key: a reload racing it (often
                // rako's own pivot.toml write) only updates what is queued
                // behind it.
                self.profile.pending_errors =
                    bundle.broken.iter().filter(|e| !self.profile.acknowledged.contains(&e.path)).cloned().collect();
                return;
            }
            self.profile.pending_errors.extend(bundle.broken.iter().cloned());
            self.profile.error_queue_active = true;
            self.present_next_broken_profile();
            return;
        }
        // Nothing is broken any more, so a broken-file notice has lost its
        // subject, as a cell's popup has when the grid is replaced. Any other
        // note stays.
        let outdated = self.showing_queue() || self.shows_grid_cells(self.mode);
        self.profile.pending_errors.clear();
        self.profile.error_queue_active = false;
        if outdated {
            self.mode = Mode::Grid;
        }
    }

    /// Loads the configuration again for the running session: the profile the
    /// session has active takes the place of the one asked for from outside.
    pub(super) fn reload(&self) -> Result<ConfigBundle, lair::Error> {
        let wanted =
            if self.profile.session_profile.is_empty() { &self.setup.profile } else { &self.profile.session_profile };
        lair::load_config(&self.setup.config_dir, &self.setup.targets, wanted)
    }

    /// Loads the configuration again and applies it to the running session.
    /// The bool is false when there is nothing new on screen: the load failed
    /// (the status line says so), or glassroot refuses what it found (the
    /// session ends).
    fn reload_and_apply(&mut self) -> (Vec<Cmd>, bool) {
        let bundle = match self.reload() {
            Ok(bundle) => bundle,
            Err(e) => {
                log::warn!("config reload failed: {e}");
                return (self.set_profile_status("Config reload failed", false), false);
            }
        };
        if self.glassroot_mode && glassroot_rejects_bundle(&bundle) {
            return (self.fail_glassroot(), false);
        }
        let (before, pin) = (self.profile.deck_name().to_string(), self.profile.pivot_name.clone());
        self.apply_reloaded_bundle(&bundle);
        let note = gone_note(&before, &pin, &bundle);
        let cmds = if note.is_empty() { Vec::new() } else { self.set_profile_status(&note, false) };
        (cmds, true)
    }

    // ── Popups rako raises itself ────────────────────────────────────

    /// A broken-profile notice is on screen, waiting for its key.
    pub(super) fn showing_queue(&self) -> bool {
        self.profile.error_queue_active && self.mode == Mode::Info
    }

    /// Shows the oldest queued notice after every message; a queue already on
    /// screen waits for the user's keypress (update_info_mode).
    fn present_deferred_if_safe(&mut self) {
        if self.showing_queue() {
            return;
        }
        if !self.profile.pending_errors.is_empty() {
            self.present_next_broken_profile();
        } else if self.mode != Mode::Info {
            // A popup already up keeps the screen.
            self.present_next_notice();
        }
    }

    /// Shows the oldest notice from the host as a popup, once. With none
    /// left, or while the mode is protected, it changes nothing.
    pub(super) fn present_next_notice(&mut self) {
        if self.notices.is_empty() || self.protects_mode() {
            return;
        }
        let notice = self.notices.remove(0);
        self.previous_mode = self.mode;
        self.profile.error_queue_active = false;
        self.active_detail = Some(notice);
        self.mode = Mode::Info;
    }

    /// Pops the next pending broken profile error and shows it. Deferred
    /// (queue left untouched) while protects_mode is true.
    pub(super) fn present_next_broken_profile(&mut self) {
        if self.protects_mode() {
            return;
        }
        // Leave out errors already acknowledged.
        let before = self.profile.pending_errors.len();
        let first_new =
            self.profile.pending_errors.iter().position(|e| !self.profile.acknowledged.contains(&e.path));
        let stale_only = first_new.unwrap_or(before);
        self.profile.pending_errors.drain(..stale_only);

        if self.profile.pending_errors.is_empty() {
            // Queue exhausted. stale_only counts errors dropped because the
            // user has already seen them: a queue made only of those showed
            // nothing, so there is nothing to drop into rescue *from*. That
            // is the Exit Rescue Mode path: the reload still reports the
            // broken config.toml it was acknowledged for, and re-entering
            // here would discard the config the caller just applied and trap
            // the user in rescue.
            if self.profile.error_queue_active && stale_only == 0 {
                self.enter_rescue(); // we just finished processing a queue
            }
            self.profile.error_queue_active = false;
            if stale_only == 0 {
                // Only reset here when the queue is genuinely done. If it
                // only emptied by discarding already-shown duplicates (a
                // second reload racing the one that just presented them),
                // leave the screen alone.
                self.mode = Mode::Grid;
                self.active_detail = None;
            }
            return;
        }

        let e = self.profile.pending_errors.remove(0);
        self.profile.acknowledged.insert(e.path.clone());
        // If we are already in info mode (chained errors), keep the original.
        if self.mode != Mode::Info {
            self.previous_mode = self.mode;
        }

        let mut desc = String::from("This profile has an error and was hidden from selection.\n\n");
        if e.name == CONFIG_FILE_NAME {
            desc = "If your config.toml is invalid, Rescue Mode can be helpful.\n\
Warning: Default keybindings are in effect. Your custom keys may not work (since the config.toml which stores them is invalid).\n\n\
Available Actions:\n\
• Edit Config: Open the config.toml in your default editor and fix the syntax error.\n\
• Reset Config: The command `rako purge --config` moves the config.toml to trash/. Rako writes a new one with default settings.\n\
• Documentation: View default controls on Documentation website.\n\
• Exit Rescue Mode: You can still keep using rako by exiting rescue mode (the top-left button, the error will keep showing up though).\n\n"
                .to_string();
        } else if e.err.starts_with("file name ") {
            desc += "rako does not use a file whose name it cannot draw exactly as written: you would have to type a name you cannot see. Rename the file.\n\n";
        } else if e.err.contains("empty profile file") {
            desc += "The file is completely empty. Either add valid TOML configuration or move/delete the file via Inventory (i).\n\n";
        } else if e.err.contains("no settings found") {
            desc += "The file exists but contains no configuration settings. Either add valid TOML configuration or move/delete the file via Inventory (i).\n\n";
        } else {
            desc += "The file has a TOML syntax error. Either fix the syntax error or move/delete the file via Inventory (i).\n\n";
        }
        desc += "Press any key to continue to the next error, or 'y' to copy error details to clipboard.";

        let subject = if e.name == CONFIG_FILE_NAME { "Config" } else { "Profile" };
        self.active_detail = Some(DetailState {
            title: format!("{subject} error: {}", glyph::clean(&e.name)),
            key_label: "Error".into(),
            value: format!(
                "Path: {}\nError: {}",
                glyph::clean(&e.path.to_string_lossy()),
                glyph::clean(e.err.trim())
            ),
            description: desc,
            meta: vec![("CWD".into(), self.profile.config_dir.to_string_lossy().into_owned())],
            ..DetailState::default()
        });
        self.mode = Mode::Info;
    }

    // ── Keys every screen shares ─────────────────────────────────────

    /// What this key does on the screen the model is showing.
    pub(super) fn act(&self, key: &Key) -> Action {
        self.config.screen(self.key_screen()).act(&key.name)
    }

    /// The key table's name for the state the model is in: the screen it
    /// shows, unless the keyboard is not the table's right now.
    fn key_screen(&self) -> ScreenId {
        let inventory_error = self.mode == Mode::Inventory && self.inventory.err.is_some();
        if self.capturing_text() || self.mode == Mode::Locked || inventory_error {
            return ScreenId::Typing;
        }
        self.shown_screen()
    }

    /// The screen of the key table the model is showing. The key sheet and
    /// the footer file the user's place by it.
    pub(super) fn shown_screen(&self) -> ScreenId {
        match self.mode {
            Mode::Grid if self.leader.pending => ScreenId::GridLeader,
            Mode::Dropdown if self.batch.choosing() => ScreenId::BatchLayout,
            Mode::Dropdown if self.leader.pending => ScreenId::FolderLeader,
            Mode::Dropdown if self.batch.dropdown => ScreenId::FolderMarking,
            Mode::Dropdown => ScreenId::Folder,
            Mode::Batch if self.batch.choosing() => ScreenId::BatchLayout,
            Mode::Batch => ScreenId::BatchMarking,
            Mode::Path => ScreenId::PathBar,
            Mode::Child => ScreenId::PathChildren,
            Mode::Inventory if self.inventory.specs.is_some() => ScreenId::InventorySpecs,
            Mode::Inventory => ScreenId::Inventory,
            Mode::Info => ScreenId::ExplainPopup,
            _ => ScreenId::Grid,
        }
    }

    /// Applies the keys that act on the deck in use: anchoring it and
    /// switching to another. The key table offers them only on the grid.
    /// None lets the caller go on to the screen's own handler.
    fn handle_deck_keys(&mut self, key: &Key) -> Option<Vec<Cmd>> {
        match self.act(key) {
            Action::PinDeck => Some(self.toggle_profile_lock()),
            Action::SwitchDeck => {
                self.switch_to_profile_index(digit(key));
                Some(Vec::new())
            }
            Action::PrevDeck => {
                self.handle_profile_cycle(-1);
                Some(Vec::new())
            }
            Action::NextDeck => {
                self.handle_profile_cycle(1);
                Some(Vec::new())
            }
            _ => None,
        }
    }

    /// Starts a leader sequence: mark pending and schedule the timeout. An
    /// unmatched continuation or the timeout cancels the sequence and
    /// swallows the key: a half-typed sequence must never fire the key's
    /// normal meaning.
    pub(super) fn arm_leader(&mut self) -> Vec<Cmd> {
        self.leader.pending = true;
        self.leader.seq += 1;
        vec![Cmd::After(LEADER_WINDOW, Msg::LeaderTimeout(self.leader.seq))]
    }

    /// Consumes the key after the leader. Every path returns with the
    /// sequence disarmed; unknown keys are swallowed on purpose.
    pub(super) fn handle_leader_continuation(&mut self, key: &Key) -> Vec<Cmd> {
        let act = self.config.screen(ScreenId::GridLeader).act(&key.name);
        self.leader.pending = false;
        match act {
            Action::PickDeck => {
                self.switch_to_profile_index(digit(key));
                Vec::new()
            }
            Action::Batch => self.enter_batch_mode(),
            _ => Vec::new(),
        }
    }

    // ── The active profile ───────────────────────────────────────────

    /// The name of the currently active profile, or "" when no profiles are
    /// loaded. Spawned commands see it as RAKO_PROFILE.
    pub fn active_profile_name(&self) -> String {
        if self.profile.rescue { String::new() } else { self.profile.deck_name().to_string() }
    }

    pub(super) fn set_profile_status(&mut self, message: &str, positive: bool) -> Vec<Cmd> {
        self.profile.status_message = message.to_string();
        self.profile.status_positive = positive;
        if message.trim().is_empty() {
            self.profile.status_clear_timer_id = 0;
            return Vec::new();
        }
        self.profile.next_timer_id += 1;
        self.profile.status_clear_timer_id = self.profile.next_timer_id;
        vec![status_clear_tick(self.profile.next_timer_id)]
    }

    fn toggle_profile_lock(&mut self) -> Vec<Cmd> {
        if self.profile.config_dir.as_os_str().is_empty() {
            return self.set_profile_status("Cannot anchor: no config folder", false);
        }
        let current = self.active_profile_name();
        if current.is_empty() {
            return self.set_profile_status("Nothing to anchor in Rescue Mode", false);
        }
        let anchored_here = self.profile.locked
            && !self.profile.pivot_name.is_empty()
            && normalize_name(&self.profile.pivot_name) == normalize_name(&current);
        let result = if anchored_here {
            lair::delete_pivot_profile(&self.profile.config_dir)
        } else {
            lair::write_pivot_locked(&self.profile.config_dir, &current)
        };
        if let Err(e) = result {
            log::warn!("pivot update failed: {e}");
            return self.set_profile_status("Could not save the anchor", false);
        }
        if anchored_here {
            self.profile.locked = false;
            self.profile.pivot_name.clear();
            self.set_profile_status("Anchor lifted", false)
        } else {
            self.profile.locked = true;
            self.profile.pivot_name = current.clone();
            self.set_profile_status(&format!("Anchored {current}"), true)
        }
    }

    /// Switches to the profile at target, and reports whether it did: not
    /// when there is none, or its file is gone.
    pub(super) fn switch_to_profile_index(&mut self, target: usize) -> bool {
        let Some(selected) = self.profile.profiles.get(target) else {
            return false;
        };
        let there = match (selected.path.parent(), selected.path.file_name()) {
            (Some(dir), Some(file)) => lair::exists(dir, file),
            _ => false,
        };
        if !there {
            log::warn!("skipping missing profile: {}", selected.path.display());
            return false;
        }
        let cfg = settings::apply_profile_overlay(&self.profile.base, &selected.profile);
        self.profile.session_profile = selected.name.clone();
        self.profile.active_index = target;
        self.profile.rescue = false;
        self.apply_config(cfg);
        true
    }

    fn handle_profile_cycle(&mut self, direction: i64) {
        let total = self.profile.profiles.len();
        if total <= 1 {
            return;
        }
        let current = self.profile.active_index;
        // Only try up to total times, starting from 1 to avoid re-selecting
        // the current profile immediately.
        for i in 1..=total as i64 {
            if self.switch_to_profile_index(next_profile_index(current, direction * i, total)) {
                return;
            }
        }
    }

    // ── The lock ─────────────────────────────────────────────────────

    pub(super) fn enter_locked_mode(&mut self) {
        if self.mode != Mode::Locked {
            self.lock.mode_before = self.mode;
        }
        self.mode = Mode::Locked;
        self.lock.progress = 0;
        self.lock.last_direction = 0;
        self.sheet = None; // nobody is reading it any more; unlocking must not spend a key on it
    }

    /// Restores the mode locked from. Anything that piled up while locked
    /// surfaces afterward via present_deferred_if_safe.
    pub(super) fn exit_locked_mode(&mut self) {
        if self.mode == Mode::Locked {
            self.mode = self.lock.mode_before;
        }
        self.lock.last_activity = Instant::now();
        self.lock.progress = 0;
        self.lock.last_direction = 0;
    }

    fn update_locked_mode(&mut self, key: &Key) -> Vec<Cmd> {
        let dir = pump_direction_for_key(&key.name);
        if dir != 0 && self.lock.pump(dir) {
            log::info!("Unlocking via pump sequence after {} steps", self.lock.progress);
            self.exit_locked_mode();
        }
        Vec::new()
    }

    // ── Glassroot ────────────────────────────────────────────────────
    //
    // Glassroot is rako's kiosk lockdown (--glassroot): the session may only
    // see and run what its decks offer. This is the single policy point.
    //
    // Blocked: entering inventory, entering path mode, toggling the anchor,
    // copying to the clipboard, starting a batch, and exposing config/rescue
    // details when a profile is broken or no profiles are equipped at all
    // (the session ends silently instead). File editing is blocked
    // transitively (it lives inside inventory mode) plus a check at the
    // handler: an editor is a shell.
    //
    // Deliberately allowed: profile switching/cycling and the explain popup.
    // Operator contract: every profile equipped on a glassroot box must be
    // kiosk-safe, because a session can reach all of them.
    //
    // Which keys those are is marked in the key table (gated); the key sheet
    // leaves the same ones out.

    /// Reports whether glassroot suppresses this keypress: the grid's gated
    /// keys, whichever screen the guest is on. A key that leaves the kiosk
    /// does nothing anywhere.
    fn glassroot_blocks_key(&self, key: &Key) -> bool {
        self.glassroot_mode
            && self.config.screen(ScreenId::Grid).binds.iter().any(|b| b.gated && b.keys.contains(&key.name))
    }

    /// Reports whether clipboard copy is permitted. Copy starts clipboard
    /// tools on the host and can expose broken-profile TOML contents, so
    /// glassroot forbids it.
    pub(super) fn allow_copy(&self) -> bool {
        !self.glassroot_mode
    }

    /// Reports whether a batch may start. A batch hands the guest a full tmux
    /// or herdr session, far outside the kiosk contract.
    pub(super) fn allow_batch(&self) -> bool {
        !self.glassroot_mode
    }

    /// Ends the session silently with exit code 1. Glassroot never shows
    /// rescue mode or config internals on a broken profile.
    pub(super) fn fail_glassroot(&mut self) -> Vec<Cmd> {
        self.quitting = true;
        self.exit_code = 1;
        vec![Cmd::Quit]
    }

    // ── Cells ────────────────────────────────────────────────────────
    //
    // A cell is known by the square it stands on. Its name is a label: two
    // cells may share one, and then the name says nothing about which is meant.

    /// The command the grid shows at row and col, with the Selection that
    /// picks it; None for an empty square.
    pub(super) fn cell_at(&self, row: usize, col: usize) -> Option<(&Command, Selection)> {
        let i = profile::shown_at(&self.config.commands, self.config.x, self.config.y, row, col)?;
        Some((&self.config.commands[i], Selection { n: i + 1, item: 0 }))
    }

    /// The cell under the cursor. A cell without a name is drawn empty and
    /// cannot be picked.
    pub(super) fn cursor_cell(&self) -> Option<(&Command, Selection)> {
        self.cell_at(self.grid_nav.cursor_row, self.grid_nav.cursor_col).filter(|(cell, _)| !cell.name.is_empty())
    }

    /// The folder cell the open dropdown belongs to.
    pub(super) fn dropdown_cell(&self) -> Option<(&Command, Selection)> {
        self.cell_at(self.dropdown.row, self.dropdown.col)
    }
}

/// Asks for the next network reading in a while.
fn network_tick() -> Cmd {
    Cmd::CheckNetworkAfter(Duration::from_millis(2500))
}

/// Checks for auto-lock every 30 seconds.
fn lock_check_tick() -> Cmd {
    Cmd::After(Duration::from_secs(30), Msg::LockCheck)
}

/// Clears the status line set under timer id, once it has been up long enough.
fn status_clear_tick(id: u64) -> Cmd {
    Cmd::After(PROFILE_STATUS_DURATION, Msg::ProfileStatusClear(id))
}

/// The 0-based number a 1-9 key, bare or in a chord, ends in.
pub(super) fn digit(key: &Key) -> usize {
    key.name.bytes().last().map_or(0, |b| b.wrapping_sub(b'1') as usize)
}

pub(super) fn is_up(c: &InputConfig, key: &Key) -> bool {
    c.nav_up.contains(&key.name)
}

pub(super) fn is_down(c: &InputConfig, key: &Key) -> bool {
    c.nav_down.contains(&key.name)
}

pub(super) fn is_left(c: &InputConfig, key: &Key) -> bool {
    c.nav_left.contains(&key.name)
}

pub(super) fn is_right(c: &InputConfig, key: &Key) -> bool {
    c.nav_right.contains(&key.name)
}

impl super::model::ProfileState {
    /// The display name of the active profile, "Rescue" when there are no
    /// profiles or the rescue grid is what's showing.
    pub(super) fn active_name(&self) -> &str {
        match self.profiles.get(self.active_index).or(self.profiles.first()) {
            Some(p) if !self.rescue && !p.name.trim().is_empty() => &p.name,
            _ => "Rescue",
        }
    }

    /// The active deck's name, or the one rescue goes back to.
    pub(super) fn deck_name(&self) -> &str {
        self.profiles.get(self.active_index).map_or("", |p| &p.name)
    }
}

/// The next profile index in direction (1 next, -1 previous), wrapping.
fn next_profile_index(current: usize, direction: i64, total: usize) -> usize {
    if total == 0 {
        return 0;
    }
    (current as i64 + direction).rem_euclid(total as i64) as usize
}

/// The pump direction of a key: -1 for left, h, a; 1 for right, l, d; else 0.
fn pump_direction_for_key(key: &str) -> i8 {
    match key {
        "left" | "h" | "a" => -1,
        "right" | "l" | "d" => 1,
        _ => 0,
    }
}

impl super::model::LockState {
    /// Advances the unlock slider for one keypress: alternating directions
    /// fill it, repeating a direction drains it. Reports whether the goal was
    /// hit.
    fn pump(&mut self, dir: i8) -> bool {
        if self.last_direction == dir {
            self.progress = self.progress.saturating_sub(1);
            return false;
        }
        self.last_direction = dir;
        let goal = if self.pump_goal == 0 { DEFAULT_LOCK_PUMP_GOAL } else { self.pump_goal };
        self.progress = (self.progress + 1).min(goal);
        self.progress >= goal
    }
}

/// Reports whether a freshly loaded bundle must not be shown in a glassroot
/// session: broken profiles expose TOML details, and zero equipped profiles
/// would land in the rescue grid (config-editing cells).
pub(super) fn glassroot_rejects_bundle(b: &ConfigBundle) -> bool {
    !b.broken.is_empty() || b.profiles.is_empty()
}

/// Reports whether bundle still has a deck file of that name, working or
/// broken.
fn loads(bundle: &ConfigBundle, name: &str) -> bool {
    let name = equip::normalize_name(name);
    bundle.profiles.iter().any(|p| normalize_name(&p.name) == name)
        || bundle.broken.iter().any(|b| normalize_name(&b.name) == name)
}

/// The status line for a load that no longer has the deck the screen was on
/// (before; "" when there was none), or "". It compares before with after
/// and keeps nothing, so a second load of the same files has nothing to say.
/// pin is the deck anchored before the load.
fn gone_note(before: &str, pin: &str, bundle: &ConfigBundle) -> String {
    if before.is_empty() || loads(bundle, before) {
        return String::new();
    }
    let mut note = format!("{before} is no longer equipped · {}", now_on(bundle));
    if normalize_name(pin) == normalize_name(before) && bundle.locked_name.is_empty() {
        note += " · anchor lifted";
    }
    note
}

/// Says which deck a load ended on.
fn now_on(bundle: &ConfigBundle) -> String {
    match bundle.profiles.get(bundle.active_index) {
        Some(p) if !bundle.rescue => format!("now on {}", p.name),
        _ => "nothing is equipped: this is the rescue grid".to_string(),
    }
}

/// The inventory and the editor's part of the dispatch.
impl Model {
    /// Reloads after the editor closes: broken decks go to the queue, else
    /// back to the inventory with a verdict. Its lists stay; an edit moves no
    /// deck.
    pub(super) fn after_edit(&mut self, err: Option<String>, path: &std::path::Path) -> Vec<Cmd> {
        let back = |m: &mut Model, status: String, ok: bool| {
            (m.inventory.status, m.inventory.status_ok) = (status, ok);
            if !m.protects_mode() {
                m.mode = Mode::Inventory;
            }
            Vec::new()
        };
        if let Some(err) = err {
            return back(self, format!("Edit failed: {err}"), false);
        }
        // The edit may have changed any equipped profile: reload the bundle.
        let bundle = match self.reload() {
            Ok(bundle) => bundle,
            Err(e) => return back(self, format!("Reload failed: {e}"), false),
        };
        if self.glassroot_mode && glassroot_rejects_bundle(&bundle) {
            return self.fail_glassroot();
        }
        self.apply_bundle(&bundle);
        if !bundle.broken.is_empty() {
            self.profile.pending_errors.extend(bundle.broken.iter().cloned());
            self.profile.error_queue_active = true;
            self.present_next_broken_profile();
            return Vec::new();
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // Not under the config directory: lair will refuse it.
        let rel = path.strip_prefix(&self.profile.config_dir).unwrap_or(path);
        match lair::check_profile_file(&self.profile.config_dir, rel) {
            Err(e) => back(self, format!("⚠️ {name} has errors: {e}"), false),
            Ok(()) => back(self, format!("✓ Saved: {name}"), true),
        }
    }

    /// Rereads the decks on disk while the inventory is open. When they
    /// changed since the last read, the lists are replaced and any staged
    /// moves go with them: they were made against a stale picture.
    fn refresh_inventory(&mut self) {
        let fresh = InventoryModel::init(&self.profile.config_dir);
        if fresh.err.is_none() && self.inventory.err.is_none() && fresh.seen == self.inventory.seen {
            return;
        }
        let prev = std::mem::replace(&mut self.inventory, fresh);
        if self.inventory.err.is_none() {
            // A failed rebuild has no lists; the view shows err.
            self.inventory.focus = prev.focus;
            self.inventory.cursor = prev.cursor;
            if let Some(list) = self.inventory.focused_list() {
                self.inventory.cursor = self.inventory.cursor.min(list.len().saturating_sub(1));
            }
            self.inventory.status = "Profiles changed on disk — inventory reloaded".to_string();
        }
    }
}
