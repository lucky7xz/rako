/// Caps how many cells share one tab. Past four, tiled panes stop being
/// readable, so a batch spills into more tabs rather than smaller panes.
pub const PANES_PER_TAB: usize = 4;

/// The fewest tabs n cells can occupy.
pub fn min_tabs(n: usize) -> usize {
    n.div_ceil(PANES_PER_TAB)
}

/// Lays n cells into k tabs. At the fewest possible tabs it fills left to
/// right, so a launch opens with a full first tab; above that it spreads
/// evenly, remainder to the left, so dialing tabs up gives readable groups
/// instead of one full tab and a tail of singletons. k is clamped to the
/// range the cells actually allow.
pub fn distribute(n: usize, k: usize) -> Vec<usize> {
    if n == 0 {
        return Vec::new();
    }
    let k = k.max(min_tabs(n)).min(n);
    if k == min_tabs(n) {
        return (0..k).map(|i| (n - i * PANES_PER_TAB).min(PANES_PER_TAB)).collect();
    }
    (0..k).map(|i| n / k + usize::from(i < n % k)).collect()
}

/// Moves one pane into (delta +1) or out of (delta -1) tab i, taking it from,
/// or giving it to, the nearest tab that can absorb the change, looking right
/// first and then left. The tab count and the pane total never change. None
/// when the move would empty or overfill a tab, or when no tab can
/// compensate; the input is never modified.
pub fn shift(tabs: &[usize], i: usize, delta: i32) -> Option<Vec<usize>> {
    if i >= tabs.len() || (delta != 1 && delta != -1) {
        return None;
    }
    let fits = |j: usize, d: i32| (1..=PANES_PER_TAB as i32).contains(&(tabs[j] as i32 + d));
    if !fits(i, delta) {
        return None;
    }
    // The nearest tab to i, right first, then left, that can take the opposite change.
    let j = (i + 1..tabs.len()).chain((0..i).rev()).find(|&j| fits(j, -delta))?;
    let mut out = tabs.to_vec();
    out[i] = (out[i] as i32 + delta) as usize;
    out[j] = (out[j] as i32 - delta) as usize;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn min_tabs_rule() {
        for (n, want) in [(0, 0), (1, 1), (4, 1), (5, 2), (8, 2), (9, 3)] {
            assert_eq!(min_tabs(n), want, "{n}");
        }
    }

    // At the fewest possible tabs, cells fill left to right: a full first tab
    // is the default a launch opens with.
    #[test]
    fn distribute_greedy_at_minimum() {
        for (n, want) in [(1, vec![1]), (4, vec![4]), (5, vec![4, 1]), (7, vec![4, 3]), (9, vec![4, 4, 1])] {
            assert_eq!(distribute(n, min_tabs(n)), want, "{n}");
        }
    }

    // Above the minimum the knob spreads cells evenly instead.
    #[test]
    fn distribute_balanced_above_minimum() {
        assert_eq!(distribute(5, 3), [2, 2, 1]);
        assert_eq!(distribute(7, 3), [3, 2, 2]);
        assert_eq!(distribute(9, 4), [3, 2, 2, 2]);
        assert_eq!(distribute(4, 4), [1, 1, 1, 1]);
    }

    // Every layout the dialog can reach must be launchable: no empty tab, no
    // tab over the ceiling, and every marked cell placed exactly once.
    #[test]
    fn distribute_invariants_across_the_whole_range() {
        for n in 1..=9 {
            for k in 0..=12 {
                let tabs = distribute(n, k);
                assert_eq!(tabs.iter().sum::<usize>(), n, "n={n} k={k}");
                assert!(tabs.iter().all(|&p| (1..=PANES_PER_TAB).contains(&p)), "n={n} k={k}: {tabs:?}");
                assert_eq!(tabs.len(), k.max(min_tabs(n)).min(n), "impossible tab counts are clamped");
            }
        }
        assert!(distribute(0, 3).is_empty());
    }

    #[test]
    fn shift_moves_one_pane_to_the_neighbour() {
        assert_eq!(shift(&[3, 2], 0, -1), Some(vec![2, 3]));
        assert_eq!(shift(&[3, 2], 0, 1), Some(vec![4, 1]));
    }

    // The immediate neighbour may be at the ceiling; the pane carries on to
    // the next tab that has room. On the last tab the search turns back, past
    // a tab that cannot spare its only pane.
    #[test]
    fn shift_looks_further_when_the_neighbour_cannot_help() {
        assert_eq!(shift(&[3, 4, 2], 0, -1), Some(vec![2, 4, 3]));
        assert_eq!(shift(&[3, 1, 2], 2, 1), Some(vec![2, 1, 3]));
    }

    // Not every layout can be fine-tuned: a single tab has no neighbour, and
    // two full tabs have nowhere to move a pane to.
    #[test]
    fn shift_refuses_rather_than_breaking_the_layout() {
        assert_eq!(shift(&[4], 0, -1), None);
        assert_eq!(shift(&[4, 4], 0, -1), None);
        assert_eq!(shift(&[4, 4], 1, 1), None);
        assert_eq!(shift(&[1, 3], 0, -1), None, "a tab is never emptied");
        assert_eq!(shift(&[4, 1], 0, 1), None, "a tab is never overfilled");
        assert_eq!(shift(&[2, 2], 5, 1), None);
        assert_eq!(shift(&[2, 2], 0, 2), None);
    }

    #[test]
    fn shift_preserves_tab_count_and_total() {
        let tabs = [3, 2, 4];
        for i in 0..tabs.len() {
            for delta in [-1, 1] {
                if let Some(out) = shift(&tabs, i, delta) {
                    assert_eq!((out.len(), out.iter().sum::<usize>()), (3, 9));
                }
            }
        }
    }
}
