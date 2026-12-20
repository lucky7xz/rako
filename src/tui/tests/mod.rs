//! drako's internal/tui tests, one file each: inventory_apply.rs holds
//! inventory_apply_test.go. setup.rs is drako's setup_test.go, the shared
//! helpers.

mod setup;

mod batch_mode;
mod broken_queue;
mod cell;
mod glassroot;
mod inventory_apply;
mod inventory_delete;
mod inventory_lock;
mod key_log;
mod lap;
mod leader;
mod outcome;
mod profile_switch;
mod rescue;
mod selection;
mod session;
mod session_lock;
mod timer_leak;
