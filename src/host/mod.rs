//! Facts about the machine and terminal rako runs on: its platform, whether
//! it is online, how much traffic flows, what colours the terminal shows,
//! where rako is working; and the clipboard.

mod clipboard;
mod network;
mod place;
mod platform;
mod terminal;
mod traffic;

pub use clipboard::copy_to_clipboard;
pub use network::{NetworkStatus, Probe, format_traffic};
pub use place::{dirs, enter, home_dir, hostname, username, work_dir};
pub use platform::targets;
pub use terminal::{ColorProfile, color_profile, hung_up};
pub use traffic::TrafficMeter;
