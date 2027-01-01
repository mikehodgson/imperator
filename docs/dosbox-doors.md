# Run 16-bit DOS doors

Imperator runs a DOS door from an `Xtern_*` menu entry on 64-bit Windows or
Linux. Callers use their usual Telnet, RLogin, or SSH connection. DOSBox-X
emulates the serial port; a separate guest FOSSIL driver is optional.

## Install and configure

1. Install **DOSBox-X with SDL2** and make its native executable accessible
   under your system directory or an allowed remapped path. On Windows,
   keep the executable and its supporting DLLs together. On Linux, install
   the runtime libraries required by your distro's DOSBox-X build. A
   tested pair is DOSBox-X 2026.12.01 VS SDL2 x64 on Windows 11 and
   `2026.01.02+dfsg-2` on Ubuntu 26.04 x86-64.
2. Put your authorized DOS program and its game files in a dedicated directory
   such as `Door Games/Example`. Back up existing game files before pointing
   Imperator at them. Set the game's serial configuration for the COM port below
   (38400 baud, 8N1), or select its FOSSIL mode.
3. If the game needs FOSSIL, obtain `wwivfoss.exe` from the
   [verified WWIVFOSS revision and build](v3-reference/dosbox-serial.md#reproduce).
   Put it somewhere the Imperator account can read, such as `Tools/wwivfoss.exe`.
   DOSBox-X and WWIVFOSS are separate sysop-installed dependencies and are
   not included in the Imperator distribution. You do not need a DOS image,
   host FOSSIL driver, or physical COM port.
4. Add a profile and a menu option. For example, on Windows:

   ```text
   Door Profile example dosbox door.sys "Tools/DOSBox-X/dosbox-x.exe" "Door Games/Example" 2 START.BAT "%{dropfile}"
   Door Fossil example Tools/wwivfoss.exe

   Menu Main
     Xtern_Run @example Normal "E Example door"
   End Menu
   ```

   Add the option to your existing menu and use an access expression valid
   for your board. On Linux, use the path to your native `dosbox-x`
   executable instead of `dosbox-x.exe`. Omit `Door Fossil` for direct
   UART doors. Restart the daemon after editing its configuration, connect
   remotely, and open the menu option. Exiting the game should return to
   the menu.

## Guest paths and permissions

- The game directory is `C:` and is the initial working directory.
  The executable or batch file must be a relative DOS 8.3 path
  under `C:` and end in `.COM`, `.EXE`, or `.BAT`. Use an existing DOS
  batch wrapper if you need to change guest directories before running
  the program. Arguments can contain quoted spaces in `max.ctl`, but
  unsupported DOS shell metacharacters and command lines longer than 126
  bytes are rejected after expansion.
- Select `door.sys`, `dorinfo`, or `chain.txt` as required by the door.
  `%{dropfile}` supplies its DOS path on `D:`. Pass the file or directory
  to the game   as its manual specifies; Imperator does not copy files into
  the game's `C:` directory for programs that assume a fixed location.
  Native formats such as `DOOR32.SYS` do not apply. Caller information
  follows the same [door disclosure rules](configuration.md#native-doors).
- `D:` is a private directory under `Path Temp` for the node and invocation.
  It holds the drop file, generated emulator configuration, and the optional
  private driver copy. Give the daemon write access to `Path Temp` (default
  `Temp`) and the intended save directory. The `C:` mount must not overlap
  `Path Temp`. Only the invocation workspace is deleted on exit.
- Multiple nodes have separate serial connections and `D:` drives. `C:`
  is shared by calls to a given profile; only allow simultaneous play where
  the game supports shared save files. Use trusted games and directories.
  DOSBox-X drive mounts and the loopback connection are not a security sandbox
  against untrusted local programs or users.

## Troubleshoot

| Symptom | Check |
|---|---|
| "The external program could not complete" | Check the daemon log for the affected profile. Confirm the executable, game directory, and optional driver resolve under the configured system paths. Check executable permission on Linux, supporting DLLs on Windows, and that the DOS launch path exists. |
| No virtual COM connection at startup | Use the tested native SDL2 build with its runtime dependencies. Keep loopback TCP available to the daemon and emulator (no incoming firewall rule for callers is needed). Imperator starts the emulator with its own config and abandons startup if it does not connect within five seconds or the call ends earlier. |
| Door says that no FOSSIL is installed | Add `Door Fossil` after the profile and use the tested driver revision. Imperator loads WWIVFOSS in resident UART mode with in-band signaling disabled and the profile's COM port selected. Do not load another FOSSIL or force carrier in the game's startup script. |
| Door starts but displays nothing | Verify that it sends output to COM/FOSSIL, not only to the DOS console. Imperator runs this guest headless and forwards serial bytes, not its VGA display or keyboard. Set the terminal to the door's encoding (typically CP437); Imperator does not transcode serial data. |
| Carrier drops or the door is cut off | Caller hangup closes the serial stream and allows the guest up to one second to handle DCD loss. Idle and call deadlines still apply. An emulator that does not exit is terminated; verify the game's own save behavior and keep backups. |

## Reproduce the compatibility checks

Install NASM 3.01 in addition to the tested emulator and driver. Set
`IMP_TEST_DOSBOX`, `IMP_TEST_NASM`, and `IMP_TEST_FOSSIL` to their
full executable paths. From the repository root run:

```text
cargo test --locked -p impd --features test-drivers --test e2e dosbox_door -- --ignored --nocapture
```

The original [DOS fixtures](../tests/fixtures/dosbox/) need no proprietary
game binaries. They exercise guest drop-file paths, repeated saves, concurrent
UART and FOSSIL calls, binary input and output, DCD loss, a one-minute call
deadline, and a fresh launch after timeout. Menu launch, binary input and
output, and return to the menu were verified for these combinations:

| Host | Telnet | RLogin | SSH |
|---|---|---|---|
| Windows 11 x64 | UART and FOSSIL | UART and FOSSIL | UART and FOSSIL |
| Ubuntu 26.04 x86-64 (WSL) | UART and FOSSIL | UART and FOSSIL | UART and FOSSIL |

The [independent serial probe](v3-reference/dosbox-serial.md) is useful for
testing the emulator and driver separately from Imperator.
