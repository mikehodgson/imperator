# Menu commands (`menus.ctl`)

**Status: VERIFIED** by [`menus.rs`](../../crates/imp-config/tests/menus.rs).
`imp_config::MenuDefinitions` parses every `Menu` section into typed menus and
options. Behaviour is derived from the Maximus SILT menu parser
(`util/s_menu.c`), the command table and enumeration in `max/option.h`, and the
shipped `ctl/menus.ctl`. For execution, see the [menu runtime](menu-runtime.md)
and the [compatibility matrix](../compatibility.md).

## Menu section

```text
Menu <name> [<copy-name> ...]
    <menu settings>
    [modifiers] <command> [argument] <access> "<description>" ["<key poke>"]
End Menu
```

Extra names after the first make copies of the same compiled menu, as Maximus
did with additional `.mnu` files. All names are kept in
`MenuDefinition::names`.

| Setting | Maximus meaning | Imperator field |
|---|---|---|
| `Title <text>` | Prompt title. `%` tokens are expanded at display time. | `title` (tokens joined by single spaces) |
| `MenuHeader <type>` | Automatic heading: `None`, `Message`, `File`, `Change`, `Chat`. | `header` |
| `SilentMenuHeader <type>` | As `MenuHeader`, but sets the silent flag (`MFLAG_SILENT`, 0x0100). | `header`, `silent_header` |
| `HeaderFile <file> [levels]` | Display file shown before the menu. | `header_file` |
| `MenuFile <file> [levels]` | Custom display file that replaces the generated menu. | `menu_file` |
| `MenuLength <n>` | Number of lines in the custom menu file. Default 0. | `menu_length` |
| `MenuColour <n>` / `MenuColor <n>` | Colour echoed for hotkeys that bypass the menu file. Default -1 (none). | `menu_colour` (`None` = -1) |
| `OptionWidth <n>` | Width of generated option columns. Default 20, clamped to 6–80. | `option_width` |
| `Reset` | Reset terminal size on display (`MFLAG_RESET`, 0x0200). | `reset` |
| `App` / `Application` | SILT annotation; ignored. | — |

`HeaderFile` and `MenuFile` accept the levels `Novice`, `Regular`, `Expert`
and `RIP`. With no levels, Maximus applies the file to novice, regular and expert
users but not RIP callers. Unknown levels produce a warning.

## Option lines

An option line has, in order:

1. **Modifiers** (optional, any order). Unknown words before a recognised
   command make Maximus reject the line; Imperator warns `unknown menu command` and skips
   the line.
2. **Command**: one of the keywords below, case-insensitive.
3. **Argument**: only for commands marked "yes" in the table.
4. **Access string**: a class name or ACS expression. It is stored
   unevaluated and checked by the ACS evaluator.
