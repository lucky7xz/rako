use crate::profile::{Command, CommandItem};

/// What the user picked: command n of the profile (counted from 1, in the
/// order the profile lists them), or item `item` (1-based) of its dropdown.
/// The zero Selection picks nothing. A cell is picked by where it stands,
/// never by its name: two cells may share a name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Selection {
    pub n: usize,
    /// 0 selects the cell itself.
    pub item: usize,
}

impl Selection {
    /// Reports whether the selection names a cell at all.
    pub fn picked(&self) -> bool {
        self.n > 0
    }

    /// Finds the cell among cells, a profile's top-level commands, and, for
    /// item > 0, the item inside it.
    pub fn resolve<'a>(&self, cells: &'a [Command]) -> Option<(&'a Command, Option<&'a CommandItem>)> {
        let cell = cells.get(self.n.checked_sub(1)?)?;
        if self.item == 0 {
            return Some((cell, None));
        }
        Some((cell, Some(cell.items.get(self.item - 1)?)))
    }

    /// The picked entry's name as shown on screen: the item's, else the
    /// cell's; "" when the selection resolves to nothing.
    pub fn name(&self, cells: &[Command]) -> String {
        match self.resolve(cells) {
            None => String::new(),
            Some((_, Some(item))) => item.name.clone(),
            Some((cell, None)) => cell.name.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(name: &str, command: &str, items: &[(&str, &str)]) -> Command {
        Command {
            name: name.into(),
            command: command.into(),
            items: items
                .iter()
                .map(|(n, c)| CommandItem { name: n.to_string(), command: c.to_string(), ..CommandItem::default() })
                .collect(),
            ..Command::default()
        }
    }

    #[test]
    fn resolve() {
        let cells = [
            cell("A", "echo A", &[]),
            cell("B", "", &[("Same", "echo B1")]),
            cell("C", "", &[("Same", "echo C1")]),
            cell("Same", "echo cell", &[]),
        ];
        for (name, sel, want) in [
            ("cell", Selection { n: 1, item: 0 }, "echo A"),
            ("item in its own folder", Selection { n: 3, item: 1 }, "echo C1"),
            ("cell sharing an item's name", Selection { n: 4, item: 0 }, "echo cell"),
            ("item past the folder's end", Selection { n: 2, item: 2 }, ""),
            ("no such cell", Selection { n: 9, item: 0 }, ""),
            ("nothing picked", Selection::default(), ""),
        ] {
            let got = match sel.resolve(&cells) {
                None => "",
                Some((_, Some(item))) => &item.command,
                Some((cell, None)) => &cell.command,
            };
            assert_eq!(got, want, "{name}");
        }
    }

    // Two cells may share a name; each is picked by where it stands.
    #[test]
    fn tells_same_named_cells_apart() {
        let cells = [cell("same", "echo first", &[]), cell("same", "echo second", &[])];
        for (n, want) in [(1, "echo first"), (2, "echo second")] {
            assert_eq!(Selection { n, item: 0 }.resolve(&cells).unwrap().0.command, want);
        }
    }
}
