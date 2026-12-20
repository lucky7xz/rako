//! Drawing: the screen the current mode sits on, with its popups floated
//! over it.

use super::batch::markable;
use super::highlight::{HL_COMMENT, highlight_shell};
use super::model::{DEFAULT_LOCK_PUMP_GOAL, Mode, Model};
use super::paint::{Align, Block, Border, Colour, Line, Paint, block_width, boxed, join_horizontal, join_vertical, overlay, place};
use super::path::MAX_CHILD_DIR_ROWS;
use super::styles::{MARGIN_H, MARGIN_V, POPUP_FRAME_H, POPUP_FRAME_V, Styles, WARN_AMBER, padded};
use super::textwrap::{wrap_script, wrap_text};
use super::viewport::{
    GRID_MAX_TEXT_WIDTH, MIN_CELL_FOOTPRINT, cell_footprint, fit_footprint, fit_rows, scroll_rows, visible_count, window,
};
use crate::equip::MAX_EQUIPPED;
use crate::glyph;
use crate::host::{self, ColorProfile};
use crate::launch::Selection;
use crate::multiplex::{MAX_COMMANDS, PANES_PER_TAB};
use crate::profile::CommandItem;
use crate::settings::Config;

// Layout constants: the geometry of the screen's elements.
const GRID_CELL_HEIGHT: usize = 4;
/// The widest a cell's content is ever allowed to be, with its chrome. Used
/// not to measure real content, but to estimate how much width the grid wants
/// before cells would be compressed.
const COMFORTABLE_CELL_FOOTPRINT: usize = GRID_MAX_TEXT_WIDTH + 4;
/// Logo and spacing.
const LAYOUT_HEADER_HEIGHT: usize = 10;
/// Left and right margins.
pub(super) const LAYOUT_SIDE_MARGIN: usize = 4;
/// Top and bottom padding.
const LAYOUT_VERT_PADDING: usize = 2;
// A bigger grid scrolls instead of demanding more terminal, so layout math
// never claims space for more than this many rows/columns.
const MIN_VISIBLE_GRID_ROWS: usize = 3;
const MIN_VISIBLE_GRID_COLS: usize = 3;

/// Decides whether the header is shown: only when the grid's minimum window,
/// a full footer and the header all fit with room to spare, and the terminal
/// is wide enough for the art. header_art is the header as text (the art, or
/// a view's title), used only to measure its width.
pub(super) fn calculate_layout(term_w: usize, term_h: usize, cfg: &Config, header_art: &str) -> bool {
    // The essential central grid: beyond the minimum window it scrolls, so it
    // never claims more height than that window.
    let grid_height = (cfg.y.max(0) as usize).min(MIN_VISIBLE_GRID_ROWS) * GRID_CELL_HEIGHT;
    // The footer elements (hint, status, profile, path), with breathing room
    // for the grid.
    let footer_height = 14;
    let full_height = grid_height + LAYOUT_HEADER_HEIGHT + footer_height + LAYOUT_VERT_PADDING;

    // If the terminal is too narrow, hide the header too: before the grid
    // would need to compress cells below their comfortable footprint, and
    // before the terminal is narrower than the header itself.
    let art_width = header_art.split('\n').map(glyph::width).max().unwrap_or(0);
    let needed_width = ((cfg.x.max(0) as usize).min(MIN_VISIBLE_GRID_COLS) * COMFORTABLE_CELL_FOOTPRINT)
        .max(art_width)
        + LAYOUT_SIDE_MARGIN;
    term_h >= full_height && term_w >= needed_width
}

/// The digit width of the grid's 1-based row labels.
fn row_label_width(total_rows: usize) -> usize {
    total_rows.to_string().len()
}

fn column_to_letter(col: usize) -> char {
    if col > 25 { '?' } else { (b'A' + col as u8) as char }
}

/// A mark's position in the launch order. Circled digits stay tellable apart
/// from the dropdown's own item numbering, and a batch never exceeds nine.
const MARK_GLYPHS: [&str; 9] = ["①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨"];

/// The platform, spelled as drako spells it on the HOST line.
fn os_arch() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        os => os,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "386",
        arch => arch,
    };
    format!("({os}/{arch})")
}

impl Model {
    /// The screen the current mode sits on, with its popups floated over it.
    /// Explain has no screen of its own: it floats over the one it was opened
    /// from.
    pub fn view(&self) -> Block {
        if self.term_width == 0 {
            return vec![Line::plain("Initializing...")];
        }
        // If even the minimum grid window cannot fit, show the blocking overlay.
        if let Some((req_w, req_h)) = self.below_minimum() {
            return self.render_size_overlay(req_w, req_h);
        }
        // The screen underneath is drawn as its own mode, but its footer hint
        // is this one's: under explain, q is not what the grid makes of it.
        let under = self.underneath();
        let mut frame = self.screen(under, &self.key_hint());
        for popup in self.popups(under) {
            frame = overlay(&frame, &popup, self.term_width, self.term_height);
        }
        frame
    }

