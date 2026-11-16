//! The rules for arranging profiles: which are equipped, which are stashed,
//! and what may move where. It only decides; moving files is the caller's
//! job.

mod inventory;
mod names;
mod plan;

pub use inventory::{InventoryState, List};
pub use names::{Entry, MAX_EQUIPPED, PROFILE_SUFFIX, SPEC_SUFFIX, normalize_name, order};
pub use plan::{Location, Move, Outcome, check_cap, files, final_count, place, plan_reconcile};
