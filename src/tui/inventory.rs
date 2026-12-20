//! The inventory screen: two lists of profiles, equipped and stashed. Lifting
//! and placing, and a spec, only stage an arrangement; Apply carries it out.
//! Trash and edit act on the file at once.

use std::path::{Path, PathBuf};

use super::key::{Key, Kind};
use super::model::{Cmd, Mode, Model, Msg};
use super::paint::{Align, Block, Line, Paint, block_width, join_horizontal};
use super::specs::SpecsOverlay;
use super::styles::{MARGIN_H, MARGIN_V, Styles};
use super::update::{is_left, is_up};
use super::view::{calculate_layout, LAYOUT_SIDE_MARGIN};
use super::viewport::{visible_count, window};
use crate::equip::{self, InventoryState, List, Location, MAX_EQUIPPED, PROFILE_SUFFIX, normalize_name};
use crate::settings::{Action, ScreenId};
use crate::{glyph, lair, version};

/// The four things the cursor can stand on, stacked in the order ↑/↓ walk
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(super) enum Focus {
    #[default]
    Visible,
    Inventory,
    Apply,
    Rescue,
}

impl Focus {
    fn list(self) -> Option<List> {
        match self {
            Focus::Visible => Some(List::Visible),
            Focus::Inventory => Some(List::Inventory),
            _ => None,
        }
    }

    fn up(self) -> Focus {
        match self {
            Focus::Rescue => Focus::Apply,
            Focus::Apply => Focus::Inventory,
            _ => Focus::Visible,
        }
    }

    fn down(self) -> Focus {
        match self {
            Focus::Visible => Focus::Inventory,
            Focus::Inventory => Focus::Apply,
            _ => Focus::Rescue,
        }
    }
}

/// A delete waiting on confirmation: the user types the profile's name before
/// the file at rel is moved to trash. Trashing is only reversible by hand, so
/// the keystroke that arms it must not be the one that performs it.
#[derive(Debug, Clone, Default)]
pub(super) struct PendingDelete {
    /// The path relative to the config dir.
    rel: PathBuf,
    /// The display name the user has to type.
    pub(super) name: String,
    /// The file is a link: only the link goes, and the texts say so.
    link: bool,
    pub(super) typed: String,
}

/// The state of the inventory screen.
#[derive(Debug, Clone, Default)]
pub(super) struct InventoryModel {
    pub state: InventoryState,
    /// The position in the current list.
    pub cursor: usize,
    pub focus: Focus,
    /// The feedback line, and whether it is a confirmation rather than a
    /// refusal.
    pub status: String,
    pub status_ok: bool,
    /// An error that takes the screen.
    pub err: Option<String>,
    /// The armed delete confirmation.
    pub pending: Option<PendingDelete>,
    /// The spec-function picker, None when it is closed.
    pub specs: Option<SpecsOverlay>,
    /// Both lists as last read from disk, so a refresh can tell a change on
    /// disk from a staged move.
    pub seen: [Vec<String>; 2],
    /// Set by a first press to leave while moves are staged; the same press
    /// again discards them. Any other key takes it back.
    leaving: bool,
}

impl InventoryModel {
    /// Reads the lists from disk.
    pub(super) fn init(config_dir: &Path) -> InventoryModel {
        let read = || -> lair::Result<InventoryModel> {
            lair::make_inventory(config_dir)?;
            let equipped = lair::list(config_dir, Location::Equipped)?;
            let stashed = lair::list(config_dir, Location::Inventory)?;
            // Equipped decks in the grid's order; an unreadable pivot.toml means none saved.
            let pivot = lair::read_pivot_profile(config_dir).unwrap_or_default();
            let visible = equip::order(&equip::files(&equipped), &pivot.equipped_order);
            let inventory = equip::files(&stashed);
            Ok(InventoryModel {
                state: InventoryState::new(&visible, &inventory, MAX_EQUIPPED),
                seen: [visible, inventory],
                ..InventoryModel::default()
            })
        };
        read().unwrap_or_else(|e| {
            log::warn!("could not read the inventory: {e}");
            InventoryModel { err: Some(e.to_string()), ..InventoryModel::default() }
        })
    }

