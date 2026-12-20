# rako

An **experimental Rust rewrite** of [drako](https://github.com/lucky7xz/drako), the customizable Command-Deck Launcher.

**Version:** rako 0.2.0 corresponds to drako 0.5.0.

## What it is

A feature-complete port that speaks drako's deck format natively. Every `*.profile.toml`
deck — grids, dropdowns, per-platform command variants ([the Weaver](https://github.com/lucky7xz/drako#-cross-platform-decks-the-weaver)),
specs, themes — works unchanged in both tools.

rako exists to answer a different question: is it better in Rust, with [ratatui](https://ratatui.rs) instead of bubbletea? 
-> There have not been any clear advantages so far, although deterministic dropping of memory may improve security to some degree (as compared to go's gc).


## Build

```bash
cargo install --git https://github.com/lucky7xz/rako
```

From a clone: `cargo install --path .`

First run bootstraps `~/.config/rako/` with the core deck, starter decks, and themes.

## Differences

rako keeps its own identity so both tools can coexist on one machine:

- Config lives in `~/.config/rako/` (formats identical — copy your decks over, they just work)
- Bootstrap decks reference `~/.cargo/bin` instead of `~/go/bin`

## Status

An experiment, offered as-is. Deck authoring, the ecosystem, and ongoing development live
with [drako](https://github.com/lucky7xz/drako) — decks you build for either tool run in
both, so nothing you make here is stranded.

## License

[GNU Affero General Public License v3.0](LICENCE), same as drako's core engine. Bootstrap
assets are MIT (`src/lair/bootstrap/LICENSE-MIT`).
