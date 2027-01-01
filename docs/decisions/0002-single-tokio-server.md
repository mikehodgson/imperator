# ADR-0002: A single tokio server process hosting all nodes

- Status: Accepted
- Date: 2026-12-11

## Context

Maximus ran one process per node and coordinated through IPC files. Modern deployments use network listeners and want shared state (who's on, chat, bans).

## Decision

One `impd` process runs Telnet, RLogin, and SSH listeners on tokio. Each connection is a session task with a node number allocated by the node manager. Admin tools (impcon, impctl) connect over a local admin socket (a Unix domain socket on Linux, a named pipe on Windows).

## Consequences

Shared state is in-memory (ChatHub, node table). A crash takes down all nodes, so session code must not panic and the supervisor restarts the process. Doors run as child processes.