    /// The list the cursor is in; None on a button.
    pub(super) fn focused_list(&self) -> Option<&Vec<String>> {
        self.focus.list().map(|l| self.state.list(l))
    }

    /// Says what Apply would change, in a few words: "" when the lists are as
    /// they are on disk. Lifting and placing, and a spec, only stage; trash
    /// and edit act on the file at once and never show here.
    pub(super) fn staged(&self) -> String {
        let lists = [&self.state.visible, &self.state.inventory];
        let mut moves: usize =
            lists.iter().zip(&self.seen).map(|(list, seen)| list.iter().filter(|f| !seen.contains(f)).count()).sum();
        moves += usize::from(self.state.held_item.is_some());
        match moves {
            1 => "1 move".to_string(),
            0 if self.state.visible != self.seen[0] => "new order".to_string(),
            0 => String::new(),
            n => format!("{n} moves"),
        }
    }

    /// The one extra place the cursor has while a deck is held: the held deck
    /// is drawn at the cursor, between the others, and may go after the last
    /// of them.
    fn slot_for_held(&self) -> usize {
        usize::from(self.state.held_item.is_some())
    }

    /// Asked by every way out of the inventory that drops staged moves. The
    /// first press stays and says what would be lost; the same press again
    /// goes.
    fn keep_staged(&mut self, armed: bool, again: &str) -> bool {
        let staged = self.staged();
        if staged.is_empty() || armed {
            return false;
        }
        self.leaving = true;
        self.status = format!("{staged} not applied — {again} again to discard");
        true
    }

    /// Finds where the highlighted deck really is: staged moves leave files
    /// in place, so it may differ from its list. The path is relative to
    /// config_dir.
    fn selected_file(&self, config_dir: &Path) -> Option<(PathBuf, String)> {
        let file = self.focused_list()?.get(self.cursor)?;
        let name = file.strip_suffix(PROFILE_SUFFIX).unwrap_or(file).to_string();
        let stashed = Path::new(lair::INVENTORY_DIR_NAME).join(file);
        if lair::exists(config_dir, file) {
            Some((PathBuf::from(file), name))
        } else if lair::exists(config_dir, &stashed) {
            Some((stashed, name))
        } else {
            None
        }
    }

    /// Removes the highlighted entry from its staged list after the file
    /// behind it is gone, keeping the cursor in range. The list is edited in
    /// place rather than rebuilt from disk so an unapplied arrangement
    /// survives.
    fn drop_selected(&mut self) {
        let Some(list) = self.focus.list() else { return };
        let list = match list {
            List::Visible => &mut self.state.visible,
            List::Inventory => &mut self.state.inventory,
        };
        if self.cursor < list.len() {
            list.remove(self.cursor);
            self.cursor = self.cursor.min(list.len().saturating_sub(1));
        }
    }
}

/// Reconciles disk to the visible list and saves its order, then asks for a
/// reload; a failure takes the inventory's screen.
fn apply_inventory_changes(config_dir: &Path, visible: &[String]) -> Msg {
    let desired: Vec<String> =
        visible.iter().map(|v| v.strip_suffix(PROFILE_SUFFIX).unwrap_or(v).to_string()).collect();
    // Equip and stash files to match the arrangement.
    if let (_, Err(e)) = lair::reconcile(config_dir, &desired) {
        return Msg::InventoryError(format!("apply inventory changes failed: {e}"));
    }
    // Keep the visible order in pivot.toml as equipped_order.
    if let Err(e) = lair::write_pivot_equipped_order(config_dir, &desired) {
        return Msg::InventoryError(format!("could not save the profile order: pivot.toml: {e}"));
    }
    Msg::ReloadProfiles
}

fn deck_name(file: &str) -> &str {
    file.strip_suffix(PROFILE_SUFFIX).unwrap_or(file)
}

