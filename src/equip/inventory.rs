use std::collections::HashSet;

/// One of the inventory screen's two lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum List {
    #[default]
    Visible,
    Inventory,
}

/// The state of profiles in the application.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InventoryState {
    pub visible: Vec<String>,
    pub inventory: Vec<String>,
    pub held_item: Option<String>,
    /// The list pick_up_item lifted from, which is what tells a rearrange
    /// apart from an equip. pick_up_item is the only thing that sets
    /// held_item, so it is always meaningful.
    pub held_from: List,
    /// Caps how many profiles may be equipped. Lists already over it stay
    /// usable; see place_item.
    pub max_visible: usize,
}

impl InventoryState {
    /// A new state with copies of the provided lists, capped at max_visible
    /// equipped profiles.
    pub fn new(visible: &[String], inventory: &[String], max_visible: usize) -> Self {
        InventoryState {
            visible: visible.to_vec(),
            inventory: inventory.to_vec(),
            max_visible,
            ..InventoryState::default()
        }
    }

    pub fn list(&self, list: List) -> &Vec<String> {
        match list {
            List::Visible => &self.visible,
            List::Inventory => &self.inventory,
        }
    }

    fn list_mut(&mut self, list: List) -> &mut Vec<String> {
        match list {
            List::Visible => &mut self.visible,
            List::Inventory => &mut self.inventory,
        }
    }

    /// Removes the item at index from the source list and holds it. Fails if
    /// an item is already held or the index is invalid.
    pub fn pick_up_item(&mut self, list: List, index: usize) -> Result<(), String> {
        if self.held_item.is_some() {
            return Err("already holding an item".to_string());
        }
        if index >= self.list(list).len() {
            return Err("index out of bounds".to_string());
        }
        self.held_item = Some(self.list_mut(list).remove(index));
        self.held_from = list;
        Ok(())
    }

    /// Inserts the held item into the destination list at index. Fails if no
    /// item is held, or if equipping this item would push the visible list
    /// past max_visible. Rearranging within the visible list is always
    /// allowed (the count doesn't change), so a list already over the cap
    /// stays workable instead of locking its owner out.
    pub fn place_item(&mut self, list: List, index: usize) -> Result<(), String> {
        if self.held_item.is_none() {
            return Err("no item held".to_string());
        }
        if list == List::Visible && self.held_from != List::Visible && self.visible.len() >= self.max_visible {
            return Err(format!("equipped is full ({} max) — stash one first", self.max_visible));
        }
        let item = self.held_item.take().expect("checked above");
        let dst = self.list_mut(list);
        dst.insert(index.min(dst.len()), item);
        Ok(())
    }

    /// Stages a whole arrangement at once: every file named in desired
    /// becomes visible, in desired's order; everything else the state holds
    /// is stashed into the inventory, sorted. Names the state does not hold
    /// are ignored, and a name repeated in desired is placed once.
    ///
    /// This is the one primitive behind every spec function. Equipping a
    /// spec, stashing a spec and stripping differ only in the desired list
    /// handed to it, which is why none of them needs its own file-moving
    /// code: the arrangement is staged, and Apply reconciles it exactly as it
    /// reconciles a hand-dragged one.
    ///
    /// desired carries filenames, the strings the lists already hold.
    /// Matching a user's bare profile name to a file is the caller's job.
    pub fn arrange(&mut self, desired: &[String]) -> Result<(), String> {
        let (visible, inventory) = self.plan_arrange(desired)?;
        self.visible = visible;
        self.inventory = inventory;
        Ok(())
    }

    /// Reports whether arrange would succeed, without doing it. A caller that
    /// offers arrangements to choose from asks this first, so it can refuse
    /// at the point of choice rather than staging something Apply would
    /// reject. It exists so the rule is stated once.
    pub fn can_arrange(&self, desired: &[String]) -> Result<(), String> {
        self.plan_arrange(desired).map(|_| ())
    }

