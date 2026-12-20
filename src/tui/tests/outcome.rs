//! drako's outcome_test.go.

use super::batch_mode::batch_test_model;
use super::setup::pick_named;
use crate::tui::model::Action;

// The host acts on the Outcome alone, so it must say one thing: quitting
// outranks a batch, a batch outranks a single run, and nothing asked means
// resume.
#[test]
fn outcome() {
    let mut m = batch_test_model(); // "one" and "two" run echo; "folder" has no command of its own
    assert_eq!(m.outcome().action, Action::Resume, "nothing asked");

    m.selected = pick_named(&m, "one", 0);
    let got = m.outcome();
    assert!(
        got.action == Action::Run && got.plans.len() == 1 && got.plans[0].name == "one" && got.plans[0].runnable(),
        "single run: {got:?}, want Run with the plan for one"
    );

    m.selected_batch = vec![pick_named(&m, "two", 0), pick_named(&m, "folder", 0)];
    m.selected_tabs = vec![2];
    m.config.batch_force_tmux = true;
    let got = m.outcome();
    assert!(
        got.action == Action::Batch && got.plans.len() == 2 && got.tabs == [2] && got.force_tmux,
        "batch: {got:?}, want Batch with a plan per mark, the tabs and the tmux setting"
    );
    assert!(got.plans[0].runnable() && !got.plans[1].runnable(), "batch plans: {:?}, want two runnable and folder not", got.plans);

    (m.quitting, m.exit_code) = (true, 3);
    let got = m.outcome();
    assert!(
        got.action == Action::Quit && got.exit_code == 3 && got.plans.is_empty(),
        "quitting: {got:?}, want Quit with exit code 3 and nothing else"
    );
}
