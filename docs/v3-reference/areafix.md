# AreaFix link management

**Status: VERIFIED.** This is Imperator behaviour with no Maximus equivalent, checked by [`areafix.rs`](../../crates/impctl/tests/areafix.rs).

Maximus delegated echo management to external tools. The Imperator manager uses
the addresses and echo links from the [Squish configuration](squish-config.md),
including merged `AREAS.BBS` entries. Squish `Password` entries are packet
passwords, not permission to administer subscriptions.

The initial import runs once per database. Afterward, the database owns the
links and subscriptions, including deliberately empty subscriptions; editing
the legacy files does not put removed subscriptions back. The Squish files
still define the local AKAs, static echo areas, spool paths and routing.
Before initialization, unchanged sites continue to use their Squish links.

Use `impcfg` > Mail Networks to edit the AreaFix policy, FTN link packet and
robot passwords, access groups, delivery flavours, auto-create permission,
and SQLite-backed echo subscriptions. Subscription edits never write the
generated area include; that file is a materialized view maintained by the
mail jobs. The editor can read and save these settings while the database is
in use; it rejects a save if links or subscriptions have changed since the
editor loaded them.

In **FTN echo subscriptions**, each configured AreaFix uplink has its own
discovery list. Opening the screen queues `%LIST` only when that uplink has no
successful cached list; F5 requests a refresh. The editor remains responsive
while ordinary mail jobs deliver the request and process its reply. Lists and
request outcomes live in SQLite across editor sessions. The screen shows list
age and request state, keeps the previous list when refresh fails, and includes
existing subscriptions even when the uplink no longer advertises them.

Area rows are keyed by both tag and uplink, so identical tags from different
nodes remain separate. Enter or Space stages a checkbox change. Saving the
SQLite source queues only changed `+TAG` and `-TAG` commands to the selected
uplinks; discarding the staged changes queues none. Queued changes are shown as
pending until a verified AreaFix reply confirms or rejects them. Failed
delivery attempts remain pending for mail-job retry, and unanswered requests
are marked timed out after ten minutes. A malformed list reply marks the
refresh failed without replacing the last successful cache. F5 refreshes
cached lists without changing staged subscriptions.

AreaFix credentials are never included in request message records, status text,
or logs. The outbound FTN encoder obtains the configured credential only when
it writes the packet subject, as for other uplink AreaFix requests.

AreaFix access groups are FTN link policy, independent of BBS user access.
Ungrouped echo tags are visible to all authenticated links. A grouped tag
requires the matching group on the link. Robot handling is opt-in.

The [published Squish sample](https://www.synchro.net/files/main/sbbs_arc/SQUISH.CFG)
declares its echoes through a separate `AREAS.BBS`. The sample import test
uses the original configuration with synthetic site sidecars. Set
`IMP_TEST_SQUISH_CFG` to the downloaded sample and run
`cargo test -p impctl --test areafix imports_published_squish_sample_with_site_sidecars -- --ignored`.

Send private netmail addressed to a local AKA and configured robot name.
The first word of the subject is the case-sensitive robot password.
One command per line: `+TAG` or `TAG` subscribes, `-TAG` unsubscribes,
and `*`/`?` select multiple tags. `%LIST` lists permitted areas,
`%QUERY` lists permitted subscriptions, `%UNLINKED` lists permitted
unsubscribed areas, and `%HELP` displays help. When enabled, `%PWD`
and `%PKTPWD` change the corresponding password; include the new
password on the same line. A request is limited to 64 commands and
8 KiB; reports are capped at 12,000 bytes.

The logical netmail source is authenticated separately from the packet.
A bad-password report is sent only to a matching source with verified
packet credentials; this prevents a forged logical address from
causing unsolicited replies. Robot actions and replies commit with the
packet receipt. Exact packet replays do not repeat actions, even after
the packet password has changed. After initialization the link database
also owns packet credentials and `Secure` echo sender authorization.

With auto-create enabled, a literal subscription to an unknown area is
forwarded to the first eligible configured uplink. The requester is
subscribed when that uplink sends the first echomail, not when it sends a
netmail reply. Further requests for the pending area share the same
uplink request; `-TAG` cancels a pending subscription locally. The hub
does not automatically send an upstream unlink when its last downlink
leaves. The uplink password is injected into the outbound subject when
the packet is encoded, not kept in the readable netmail record.

Only a link with a verified nonempty packet password and explicit
auto-create permission can introduce an unknown tag. Generated tags use
1 to 64 ASCII letters, digits, dots, underscores or hyphens, beginning
with a letter or digit. The generated BBS area name is `af_` followed by
the hexadecimal bytes of the uppercase tag. The generated file is an
ordinary Maximus-style `MsgArea` include. It is rewritten atomically from the
authoritative database, and a file without the ownership marker is never
replaced.