    /// The view as plain text, a line break between rows.
    pub fn view_text(&self) -> String {
        super::paint::block_text(&self.view())
    }

    /// The mode whose screen shows beneath the current one. Explain floats
    /// over the screen it was opened from; a profile note returns to the grid
    /// when it is dismissed, so it floats over the grid: a folder it
    /// interrupted belongs to the config the reload replaced.
    fn underneath(&self) -> Mode {
        if self.mode != Mode::Info {
            self.mode
        } else if self.profile.error_queue_active {
            Mode::Grid
        } else {
            self.previous_mode
        }
    }

    /// The screen of mode, with nothing floating over it, its footer carrying
    /// hint. Every mode but the lock screen and the inventory sits on the grid.
    fn screen(&self, mode: Mode, hint: &str) -> Block {
        match mode {
            Mode::Locked => self.view_locked_mode(),
            Mode::Inventory => self.view_inventory_mode(hint),
            _ => self.view_grid(mode, hint),
        }
    }

    /// Lists what floats over the screen of mode under, bottom to top: the
    /// folder's dropdown, or the batch layout dialog that takes its place;
    /// the spec picker; explain; the key sheet. The lock screen hides them
    /// all. A dropdown with no items is a folder that already closed.
    fn popups(&self, under: Mode) -> Vec<Block> {
        let mut ps = Vec::new();
        if self.mode == Mode::Locked {
            return ps;
        }
        if self.batch.choosing() {
            ps.push(self.render_layout_popup());
        } else if under == Mode::Dropdown && !self.dropdown.items.is_empty() {
            ps.push(self.render_dropdown_popup());
        }
        if under == Mode::Inventory && self.inventory.specs.is_some() {
            ps.push(self.render_specs_popup());
        }
        if self.mode == Mode::Info {
            ps.push(self.render_info_popup());
        }
        if self.sheet.is_some() {
            ps.push(self.render_key_sheet());
        }
        ps
    }

    /// Centres content on the screen, inside the margin: the frame is exactly
    /// the terminal's size unless the content is larger.
    pub(super) fn frame(&self, content: &[Line]) -> Block {
        let none = Paint::default();
        let inner = place(self.term_width.saturating_sub(MARGIN_H), self.term_height.saturating_sub(MARGIN_V), content);
        let mut out = vec![Line::new()];
        out.extend(inner.into_iter().map(|l| Line::spaces(MARGIN_H / 2, none).then(l)));
        out.push(Line::new());
        out
    }

    /// The grid screen: header, deck counter, grid and footer.
    ///
    /// The grid comes first: it keeps its minimum window. The deck counter
    /// and the footer's hint line are always there too. Every other line of
    /// the screen is taken only while it fits beside those, in a fixed order
    /// of importance (render_combined_footer), and the grid then gets what is
    /// left.
    fn view_grid(&self, mode: Mode, hint: &str) -> Block {
        let counter = if mode == Mode::Batch { self.batch_count() } else { self.profile_counter() };
        let counter = vec![padded(&counter, self.styles.title)];
        let mut room = self.term_height as i64 - MARGIN_V as i64 - 1 - self.grid_min_height() as i64;

        // The header art asks for a roomy terminal; it is the one piece
        // decided by that estimate, since it is decoration.
        let show_header = calculate_layout(self.term_width, self.term_height, &self.config, &self.styles.header_art);
        let mut header = vec![Line::new()];
        if show_header {
            header = self.styles.render_header_art(self.spinner_view());
            room -= header.len() as i64;
        }
        let (footer, room) = self.render_combined_footer(mode, hint, room);

        // Without the art its place stays a blank line, the last thing to get one.
        let mut top: Vec<Block> = Vec::new();
        if show_header || room > 0 {
            top.push(header);
        }
        top.push(counter);

        // The grid gets whatever vertical space the chrome leaves over.
        let chrome: usize = top.iter().map(Vec::len).sum::<usize>() + footer.len();
        let budget = self.term_height.saturating_sub(MARGIN_V + chrome);
        top.push(self.render_grid(mode, budget));
        let main = join_vertical(Align::Centre, &top);
        self.frame(&join_vertical(Align::Centre, &[main, footer]))
    }

    /// The lines the grid's minimum window takes: the column labels,
    /// MIN_VISIBLE_GRID_ROWS rows (or all of a smaller grid), and the scroll
    /// marker line when there are more.
    fn grid_min_height(&self) -> usize {
        let rows = self.grid_nav.grid.len();
        1 + rows.min(MIN_VISIBLE_GRID_ROWS) * Styles::CELL_HEIGHT + usize::from(rows > MIN_VISIBLE_GRID_ROWS)
    }

