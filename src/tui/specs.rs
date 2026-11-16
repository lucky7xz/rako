//! The spec-function picker, end to end: what a spec function is, which ones
//! the specs directory offers, what each would do to the two staged lists,
//! the keys that drive it, and how it draws. The inventory knows only two
//! things about it: that a key opens it, and that it floats over the
//! inventory while open.
//!
//! The shape inside is three layers, kept apart on purpose:
//!
//!   SpecPlan            what a function would do, as fact: no wording, no layout
//!   plan_verdict        facts -> a sentence, and how loudly to say it
//!   render_specs_popup  sentences and facts -> a box
//!
//! Nothing here moves a file. Every function stages an arrangement and leaves
//! the disk to [ Apply Changes ].

use std::collections::HashMap;

use super::inventory::Focus;
use super::key::Key;
use super::model::{Cmd, Model};
use super::paint::{Block, Line, Paint};
use super::styles::{POPUP_FRAME_H, POPUP_FRAME_V, WARN_AMBER};
use super::textwrap::wrap_text;
use super::update::is_up;
use super::viewport::{visible_count, window};
use crate::equip::{PROFILE_SUFFIX, normalize_name};
use crate::glyph::{truncate, width};
use crate::lair;
use crate::settings::{Action, ScreenId};

/// One of the three things a spec file can be used for. They are not three
/// operations: each one only computes a different arrangement to stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpecVerb {
    /// Equip exactly this spec, stash the rest.
    Equip,
    /// Stash this spec's decks, leave the rest alone.
    Stash,
    /// Stash everything.
    Strip,
}

impl SpecVerb {
    /// The bare verb, in the imperative. The popup's key hint shows it for
    /// the selected row: the group header can scroll off a long spec list,
    /// and "which verb am I about to fire?" must never be a question.
    fn action(self) -> &'static str {
        match self {
            SpecVerb::Equip => "equip",
            SpecVerb::Stash => "stash",
            SpecVerb::Strip => "strip",
        }
    }

    /// Names the group a plan belongs to. The overlay draws a header wherever
    /// the verb changes, so headers never become rows the cursor can land on.
    fn header(self) -> &'static str {
        match self {
            SpecVerb::Equip => "EQUIP",
            SpecVerb::Stash => "STASH",
            SpecVerb::Strip => "STRIP",
        }
    }
}

/// One spec function, as fact: what it is and what it would do. Everything
/// the picker says about a row is derived from these fields rather than
/// stored beside them.
#[derive(Debug, Clone)]
pub(super) struct SpecPlan {
    verb: SpecVerb,
    /// The spec's name; empty for strip.
    name: String,
    /// What the spec file asked for; empty for strip.
    profiles: Vec<String>,
    /// The arrangement it would stage, anchored deck included.
    desired: Vec<String>,
    /// Profiles it names that are not installed.
    missing: Vec<String>,
    /// The spec file does not parse; the lists above are empty.
    parse_err: Option<String>,
}

impl SpecPlan {
    fn of(verb: SpecVerb, name: &str) -> SpecPlan {
        SpecPlan {
            verb,
            name: name.to_string(),
            profiles: Vec::new(),
            desired: Vec::new(),
            missing: Vec::new(),
            parse_err: None,
        }
    }

    /// Names the plan for a sentence about it.
    fn subject(&self) -> String {
        if self.verb == SpecVerb::Strip { "strip".to_string() } else { format!("spec '{}'", self.name) }
    }

    /// The row's left column.
    fn label(&self) -> &str {
        if self.verb == SpecVerb::Strip { "strip" } else { &self.name }
    }

    /// The row's right column: what this plan is made of.
    fn detail(&self) -> String {
        if self.verb == SpecVerb::Strip {
            "stash every equipped profile".to_string()
        } else if self.parse_err.is_some() {
            "unreadable".to_string()
        } else {
            self.profiles.join(" ")
        }
    }

    /// Names what this plan did, for the status line after it runs.
    fn action(&self) -> String {
        if self.verb == SpecVerb::Strip { "strip".to_string() } else { format!("{} {}", self.verb.action(), self.subject()) }
    }
}

/// The spec-function picker floating over the inventory.
#[derive(Debug, Clone, Default)]
pub(super) struct SpecsOverlay {
    pub plans: Vec<SpecPlan>,
    pub cursor: usize,
}

/// How loudly a verdict is said, and, for Blocked, whether the plan may run
/// at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    None,
    /// Neutral: what the row could not fit.
    Info,
    /// It will run, but skip something.
    Warn,
    /// It cannot run.
    Blocked,
}

