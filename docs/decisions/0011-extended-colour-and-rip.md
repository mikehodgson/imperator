# ADR-0011: Extended colour model and first-class RIPscrip

- Status: Accepted
- Date: 2026-12-12

## Context

Maximus's output model is the 16-colour DOS attribute, plus RIPscrip 1.54 for graphical callers. Modern terminals (SyncTERM, NetRunner, xterm-compatible terminals, and Windows Terminal) support 256-colour and 24-bit SGR, iCE colour, and other extensions. RIP is still used by enthusiasts through clients such as SyncTERM.

## Decision

- **Colour.** `imp-term` models colour as one of three kinds: a classic 16-colour attribute, a 256-palette index, or 24-bit RGB. Each session has a colour depth, set by capability detection and changeable by the user. The encoder maps every colour to the nearest one the session can show, so content authored at any depth displays everywhere. Classic output stays byte-for-byte the same as Maximus.
- **Authoring.** ANSI files may contain extended SGR. MECCA sources, language strings, `colors.ctl`, and MEX get an Imperator colour syntax that Maximus content never contains, so Maximus files keep their meaning. The syntax is designed and documented in M4-E01-S06.
- **Extensions.** Capability probes run at connect time with a short timeout. Optional extensions (fonts, OSC title and hyperlinks, bracketed paste, and ANSI music) are sent only to terminals that report support for them.
- **RIP.** RIPscrip 1.54 is a must-have, supported to at least the Maximus level: detection, RIP files and language alternates, RIP-safe output, text windows, resets, and icon and scene delivery. Later RIPscrip versions pass through unchanged.

## Consequences

The attribute type grows beyond one byte, and the encoders need nearest-colour tables. Probing adds a bounded delay at connect time. The RIP output rules affect wrapping and paging everywhere, so they live in the terminal layer rather than in individual commands.