    /// The bottom block: NET | hint line | status message | path bar |
    /// folders. room is how many lines it may fill while the grid keeps its
    /// minimum window; the room left over comes back with the block.
    ///
    /// Always there, whatever the room: the hint line (how to find every
    /// other key) and a status message, when there is one (the answer to the
    /// last key). In path mode also the path bar and one folder row, since
    /// that is where the cursor is. The rest is taken while it fits, most
    /// useful first: more folder rows, the path bar, NET, then the blank
    /// lines that set the bars apart.
    ///
    /// Every bar trims to its width rather than wrapping.
    fn render_combined_footer(&self, mode: Mode, hint: &str, mut room: i64) -> (Block, i64) {
        let avail = self.term_width.saturating_sub(LAYOUT_SIDE_MARGIN);
        let hint_bar = self.render_profile_bar(avail, hint);

        // The block's left edge is set by the hint line alone, centred; every
        // other bar starts there and trims at the right. A path growing
        // longer or a traffic figure changing width moves nothing.
        let left = avail.saturating_sub(hint_bar.width()) / 2;
        let width = avail - left;

        let take = |room: &mut i64, lines: i64| {
            if lines > *room {
                return false;
            }
            *room -= lines;
            true
        };

        let status = self.render_status_message(width);
        room -= 1; // the hint line
        if status.is_some() {
            room -= 1;
        }

        let path_bar = self.path.render_path_bar(mode == Mode::Path, &self.styles, width);
        let mut dirs: Block = Vec::new();
        let show_path;
        if mode == Mode::Path || mode == Mode::Child {
            show_path = true;
            let least = self.path.render_child_dirs(mode, &self.styles, width, 1).len() as i64;
            room -= 1 + least;
            let more = (room.max(0) as usize).min(MAX_CHILD_DIR_ROWS - 1);
            dirs = self.path.render_child_dirs(mode, &self.styles, width, 1 + more);
            room -= dirs.len() as i64 - least;
        } else {
            show_path = path_bar.width() > 0 && take(&mut room, 1);
        }
        let show_net = take(&mut room, 1);
        let pad_path = show_path && take(&mut room, 1);
        let pad_hint = show_net && take(&mut room, 1);
        let pad_top = take(&mut room, 1);
        // Outside path mode the folders' place stays a blank line.
        let trailing = dirs.is_empty() && take(&mut room, 1);

        let mut lines: Block = Vec::new();
        if pad_top {
            lines.push(Line::new());
        }
        if show_net {
            lines.push(self.render_network_bar(width));
        }
        if pad_hint {
            lines.push(Line::new());
        }
        lines.push(hint_bar);
        lines.extend(status);
        if pad_path {
            lines.push(Line::new());
        }
        if show_path {
            lines.push(path_bar);
        }
        lines.extend(dirs);
        if trailing {
            lines.push(Line::new());
        }
        let none = Paint::default();
        let block = lines.into_iter().map(|l| Line::spaces(left, none).then(l).pad_to(avail, none)).collect();
        (block, room)
    }

    /// NET | STATUS | THEME. When it doesn't fit, THEME drops first, then
    /// STATUS: NET (live throughput) stays as long as anything does.
    fn render_network_bar(&self, avail: usize) -> Line {
        let s = &self.styles;
        let net = Line::plain("NET: ").then(self.net.traffic.clone());
        let status = Line::plain("STATUS: ").then(self.net.online.clone());
        let mut theme = Line::plain("THEME: ").then(Line::styled(self.config.theme.clone(), s.theme_name));
        if self.colors != ColorProfile::TrueColor {
            theme.push(format!(" ({})", self.colors.name()), s.theme_name);
        }
        let sep = || Line::styled(" | ", s.help);

        let mid = net.clone().then(sep()).then(status);
        let full = mid.clone().then(sep()).then(theme);
        if full.width() <= avail {
            full
        } else if mid.width() <= avail {
            mid
        } else {
            net.truncate(avail, "...")
        }
    }

    /// HOST | PROFILE | anchor/glassroot badges | key hint. When it doesn't
    /// fit, PROFILE drops first, then HOST shortens: the badges and the hint
    /// stay. The badges are what you'd check when something's gone sideways,
    /// and the hint is how you find every other key.
    fn render_profile_bar(&self, avail: usize, hint: &str) -> Line {
        let s = &self.styles;
        // A user name that carries a domain keeps only the name.
        let username = host::username().rsplit('\\').next().unwrap_or_default();
        let sep = || Line::styled(" | ", s.help);
        let host_seg = Line::plain(format!("HOST: {username}@{} {}", host::hostname(), os_arch()));
        let profile_seg = Line::plain(format!("PROFILE: {}", self.profile.active_name()));

        let mut badges = Line::new();
        if !self.profile.pivot_name.is_empty() {
            badges.push(" ", Paint::default());
            badges.push(format!(" ⚓ {} ", self.profile.pivot_name), s.lock_badge);
        }
        if self.glassroot_mode {
            badges.push("🧊 G-ROOT", Paint::fg(Colour::hex("#A8E6CF")));
        }
        // The hint is not dimmed: the terminal's own text colour, like PROFILE.
        let mut tail = Line::plain(hint);
        if badges.width() > 0 {
            tail = badges.then(sep()).then(tail);
        }

        let full = host_seg.clone().then(sep()).then(profile_seg).then(sep()).then(tail.clone());
        if full.width() <= avail {
            return full;
        }
        match avail.checked_sub(sep().width() + tail.width()) {
            Some(room) if room >= 1 => host_seg.truncate(room, "...").then(sep()).then(tail),
            _ => tail.truncate(avail, "..."),
        }
    }

