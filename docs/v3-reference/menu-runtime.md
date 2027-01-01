# Menu runtime

**Status: VERIFIED.** Derived from the Maximus sources and checked by the daemon tests in [`e2e.rs`](../../crates/impd/tests/e2e.rs); not compared screen by screen with a running Maximus.

Reference: `v3/max/max_menu.c`, `v3/max/max_runo.c`, and `v3/max/max_rmen.c`.

- Custom header and menu files apply when either the caller's help level
  matches or the file is marked RIP and the caller has RIP. A custom menu
  replaces the generated body. `MenuLength` records its screen footprint;
  `MenuColour` restores the attribute before a custom menu's hotkey echo.
- A novice sees descriptions in columns sized by `OptionWidth`; a regular
  caller sees a compact list of keys, and an expert sees only the title.
  `.` temporarily asks for novice help. Enter selects `|`; a backquote and
  decimal scan code in a description binds an extended key.
- Visibility and execution both check privileges, area type, local/remote,
  and RIP restrictions. `NoDsp` hides an option without disabling its key.
  Matching options execute in source order. Stacked keys run before further
  terminal input; queued input suppresses the next menu body.
- Displaying another menu replaces the current menu. Linking saves the
  caller and returning resumes it. At most seven linked menus may be
  active above the root. Returning at the root exits the menu handler.

In Imperator, `First Menu` selects the initial definition (`MAIN` by default).
An installation without menu definitions retains the pre-menu login flow.
`MenuPath` changes lookup for subsequent named transitions to `menus.ctl`
in that directory, resolved through the system path policy. It does not load
legacy compiled `.mnu` files. `MenuLength` records the custom body footprint;
message reading will use it when that command block is implemented.