    /// Computes the arrangement without applying it. Both arrange and
    /// can_arrange go through here, so a plan can never be judged by one rule
    /// and applied under another.
    fn plan_arrange(&self, desired: &[String]) -> Result<(Vec<String>, Vec<String>), String> {
        if self.held_item.is_some() {
            return Err("place the held item first".to_string());
        }
        // Index what actually exists, so desired can name profiles that don't.
        let held: HashSet<&String> = self.visible.iter().chain(&self.inventory).collect();
        let mut visible: Vec<String> = Vec::with_capacity(desired.len());
        for f in desired {
            if held.contains(f) && !visible.contains(f) {
                visible.push(f.clone());
            }
        }
        // Refuse growth past the cap, not the cap itself: the same monotonic
        // rule place_item and check_cap keep. A list already over it (a spec
        // applied from the CLI, with consent) has to stay workable, and
        // stashing is how you get back under.
        if visible.len() > self.max_visible && visible.len() > self.visible.len() {
            return Err(format!(
                "that would equip {} profiles, over the limit of {}",
                visible.len(),
                self.max_visible
            ));
        }
        let mut inventory: Vec<String> = held.into_iter().filter(|f| !visible.contains(f)).cloned().collect();
        inventory.sort();
        Ok((visible, inventory))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(visible: &[&str], inventory: &[&str], cap: usize) -> InventoryState {
        let own = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        InventoryState::new(&own(visible), &own(inventory), cap)
    }

    fn names(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn pick_up_item() {
        let mut s = state(&["a", "b"], &[], 9);
        s.pick_up_item(List::Visible, 0).unwrap();
        assert_eq!(s.held_item.as_deref(), Some("a"));
        assert_eq!(s.visible, ["b"]);
        assert!(s.pick_up_item(List::Visible, 0).is_err(), "no pickup while holding");
        s.held_item = None;
        assert!(s.pick_up_item(List::Visible, 99).is_err(), "no pickup out of bounds");
    }

    #[test]
    fn place_item() {
        let mut s = state(&["b"], &[], 9);
        assert!(s.place_item(List::Visible, 0).is_err(), "no place without holding");
        s.held_item = Some("a".into());
        s.place_item(List::Visible, 0).unwrap();
        assert_eq!(s.visible, ["a", "b"]);
        assert!(s.held_item.is_none());
        s.held_item = Some("c".into());
        s.place_item(List::Visible, 99).unwrap();
        assert_eq!(s.visible, ["a", "b", "c"], "an index past the end appends");
    }

    // The cap only blocks growth. Rearranging and stashing must keep working,
    // or a list that arrived over the cap would lock its owner out of fixing it.
    #[test]
    fn place_item_cap() {
        let mut s = state(&["a", "b"], &["c"], 2);
        s.pick_up_item(List::Inventory, 0).unwrap();
        assert!(s.place_item(List::Visible, 0).is_err(), "equipping at the cap is refused");
        assert_eq!(s.visible.len(), 2, "a refused place must not change the list");
        assert_eq!(s.held_item.as_deref(), Some("c"), "the item stays held");

        let mut s = state(&["a"], &["c"], 2);
        s.pick_up_item(List::Inventory, 0).unwrap();
        s.place_item(List::Visible, 1).unwrap();
        assert_eq!(s.visible, ["a", "c"], "equipping below the cap is allowed");

        let mut s = state(&["a", "b", "c", "d"], &[], 2);
        s.pick_up_item(List::Visible, 3).unwrap();
        s.place_item(List::Visible, 0).unwrap();
        assert_eq!(s.visible, ["d", "a", "b", "c"], "rearranging over the cap is allowed");

        let mut s = state(&["a", "b", "c"], &[], 2);
        s.pick_up_item(List::Visible, 0).unwrap();
        s.place_item(List::Inventory, 0).unwrap();
        assert_eq!((s.visible.len(), s.inventory.len()), (2, 1), "stashing over the cap is allowed");
    }

    #[test]
    fn arrange_follows_desired_and_stashes_the_rest_sorted() {
        let mut s = state(&["a", "b"], &["c", "d"], 9);
        s.arrange(&names(&["d", "a"])).unwrap();
        assert_eq!(s.visible, ["d", "a"]);

        let mut s = state(&["b", "a"], &["d", "c"], 9);
        s.arrange(&names(&["a"])).unwrap();
        assert_eq!(s.inventory, ["b", "c", "d"]);
    }

    // A spec may name a profile that was never installed. arrange stages what
    // it has; deciding whether that is acceptable belongs to the caller.
    #[test]
    fn arrange_ignores_unknown_names_and_counts_duplicates_once() {
        let mut s = state(&["a"], &["b"], 9);
        s.arrange(&names(&["b", "ghost"])).unwrap();
        assert_eq!((s.visible.clone(), s.inventory.clone()), (names(&["b"]), names(&["a"])));

        let mut s = state(&["a"], &["b"], 9);
        s.arrange(&names(&["a", "a", "b"])).unwrap();
        assert_eq!(s.visible, ["a", "b"]);

        let mut s = state(&["a", "b"], &["c"], 9);
        s.arrange(&[]).unwrap();
        assert!(s.visible.is_empty());
        assert_eq!(s.inventory.len(), 3, "an empty desired list stashes everything");
    }

    #[test]
    fn arrange_refuses_over_cap_and_while_holding() {
        let mut s = state(&["a"], &["b", "c"], 2);
        assert!(s.arrange(&names(&["a", "b", "c"])).is_err());
        assert_eq!(s.visible, ["a"], "a refused arrange must not touch the lists");

        let mut s = state(&["a", "b"], &[], 9);
        s.pick_up_item(List::Visible, 0).unwrap();
        assert!(s.arrange(&names(&["b"])).is_err());
        assert!(s.held_item.is_some(), "the held item survives a refused arrange");
    }

    // The cap refuses growth, not the cap itself.
    #[test]
    fn arrange_already_over_cap_can_still_shrink() {
        let mut s = state(&["a", "b", "c", "d"], &[], 2);
        s.arrange(&names(&["a", "b", "c"])).unwrap();
        assert_eq!(s.visible.len(), 3);
        assert!(s.arrange(&names(&["a", "b", "c", "d"])).is_err(), "growing back past the cap is refused");
    }

    // can_arrange is what a picker asks before offering a row, so the two
    // must never disagree: anything it accepts, arrange performs.
    #[test]
    fn can_arrange_agrees_with_arrange_and_does_not_mutate() {
        for (mut s, desired) in [
            (state(&["a"], &["b"], 9), names(&["a", "b"])),
            (state(&["a"], &["b", "c"], 2), names(&["a", "b", "c"])),
            (state(&["a"], &[], 9), names(&["ghost"])),
            (state(&["a"], &[], 9), names(&[])),
        ] {
            let before = s.clone();
            let check = s.can_arrange(&desired);
            assert_eq!(s, before);
            assert_eq!(check.is_ok(), s.arrange(&desired).is_ok());
        }
    }
}