    /// The status message is its own row rather than a segment of the profile
    /// bar: a batch error is often the most important thing on screen, and
    /// shouldn't compete for space with HOST and PROFILE.
    fn render_status_message(&self, avail: usize) -> Option<Line> {
        if self.profile.status_message.is_empty() {
            return None;
        }
        let paint = if self.profile.status_positive { self.styles.status_positive } else { self.styles.status_negative };
        Some(Line::plain(" ").then(Line::styled(self.profile.status_message.clone(), paint)).truncate(avail, "..."))
    }

    fn render_footer(&self) -> Line {
        Line::styled("[ github.com/lucky7xz | {chronyx}.xyz ]", self.styles.footer)
    }

    /// Reports the size the terminal must have when it cannot fit even the
    /// minimum grid window (2x2, capped by the grid's own size). It uses the
    /// same measured quantities as render_grid, so the overlay fires exactly
    /// when the window would otherwise shrink below the floor.
    fn below_minimum(&self) -> Option<(usize, usize)> {
        let total_rows = self.grid_nav.grid.len();
        let total_cols = self.grid_nav.grid.first().map_or(0, Vec::len);
        let (min_rows, min_cols) = (total_rows.min(2), total_cols.min(2));

        // Chrome floor: hidden header/counter/footer still cost one line
        // each, plus the column-header line; the ▾ ▴ marker line only when
        // the axis scrolls.
        let req_h = MARGIN_V + 3 + 1 + min_rows * Styles::CELL_HEIGHT + usize::from(total_rows > min_rows);
        // Cells compress down to MIN_CELL_FOOTPRINT before the overlay fires,
        // so long text cannot raise the demand past a constant; the appended
        // ▸ marker takes two columns while the grid scrolls.
        let req_w = MARGIN_H
            + row_label_width(total_rows)
            + 1
            + min_cols * self.cell_footprint(self.mode).min(MIN_CELL_FOOTPRINT)
            + if total_cols > min_cols { 2 } else { 0 };
        (self.term_width < req_w || self.term_height < req_h).then_some((req_w, req_h))
    }

    /// A centred panel with the current and the required dimensions.
    fn render_size_overlay(&self, req_w: usize, req_h: usize) -> Block {
        let s = &self.styles;
        let none = Paint::default();
        let text = join_vertical(
            Align::Centre,
            &[vec![
                padded("Terminal too small", s.title),
                Line::styled(
                    format!("Current: {}x{}  |  Required: {req_w}x{req_h}", self.term_width, self.term_height),
                    s.help,
                ),
                Line::styled("Hint: maximize the window or lower grid size (x,y)", s.help),
            ]],
        );
        let panel = boxed(&text, Border::ROUNDED, Paint::fg(Colour::hex("#FF5F5F")), 2, 1, none);
        place(self.term_width, self.term_height, &panel)
    }

    // ── The grid ─────────────────────────────────────────────────────

    /// The cell width for the grid as it is drawn now. In batch mode every
    /// cell makes room for its mark, so a short name is not cut to nothing by
    /// the sign in front of it.
    fn cell_footprint(&self, mode: Mode) -> usize {
        let mark = if mode == Mode::Batch { glyph::width("○ ") } else { 0 };
        cell_footprint(&self.grid_nav.grid, mark)
    }

