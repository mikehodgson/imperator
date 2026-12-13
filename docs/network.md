# Network transports

Maximus v4 accepts callers over Telnet, RLogin, and SSH instead of modems
and FOSSIL drivers. The `max-net` crate implements the transports. Each one
turns an accepted socket into a `Connection`, which gives the session:

- a plain duplex byte stream with all protocol framing removed;
- a `ConnectionInfo` describing what the transport learned while
  connecting: the transport, the peer address, the terminal type, the SSH
  `COLORTERM` value, and any remote user name;
- a `Control` handle for the window size and its changes, binary mode for
  file transfers, and idle tracking.

A small pump (two tasks) moves bytes between the network and the session
stream. When the session drops its stream, the socket is closed. When the
caller disconnects, the session reads end-of-file.

## Telnet (REQ-NET-01)

On connect the server sends:

| Request | Meaning |
| --- | --- |
| `WILL ECHO` | the server echoes input (the caller's terminal must not) |
| `WILL SGA`, `DO SGA` | character-at-a-time, no go-ahead |
| `WILL BINARY`, `DO BINARY` | 8-bit clean in both directions (CP437, UTF-8, transfers) |
| `DO NAWS` | ask for the window size (RFC 1073) |
| `DO TTYPE` | ask for the terminal type (RFC 1091) |

The server then waits up to one second (`TelnetOptions::negotiation_timeout`)
for the answers, the window size, and the terminal type. It starts the
session as soon as everything has arrived, or when the time is up.

- A raw TCP client that never sends a Telnet command is served anyway (the
  raw fallback). Anything it typed during the wait is passed to the session.
- Options the server does not support are refused (`WONT`/`DONT`).
  Acknowledgements of the server's own requests are not answered again, so
  negotiation cannot loop.
- The server keeps tracking NAWS updates for the whole call, so a session
  sees window resizes.
- `IAC IAC` in input is a literal 0xFF. Every 0xFF in output is doubled.
- Outside binary mode, the Telnet end-of-line forms `CR NUL` and `CR LF`
  reach the session as a single `CR`. In binary mode (set by the session
  around file transfers) input passes through untouched.
- Are-you-there (`IAC AYT`) is answered with `[Yes]`.
- Subnegotiations are capped at 256 bytes and terminal names at 40
  characters, so a hostile client cannot grow server memory.

## RLogin (REQ-NET-02)

The client opens with `\0client-user\0server-user\0terminal/speed\0` and
has 10 seconds to do so. Each field is limited to 256 bytes, and a
malformed or slow handshake closes the connection. The server replies with
`\0`, then sends the urgent (out-of-band) byte `0x80` to ask for
window-size messages. It waits up to 250 ms for the first one, so the
session normally starts with a known window size.

- The terminal type is the part before `/`, for example `ansi` from
  `ansi/38400`.
- The user names reach the session as `RemoteUser::RLogin`. They are only
  used to log the caller in automatically when `RLogin AutoLogin Yes` is set
  (default `No`). Otherwise the name only pre-fills the login prompt. RLogin
  carries no password, so enable auto-login only behind a trusted gateway.
- Window-size messages (`FF FF 's' 's'` followed by rows, columns, and
  pixel sizes as big-endian 16-bit numbers) are removed from the input and
  reported as window changes. In binary mode (file transfers) input passes
  through untouched, so transferred data is never mistaken for a window
  message.