impl Model {
    /// Reports whether name is the profile the anchor points at. Moving or
    /// deleting it would quietly change what rako launches next, so both
    /// refuse and send the user to the grid to lift the anchor themselves.
    pub(super) fn is_locked_profile(&self, name: &str) -> bool {
        !self.profile.pivot_name.is_empty() && normalize_name(&self.profile.pivot_name) == normalize_name(name)
    }

    /// The message both guards show, naming the configured key.
    fn locked_refusal(&self) -> String {
        format!("Anchored profile — lift the anchor with {} in the grid", self.config.keys.lock)
    }

    pub(super) fn update_inventory_mode(&mut self, key: &Key) -> Vec<Cmd> {
        if self.inventory.err.is_some() {
            // Any key dismisses an error.
            self.mode = Mode::Grid;
            self.inventory.err = None;
            return Vec::new();
        }
        // An armed delete swallows every key: the name is typed one character
        // at a time, so letters must reach the prompt instead of firing their
        // normal action.
        if self.inventory.pending.is_some() {
            return self.update_pending_delete(key);
        }
        // The spec picker owns every key while it is open: the inventory's
        // own bindings act on a cursor the user can no longer see.
        if self.inventory.specs.is_some() {
            return self.update_specs_overlay(key);
        }

        // Each keystroke starts from a clean slate, so a rejected action's
        // message reads as feedback on the last key rather than lingering
        // over later ones.
        let config_dir = self.profile.config_dir.clone();
        let glassroot = self.glassroot_mode;
        let act = self.config.screen(ScreenId::Inventory).act(&key.name);
        let (left, up) = (is_left(&self.config.keys, key), is_up(&self.config.keys, key));
        let inv = &mut self.inventory;
        inv.status.clear();
        inv.status_ok = false;
        let armed = std::mem::take(&mut inv.leaving);
        let held = inv.state.held_item.is_some();

        match act {
            Action::Back => {
                if !inv.keep_staged(armed, "Esc") {
                    self.present_next_broken_profile(); // on to the next error, or the grid
                }
            }
            Action::Quit => {
                self.quitting = true;
                return vec![Cmd::Quit];
            }
            Action::MoveV => {
                if up {
                    if inv.focus != Focus::Visible {
                        inv.focus = inv.focus.up();
                        inv.cursor = 0;
                    }
                } else if held && inv.focus == Focus::Inventory {
                    // A held deck is drawn in a list, where it will land.
                    // Below the lists there is nowhere to show it.
                    inv.status = "Place the profile first".to_string();
                } else if inv.focus != Focus::Rescue {
                    inv.focus = inv.focus.down();
                    inv.cursor = 0;
                }
            }
            Action::MoveH => {
                if let Some(len) = inv.focused_list().map(Vec::len) {
                    if left {
                        inv.cursor = inv.cursor.saturating_sub(1);
                    } else if inv.cursor + 1 < len + inv.slot_for_held() {
                        inv.cursor += 1;
                    }
                }
            }
            // Open the spec picker.
            Action::Specs => {
                if held {
                    inv.status = "Place the held item before choosing a spec".to_string();
                } else {
                    let plans = self.build_spec_plans();
                    self.inventory.specs = Some(SpecsOverlay { plans, cursor: 0 });
                }
            }
            // Edit the selected profile file in the user's editor.
            Action::Edit => {
                // Glassroot gates the inventory itself; kept as defence in
                // depth: an editor is a shell.
                if glassroot {
                    return Vec::new();
                }
                if held {
                    inv.status = "Place the held item before editing".to_string();
                } else if let Some((rel, _)) = inv.selected_file(&config_dir) {
                    return vec![Cmd::Edit(config_dir.join(rel))];
                }
            }
            // Arm a delete; the trashing itself waits on the typed name.
            Action::Trash => {
                // Kept as defence in depth: this destroys a file.
                if glassroot {
                    return Vec::new();
                }
                if held {
                    inv.status = "Place the held item before deleting".to_string();
                } else if let Some((rel, name)) = inv.selected_file(&config_dir) {
                    if self.is_locked_profile(&name) {
                        self.inventory.status = self.locked_refusal();
                    } else {
                        let link = lair::link_target(&config_dir, &rel).is_some();
                        self.inventory.pending = Some(PendingDelete { rel, name, link, typed: String::new() });
                    }
                }
            }
            // Lift and place.
            Action::Confirm => return self.inventory_confirm(armed),
            _ => {}
        }
        Vec::new()
    }