    /// The grid in at most budget_lines terminal lines. When the grid is
    /// bigger than the terminal, a centre-locked window around the cursor is
    /// shown, with markers for the clipped rows and columns.
    fn render_grid(&self, mode: Mode, budget_lines: usize) -> Block {
        let s = &self.styles;
        let none = Paint::default();
        let nav = &self.grid_nav;
        let total_rows = nav.grid.len();
        let total_cols = nav.grid.first().map_or(0, Vec::len);

        // Row labels are 1-based, so the last row is labelled total_rows.
        let label_w = row_label_width(total_rows);
        let width_budget = self.term_width.saturating_sub(MARGIN_H + label_w + 1);
        let cell_w = fit_footprint(self.cell_footprint(mode), width_budget, total_cols);
        let content_w = cell_w - 4;
        // reserve 2: the right scroll marker appended to the header line
        let col_win = window(nav.cursor_col, total_cols, visible_count(width_budget, cell_w, total_cols, 2));
        // The column header takes a line; reserve 1: the marker line under
        // the grid while scrolling.
        let row_budget = budget_lines.saturating_sub(1);
        let row_win = window(nav.cursor_row, total_rows, visible_count(row_budget, Styles::CELL_HEIGHT, total_rows, 1));

        let in_grid_or_batch = mode == Mode::Grid || mode == Mode::Batch;
        // A folder's dropdown floats over the grid, so the folder stays selected.
        let show_cursor = in_grid_or_batch || mode == Mode::Dropdown;

        // The header: each column's letter in a rule as wide as its cell.
        let mut header = Line::new();
        for c in col_win.start..col_win.end {
            let picked = in_grid_or_batch && nav.nav_pending && c == nav.cursor_col;
            let label = Line::styled(format!("[{}]", column_to_letter(c)), if picked { s.picked_label } else { none });
            header.push("┌", none);
            header = header.then(label.centre(cell_w - 2, none).spaces_to("─"));
            header.push("┐", none);
        }

        // The grid: the visible window only, absolute r and c throughout.
        let row_prefix = Line::spaces(label_w + 1, none); // for the lines the row's number is not on
        let mut rows: Vec<Block> = Vec::new();
        for r in row_win.start..row_win.end {
            let cells: Vec<Block> = (col_win.start..col_win.end)
                .map(|c| {
                    let selected = show_cursor && r == nav.cursor_row && c == nav.cursor_col;
                    let text = format!("{}{}", self.batch_cell_prefix(mode, r, c), nav.grid[r][c]);
                    let content = Line::styled(glyph::truncate(&text, content_w, "..."), s.cell_text(selected))
                        .pad_to(content_w, none);
                    s.cell_box(content, selected)
                })
                .collect();
            let flashed = in_grid_or_batch && nav.flash_active && r == nav.cursor_row;
            let number = Line::styled(format!("{:>label_w$}❭", r + 1), if flashed { s.picked_label } else { none });
            // The label goes on the row's middle line.
            let lines = join_horizontal(Align::Start, &cells);
            let mid = lines.len() / 2;
            rows.push(
                lines
                    .into_iter()
                    .enumerate()
                    .map(|(j, line)| if j == mid { number.clone() } else { row_prefix.clone() }.then(line))
                    .collect(),
            );
        }

        // Scroll markers. A marker points at hidden cells: it shows the
        // directions the cursor can still move toward. Both vertical
        // directions share one line under the grid; a blank slot keeps its
        // size constant while scrolling.
        if row_win.scrolling() {
            let down = if row_win.hidden_after > 0 { "▾" } else { " " };
            let up = if row_win.hidden_before > 0 { "▴" } else { " " };
            rows.push(vec![Line::styled(format!("{down} {up}"), s.selected_cursor)]);
        }

        // The header is padded to stand over the grid body; the horizontal
        // scroll markers flank it.
        let padded_header = if col_win.scrolling() {
            let mut line = Line::spaces(label_w - 1, none);
            if col_win.hidden_before > 0 {
                line.push("◂", s.selected_cursor);
            } else {
                line.push(" ", none);
            }
            line.push(" ", none);
            line = line.then(header);
            if col_win.hidden_after > 0 {
                line.push(" ", none);
                line.push("▸", s.selected_cursor);
            }
            line
        } else {
            row_prefix.clone().then(header)
        };
        let body = join_vertical(Align::Centre, &rows);
        join_vertical(Align::Start, &[vec![padded_header], body])
    }

    fn profile_counter(&self) -> String {
        let p = &self.profile;
        let total = p.profiles.len();
        // The rescue grid shows no deck: "< 0 / N >".
        let active = p.profiles.get(p.active_index).filter(|_| !p.rescue);
        let x = if active.is_some() { p.active_index + 1 } else { 0 };

        // Flag both ends of the healthy range: past the cap, cycling still
        // reaches every profile but only the first nine have a 1-9 chord; at
        // zero there is nothing to switch to and the grid is the rescue
        // fallback.
        let mut marker = String::new();
        if total == 0 {
            marker = format!("⚠ (press [{}]) ", self.config.keys.inventory);
        } else if total > MAX_EQUIPPED {
            marker = format!("⚠ ({MAX_EQUIPPED} max) ");
        }
        // A profile that loaded with flaws says so here. No popup: it works,
        // and rako check lists what is wrong.
        if active.is_some_and(|a| !a.flaws.is_empty()) {
            marker = "⚠ (flawed) ".to_string();
        }
        format!("< {x} / {total} {marker}>")
    }

    // ── Batch ────────────────────────────────────────────────────────

    /// The mark count every batch view shows.
    fn batch_count(&self) -> String {
        format!("[ BATCH {}/{MAX_COMMANDS} ]", self.batch.marked.len())
    }

    /// The prefix for sel: its position when marked, ○ when not.
    fn mark_glyph(&self, sel: Selection) -> String {
        match self.batch.mark(sel) {
            0 => "○ ".to_string(),
            i => format!("{} ", MARK_GLYPHS[(i - 1).min(8)]),
        }
    }

