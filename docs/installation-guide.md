# Fresh installation

This guide is for a new Imperator board on 64-bit Windows or Linux. It does
not require a source checkout, a network connection during setup, or a
Maximus installation. To retain an existing Maximus board, use the
[migration guide](migration-guide.md) instead; do not initialize over it.

## 1. Install Imperator

Choose **one** of the native package or archive paths below. Download the
matching release and verify it against the release's `SHA256SUMS` manifest.
Release packages are not signed; see [native package installation](configuration.md#native-package-installation)
for RPM signature-policy guidance.

For example, run `Get-FileHash -Algorithm SHA256 <release-file>` in
PowerShell or `sha256sum <release-file>` on Linux and compare the result
with the entry for that exact file in the manifest obtained from the release.

### Native package

- **Windows:** install the x64 MSI as administrator. Binaries are installed
  under `%ProgramFiles%\Imperator` and the board under its `Board` directory.
- **Linux:** install the matching package, for example
  `sudo apt install ./imperator_..._amd64.deb` or
  `sudo dnf install ./imperator-...x86_64.rpm`. The binaries go in `/usr/bin`
  and the board in `/var/lib/imperator`.

The installer runs `impctl init` with package defaults, creates a `Sysop`
account with no known password, and registers the service without starting
it. Do **not** run `init` again on that board. Set a password before starting:

```powershell
# Windows: elevated PowerShell
$imperator = Join-Path $env:ProgramFiles Imperator
& "$imperator\impctl.exe" --system "$imperator\Board" set-password Sysop
```

```sh
# Linux
sudo -u imperator /usr/bin/impctl --system /var/lib/imperator set-password Sysop
```

Both commands prompt without echoing the password. If the destination contains
an existing Maximus board, the installer stops without changing it and directs
you to an upgrade preview. Uninstall preserves the board and database.

### Archive

Extract the release archive to a trusted location, separate from the new board
directory. It contains the executables and original starter content bundled in
`impctl`. Use a new or empty board directory; setup refuses to overwrite an
existing board.

On Windows, in an elevated PowerShell, substitute your extracted directory:

```powershell
$bin = 'C:\Imperator\bin'
$board = 'C:\ProgramData\Imperator\Board'
& "$bin\impctl.exe" init $board
```

On Linux, on a systemd host, from the extracted archive directory:

```sh
sudo install -m 0755 ./impd ./impctl ./imp-tools ./imp-import ./impcon ./impcfg /usr/bin/
sudo useradd --system --user-group --home-dir /var/lib/imperator --shell /usr/sbin/nologin imperator
sudo install -d -m 0750 -o imperator -g imperator /var/lib/imperator
sudo -u imperator /usr/bin/impctl init /var/lib/imperator
```

Skip `useradd` if the dedicated account already exists. Setup asks for the BBS
name, sysop name and password, maximum node count, and each listener address.
For unattended setup use `--non-interactive` with `--name`, `--sysop`,
`--nodes`, `--telnet`, `--rlogin`, `--ssh`, and `--password-stdin` to read
the password from standard input. See `impctl init --help`. Avoid passing
passwords as command-line arguments.

The starter screens identify Imperator and call its full-screen editor **ImpEd**.
The fresh `Reader` section sets `Packet Name IMPERATR`, so offline readers use
`IMPERATR.QWK` and `IMPERATR.REP`. This does not change packet IDs on upgraded
Maximus boards or rename compatibility keywords such as `Uses MaxedHelp`.

## 2. Choose listeners and host key

The fresh defaults are Telnet `127.0.0.1:2323`, RLogin `127.0.0.1:5130`,
and SSH `127.0.0.1:2222`: they accept connections only from the same
machine. During archive setup, enter an IP address and port, or `off`, for
each listener; at least one must remain enabled. Package users can edit the
`Listen` lines in the board's `max.ctl` before starting. Set an appropriate
interface and firewall rules before allowing remote callers. Telnet and
RLogin do not encrypt passwords or session traffic; prefer SSH on untrusted
networks.

With SSH enabled, `SSH HostKey Keys\ssh_host_ed25519_key` in `max.ctl`
selects the private host-key file relative to the board. On first start,
Imperator generates an Ed25519 key if it is missing; alternatively place a
supported unencrypted OpenSSH private key at the configured path before
starting. Keep the key and its directory private and writable by the service
account. On Unix a generated key is owner-only; on Windows it inherits the
directory permissions. Retain the key across restarts and verify its
fingerprint independently before accepting it in a client. See
[SSH host keys](network.md#ssh-req-net-03) for additional key types and
client compatibility.
For example, an administrator with access to the key can run
`ssh-keygen -lf <board>/Keys/ssh_host_ed25519_key` on the server and compare
the fingerprint with the one displayed by the client.

## 3. Start the board

For a native package, start the registered service:

```powershell
# Windows: elevated PowerShell
Start-Service Imperator
Get-Service Imperator
```

```sh
# Linux
sudo systemctl enable --now imperator.service
systemctl status imperator.service
```

For a Windows archive, grant the service's LocalService account access to the
board and register it from an elevated PowerShell, using the same `$bin` and
`$board` as above:

```powershell
icacls.exe $board /grant '*S-1-5-19:(OI)(CI)M'
& "$bin\impd.exe" service install --system $board
Start-Service Imperator
Get-Service Imperator
```

Keep the executable directory writable only by trusted administrators. For a
Linux archive, install the included systemd unit from the extracted directory:

```sh
sudo install -m 0644 ./imperator.service /etc/systemd/system/imperator.service
sudo systemd-analyze verify /etc/systemd/system/imperator.service
sudo systemctl daemon-reload
sudo systemctl enable --now imperator.service
systemctl status imperator.service
```

The unit runs as `imperator` and uses `/var/lib/imperator`. For other paths,
permissions, logs, stopping, and troubleshooting, see the
[Windows Service](configuration.md#windows-service) and
[systemd service](configuration.md#systemd-service) references.

## 4. Sign in and try the board

With the default SSH listener, connect from the board machine:

```sh
ssh -p 2222 Sysop@127.0.0.1
```

Replace `Sysop` with the name chosen during archive setup. Verify the host-key
fingerprint and enter the sysop password. SSH account authentication normally
opens the BBS session directly; `ssh -p 2222 new@127.0.0.1` instead opens the
ordinary BBS login, where you can enter the sysop name and password. A local
Telnet client can also connect to port 2323. If you changed the listener, use
its configured address and port.

In the lobby, `?` opens help, `M` opens the message desk, `F` the file desk,
`C` account settings, and `#` the sysop operator desk. Try posting in
`GENERAL`, then reading the post. The `UPLOADS` file area starts empty: add
a file and scan its catalogue as described below before trying a download.
Use a terminal supporting the selected transfer protocol.

## 5. Customize

Back up the board directory and database before editing. The starter control
files and content are editable. On Windows, invoke `impctl.exe` and
`imp-tools.exe` from `%ProgramFiles%\Imperator` for the MSI, or from the
extracted archive directory.

Use the packaged `impcfg` for offline BBS, FTN and binkp setup; see the
[installed-system workflow](../README.md#configure-an-installed-system).

- **Menus:** edit `menus.ctl`; see the [menu command reference](v3-reference/menu-commands.md).
- **Screens and help:** edit the MECCA sources in `Misc` and `Hlp`. For
  example, rebuild the login logo with `imp-tools mecca <board>/Misc/Logo.mec`
  (use `imp-tools.exe` on Windows). The compiler writes TTY and ANSI output
  and, when the matching `.mer` exists, RIP output. Edit the matching RIP
  source and test with a RIP-capable client; `Check RIP` is enabled in the
  starter `max.ctl`. See [MECCA compilation](v3-reference/mecca-source.md)
  and [RIP setup](configuration.md#pre-login-artwork-and-rip).
- **Extended colour:** use `v4color` in MECCA sources or standard indexed/RGB
  SGR in ANSI art. See [authoring extended colours](terminal.md#authoring-extended-colours)
  and check output with both capable and fallback terminals.
- **Areas:** edit `msgarea.ctl` and `filearea.ctl`; see the
  [area reference](v3-reference/areas.md). The starter message areas are
  `GENERAL` and private `SYSOP`; the `UPLOADS` file area's upload and
  download directory is `File/Uploads`. Place a test file there and run
  `imp-tools impfb --system <board> --area UPLOADS` as the board-owning
  account to add it to the catalogue.

Validate changes with `impctl --system <board> config check`, then restart the
service and test the affected menus, displays, and areas. On Linux, run tools
that write board files as `imperator`; on Windows use an account with board
access. For more settings, see the [configuration reference](configuration.md).
