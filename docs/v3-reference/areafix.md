# AreaFix link management

Maximus v3 delegated echo management to external tools. The v4 manager uses
the addresses and echo links from the [Squish configuration](squish-config.md),
including merged `AREAS.BBS` entries. Squish `Password` entries are packet
passwords, not permission to administer subscriptions.

The initial import runs once per database. Afterward, the database owns the
links and subscriptions, including deliberately empty subscriptions; editing
the legacy files does not put removed subscriptions back. The Squish files
still define the local AKAs, static echo areas, spool paths and routing.
Before initialization, unchanged sites continue to use their Squish links.

AreaFix access groups are FTN link policy, independent of BBS user access.
Ungrouped echo tags are visible to all authenticated links. A grouped tag
requires the matching group on the link. Robot handling is opt-in.

The [published Squish sample](https://www.synchro.net/files/main/sbbs_arc/SQUISH.CFG)
declares its echoes through a separate `AREAS.BBS`. The sample import test
uses the original configuration with synthetic site sidecars. Set
`MAXIMUS_TEST_SQUISH_CFG` to the downloaded sample and run
`cargo test -p maxctl --test areafix imports_published_squish_sample_with_site_sidecars -- --ignored`.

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