    /// Mark glyphs for the folder's items (i is the item's index) while a
    /// dropdown batch is active.
    fn item_mark_prefix(&self, i: usize, item: &CommandItem) -> String {
        match self.dropdown_cell() {
            Some((_, mut sel)) if self.batch.dropdown && !item.command.is_empty() => {
                sel.item = i + 1;
                self.mark_glyph(sel)
            }
            _ => String::new(),
        }
    }

    /// The mark prefix for a cell, and nothing for cells a batch can't include.
    fn batch_cell_prefix(&self, mode: Mode, row: usize, col: usize) -> String {
        match self.cell_at(row, col) {
            Some((cell, sel)) if mode == Mode::Batch && markable(Some(cell)) => self.mark_glyph(sel),
            _ => String::new(),
        }
    }

    /// The batch layout dialog, floated over the grid. It takes the
    /// dropdown's place when the batch came from a folder, so one framed box
    /// is on screen at a time. It draws the fields as a row of grid cells, so
    /// the dialog reads as rako rather than as a form. The focused field's
    /// header rule turns double, which shows focus without relying on colour.
    fn render_layout_popup(&self) -> Block {
        let s = &self.styles;
        let bg = s.popup_bg;
        let fill = Paint::default().on(bg);
        let title = s.title.on(bg);
        let tabs = self.batch.tabs.clone().unwrap_or_default();

        // The dialog's boxes, in a row: the tab count, then one per tab
        // holding the marks it will run.
        let mut fields = vec![("tabs".to_string(), tabs.len().to_string())];
        let mut cell = 0;
        for (i, panes) in tabs.iter().enumerate() {
            let glyphs: Vec<&str> = (cell..cell + panes).map(|j| MARK_GLYPHS[j.min(8)]).collect();
            fields.push((format!("T{}", i + 1), glyphs.join(" ")));
            cell += panes;
        }
        // The content width every box uses. A full tab is the widest a box
        // can get, so it does not change while the knobs turn.
        let full = self.batch.marked.len().min(PANES_PER_TAB);
        let content = glyph::width(&MARK_GLYPHS[..full].join(" ")).max("tabs".len() + 2);

        let (mut head_row, mut cells) = (Line::new(), Vec::new());
        for (i, (label, body)) in fields.iter().enumerate() {
            let focused = i == self.batch.focus;
            let rule = if focused { "═" } else { "─" };
            // Centre the label, then turn the padding into rule: the same
            // trick the grid uses for its column headers.
            let head = Line::styled(format!(" [{label}] "), title).centre(content + 2, fill).spaces_to(rule);
            head_row = head_row.then(Line::styled("┌", fill)).then(head).then(Line::styled("┐", fill));

            let (border, edge) = if focused {
                (Border::CURSOR, s.selected_cell_border.on(bg))
            } else {
                (Border::RETRO, s.cell_border.on(bg))
            };
            let text = Line::styled(body.clone(), s.cell_text(focused).on(bg)).centre(content, fill);
            cells.push(boxed(&[text], border, edge, 1, 0, fill));
        }
        let width = head_row.width();
        let mut raw = vec![head_row];
        raw.extend(join_horizontal(Align::Start, &cells));
        raw.push(Line::new());
        raw.push(Line::styled(format!(" {} ", self.batch_count()), title).centre(width, fill));
        s.frame_popup(&raw)
    }

    // ── The folder's dropdown ────────────────────────────────────────