fn deck_name(file: &str) -> &str {
    file.strip_suffix(PROFILE_SUFFIX).unwrap_or(file)
}

/// Keeps the anchored deck in an arrangement without moving it: where the
/// plan has it, else after the decks that precede it in visible.
fn with_locked(locked: &str, files: &[String], visible: &[String]) -> Vec<String> {
    let mut out = files.to_vec();
    if out.iter().any(|f| f == locked) {
        return out;
    }
    let at = visible.iter().take_while(|f| *f != locked).filter(|f| files.contains(f)).count();
    out.insert(at, locked.to_string());
    out
}

/// How many names a sentence about them may list before it starts counting
/// instead. A spec missing twenty decks has to stay one readable sentence.
const NAMES_IN_A_MESSAGE: usize = 3;

/// Lists a few names and counts the rest.
fn summarize_names(names: &[String]) -> String {
    if names.len() <= NAMES_IN_A_MESSAGE {
        return names.join(", ");
    }
    format!("{} and {} more", names[..NAMES_IN_A_MESSAGE].join(", "), names.len() - NAMES_IN_A_MESSAGE)
}

// The picker's box is a fixed size, not one derived from what it happens to
// contain. Sizing it to its content means every keystroke that changes a
// message resizes the border around it, and the box appears to shake as you
// navigate.

/// How many rows the box spends inside its frame on everything that is not a
/// spec line: the title and the blank under it, the blank above the footer,
/// the two reserved verdict lines, and the key hints.
const SPEC_POPUP_ROWS: usize = 6;
/// Content columns, before border and padding.
const SPEC_POPUP_WIDTH: usize = 60;
/// The last resort, so something still renders.
const SPEC_POPUP_FLOOR: usize = 8;
/// Reserved, so a wrapped warning cannot change the height.
const SPEC_VERDICT_LINES: usize = 2;

/// Shrinks a space-separated deck list to max by dropping whole names and
/// counting what it dropped: "alpha bravo charlie +6". A plain truncation
/// would cut mid-name and, worse, hide how much is hidden.
fn spec_detail_fit(detail: &str, max: usize) -> String {
    if max == 0 || width(detail) <= max {
        return detail.to_string();
    }
    let names: Vec<&str> = detail.split_whitespace().collect();
    if names.len() < 2 {
        return truncate(detail, max, "...");
    }
    let (mut used, mut shown) = (0, 0);
    for (i, n) in names.iter().enumerate() {
        let cost = width(n) + usize::from(i > 0); // the separating space
        let rest = names.len() - i - 1;
        let tail = if rest > 0 { width(&format!(" +{rest}")) } else { 0 };
        if used + cost + tail > max {
            break;
        }
        used += cost;
        shown += 1;
    }
    // Too narrow for even one name and its counter: give the count alone.
    if shown == 0 {
        let count = format!("{} profiles", names.len());
        return if width(&count) <= max { count } else { truncate(&format!("+{}", names.len()), max, "...") };
    }
    format!("{} +{}", names[..shown].join(" "), names.len() - shown)
}

impl Model {
    /// The equipped file the anchor points at, if any. The anchored deck is
    /// the one thing no spec function may move: the inventory already refuses
    /// to lift it by hand, and a bulk function must not be the way around
    /// that guard.
    fn locked_file(&self) -> Option<&String> {
        self.inventory.state.visible.iter().find(|f| self.is_locked_profile(deck_name(f)))
    }

    /// Reads the specs directory once and turns every spec into its equip and
    /// stash plans, followed by the single strip plan. Strip is offered even
    /// with no specs on disk: it needs no spec file. It decides nothing about
    /// what is allowed and says nothing in English.
    pub(super) fn build_spec_plans(&self) -> Vec<SpecPlan> {
        // A directory that cannot be read yields no specs; strip still works.
        let specs = lair::discover_specs(&self.profile.config_dir).unwrap_or_default();
        let state = &self.inventory.state;

        // Every file the inventory knows about, by normalized name, so a
        // spec's bare "git" finds "git.profile.toml" wherever it sits.
        let by_name: HashMap<String, &String> =
            state.visible.iter().chain(&state.inventory).map(|f| (normalize_name(deck_name(f)), f)).collect();

        let (mut equip_plans, mut stash_plans) = (Vec::new(), Vec::new());
        for s in specs {
            let mut equip = SpecPlan::of(SpecVerb::Equip, &s.name);
            let mut stash = SpecPlan::of(SpecVerb::Stash, &s.name);
            if s.err.is_some() {
                (equip.parse_err, stash.parse_err) = (s.err.clone(), s.err);
            } else {
                let mut files = Vec::new();
                for p in &s.profiles {
                    match by_name.get(&normalize_name(p)) {
                        Some(f) => files.push((*f).clone()),
                        None => equip.missing.push(p.clone()),
                    }
                }
                stash.desired = state.visible.iter().filter(|f| !files.contains(f)).cloned().collect();
                equip.desired = files;
                (equip.profiles, stash.profiles) = (s.profiles.clone(), s.profiles);
            }
            equip_plans.push(equip);
            stash_plans.push(stash);
        }
        let mut plans = equip_plans;
        plans.extend(stash_plans);
        plans.push(SpecPlan::of(SpecVerb::Strip, ""));

        // The anchored deck is kept by every plan, applied here in one pass
        // rather than at each construction site.
        if let Some(locked) = self.locked_file() {
            for plan in &mut plans {
                plan.desired = with_locked(locked, &plan.desired, &state.visible);
            }
        }
        plans
    }

