# MEX miscellaneous imports

Status: VERIFIED against the independent VM tests.

The calling convention is the packed ABI documented in `mex-vm.md`.
Sources consulted for observable contracts: `max/mexint.c`,
`max/mexrip.c`, `max/mexcall.c`, `max/mexstat.c`, `max/mexxtrn.c`,
`max/mextime.c`, `max/max_misc.c`, `max/f_intrin.c`, protocol identifiers
in `max/max_p.h`, and declarations in `m/max.mh`. No implementation is copied.

* Terminal dimensions and detection report the active session, not a local
  video adapter. Text-size changes are validated by the session endpoint.
* Chat status takes a 16-byte record: node word at 0, availability word at 2,
  name string at 4, activity string at 10. Hidden users remain invisible.
  Chat-start enters the normal session chat service.
* RIP send and client-cache queries use the normal confined asset service.
  Cache queries write a dword size through their second argument.
* Caller open/close manage a private logical cursor, not an OS descriptor.
  Counts are dwords; record numbers are zero-based in chronological order.
  The 62-byte caller record has strings at 0, 6, 30 and 38; stamps at 12 and
  18; node, flags, login privilege and logout privilege at 24, 26, 28 and 36;
  eight words of counters at 44 through 58, and signed minutes added at 60.
  Values wider than legacy words saturate on export.
* Static bytes and strings have separate, case-sensitive namespaces shared
  by hosts explicitly given the same store. Create returns 0, duplicate -3,
  invalid size/key -2 and resource exhaustion -1. Get/set/destroy return 0
  or -1 for a missing key. Stores are bounded to 256 objects and 1 MiB.
  References always use checked VM memory; strings retain their length.
* Sleep is in hundredths of a second and cannot exceed the VM deadline.
  Time-on is elapsed whole minutes. Time-left is remaining whole minutes plus
  one, or `0xffffffff` when expired. Adjustments take signed seconds: hard
  adjustment returns the new absolute Unix deadline; soft adjustment respects
  the call cap, returns actual seconds applied and updates minute credits.
  Scripts cannot disable security/event limits or VM execution budgets.
  In the live adapter both adjustments are limited by the current access-class,
  operator, event and subscription ceiling; positive adjustments can restore
  previously removed time but cannot raise that ceiling. Soft adjustments add
  the applied seconds divided by 60 (truncated toward zero) to the latest
  user's daily minute credits and, when enabled, subscription minutes. The
  signed minute delta is also recorded in the caller log. Those credits do not
  themselves raise this call's security ceiling. Pre-login adjustments fail.
* `xfertime` takes a signed protocol word followed by a signed byte-count
  dword and returns estimated seconds. The Maximus no-baud/local fallback is
  38,400 bits/s, or 3,840 bytes/s; Imperator uses that fallback for network sessions.
  First truncate bytes / 3,840, then multiply by the protocol percentage and
  truncate / 100: Xmodem (-2) 138, Ymodem (-3) and Xmodem1K (-4) 110,
  Sealink (-5) 107, none (-1), Zmodem (-6), YmodemG (-7) 104, otherwise 111.
  Zero bytes returns zero; negative byte counts are rejected rather than
  producing a negative duration. This is a legacy estimate, not measured
  network throughput.
* Logging and protocol/compressor name queries go through session services.
* Physical modem commands fail with -1; flow control is a logged no-op.
  Carrier reports network connectivity. The legacy DCD/time-check toggles
  retain their invocation-local old-value convention but cannot disable
  transport disconnect handling or enforced call limits.
* Shell is deliberately unavailable until the M10 allowlisted door runner:
  it consumes its arguments, logs a warning and returns -1, never executes an
  arbitrary host command. There is no separate `xtern` intrinsic in Maximus.