    fn inventory_confirm(&mut self, armed: bool) -> Vec<Cmd> {
        let held = self.inventory.state.held_item.is_some();
        match self.inventory.focus {
            Focus::Apply => {
                if held {
                    self.inventory.status = "Place the held item before applying".to_string();
                    return Vec::new();
                }
                // Apply rearranges profiles, it does not switch them: when
                // nothing has asked for a profile yet, the reload asks for the
                // one on screen instead of taking the first in the new order.
                if self.profile.session_profile.is_empty() && self.setup.profile.is_empty() && !self.profile.rescue {
                    self.profile.session_profile = self.profile.deck_name().to_string();
                }
                vec![Cmd::Send(apply_inventory_changes(&self.profile.config_dir, &self.inventory.state.visible))]
            }
            Focus::Rescue => {
                if !self.inventory.keep_staged(armed, "Enter") {
                    self.mode = Mode::Grid;
                    self.enter_rescue();
                }
                Vec::new()
            }
            focus => {
                let Some(list) = focus.list() else { return Vec::new() };
                let cursor = self.inventory.cursor;
                if held {
                    if let Err(e) = self.inventory.state.place_item(list, cursor) {
                        self.inventory.status = e;
                    }
                    return Vec::new();
                }
                // Refusing the lift is what blocks the move: nothing can be
                // placed that was never picked up. Without this, stashing the
                // anchored profile leaves pivot.toml pointing at an unequipped
                // profile, which drops the next launch into the rescue grid.
                let anchored = self.inventory.state.list(list).get(cursor).is_some_and(|f| self.is_locked_profile(deck_name(f)));
                if anchored {
                    self.inventory.status = self.locked_refusal();
                    return Vec::new();
                }
                // The cursor stays: it now stands for the held deck, drawn
                // where it was lifted from, which is where Enter would put it
                // back.
                if let Err(e) = self.inventory.state.pick_up_item(list, cursor) {
                    self.inventory.status = e;
                }
                Vec::new()
            }
        }
    }

    /// Drives the typed-name confirmation. Cancel is esc alone, not the
    /// table's Back, which also takes 'q': while typing a name every letter
    /// has to stay a literal.
    fn update_pending_delete(&mut self, key: &Key) -> Vec<Cmd> {
        if self.glassroot_mode {
            // Glassroot gates the inventory itself, and arming re-checks;
            // kept as defence in depth: this is the step that destroys the
            // file, so it must not be the one place that trusts the gate
            // above it.
            self.inventory.pending = None;
            return Vec::new();
        }
        let inv = &mut self.inventory;
        let Some(pd) = &mut inv.pending else { return Vec::new() };
        match key.kind {
            Kind::Esc => {
                inv.pending = None;
                inv.status = "Cancelled".to_string();
            }
            Kind::CtrlC => {
                self.quitting = true;
                return vec![Cmd::Quit];
            }
            Kind::Backspace => {
                pd.typed.pop();
            }
            Kind::Text => pd.typed.push_str(&key.text),
            Kind::Enter => {
                let pd = std::mem::take(pd);
                inv.pending = None;
                if normalize_name(&pd.typed) != normalize_name(&pd.name) {
                    inv.status = "Name doesn't match — nothing deleted".to_string();
                    return Vec::new();
                }
                if let Err(e) = lair::move_to_trash(&self.profile.config_dir, &pd.rel) {
                    inv.status = format!("Could not delete: {e}");
                    return Vec::new();
                }
                inv.drop_selected();
                // rako's own trashing is no news to a refresh.
                let file = pd.rel.file_name().unwrap_or_default().to_string_lossy().into_owned();
                for seen in &mut inv.seen {
                    seen.retain(|f| *f != file);
                }
                inv.status_ok = true;
                inv.status = if pd.link {
                    format!("Trashed the link {} → trash/ · the file stays", pd.name)
                } else {
                    format!("Trashed {} → trash/", pd.name)
                };
            }
            _ => {}
        }
        Vec::new()
    }