    /// Turns a plan's facts into the sentence the picker shows, in priority
    /// order: cannot-parse, cannot-arrange, will-skip. Everything the picker
    /// refuses or warns about is decided here, once, so the dimming, the key
    /// hint and the enter handler cannot disagree.
    ///
    /// Whether the arrangement fits is asked of equip rather than recomputed:
    /// the cap is equip's rule.
    fn plan_verdict(&self, p: &SpecPlan) -> (String, Verdict) {
        let subject = p.subject();
        if let Some(e) = &p.parse_err {
            return (format!("{subject} does not parse: {e}"), Verdict::Blocked);
        }
        if p.verb == SpecVerb::Equip && p.profiles.is_empty() {
            return (format!("{subject} lists no profiles"), Verdict::Blocked);
        }
        if p.verb == SpecVerb::Equip && p.missing.len() == p.profiles.len() {
            // Equipping it would stash every deck; strip is the row for that.
            return (format!("{subject}: none installed ({})", summarize_names(&p.missing)), Verdict::Blocked);
        }
        if let Err(e) = self.inventory.state.can_arrange(&p.desired) {
            return (format!("{subject}: {e}"), Verdict::Blocked);
        }
        if !p.missing.is_empty() {
            // Not a refusal: the picker equips the rest, and says out loud
            // what it skipped.
            return (format!("{subject} skips {} — not installed", summarize_names(&p.missing)), Verdict::Warn);
        }
        (String::new(), Verdict::None)
    }

    /// Drives the picker. It owns every key while open, so the inventory's
    /// own bindings can't fire underneath it.
    pub(super) fn update_specs_overlay(&mut self, key: &Key) -> Vec<Cmd> {
        let act = self.config.screen(ScreenId::InventorySpecs).act(&key.name);
        let up = is_up(&self.config.keys, key);
        let Some(ov) = &mut self.inventory.specs else { return Vec::new() };
        match act {
            Action::Quit => {
                self.quitting = true;
                return vec![Cmd::Quit];
            }
            // The key that opens it also closes it: the overlay is a place
            // you step into and back out of.
            Action::Back => self.inventory.specs = None,
            Action::MoveV => {
                if up {
                    ov.cursor = ov.cursor.saturating_sub(1);
                } else if ov.cursor + 1 < ov.plans.len() {
                    ov.cursor += 1;
                }
            }
            Action::Confirm => {
                let Some(plan) = ov.plans.get(ov.cursor).cloned() else {
                    return Vec::new();
                };
                // A blocked plan does nothing. Its reason is already on
                // screen: the popup shows the selected row's verdict.
                if self.plan_verdict(&plan).1 == Verdict::Blocked {
                    return Vec::new();
                }
                self.inventory.specs = None;
                if let Err(e) = self.inventory.state.arrange(&plan.desired) {
                    // plan_verdict asked the same question, and nothing can
                    // change the state while the picker holds every key.
                    (self.inventory.status, self.inventory.status_ok) = (format!("Could not stage: {e}"), false);
                    return Vec::new();
                }
                (self.inventory.status, self.inventory.status_ok) = (self.staged_summary(&plan), true);
                // Land on Apply, which is the only thing left to do.
                (self.inventory.focus, self.inventory.cursor) = (Focus::Apply, 0);
            }
            _ => {}
        }
        Vec::new()
    }

