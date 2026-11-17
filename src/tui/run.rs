//! The terminal: reading keys, drawing the view, and carrying out what the
//! model asks for between the two.

use std::io::{self, IsTerminal};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyEventKind};
use crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode};
use crossterm::{cursor, execute};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line as DrawnLine, Span as DrawnSpan};
use ratatui::widgets::Paragraph;

use super::key::Key;
use super::model::{Cmd, Model, Msg};
use super::paint::{Colour, Line, Paint};
use crate::host::{self, ColorProfile, Probe};
use crate::proc;

/// How long the loop waits for a key before it looks at its timers and at
/// what arrived from elsewhere.
const TICK: Duration = Duration::from_millis(50);

/// The terminal as rako found it, given back when this is dropped.
struct Screen;

impl Screen {
    fn enter() -> io::Result<Screen> {
        enable_raw_mode()?;
        execute!(io::stdout(), EnterAlternateScreen, cursor::Hide)?;
        Ok(Screen)
    }

    fn leave() {
        let _ = execute!(io::stdout(), cursor::Show, LeaveAlternateScreen);
        let _ = disable_raw_mode();
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        Screen::leave();
    }
}

/// What waits for its time: a message to hand back, or a network reading.
enum Due {
    Msg(Msg),
    Network,
}

/// Shows model until it asks to quit. outside delivers what happens
/// elsewhere (a config file changed). The error is the terminal's: rako needs
/// one for its screen.
pub fn run(model: &mut Model, outside: &Receiver<Msg>) -> io::Result<()> {
    if !io::stdin().is_terminal() {
        return Err(io::Error::other("not a terminal"));
    }
    let _screen = Screen::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let colors = host::color_profile();
    let mut probe = Probe::default();
    let mut timers: Vec<(Instant, Due)> = Vec::new();

    let size = terminal.size()?;
    let mut inbox = vec![Msg::Resize(size.width as usize, size.height as usize)];
    let mut cmds = model.init();

    loop {
        // Carry out what the model asked for; what that hands back joins the inbox.
        for cmd in std::mem::take(&mut cmds) {
            match cmd {
                Cmd::Quit => return Ok(()),
                Cmd::After(wait, msg) => timers.push((Instant::now() + wait, Due::Msg(msg))),
                Cmd::Send(msg) => inbox.push(msg),
                Cmd::CheckNetwork => inbox.push(network(&mut probe)),
                Cmd::CheckNetworkAfter(wait) => timers.push((Instant::now() + wait, Due::Network)),
                Cmd::Copy(text) => host::copy_to_clipboard(&text),
                Cmd::Edit(path) => {
                    // The editor gets the terminal as rako found it.
                    Screen::leave();
                    let err = match proc::editor(&path).map(|mut cmd| cmd.status()) {
                        Ok(Ok(status)) if status.success() => None,
                        Ok(Ok(status)) => Some(status.to_string()),
                        Ok(Err(e)) => Some(e.to_string()),
                        Err(e) => Some(e),
                    };
                    enable_raw_mode()?;
                    execute!(io::stdout(), EnterAlternateScreen, cursor::Hide)?;
                    terminal.clear()?;
                    inbox.push(Msg::EditorFinished { err, path });
                }
            }
        }
        if !inbox.is_empty() {
            for msg in std::mem::take(&mut inbox) {
                cmds.extend(model.update(msg));
            }
            continue; // what the messages asked for comes before the next key
        }

        // TERM or HUP, or a terminal that hung up without one: rako ends,
        // with the terminal given back if it is still there. A hang-up counts
        // as HUP.
        if let Some(code) = proc::told_to_end().or_else(|| host::hung_up().then_some(128 + 1)) {
            model.end(code);
            return Ok(());
        }

        let frame = model.view();
        terminal.draw(|f| {
            let area = f.area();
            // A frame taller than the terminal shows its last rows.
            let rows = &frame[frame.len().saturating_sub(area.height as usize)..];
            let drawn: Vec<DrawnLine> = rows.iter().map(|l| drawn_line(l, colors)).collect();
            f.render_widget(Paragraph::new(drawn), area);
        })?;

        // Wait for a key, but not past the next timer.
        let now = Instant::now();
        let next = timers.iter().map(|(at, _)| at.saturating_duration_since(now)).min().unwrap_or(TICK);
        if event::poll(next.min(TICK))? {
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => {
                    if let Some(key) = Key::from_event(k) {
                        inbox.push(Msg::Key(key));
                    }
                }
                Event::Paste(text) => inbox.push(Msg::Key(Key::typed(&text))),
                Event::Resize(w, h) => inbox.push(Msg::Resize(w as usize, h as usize)),
                _ => {}
            }
        }
        inbox.extend(outside.try_iter());

        let now = Instant::now();
        let mut waiting = Vec::new();
        for (at, due) in std::mem::take(&mut timers) {
            if at > now {
                waiting.push((at, due));
                continue;
            }
            match due {
                Due::Msg(msg) => inbox.push(msg),
                Due::Network => inbox.push(network(&mut probe)),
            }
        }
        timers = waiting;
    }
}