5. **Description**: the first quoted string. Its first character is the
   hotkey. A description starting with a backquote and a decimal number
   (`` `75 ``) is an extended scan-code key. If the text is unquoted, Imperator
   joins the remaining tokens.
6. **Key poke** (optional): a second quoted string, stuffed into the
   keyboard buffer after selection.

### Modifiers

| Modifier | `OFLAG_*` bits | Meaning |
|---|---|---|
| `NoDsp` | 0x0001 | Hidden from generated menus, but the hotkey works. |
| `Ctl` | 0x0002 | Write a `.ctl` drop file for external commands. |
| `NoCls` | 0x0004 | `Display_Menu` does not clear the screen. |
| `Then` | 0x0009 | Run only if the last `If` was true; implies `NoDsp`. |
| `Else` | 0x0011 | Run only if the last `If` was false; implies `NoDsp`. |
| `UsrLocal` | 0x0020 | Local console users only. |
| `UsrRemote` | 0x0040 | Remote users only. |
| `ReRead` | 0x0080 | Re-read the user record after the command. |
| `Stay` | 0x0100 | Skip menu clean-up. |
| `RIP` | 0x0200 | RIP callers only. |
| `NoRIP` | 0x0400 | Non-RIP callers only. |
| `Local`, `Matrix`, `Echo`, `Conf` | area type 0x01, 0x02, 0x04, 0x08 | Restrict the option to those message-area types. Default: all (0x0f). |

## Commands

The code is the Maximus `option` enumeration value stored in compiled `.mnu`
records (`MenuCommand::code`). Aliases map to the same command.

| Keyword | Code | Argument | Semantics |
|---|---:|---|---|
| `Display_Menu` | 101 | yes: menu name | Go to the named menu. |
| `Display_File` | 102 | yes: display file | Show a `.bbs`/`.mec` display file. |
| `Message` | 103 | no | Legacy section jump. |
| `File` | 104 | no | Legacy section jump. |
| `Other` | 105 | no | Legacy section jump. |
| `Press_Enter` | 106 | no | Wait for Enter. |
| `Key_Poke` | 107 | yes: keystrokes | Stuff keystrokes into the input buffer. |
| `Clear_Stacked` | 108 | no | Discard stacked keystrokes. |
| `If` | 109 | yes: condition | Evaluate a condition for later `Then`/`Else` options. |
| `MenuPath` | 110 | yes: directory | Change the menu directory. |
| `Cls` | 111 | no | Clear the screen. |
| `MEX` | 112 | yes: program [args] | Run a MEX program. |
| `Link_Menu` | 113 | yes: menu name | Enter a menu, remembering the return point. |
| `Return` | 114 | no | Return from `Link_Menu`. |
| `Xtern_Erlvl` | 201 | yes: errorlevel | Exit with an errorlevel in Maximus. In Imperator, a configured shared command action runs without stopping the daemon. |
| `Xtern_Dos`, `Xtern_OS2`, `Xtern_Shell` | 202 | yes: command | Run a command through the shell. Underscores in the argument stand for spaces. |
| `Xtern_Run` | 203 | yes: command | Run an external program. |
| `Xtern_Chain` | 204 | yes: command | Chain to a program. Not supported in Imperator. |
| `Xtern_Concur` | 205 | yes: command | Concurrent program. Not supported in Imperator. |
| `Goodbye` | 301 | no | Log off. |
| `Yell` | 303 | no | Page the sysop. |
| `Userlist` | 304 | no | List users. |
| `Version` | 305 | no | Version information. |
| `User_Editor` | 306 | no | Sysop user editor. |
| `Leave_Comment` | 307 | no | Message to the sysop. |
| `Climax` | 308 | no | Legacy; no behaviour. |
| `Same_Direction` | 401 | no | Next message in current direction. |
| `Read_Next` | 402 | no | Next message. |
| `Read_Previous` | 403 | no | Previous message. |
| `Msg_Enter` | 404 | no | Enter a message. |
| `Msg_Reply` | 405 | no | Reply. |
| `Read_Nonstop` | 406 | no | Read without pausing. |
| `Read_Original` | 407 | no | Read the replied-to message. |
| `Read_Reply` | 408 | no | Read the reply. |
| `Msg_List` | 409 | no | Brief listing. |
| `Msg_Scan` | 410 | no | Header scan. |
| `Msg_Inquire` | 411 | no | Search. |
| `Msg_Kill` | 412 | no | Delete. |
| `Msg_Hurl` | 413 | no | Move to another area. |
| `Msg_Forward` | 414 | no | Forward a copy. |
| `Msg_Upload` | 415 | no | Upload message text. |
| `Msg_Xport` | 416 | no | Export to disk. |
| `Read_Individual` | 417 | no | Read by number (the hotkey digit starts the number). |
| `Msg_Checkmail` | 418 | no | Check personal mail. |
| `Msg_Change` | 419 | no | Edit an existing message. |
| `Msg_Tag` | 420 | no | Tag areas. |
| `Msg_Browse` | 421 | no | Browse / offline download. |
| `Msg_Current` | 422 | no | Redisplay current message. |
| `Msg_Edit_User` | 423 | no | Edit the message author's user record. |
| `Msg_Upload_QWK` | 424 | no | Upload QWK replies. |
| `Msg_Kludges` | 425 | no | Toggle kludge display. |
| `Msg_Unreceive` | 426 | no | Clear the received flag. |
| `Msg_Restrict` | 427 | no | Restrict offline downloads by date. |
| `Msg_Area` | 428 | no | Change message area. |
| `Msg_Track` | 429 | no | Message tracking. |
| `Msg_Download_Attach` | 430 | no | Download file attaches. |
| `Msg_Reply_Area` | 431 | yes: area or `.` | Reply in another area. `.` (stored as `None`) lets the user choose. |
| `File_Locate` | 501 | no | Locate files. |
| `File_Titles` | 502 | no | List files. |
| `File_View`, `File_Type` | 503 | no | View a text file. `File_Type` is a compatibility alias. |
| `File_Upload` | 504 | no | Upload. |
| `File_Download` | 505 | no | Download. |
| `File_Raw` | 506 | no | Raw directory. |
| `File_Kill` | 507 | no | Delete a file. |
| `File_Contents` | 508 | no | Archive contents. |
| `File_Hurl` | 509 | no | Move a file. |
| `File_Override` | 510 | no | Override area path. |
| `File_NewFiles` | 511 | no | New-files scan. |
| `File_Tag` | 512 | no | Tag files. |
| `File_Area` | 513 | no | Change file area. |
| `Chg_City` | 601 | no | Change city. |
| `Chg_Password` | 602 | no | Change password. |
| `Chg_Help` | 603 | no | Help level. |
| `Chg_Nulls` | 604 | no | Nulls. |
| `Chg_Width` | 605 | no | Screen width. |
| `Chg_Length` | 606 | no | Screen length. |
| `Chg_Tabs` | 607 | no | Tabs. |
| `Chg_More` | 608 | no | More prompt. |
| `Chg_Video` | 609 | no | Video mode. |
| `Chg_Editor` | 610 | no | Full-screen editor. |
| `Chg_Clear` | 611 | no | Screen clearing. |
| `Chg_IBM` | 612 | no | IBM characters. |
| `Chg_Phone` | 613 | no | Telephone number. |
| `Chg_RealName`, `Chg_Alias` | 614 | no | Alias / real name. |
| `Chg_Hotkeys` | 615 | no | Hotkeys. |
| `Chg_Language` | 616 | no | Language. |
| `Chg_Userlist` | 617 | no | User-list visibility. |
| `Chg_Protocol` | 618 | no | Default protocol. |
| `Chg_FSR` | 619 | no | Full-screen reader. |
| `Chg_Archiver` | 620 | no | Default archiver. |
| `Chg_RIP` | 621 | no | RIP graphics. |
| `Chg_Charset` | 1001 | no | Choose the caller's output character set. |
| `Chg_Colour` | 1002 | no | Choose the ANSI colour depth. |
| `Chg_SSH_Keys` | 1003 | no | Manage registered SSH public keys. |
| `Edit_Save` | 701 | no | Save message. |
| `Edit_Abort` | 702 | no | Abort message. |
| `Edit_List` | 703 | no | List message. |
| `Edit_Edit` | 704 | no | Edit a line. |
| `Edit_Insert` | 705 | no | Insert a line. |
| `Edit_Delete` | 706 | no | Delete a line. |
| `Edit_Continue` | 707 | no | Continue typing. |
| `Edit_To` | 708 | no | Change recipient. |
| `Edit_From` | 709 | no | Change author. |
| `Edit_Subj` | 710 | no | Change subject. |
| `Edit_Handling` | 711 | no | Change attributes. |
| `Read_DiskFile` | 712 | no | Import a file. |
| `Edit_Quote` | 713 | no | Quote original. |
| `Who_Is_On` | 801 | no | List online users. |
| `Chat_Page` | 802 | no | Page a user. |
| `Chat_CB` | 803 | no | Group chat. |
| `Chat_Toggle` | 804 | no | Toggle chat availability. |
| `Chat_Pvt` | 805 | no | Answer a page. |

The Maximus enumeration also defines `statistics` (302), but SILT has no keyword
for it, so it cannot be used in `menus.ctl`.

## Differences from Maximus

- Maximus SILT aborts on unknown option words. Imperator warns and skips the line, so the
  rest of the file still loads.
- `Title` and unquoted descriptions are rebuilt from tokens, so runs of spaces
  collapse to one space.
- Imperator does not limit the menu string heap to 4096 bytes.