    /// Says what was staged and what it cost, including the things the plan
    /// did not do: skip a deck it could not find, move the anchored one. What
    /// happened, then what it did not do, then what to press: the line is
    /// truncated to the terminal width, so the exceptions come first.
    fn staged_summary(&self, p: &SpecPlan) -> String {
        let state = &self.inventory.state;
        let mut msg =
            format!("Staged: {} — {} equipped, {} stashed.", p.action(), state.visible.len(), state.inventory.len());
        if !p.missing.is_empty() {
            msg += &format!(" Skipped {} (not installed).", summarize_names(&p.missing));
        }
        if let Some(locked) = self.locked_file() {
            msg += &format!(" Kept {} (anchored).", deck_name(locked));
        }
        msg + " Apply to commit."
    }

    /// The box's inner width: fixed, and only ever narrowed to fit a small
    /// terminal. The floor is a last resort, applied only after the terminal
    /// has had its say.
    fn spec_content_width(&self) -> usize {
        SPEC_POPUP_WIDTH.min(self.term_width.saturating_sub(POPUP_FRAME_H)).max(SPEC_POPUP_FLOOR)
    }

    /// Draws the spec-function picker. Group headers are derived from where
    /// the verb changes rather than stored as rows, so every row is one the
    /// cursor can land on. Like the other popups, every segment is drawn on
    /// the popup background.
    pub(super) fn render_specs_popup(&self) -> Block {
        let Some(ov) = &self.inventory.specs else { return Vec::new() };
        let s = &self.styles;
        let bg = s.popup_bg;
        let fill = Paint::default().on(bg);
        let item = s.item.on(bg);
        // Dim borrows Help's colour: a blocked row has to line up with the
        // rows around it.
        let dim = item.with_fg(s.help.fg);
        let cursor = s.selected_cursor.on(bg);
        // A row's text stands one column in from the gutter, as items do.
        let row = |mark: Line, text: String, paint: Paint| {
            mark.then(Line::styled(" ", fill)).then(Line::styled(text, paint)).then(Line::styled(" ", fill))
        };
        let gutter = || Line::styled("  ", fill);

        let width_all = self.spec_content_width();
        // A row is the gutter plus one column of padding each side.
        let row_text = width_all.saturating_sub(4);

        // Size the name column to the widest label so the details line up,
        // but never past half the row.
        let label_w = ov.plans.iter().map(|p| width(p.label())).max().unwrap_or(0).min(row_text / 2);
        let detail_w = row_text.saturating_sub(label_w + 2);

        // Ask each plan's verdict once, here: the row's colour, its ⚠, the
        // key hint and the lines at the bottom are four views of one answer.
        let verdicts: Vec<(String, Verdict)> = ov.plans.iter().map(|p| self.plan_verdict(p)).collect();
        let fitted: Vec<String> = ov.plans.iter().map(|p| spec_detail_fit(&p.detail(), detail_w)).collect();

        // Build every display line, remembering where the cursor's line
        // landed so the window can centre on it even though headers shift
        // the indices.
        let mut lines: Vec<Line> = Vec::new();
        let mut cursor_line = 0;
        let mut last_verb = None;
        for (i, p) in ov.plans.iter().enumerate() {
            if last_verb != Some(p.verb) {
                if last_verb.is_some() {
                    lines.push(Line::new());
                }
                lines.push(row(gutter(), p.verb.header().to_string(), s.list_header.on(bg)));
                last_verb = Some(p.verb);
            }
            let paint = if i == ov.cursor {
                s.selected_item.on(bg)
            } else if verdicts[i].1 == Verdict::Blocked {
                dim
            } else {
                item
            };
            let mut detail = fitted[i].clone();
            if verdicts[i].1 == Verdict::Warn {
                // The lines below name what is missing; this only has to say
                // that something is.
                detail += "  ⚠";
            }
            let label = truncate(p.label(), label_w, "...");
            let pad = " ".repeat(label_w.saturating_sub(width(&label)));
            let body = truncate(&format!("{label}{pad}  {detail}"), row_text, "...");
            let mark = if i == ov.cursor {
                cursor_line = lines.len();
                Line::styled("► ", cursor)
            } else {
                gutter()
            };
            lines.push(row(mark, body, paint));
        }

        // Window the lines when the popup would outgrow the terminal.
        let budget = self.term_height.saturating_sub(POPUP_FRAME_V + SPEC_POPUP_ROWS);
        let visible = visible_count(budget, 1, lines.len(), 1);
        if visible < lines.len() {
            let win = window(cursor_line, lines.len(), visible);
            lines = lines[win.start..win.end].to_vec();
            let down = if win.hidden_after > 0 { "▾" } else { " " };
            let up = if win.hidden_before > 0 { "▴" } else { " " };
            lines.push(Line::styled(format!("{down} {up}"), cursor));
        }

        // Name the verb enter will take, and offer no action at all on a row
        // that has none.
        let selected = ov.plans.get(ov.cursor);
        let mut keys = "↑/↓: pick  tab/esc: back".to_string();
        if let Some(p) = selected
            && verdicts[ov.cursor].1 != Verdict::Blocked
        {
            keys = format!("enter: {}  {keys}", p.verb.action());
        }

        // The reserved lines describe the selected row: its verdict if it
        // has one, otherwise the decks it names in full, when the row itself
        // only had space for a preview. A verdict always wins.
        let (mut text, mut kind) = (String::new(), Verdict::None);
        if let Some(p) = selected {
            (text, kind) = verdicts[ov.cursor].clone();
            if kind == Verdict::None && p.verb != SpecVerb::Strip && fitted[ov.cursor] != p.detail() {
                (text, kind) = (p.detail(), Verdict::Info);
            }
        }
        // Red for "this cannot run", amber for "this will skip something",
        // the quiet Help colour for a plain listing.
        let tone = match kind {
            Verdict::Blocked => item.with_fg(s.status_negative.fg),
            Verdict::Warn => item.with_fg(Some(WARN_AMBER)),
            _ => dim,
        };
        let mut verdict = vec![Line::styled(" ", fill); SPEC_VERDICT_LINES];
        let wrapped = wrap_text(&text, row_text);
        for (i, ln) in wrapped.iter().enumerate().take(SPEC_VERDICT_LINES) {
            let mut shown = ln.clone();
            if i == SPEC_VERDICT_LINES - 1 && wrapped.len() > SPEC_VERDICT_LINES {
                // More than fits: mark the last kept line so the cut is visible.
                shown = truncate(&wrapped[i..].join(" "), row_text, "...");
            }
            if !text.is_empty() {
                verdict[i] = row(gutter(), shown, tone);
            }
        }

        let mut raw = vec![row(gutter(), truncate("Specs Found", row_text, "..."), s.title.on(bg)), Line::new()];
        raw.extend(lines);
        raw.push(Line::new());
        raw.extend(verdict);
        raw.push(row(gutter(), truncate(&keys, row_text, "..."), dim));
        let solid: Block = raw.into_iter().map(|l| l.pad_to(width_all, fill)).collect();
        s.frame_popup(&solid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_anchored_deck_keeps_its_place() {
        let visible = strings(&["a", "lock", "b", "c"]);
        assert_eq!(with_locked("lock", &strings(&["b", "lock"]), &visible), ["b", "lock"], "where the plan has it");
        assert_eq!(with_locked("lock", &strings(&["a", "c"]), &visible), ["a", "lock", "c"]);
        assert_eq!(with_locked("lock", &strings(&["c"]), &visible), ["lock", "c"]);
        assert_eq!(with_locked("lock", &[], &visible), ["lock"]);
    }

    #[test]
    fn names_are_listed_then_counted() {
        assert_eq!(summarize_names(&strings(&["a", "b", "c"])), "a, b, c");
        assert_eq!(summarize_names(&strings(&["a", "b", "c", "d", "e"])), "a, b, c and 2 more");
    }

    // A deck list shrinks by whole names, and says how many it dropped.
    #[test]
    fn detail_fit_drops_whole_names() {
        let detail = "alpha bravo charlie delta echo";
        assert_eq!(spec_detail_fit(detail, 40), detail);
        assert_eq!(spec_detail_fit(detail, 20), "alpha bravo +3");
        assert_eq!(spec_detail_fit(detail, 9), "alpha +4");
        assert_eq!(spec_detail_fit(detail, 7), "+5");
        assert_eq!(spec_detail_fit("averyveryverylongname other", 12), "2 profiles");
        assert_eq!(spec_detail_fit("singleverylongname", 9), "single...");
        for max in 1..40 {
            assert!(width(&spec_detail_fit(detail, max)) <= max.max(2), "{max}");
        }
    }

    #[test]
    fn plans_name_themselves() {
        let mut p = SpecPlan::of(SpecVerb::Equip, "dev");
        p.profiles = strings(&["git", "work"]);
        assert_eq!((p.subject().as_str(), p.label(), p.detail().as_str(), p.action().as_str()), ("spec 'dev'", "dev", "git work", "equip spec 'dev'"));
        p.parse_err = Some("bad".into());
        assert_eq!(p.detail(), "unreadable");
        let strip = SpecPlan::of(SpecVerb::Strip, "");
        assert_eq!((strip.subject().as_str(), strip.label(), strip.action().as_str()), ("strip", "strip", "strip"));
        assert_eq!(strip.detail(), "stash every equipped profile");
        assert_eq!((SpecVerb::Stash.header(), SpecVerb::Stash.action()), ("STASH", "stash"));
    }
}
