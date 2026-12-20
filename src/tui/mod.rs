//! rako's screen: one model that holds the state, whose update turns keys
//! and messages into new state, and whose view draws it. It starts nothing
//! and writes nothing itself: it asks lair for rako's folder, host for the
//! machine and terminal, proc for the editor, and hands its host (app) an
//! Outcome saying what to run once it is off screen.
//!
//! Where things are:
//!
//!   the loop      model.rs (the state, Setup in, Outcome out, the Session
//!                 between laps), update.rs (dispatch, applying a loaded
//!                 configuration, notices, shared keys, the lock, glassroot),
//!                 view.rs, run.rs (the terminal)
//!   grid          grid.rs, view.rs, viewport.rs
//!   dropdown,     batch.rs (keys), view.rs (drawing), highlight.rs,
//!   popups, batch textwrap.rs
//!   inventory     inventory.rs, specs.rs (the spec picker)
//!   path browser  path.rs
//!   key sheet     key_sheet.rs
//!   look          styles.rs, paint.rs (text as it is drawn)
//!
//! The screens are modes of the one program, not programs of their own: they
//! share the keybindings, the styles, the terminal size and the active
//! profile, which all sit on the model.

mod batch;
mod grid;
mod highlight;
mod inventory;
mod key;
mod key_sheet;
mod model;
mod paint;
mod path;
mod run;
mod specs;
mod styles;
mod textwrap;
mod update;
mod view;
mod viewport;

#[cfg(test)]
mod tests;

pub use key::Key;
pub use model::{Action, DetailState, Model, Msg, Outcome, Session, Setup};
pub use run::run;
pub use update::initial_model;