    /// The open folder's items, floated over the grid.
    fn render_dropdown_popup(&self) -> Block {
        let s = &self.styles;
        let bg = s.popup_bg;
        let fill = Paint::default().on(bg);
        let item_line = |text: String, paint: Paint| {
            Line::styled(" ", fill).then(Line::styled(text, paint.on(bg))).then(Line::styled(" ", fill))
        };

        // Items are always numbered: digits jump the selector; in a dropdown
        // batch each runnable item also carries its mark glyph.
        let raw: Vec<Line> = self
            .dropdown
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let label = format!("{} {}{}", i + 1, self.item_mark_prefix(i, item), item.name);
                if i == self.dropdown.selected_idx {
                    Line::styled("► ", s.selected_cursor.on(bg)).then(item_line(label, s.selected_item))
                } else {
                    Line::styled("  ", fill).then(item_line(label, s.item))
                }
            })
            .collect();

        let mut pinned = Vec::new();
        if self.batch.dropdown {
            // The same look as the grid's batch counter, so the mode reads at
            // a glance; the key hints stay in the quiet item style.
            pinned.push(
                Line::styled("  ", fill)
                    .then(Line::styled(format!(" {} ", self.batch_count()), s.title.on(bg)))
                    .then(item_line(" Space mark · Enter launch · Esc/q cancel".to_string(), s.item)),
            );
        }

        // More items than the terminal has rows: the list scrolls with the
        // selector, which is always on screen, and the batch line stays
        // pinned under it.
        let room = self.term_height.saturating_sub(POPUP_FRAME_V + pinned.len());
        let (viewport_h, _) = fit_rows(raw.len(), room);
        let offset = window(self.dropdown.selected_idx, raw.len(), viewport_h).start;
        let width = block_width(&raw).max(block_width(&pinned));
        let mut rows = scroll_rows(&raw, offset, viewport_h, width, fill, fill.with_fg(Some(HL_COMMENT)));
        rows.extend(pinned);
        s.frame_popup(&rows)
    }

    // ── The lock screen ──────────────────────────────────────────────

    fn view_locked_mode(&self) -> Block {
        // The lock screen budgets its own width: there is no header, grid or
        // help line to hide. The heights count usable rows: the terminal less
        // the margin.
        const LOCK_BOX_CHROME: usize = 10; // four columns of padding both sides plus the border
        const LOCK_ROOMY_HEIGHT: usize = 23; // below this the spacers go, then the padding
        const LOCK_TIGHT_HEIGHT: usize = 15; // below this the idle line goes too

        let s = &self.styles;
        let none = Paint::default();
        let elapsed_mins = self.lock.last_activity.elapsed().as_secs() / 60;
        let goal = if self.lock.pump_goal == 0 { DEFAULT_LOCK_PUMP_GOAL } else { self.lock.pump_goal };

        let avail = self.term_width.saturating_sub(MARGIN_H + LOCK_BOX_CHROME).max(1);
        let progress = self.lock.progress.min(goal);
        let bar_width = avail.saturating_sub(2).clamp(2, 24);
        let filled = progress * bar_width / goal;
        let bar = format!("[{}{}]", "█".repeat(filled), "░".repeat(bar_width - filled));

        // Shorter phrasing beats wrapping the full line over four rows.
        let mut instruction = "Pump ← → (A/D or H/L) to fill the slider and unlock";
        if glyph::width(instruction) > avail {
            instruction = "Pump ← → to unlock";
        }
        // The box is as wide as its widest row, so every row is bounded.
        let fit = |line: Line| line.truncate(avail, "...");

        let usable = self.term_height.saturating_sub(MARGIN_V);
        let roomy = usable >= LOCK_ROOMY_HEIGHT;
        let tight = usable < LOCK_TIGHT_HEIGHT;

        let mut rows = vec![Line::plain("🔒"), fit(padded("Session Locked", s.title))];
        if !tight {
            rows.push(fit(Line::styled(format!("Idle for {elapsed_mins} minute(s)"), s.help)));
        }
        rows.extend(wrap_text(instruction, avail).into_iter().map(|l| Line::styled(l, s.help)));
        rows.push(fit(Line::styled(format!("{} / {goal} pumps", self.lock.progress), s.help)));
        rows.push(Line::plain(bar));
        rows.push(fit(Line::styled("Press Ctrl+C to quit", s.help)));
        if roomy {
            // A blank line between each row, and one above the first.
            rows = rows.into_iter().flat_map(|r| [Line::new(), r]).collect();
        }
        let content = join_vertical(Align::Centre, &[rows]);
        let v_pad = if tight { 0 } else if roomy { 2 } else { 1 };
        let panel = boxed(&content, Border::ROUNDED, Paint::fg(Some(WARN_AMBER)), 4, v_pad, none);

        let inner = self.term_width.saturating_sub(MARGIN_H);
        let mut footer = vec![Line::spaces(inner, none); 3];
        footer.push(self.render_footer().truncate(inner, "...").centre(inner, none));
        self.frame(&join_vertical(Align::Centre, &[panel, footer]))
    }

    // ── The explain popup ────────────────────────────────────────────

    /// The explain popup's last line, plain and while the script scrolls. It
    /// names copy only where copy is allowed.
    pub(super) fn info_help(&self) -> (&'static str, &'static str) {
        if self.allow_copy() {
            ("y copy · any other key closes", "PgUp/PgDn scroll · y copy · any other key closes")
        } else {
            ("any key closes", "PgUp/PgDn scroll · any other key closes")
        }
    }

    /// The wrap width for explain-popup content: what is left of the terminal
    /// once the popup's frame, the value's padding and the scrollbar have
    /// their columns, so the popup always fits on screen.
    fn info_wrap_width(&self) -> usize {
        self.term_width.saturating_sub(POPUP_FRAME_H + 4).clamp(1, 80)
    }

    /// Lays out the current detail for the current terminal: rows pinned
    /// above and below, and between them a body that scrolls when it does not
    /// fit. While there is room, the body is the command alone and the
    /// description and details stay in view under it. When they leave the
    /// command no room, they join the body and everything under the title
    /// scrolls as one, so nothing is ever pushed off the screen. The view
    /// draws it and PgUp/PgDn page through it, so their numbers cannot
    /// disagree.
    pub(super) fn explain_layout(&self) -> ExplainLayout {
        /// The most rows of a command shown at once while the description
        /// and details stay in view under it.
        const INFO_VIEWPORT_ROWS: usize = 18;

        let mut l = ExplainLayout::default();
        let Some(d) = &self.active_detail else { return l };
        let s = &self.styles;
        let ww = self.info_wrap_width();
        let bg = s.popup_bg;
        let fill = Paint::default().on(bg);
        let label = s.help.on(bg);
        let value = |text: &str| Line::styled(" ", fill).then(Line::styled(text, s.item.on(bg))).then(Line::styled(" ", fill));

        if !d.title.trim().is_empty() {
            let title = glyph::truncate(&d.title, ww, "...");
            l.head.push(Line::styled(" ", fill).then(Line::styled(title, s.title.on(bg))).then(Line::styled(" ", fill)));
        }

        let (mut script_label, mut script, mut rest) = (Vec::new(), Vec::new(), Vec::new());
        if !d.value.trim().is_empty() {
            let name = if d.key_label.is_empty() { "Value:".to_string() } else { format!("{}:", d.key_label) };
            script_label = vec![Line::new(), Line::styled(name, label)];
            // Only real command values get shell colouring; error overlays
            // stay plain so paths and TOML errors aren't mis-coloured as
            // shell. Both keep the value's padding width.
            for ln in wrap_script(&d.value, ww) {
                script.push(if d.key_label == "Command" { highlight_shell(&ln, bg) } else { value(&ln) });
            }
        }
        if !d.description.trim().is_empty() {
            rest.push(Line::new());
            rest.push(Line::styled("Description:", label));
            rest.extend(wrap_text(&d.description, ww).iter().map(|ln| value(ln)));
        }
        if !d.meta.is_empty() {
            rest.push(Line::new());
            for (name, v) in &d.meta {
                let room = ww.saturating_sub(glyph::width(name) + 2).max(1);
                // A path keeps its end: the part that says where.
                let shown = Line::plain(v.clone());
                let shown = if shown.width() > room { shown.truncate_left(shown.width() - room + 1, "…").text() } else { v.clone() };
                rest.push(Line::styled(format!("{name}: "), label).then(value(&shown)));
            }
        }

        // The last pinned rows are a blank and the help line. Which help
        // shows depends on whether the body scrolls, which depends on the
        // room the help leaves, so the room is counted for the longer of the
        // two.
        let (plain_help, scroll_help) = self.info_help();
        let (plain, scrolling) = (wrap_text(plain_help, ww), wrap_text(scroll_help, ww));
        let help_rows = 1 + plain.len().max(scrolling.len());
        let space = self.term_height.saturating_sub(POPUP_FRAME_V + l.head.len() + help_rows);
        let room = space as i64 - script_label.len() as i64 - rest.len() as i64;

        if self.profile.error_queue_active {
            // A notice in the error queue steers every key, so it cannot
            // page: it is short, and is drawn in full.
            l.body = [script_label, script, rest].concat();
            l.viewport_h = l.body.len();
        } else if room >= script.len().min(3) as i64 {
            l.head.extend(script_label);
            (l.viewport_h, l.max_offset) = fit_rows(script.len(), INFO_VIEWPORT_ROWS.min(room as usize));
            (l.body, l.tail) = (script, rest);
        } else {
            l.body = [script_label, script, rest].concat();
            (l.viewport_h, l.max_offset) = fit_rows(l.body.len(), space);
        }

        let help = if l.max_offset > 0 { scrolling } else { plain };
        l.tail.push(Line::new());
        l.tail.extend(help.into_iter().map(|ln| Line::styled(ln, s.help)));
        l
    }

    /// The explain popup (and the profile notes that share it), floated over
    /// the screen it was opened from.
    fn render_info_popup(&self) -> Block {
        let s = &self.styles;
        let Some(d) = &self.active_detail else {
            return s.frame_popup(&[Line::plain("Error: No detail state")]);
        };
        let l = self.explain_layout();
        let fill = Paint::default().on(s.popup_bg);
        // One width for every row, so the scrollbar stands at the popup's
        // edge and the border stays still while the body scrolls.
        let width = block_width(&l.head).max(block_width(&l.body)).max(block_width(&l.tail));
        let body = scroll_rows(&l.body, d.scroll_offset, l.viewport_h, width, fill, fill.with_fg(Some(HL_COMMENT)));
        s.frame_popup(&[l.head, body, l.tail].concat())
    }
}

/// The explain popup laid out for the current terminal.
#[derive(Debug, Default)]
pub(super) struct ExplainLayout {
    /// Rows pinned above and below the body.
    head: Vec<Line>,
    tail: Vec<Line>,
    /// Rows that scroll.
    body: Vec<Line>,
    /// Body rows on screen at once.
    pub viewport_h: usize,
    pub max_offset: usize,
}