fn network(probe: &mut Probe) -> Msg {
    let status = probe.check();
    Msg::Network { online: status.online, sent: status.bytes_sent, recv: status.bytes_recv, at: status.time }
}

fn drawn_line(line: &Line, colors: ColorProfile) -> DrawnLine<'static> {
    DrawnLine::from(line.0.iter().map(|s| DrawnSpan::styled(s.text.clone(), drawn_style(s.paint, colors))).collect::<Vec<_>>())
}

fn drawn_style(paint: Paint, colors: ColorProfile) -> Style {
    let mut style = Style::default();
    if let Some(c) = paint.fg.and_then(|c| drawn_colour(c, colors)) {
        style = style.fg(c);
    }
    if let Some(c) = paint.bg.and_then(|c| drawn_colour(c, colors)) {
        style = style.bg(c);
    }
    if paint.bold {
        style = style.add_modifier(Modifier::BOLD);
    }
    if paint.underline {
        style = style.add_modifier(Modifier::UNDERLINED);
    }
    style
}

/// The colour as this terminal can show it: as named, or the nearest of the
/// colours it has; none on a terminal without colour.
fn drawn_colour(colour: Colour, colors: ColorProfile) -> Option<Color> {
    match (colour, colors) {
        (_, ColorProfile::NoColor) => None,
        (Colour::Rgb(r, g, b), ColorProfile::TrueColor) => Some(Color::Rgb(r, g, b)),
        (Colour::Rgb(r, g, b), ColorProfile::Ansi256) => Some(Color::Indexed(nearest_256(r, g, b))),
        (Colour::Rgb(r, g, b), ColorProfile::Ansi) => Some(Color::Indexed(nearest_16(r, g, b))),
        (Colour::Indexed(i), ColorProfile::Ansi) if i > 15 => {
            let (r, g, b) = rgb_of_256(i);
            Some(Color::Indexed(nearest_16(r, g, b)))
        }
        (Colour::Indexed(i), _) => Some(Color::Indexed(i)),
    }
}

/// The steps of the 6x6x6 colour cube.
const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];

fn distance(a: (u8, u8, u8), b: (u8, u8, u8)) -> u32 {
    let d = |x: u8, y: u8| (x as i32 - y as i32).pow(2) as u32;
    d(a.0, b.0) + d(a.1, b.1) + d(a.2, b.2)
}

/// The colour numbered i (16-255) of the 256.
fn rgb_of_256(i: u8) -> (u8, u8, u8) {
    if i >= 232 {
        let v = 8 + 10 * (i - 232);
        return (v, v, v);
    }
    let i = i.saturating_sub(16);
    (CUBE[(i / 36) as usize], CUBE[(i / 6 % 6) as usize], CUBE[(i % 6) as usize])
}

/// The nearest of the cube's and the grey ramp's colours.
fn nearest_256(r: u8, g: u8, b: u8) -> u8 {
    (16..=255u8).min_by_key(|&i| distance(rgb_of_256(i), (r, g, b))).unwrap_or(15)
}

/// The nearest of the sixteen named colours, as xterm draws them.
fn nearest_16(r: u8, g: u8, b: u8) -> u8 {
    const BASE: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (205, 0, 0),
        (0, 205, 0),
        (205, 205, 0),
        (0, 0, 238),
        (205, 0, 205),
        (0, 205, 205),
        (229, 229, 229),
        (127, 127, 127),
        (255, 0, 0),
        (0, 255, 0),
        (255, 255, 0),
        (92, 92, 255),
        (255, 0, 255),
        (0, 255, 255),
        (255, 255, 255),
    ];
    (0..16u8).min_by_key(|&i| distance(BASE[i as usize], (r, g, b))).unwrap_or(7)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_fall_back_to_what_the_terminal_has() {
        let red = Colour::Rgb(255, 0, 0);
        assert_eq!(drawn_colour(red, ColorProfile::TrueColor), Some(Color::Rgb(255, 0, 0)));
        assert_eq!(drawn_colour(red, ColorProfile::Ansi256), Some(Color::Indexed(196)));
        assert_eq!(drawn_colour(red, ColorProfile::Ansi), Some(Color::Indexed(9)));
        assert_eq!(drawn_colour(red, ColorProfile::NoColor), None);
        assert_eq!(drawn_colour(Colour::Indexed(220), ColorProfile::Ansi256), Some(Color::Indexed(220)));
        assert_eq!(drawn_colour(Colour::Indexed(220), ColorProfile::Ansi), Some(Color::Indexed(11)));
        assert_eq!(nearest_256(0x1a, 0x1a, 0x1a), 234, "a dark grey lands on the grey ramp");
    }

    #[test]
    fn paint_becomes_style() {
        let paint = Paint::fg(Some(Colour::Rgb(1, 2, 3))).bold().underline();
        let style = drawn_style(paint, ColorProfile::TrueColor);
        assert_eq!(style.fg, Some(Color::Rgb(1, 2, 3)));
        assert!(style.add_modifier.contains(Modifier::BOLD | Modifier::UNDERLINED));
        assert_eq!(drawn_style(Paint::default(), ColorProfile::TrueColor), Style::default());
    }
}
