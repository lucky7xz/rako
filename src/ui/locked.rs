//! The idle lock screen with the pump-to-unlock slider.
//! Mirrors drako's ui/overlays_view.go viewLockedMode + updateLockedMode.

use ratatui::style::Style;

use super::compose::{Block, HAlign, join_vertical, plain, styled};
use super::grid::{boxed, render_footer};
use super::nav::pump_direction_for_key;
use super::App;

pub fn update(app: &mut App, key: &str) {
    // ctrl+c is handled globally before dispatch.
    let dir = pump_direction_for_key(key);
    if dir == 0 {
        return;
    }
    if app.pump(dir) {
        log::info!("unlocking via pump sequence");
        app.exit_locked_mode();
    }
}

pub fn view(app: &App) -> Block {
    let elapsed_mins = app.lock.last_activity.elapsed().as_secs() / 60;
    let goal = app.lock.pump_goal.max(1);
    let bar_width: i64 = 24;
    let progress = app.lock.progress.clamp(0, goal);
    let filled = (progress * bar_width / goal).min(bar_width) as usize;
    let bar = format!("[{}{}]", "█".repeat(filled), "░".repeat(bar_width as usize - filled));

    let content = join_vertical(
        HAlign::Center,
        vec![vec![
            plain(""),
            plain("🔒"),
            plain(""),
            styled("Session Locked", app.styles.title),
            plain(""),
            styled(format!("Idle for {elapsed_mins} minute(s)"), app.styles.help),
            plain(""),
            styled("Pump ← → (A/D or H/L) to fill the slider and unlock", app.styles.help),
            plain(""),
            styled(format!("{} / {goal} pumps", app.lock.progress), app.styles.help),
            plain(bar),
            plain(""),
            styled("Press Ctrl+C to quit", app.styles.help),
        ]],
    );

    let border = Style::default().fg(super::styles::color("#FFA500"));
    let boxed_content = boxed(content, border, 2, 4);
    join_vertical(HAlign::Center, vec![boxed_content, render_footer(app)])
}
