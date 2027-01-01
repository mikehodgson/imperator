# Multinode chat and presence

**Status: VERIFIED.** Derived from the Maximus sources and checked by the daemon tests in [`e2e.rs`](../../crates/impd/tests/e2e.rs); not compared with a running Maximus.

## Maximus behaviour

`Who_Is_On` lists callers by node, with an activity label. Chat availability
is a stored user preference: `USER.BBS` `bits & 0x02` means unavailable.
That preference is distinct from `bits & 0x10`, which hides a caller from
the user list. See `v3/max/max_cho.c` (menu behaviour), `v3/max/max_u.h`
(flags), and `v3/max/max_chat.c` and `v3/max/max_chat.h` (node status and
IPC).

Paging in `v3/max/max_cho.c` sends a notice to an available node and
puts the pager into chat to wait for an answer. `?` at the node prompt
lists callers. The recipient uses `Chat_Pvt` to answer; `Chat_Toggle`
changes the stored availability preference. The pager can quit without
waiting for an answer.

`Chat_CB` in `v3/max/max_cho.c` joins a public channel numbered 1–255,
separate from private chat. `/w` lists that channel's participants,
`/s` lists online nodes, `/?` shows help, and `/q` leaves the channel.

`v3/max/max_cho.c` handles pages and general notices as separate IPC
messages. Both request a prompt redraw after the notice is printed.
`v3/max/max_fini.c` also uses notices when a chat participant disconnects.

## Imperator mapping

The daemon keeps live presence in one in-process hub. A node is listed
after authentication and admission until its session ends. `Who_Is_On`
shows the configured account name or alias, node number, and activity;
it omits accounts marked hidden. An SSH file session is visible as file
transfer activity but does not accept chat. The old IPC files are not
opened or recreated. Existing account flags retain their meaning.

`Chat_Page` takes a node number (`?` lists callers) and waits in line-mode
chat. `Chat_Pvt` accepts the single pending page without having to retype
the pager's node number. `/q` or Escape cancels the page or leaves chat;
disconnecting releases the other caller. Hidden nodes cannot send or
receive pages. `Chat_Toggle` saves the preference to the account; waiting
for an answer or being in chat makes a node temporarily unavailable
without changing that preference.
Chat text keeps Unicode for UTF-8 terminals; CP437 terminals see `?`
in place of characters they cannot display.

`Chat_CB` uses the same line-mode interface. The selected channel
receives each line; other channels and private chats do not. `/w` shows
current membership. Leaving or disconnecting removes the caller from
the channel. Hidden accounts cannot join, so participation does not
disclose a hidden caller. New installations expose these commands under
**Chat and help**; existing systems can add them to their menu definitions.

Pages and administrative broadcasts are displayed at a safe menu
prompt, then the configured menu and any partial input are redrawn.
Broadcasts can also appear during line-mode chat without losing the
current line or cursor position. Other interactive commands and binary
transfers defer broadcasts until a prompt is safe. The daemon keeps a
bounded broadcast queue per terminal caller and logs a warning if it fills.
