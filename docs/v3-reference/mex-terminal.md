# MEX terminal intrinsics

**Status: VERIFIED.** Derived from the shipped `max.mh` and Maximus sources, and checked by [`mex_terminal.rs`](../../crates/imp-session/tests/mex_terminal.rs).

The ABI passes packed values in declaration order. `print` is compiled
into type-specific imports: characters emit a byte, signed integers use
16/32-bit decimal, unsigned integers use unsigned decimal, and strings
emit their legacy bytes (including AVATAR control sequences).

`input_str` accepts a string reference, option word, echo/initial byte,
maximum word (zero means 256), and prompt string. It returns the accepted
byte count. `input_ch` accepts options and prompt/acceptable characters.
`input_list` accepts choices, options, help file, invalid-response text,
and prompt. It returns the selected character as a word. `getch`, `kbhit`
and `localkey` return bytes. Keyboard and snoop setters return the old
state; their queries return the current state. `set_output` returns the
old disable mask (local=1, remote=2).

`display_file` accepts a filename and a byte reference used for nonstop
paging, and returns success. `menu_cmd` accepts the numeric Maximus command and
argument string. `reset_more` clears the referenced nonstop byte;
`do_more` accepts that reference and a colour string and returns whether
output should continue. `vidsync` flushes pending terminal output.

Imperator sends these operations to the active session through a synchronous
host interface, intended to run on the VM's blocking worker. Every
request carries the remaining VM deadline. Input, display, menu execution
and output errors terminate the invocation explicitly; neither a lost
caller nor an unhandled request becomes a successful empty response.
The host must honour the deadline and the session's earlier call limit.

Sources: Maximus `max/mexoutp.c`, `max/mexinp.c`, `max/mexrtl.c`,
`m/max.mh`. Verified by VM-level request/response tests.
