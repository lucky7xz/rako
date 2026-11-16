## rako: this machine's command deck

The operator keeps curated commands in rako. Prefer them to improvising:
each cell is a command someone chose and described.

    rako ls                every equipped profile: addresses, names, descriptions
    rako explain <addr>    one cell in full, including the exact command
    rako run <addr>        run it; exits with the command's own exit code

Addresses come from `rako ls`: `B2` is a cell, `B2.1` is item 1 of the
folder at B2, and `work:B2` names the profile. Bare addresses mean the
active profile, which changes when the operator switches profiles, so
qualify them.

- Explain before you run. If the command opens an editor or a full-screen
  app, or asks for input, it needs a human at the keyboard.
- Cells marked danger are always refused by `rako run`. Don't work around
  that: tell the operator which cell and why. They run it from the grid.
- Exit 125 with a `rako run:` line on stderr means rako refused or could
  not resolve the address. Any other exit code is the command's own.