    // ── Drawing ──────────────────────────────────────────────────────

    /// Reports whether name is the deck the grid is showing.
    fn is_active_profile(&self, name: &str) -> bool {
        let active = self.active_profile_name();
        !active.is_empty() && normalize_name(&active) == normalize_name(name)
    }

    /// Says what is special about the deck under the cursor: the one in use,
    /// the anchored one. It reads off the status line while nothing else has
    /// something to say there.
    fn about_selected(&self) -> String {
        let inv = &self.inventory;
        // While a deck is held the cursor stands for it, not for one in the list.
        let Some(file) = inv.focused_list().and_then(|l| l.get(inv.cursor)).filter(|_| inv.state.held_item.is_none())
        else {
            return String::new();
        };
        let name = deck_name(file);
        let mut about = Vec::new();
        if self.is_active_profile(name) {
            about.push("active profile".to_string());
        }
        if self.is_locked_profile(name) {
            about.push(format!("anchored — lift it with {} in the grid", self.config.keys.lock));
        }
        about.join(" · ")
    }

    /// The inventory screen, its footer carrying hint.
    pub(super) fn view_inventory_mode(&self, hint: &str) -> Block {
        let s = &self.styles;
        let none = Paint::default();
        // If there's an error, just show that.
        if let Some(err) = &self.inventory.err {
            let mut text = vec![Line::styled("Error", s.error_title)];
            text.extend(super::styles::lines(err, s.error_text));
            text.push(Line::new());
            text.push(Line::styled("Press any key to return to the grid.", s.help));
            return self.frame(&super::paint::join_vertical(Align::Centre, &[text]));
        }
        let wide = self.term_width.saturating_sub(LAYOUT_SIDE_MARGIN);

        // The title asks for a roomy terminal, like the grid's header art.
        let show_title = calculate_layout(self.term_width, self.term_height, &self.config, "Inventory Management");
        let mut title = super::paint::boxed(
            &[Line::styled("Inventory Management", s.title)],
            super::paint::Border::DOUBLE,
            s.inventory_title_border,
            1,
            0,
            none,
        );
        title.push(Line::new());

        let visible = &self.inventory.state.visible;
        let inventory = &self.inventory.state.inventory;
        // The count is of the staged list, so the budget updates while arranging.
        let mut equipped_label = format!("Equipped Items ({}/{MAX_EQUIPPED})", visible.len());
        if visible.len() > MAX_EQUIPPED {
            equipped_label.push_str(&format!(" ⚠ ({MAX_EQUIPPED} max)"));
        }
        let equipped_header = super::styles::padded(&equipped_label, s.list_header);
        let inventory_header = super::styles::padded("Inventory Items", s.list_header);

        // The two buttons, each under margin blank lines. While something is
        // staged the Apply button says so.
        let button = |label: &str, focused: bool, plain: Paint, selected: Paint| {
            if focused {
                Line::styled(format!(" {BUTTON_MARK}{label}   "), selected)
            } else {
                Line::styled(format!("   {label}   "), plain)
            }
        };
        let buttons = |margin: usize| -> (Block, Block) {
            let mut apply_line = button("[ Apply Changes ]", self.inventory.focus == Focus::Apply, s.button, s.selected_button);
            let staged = self.inventory.staged();
            if !staged.is_empty() {
                let room = wide.saturating_sub(apply_line.width()).max(1);
                let note = glyph::truncate(&format!("  {staged} waiting — nothing changes until Apply"), room, "...");
                apply_line.push(note, s.help);
            }
            let rescue_line =
                button("[ Rescue Mode ]", self.inventory.focus == Focus::Rescue, s.rescue_button, s.selected_rescue_button);
            let under = |line: Line| {
                let mut b = vec![Line::new(); margin];
                b.push(line);
                b
            };
            (under(apply_line), under(rescue_line))
        };
        let (mut apply_button, mut rescue_button) = buttons(1);

        // One line under the buttons carries every piece of inventory
        // feedback: a rejected action, and the delete confirmation prompt. It
        // is reserved either way so the lists don't jump when a message
        // appears, and truncated rather than wrapped to keep it one row.
        let fit = |text: &str| glyph::truncate(text, wide, "...");
        let status_line = if let Some(pd) = &self.inventory.pending {
            let prompt = if pd.link {
                format!("Type '{}' to trash its link (the file stays): {}_", pd.name, pd.typed)
            } else {
                format!("Type '{}' to trash it now: {}_", pd.name, pd.typed)
            };
            Line::plain(" ").then(Line::styled(fit(&prompt), s.status_negative))
        } else if !self.inventory.status.is_empty() {
            let paint = if self.inventory.status_ok { s.status_positive } else { s.status_negative };
            Line::plain(" ").then(Line::styled(fit(&self.inventory.status), paint))
        } else {
            match self.about_selected() {
                about if about.is_empty() => Line::plain(" "), // reserve the row
                about => Line::styled(fit(&about), s.help),
            }
        };

        // The footer line carries the key hint, so it is always there.
        // Trimmed like the HOST bar: the version shortens, the hint stays.
        let tail = format!(" | {hint}");
        let room = self.term_width.saturating_sub(MARGIN_H + glyph::width(&tail)).max(1);
        let label = glyph::truncate(&format!("{} | {}", version::APP_NAME, version::string()), room, "...");
        // The hint is not dimmed: it takes the terminal's own text colour.
        let footer_line = Line::styled(format!("{label} | "), s.help).then(Line::plain(hint));
        let footer = |pad: usize| {
            let mut b = vec![Line::new(); pad];
            b.push(footer_line.clone());
            b
        };

        // Everything except the two lists is fixed-height chrome: measure it
        // so the lists get whatever vertical room is actually left.
        let budget = |apply: &Block, rescue: &Block, footer_rows: usize| {
            let mut chrome = 2 + apply.len() + rescue.len() + 1 + footer_rows; // two headers, the status line
            if show_title {
                chrome += title.len();
            }
            self.term_height.saturating_sub(MARGIN_V + chrome)
        };
        let mut fixed_budget = budget(&apply_button, &rescue_button, 1);

        // The screen's blank lines take only room the lists can spare. The
        // ones over the buttons go when a list would otherwise not get a row
        // with its scroll marker. The three over the footer take only room
        // the lists do not need at all.
        let row_height = Styles::CELL_HEIGHT;
        let equipped_whole = self.render_inventory_grid(visible, List::Visible, UNLIMITED_ROW_BUDGET).len();
        let inventory_whole = self.render_inventory_grid(inventory, List::Inventory, UNLIMITED_ROW_BUDGET).len();
        if fixed_budget < equipped_whole.min(row_height + 1) + inventory_whole.min(row_height + 1) {
            (apply_button, rescue_button) = buttons(0);
            fixed_budget = budget(&apply_button, &rescue_button, 1);
        }
        let footer_pad = fixed_budget.saturating_sub(equipped_whole + inventory_whole).min(FOOTER_PAD);
        let fixed_budget = fixed_budget - footer_pad;

        // Split the remaining room between the two lists: whichever is
        // focused gets priority, the other is capped to a small fixed row
        // count, or to its own height when it is shorter. The focused list
        // keeps at least a row and its scroll marker.
        let secondary = MIN_SECONDARY_LIST_ROWS * row_height;
        let (mut equipped_budget, mut inventory_budget) = (secondary.min(equipped_whole), secondary.min(inventory_whole));
        match self.inventory.focus {
            Focus::Visible => {
                inventory_budget = inventory_budget.min(fixed_budget.saturating_sub(equipped_whole.min(row_height + 1)));
                equipped_budget = fixed_budget - inventory_budget;
            }
            Focus::Inventory => {
                equipped_budget = equipped_budget.min(fixed_budget.saturating_sub(inventory_whole.min(row_height + 1)));
                inventory_budget = fixed_budget - equipped_budget;
            }
            _ => {}
        }

        let mut sections: Block = Vec::new();
        if show_title {
            sections.extend(title);
        }
        sections.push(equipped_header);
        sections.extend(self.render_inventory_grid(visible, List::Visible, equipped_budget));
        sections.push(inventory_header);
        sections.extend(self.render_inventory_grid(inventory, List::Inventory, inventory_budget));
        sections.extend(apply_button);
        sections.extend(rescue_button);
        sections.push(status_line);
        sections.extend(footer(footer_pad));

        // The screen is as wide as the terminal, so its left edge stays where
        // it is whatever the lists hold.
        let avail = self.term_width.saturating_sub(MARGIN_H);
        let sections: Block = sections.into_iter().map(|l| l.pad_to(avail, none)).collect();
        self.frame(&sections)
    }

