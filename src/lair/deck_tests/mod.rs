//! drako's internal/lair tests about the shipped decks, one file each (the
//! inline tests in lair/mod.rs and its modules hold the rest):
//! bootstrap.rs holds bootstrap_test.go. platform.rs is drako's
//! platform_helper_test.go, the shared helpers.

mod platform;

mod bootstrap;
mod bootstrap_guard;
mod immutable;
mod resolve_golden;
mod sudo_switch;
