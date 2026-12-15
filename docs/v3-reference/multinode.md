# Multinode chat and presence

## v3 behaviour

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

## v4 mapping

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