    /// Wraps profiles into rows and windows those rows to row_budget lines,
    /// with the same window and ▴/▾ marker the main grid uses for its own
    /// scrolling. The window centres on the cursor's row when this list is
    /// focused; otherwise it starts from the top.
    pub(super) fn render_inventory_grid(&self, items: &[String], list: List, row_budget: usize) -> Block {
        let s = &self.styles;
        let inv = &self.inventory;
        let focused = inv.focus.list() == Some(list);
        // A held deck is drawn at the cursor, where Enter will put it:
        // between the decks either side of it, or after the last.
        let held = inv.state.held_item.as_ref().filter(|_| focused).map(|item| (inv.cursor.min(items.len()), item));
        let name = |p: &str| {
            if self.is_active_profile(deck_name(p)) { format!("{ACTIVE_MARK}{p}") } else { p.to_string() }
        };
        let held_cell = |item: &str| s.cell_box(Line::styled(format!("« {} »", name(item)), s.selected_cell), true);

        let mut cells: Vec<Block> = Vec::new();
        for (i, p) in items.iter().enumerate() {
            if let Some((at, item)) = held
                && at == i
            {
                cells.push(held_cell(item));
            }
            let selected = focused && held.is_none() && i == inv.cursor;
            let paint = if self.is_locked_profile(deck_name(p)) { s.locked_cell } else { s.cell_text(selected) };
            cells.push(s.cell_box(Line::styled(name(p), paint), selected));
        }
        match held {
            Some((at, item)) if at == items.len() => cells.push(held_cell(item)),
            // A placeholder to stand on while the list is empty.
            None if items.is_empty() => cells.push(s.cell_box(Line::styled(" (empty) ", s.cell_text(focused)), focused)),
            _ => {}
        }
        if cells.is_empty() {
            return Vec::new();
        }

        // Wrap cells into rows of however many fit inside the margin, by each
        // cell's own width: deck names differ in length.
        let room = self.term_width.saturating_sub(MARGIN_H);
        let cursor_cell = focused.then(|| inv.cursor.min(cells.len() - 1));
        let mut rows: Vec<Block> = Vec::new();
        let (mut cursor_row, mut start, mut used) = (0, 0, 0);
        for (i, c) in cells.iter().enumerate() {
            let w = block_width(c);
            if i > start && used + w > room {
                rows.push(join_horizontal(Align::Start, &cells[start..i]));
                (start, used) = (i, 0);
            }
            used += w;
            if cursor_cell == Some(i) {
                cursor_row = rows.len();
            }
        }
        rows.push(join_horizontal(Align::Start, &cells[start..]));

        // reserve 1: the marker line while scrolling
        let win = window(cursor_row, rows.len(), visible_count(row_budget, Styles::CELL_HEIGHT, rows.len(), 1));
        let mut out: Block = rows[win.start..win.end].iter().flatten().cloned().collect();
        if win.scrolling() {
            let down = if win.hidden_after > 0 { "▾" } else { " " };
            let up = if win.hidden_before > 0 { "▴" } else { " " };
            out.push(Line::styled(format!("{down} {up}"), s.selected_cursor));
        }
        out
    }
}

