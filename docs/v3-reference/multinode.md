# Multinode chat and presence

## v3 behaviour

`Who_Is_On` lists callers by node, with an activity label. Chat availability
is a stored user preference: `USER.BBS` `bits & 0x02` means unavailable.
That preference is distinct from `bits & 0x10`, which hides a caller from
the user list. See `v3/max/max_cho.c` (menu behaviour), `v3/max/max_u.h`
(flags), and `v3/max/max_chat.c` and `v3/max/max_chat.h` (node status and
IPC).

## v4 mapping

The daemon keeps live presence in one in-process hub. A node is listed
after authentication and admission until its session ends. `Who_Is_On`
shows the configured account name or alias, node number, and activity;
it omits accounts marked hidden. An SSH file session is visible as file
transfer activity but does not accept chat. The old IPC files are not
opened or recreated. Existing account flags retain their meaning.
