# Menu runtime

Reference: `v3/max/max_menu.c` and `v3/max/max_runo.c`.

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