/// Stands before the button the cursor is on, in the place of two columns of
/// its padding: a sign that does not depend on colour.
const BUTTON_MARK: &str = "► ";
/// Stands before the deck the grid is showing.
const ACTIVE_MARK: &str = "▸ ";
/// The blank rows over the footer line, while the lists do not need them.
const FOOTER_PAD: usize = 3;
/// Large enough that every row shows: no scrolling.
const UNLIMITED_ROW_BUDGET: usize = 1 << 30;
/// How many rows the list that is not focused is guaranteed, even when the
/// focused list claims the rest.
const MIN_SECONDARY_LIST_ROWS: usize = 2;

#[cfg(test)]
mod tests {
    use super::*;

    fn inv(visible: &[&str], inventory: &[&str]) -> InventoryModel {
        let own = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        InventoryModel {
            state: InventoryState::new(&own(visible), &own(inventory), MAX_EQUIPPED),
            seen: [own(visible), own(inventory)],
            ..InventoryModel::default()
        }
    }

    // Staged moves are named: what Apply would change, in a few words.
    #[test]
    fn staged_says_what_apply_would_change() {
        let mut m = inv(&["a", "b"], &["c"]);
        assert_eq!(m.staged(), "");
        m.state.pick_up_item(List::Visible, 0).unwrap();
        assert_eq!(m.staged(), "1 move", "a held deck is a move");
        m.state.place_item(List::Visible, 1).unwrap();
        assert_eq!(m.staged(), "new order");
        m.state.pick_up_item(List::Visible, 0).unwrap();
        m.state.place_item(List::Inventory, 0).unwrap();
        m.state.pick_up_item(List::Inventory, 1).unwrap();
        m.state.place_item(List::Visible, 0).unwrap();
        assert_eq!(m.staged(), "2 moves");
    }

    // The first press to leave stays and says what would be lost; the same
    // press again goes.
    #[test]
    fn leaving_with_staged_moves_takes_two_presses() {
        let mut m = inv(&["a"], &["b"]);
        assert!(!m.keep_staged(false, "Esc"), "nothing staged: leave");
        m.state.pick_up_item(List::Inventory, 0).unwrap();
        m.state.place_item(List::Visible, 0).unwrap();
        assert!(m.keep_staged(false, "Esc"));
        assert_eq!(m.status, "1 move not applied — Esc again to discard");
        assert!(m.leaving);
        assert!(!m.keep_staged(true, "Esc"), "the second press goes");
    }

    #[test]
    fn dropping_the_selected_entry_keeps_the_cursor_in_range() {
        let mut m = inv(&["a", "b", "c"], &[]);
        m.cursor = 2;
        m.drop_selected();
        assert_eq!((m.state.visible.clone(), m.cursor), (vec!["a".to_string(), "b".to_string()], 1));
        m.focus = Focus::Apply;
        m.drop_selected();
        assert_eq!(m.state.visible.len(), 2, "a button holds no entry");
    }

    #[test]
    fn focus_walks_lists_then_buttons() {
        assert_eq!(Focus::Visible.down().down().down(), Focus::Rescue);
        assert_eq!(Focus::Rescue.down(), Focus::Rescue);
        assert_eq!(Focus::Rescue.up().up().up().up(), Focus::Visible);
        assert_eq!(Focus::Apply.list(), None);
    }
}
