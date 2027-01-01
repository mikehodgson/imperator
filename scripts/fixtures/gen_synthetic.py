#!/usr/bin/env python3
"""Generate synthetic Maximus data-file fixtures.

Writes tests/fixtures/v3/synthetic/ from the layouts documented in
docs/v3-reference/*.md. The output is deterministic: fixed timestamps,
a seeded PRNG, and sorted manifest entries. Rerunning rewrites identical
bytes.

Usage:
    python scripts/fixtures/gen_synthetic.py           # write the fixtures
    python scripts/fixtures/gen_synthetic.py --check   # exit 1 if stale

Dev-only tooling; standard library only (Python 3.11+). The output is
MIT licensed and contains no Maximus material.
"""

from __future__ import annotations

import argparse
import hashlib
import random
import shutil
import struct
import sys
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
OUT = REPO / "tests" / "fixtures" / "v3" / "synthetic"

# --------------------------------------------------------------------------
# Shared primitives (docs/v3-reference/stamp.md, user-file.md)
# --------------------------------------------------------------------------


def stamp(year: int, month: int, day: int, hh: int = 0, mm: int = 0, ss: int = 0) -> bytes:
    """Encode a Maximus date/time stamp: date word first, then time word."""
    date = ((year - 1980) << 9) | (month << 5) | day
    time = (hh << 11) | (mm << 5) | (ss // 2)
    return struct.pack("<HH", date, time)


ZERO_STAMP = b"\0\0\0\0"


def ascii_lower(data: bytes) -> bytes:
    """Lower-case ASCII A-Z only, as Maximus does in the C locale."""
    return bytes(b + 0x20 if 0x41 <= b <= 0x5A else b for b in data)


def max_hash(data: bytes) -> int:
    """The Maximus hash used by USER.IDX and the Squish .SQI To-hash."""
    acc = 0
    for b in data:
        if 0x41 <= b <= 0x5A:
            b += 0x20
        acc = ((acc << 4) + b) & 0xFFFFFFFF
        top = acc & 0xF0000000
        if top:
            acc |= top >> 24
            acc |= top
    return acc & 0x7FFFFFFF


def fstr(text: str | bytes, size: int) -> bytes:
    """A fixed-size, NUL-padded CP437 string field (always NUL-terminated)."""
    raw = text if isinstance(text, bytes) else text.encode("cp437")
    if len(raw) >= size:
        raise ValueError(f"{raw!r} does not fit in {size} bytes")
    return raw.ljust(size, b"\0")


def put(buf: bytearray, offset: int, data: bytes) -> None:
    buf[offset : offset + len(data)] = data


# --------------------------------------------------------------------------
# Users (docs/v3-reference/user-file.md)
# --------------------------------------------------------------------------

USER_LEN = 460


@dataclass
class User:
    name: str
    alias: str = ""
    city: str = "Ottawa, ON"
    phone: str = "613-555-0100"
    pwd: str = "secret"
    encrypt: bool = False
    lastread_ptr: int = 0
    priv: int = 30
    xkeys: int = 0
    deleted: bool = False
    video: int = 1
    times: int = 1
    msgs_posted: int = 0
    msgs_read: int = 0
    msg_area: str = "1"
    file_area: str = "1"
    first_call: bytes = field(default_factory=lambda: stamp(2001, 1, 5, 14, 3, 22))
    last_call: bytes = field(default_factory=lambda: stamp(2002, 3, 9, 21, 15, 40))


def user_record(u: User) -> bytes:
    r = bytearray(USER_LEN)
    put(r, 0, fstr(u.name, 36))
    put(r, 36, fstr(u.city, 36))
    put(r, 72, fstr(u.alias, 21))
    put(r, 93, fstr(u.phone, 15))
    put(r, 108, struct.pack("<H", u.lastread_ptr))
    put(r, 110, struct.pack("<H", 0))  # timeremaining
    bits = 0x01  # hotkeys
    if u.encrypt:
        put(r, 112, hashlib.md5(ascii_lower(u.pwd.encode("cp437"))).digest())
        bits |= 0x40
    else:
        put(r, 112, fstr(u.pwd, 16))
    put(r, 128, struct.pack("<H", u.times))
    r[130] = 2  # help level
    put(r, 131, struct.pack("<H", 0))  # group
    r[133] = u.video
    r[134] = 0  # nulls
    r[135] = bits
    put(r, 136, struct.pack("<H", 1970))  # dob_year
    put(r, 138, struct.pack("<H", 0x0002 | 0x0010 | 0x0040 | 0x0080))  # bits2
    put(r, 142, fstr("613-555-0199", 19))
    r[161] = USER_LEN // 20
    put(r, 162, struct.pack("<H", 12))  # time today
    put(r, 164, struct.pack("<H", 0x01 if u.deleted else 0))
    put(r, 166, struct.pack("<II", u.msgs_posted, u.msgs_read))
    r[174] = 80
    r[175] = 24
    put(r, 176, struct.pack("<HHH", 0, 0, 0))  # credit, debit, xp_priv
    put(r, 182, ZERO_STAMP)  # xp_date
    put(r, 186, struct.pack("<I", 0))  # xp_mins
    r[190] = 0  # xp_flag
    r[191] = 0  # sex unknown
    put(r, 192, u.last_call)
    put(r, 196, struct.pack("<I", u.xkeys))
    r[200] = 0  # lang
    put(r, 201, struct.pack("<b", -1))  # def_proto: none
    put(r, 202, struct.pack("<IIi", 1234, 5678, 0))  # up, down, downtoday
    put(r, 232, struct.pack("<H", 1))  # calls today
    r[234] = 0  # compress
    r[235] = 0  # df_save
    put(r, 240, u.first_call)
    put(r, 244, u.first_call)  # date_pwd_chg
    put(r, 248, struct.pack("<IIi", 3, 7, 0))  # nup, ndown, ndowntoday
    put(r, 260, struct.pack("<H", 0))
    put(r, 262, fstr(u.msg_area, 64))
    put(r, 326, fstr(u.file_area, 64))
    r[390] = 15
    r[391] = 6
    put(r, 392, struct.pack("<II", 0, 0))
    put(r, 400, u.last_call)  # date_newfile
    put(r, 404, struct.pack("<H", u.priv))
    assert len(r) == USER_LEN
    return bytes(r)


def user_index(users: list[User]) -> bytes:
    out = bytearray()
    for u in users:
        out += struct.pack(
            "<II",
            max_hash(u.name.encode("cp437")),
            max_hash(u.alias.encode("cp437")),
        )
    return bytes(out)


USERS = [
    User("Sysop Mike", alias="Sysop", pwd="Secret", encrypt=True, lastread_ptr=0,
         priv=100, xkeys=0xFFFFFFFF, times=412, msgs_posted=88, msgs_read=1024),
    User("Alice Example", alias="Ally", pwd="wonderland", lastread_ptr=1,
         priv=30, xkeys=0x00000101, times=17, msgs_posted=4, msgs_read=60),
    User("Deleted Person", alias="Gone", lastread_ptr=2, deleted=True, priv=10),
    User("J\u00fcrgen M\u00fcller", alias="\u00c7a\u00e7a", city="K\u00f6ln",
         pwd="Gr\u00fc\u00dfe", encrypt=True, lastread_ptr=3, priv=30, video=2),
    User("A" * 35, alias="B" * 20, city="C" * 35, phone="D" * 14, pwd="E" * 15,
         lastread_ptr=4, priv=65535, msg_area="M" * 63, file_area="F" * 63),
]


def gen_users(files: Files) -> None:
    bbs = b"".join(user_record(u) for u in USERS)
    files.add("users/USER.BBS", bbs,
              "5 users: sysop (MD5 pwd, all keys), normal (plaintext pwd), "
              "deleted (delflag 0x01), CP437 name/alias/city (MD5 pwd), "
              "maximum-length fields with priv 65535")
    files.add("users/USER.IDX", user_index(USERS),
              "index matching users/USER.BBS (name hash, alias hash)")
    # A crash left half a record on the end; the index still has 2 entries.
    files.add("users-truncated/USER.BBS", bbs[: 2 * USER_LEN + 200],
              "2 whole records plus a truncated 200-byte third record")
    files.add("users-truncated/USER.IDX", user_index(USERS[:2]),
              "index for the 2 whole records")


# --------------------------------------------------------------------------
# Squish (docs/v3-reference/squish.md)
# --------------------------------------------------------------------------

SQBASE_LEN = 256
SQHDR_LEN = 28
XMSG_LEN = 238
SQHDR_ID = 0xAFAE4453

MSGPRIVATE = 0x0001
MSGREAD = 0x0004
MSGSENT = 0x0008
MSGLOCAL = 0x0100
MSGSCANNED = 0x00010000
MSGUID = 0x00020000


@dataclass
class SqMsg:
    uid: int
    frm: str
    to: str
    subj: str
    text: bytes
    ctrl: bytes
    attr: int = MSGLOCAL | MSGUID
    written: bytes = field(default_factory=lambda: stamp(2002, 3, 9, 20, 0, 0))
    arrived: bytes = field(default_factory=lambda: stamp(2002, 3, 9, 20, 0, 2))
    replyto: int = 0
    replies: tuple[int, ...] = ()
    received: bool = False


def xmsg(m: SqMsg) -> bytes:
    r = bytearray(XMSG_LEN)
    put(r, 0, struct.pack("<I", m.attr))
    put(r, 4, fstr(m.frm, 36))
    put(r, 40, fstr(m.to, 36))
    put(r, 76, fstr(m.subj, 72))
    put(r, 148, struct.pack("<4H", 1, 249, 106, 0))  # orig
    put(r, 156, struct.pack("<4H", 1, 249, 0, 0))  # dest
    put(r, 164, m.written)
    put(r, 168, m.arrived)
    put(r, 172, struct.pack("<h", -300))  # utc_ofs: UTC-5
    put(r, 174, struct.pack("<I", m.replyto))
    replies = list(m.replies) + [0] * (9 - len(m.replies))
    put(r, 178, struct.pack("<9I", *replies))
    put(r, 214, struct.pack("<I", m.uid))
    put(r, 218, fstr("09 Mar 02  20:00:00", 20))
    assert len(r) == XMSG_LEN
    return bytes(r)


def kludges(uid: int, extra: bytes = b"") -> bytes:
    return (b"\x01MSGID: 1:249/106 %08x\x01PID: Max4-synth" % (0x5D000000 + uid)) + extra + b"\0"


def body(*lines: str) -> bytes:
    return b"".join(line.encode("cp437") + b"\r" for line in lines) + b"\0"


@dataclass
class Frame:
    msg: SqMsg | None  # None = free frame
    frame_length: int
    stale: bytes = b""  # leftover payload in a free frame
    ofs: int = 0
    prev: int = 0
    next: int = 0


def squish_messages() -> dict[int, SqMsg]:
    rng = random.Random(0x5A5A)
    words = ["squish", "frame", "echo", "maximus", "fidonet", "node", "\u2591\u2592\u2593", "caf\u00e9"]
    huge_lines = []
    size = 0
    while size < 70_000:
        line = " ".join(rng.choice(words) for _ in range(rng.randint(4, 12)))
        huge_lines.append(line)
        size += len(line.encode("cp437")) + 1
    return {
        1: SqMsg(1, "Sysop Mike", "All", "Welcome to the synthetic echo",
                 body("Hello, world.", "", "This base was written by gen_synthetic.py."),
                 kludges(1), replies=(3,)),
        3: SqMsg(3, "Alice Example", "Sysop Mike", "Re: Welcome to the synthetic echo",
                 body("Thanks! \u2554\u2550\u2550\u2557 box chars \u2551", " * Origin: nowhere (1:249/106)"),
                 kludges(3, b"\x01REPLY: 1:249/106 5d000001"), replyto=1,
                 attr=MSGLOCAL | MSGUID | MSGREAD | MSGSCANNED | MSGSENT, received=True),
        5: SqMsg(5, "J\u00fcrgen M\u00fcller", "All", "A very large message",
                 body(*huge_lines), kludges(5), attr=MSGLOCAL | MSGUID | MSGSCANNED),
        6: SqMsg(6, "Alice Example", "Alice Example", "Private note to self",
                 body("Kludges only above; private flag set."), kludges(6),
                 attr=MSGLOCAL | MSGUID | MSGPRIVATE),
        7: SqMsg(7, "Sysop Mike", "Alice Example", "Reused frame",
                 body("Short text in a frame that once held a longer message."),
                 kludges(7)),
    }


def payload(m: SqMsg) -> bytes:
    return xmsg(m) + m.ctrl + m.text


def build_squish(corrupt: bool = False) -> tuple[bytes, bytes, bytes]:
    msgs = squish_messages()
    stale2 = b"STALE " * 80
    stale4 = b"deleted message four " * 10
    stale8 = b"deleted message eight " * 4
    # Physical order. Frame 2 originally held uid 2 (deleted), then was
    # reused for uid 7; frames 4 and 7 held uids 4 and 8 and are now free.
    frames = [
        Frame(msgs[1], len(payload(msgs[1]))),
        Frame(msgs[7], XMSG_LEN + len(stale2) + 40),
        Frame(msgs[3], len(payload(msgs[3]))),
        Frame(None, XMSG_LEN + len(stale4), stale=b"\0" * XMSG_LEN + stale4),
        Frame(msgs[5], len(payload(msgs[5]))),
        Frame(msgs[6], len(payload(msgs[6]))),
        Frame(None, XMSG_LEN + len(stale8), stale=b"\0" * XMSG_LEN + stale8),
    ]
    ofs = SQBASE_LEN
    for f in frames:
        f.ofs = ofs
        ofs += SQHDR_LEN + f.frame_length
    end = ofs

    live = sorted((f for f in frames if f.msg), key=lambda f: f.msg.uid)
    free = [f for f in frames if not f.msg]
    for chain in (live, free):
        for i, f in enumerate(chain):
            f.prev = chain[i - 1].ofs if i else 0
            f.next = chain[i + 1].ofs if i + 1 < len(chain) else 0

    base = bytearray(SQBASE_LEN)
    put(base, 0, struct.pack("<HH", SQBASE_LEN, 0))
    put(base, 4, struct.pack("<IIIII", len(live), len(live), 0, 2, 9))
    put(base, 24, fstr("Msg\\Synth\\SYNTH", 80))
    put(base, 104, struct.pack("<iiiii", live[0].ofs, live[-1].ofs, free[0].ofs, free[-1].ofs, end))
    put(base, 124, struct.pack("<IHH", 500, 90, SQHDR_LEN))

    sqd = bytearray(base)
    for n, f in enumerate(frames):
        if f.msg:
            data = payload(f.msg)
            ftype, clen = 0, len(f.msg.ctrl)
            if f.msg.uid == 7:
                data = data + stale2[: f.frame_length - len(data)]  # slack keeps old bytes
            else:
                assert len(data) == f.frame_length
            msg_length = len(payload(f.msg))
        else:
            data, ftype, clen, msg_length = f.stale, 1, 0, 0
        data = data.ljust(f.frame_length, b"\0")
        fid = SQHDR_ID
        if corrupt and n == 2:
            fid = 0xDEADBEEF
        sqd += struct.pack("<IiiIIIHH", fid, f.next, f.prev, f.frame_length, msg_length, clen, ftype, 0)
        sqd += data
    assert len(sqd) == end

    sqi = bytearray()
    for f in live:
        h = max_hash(f.msg.to.encode("cp437"))
        if f.msg.received:
            h |= 0x80000000
        sqi += struct.pack("<iII", f.ofs, f.msg.uid, h)

    # Last-read slots follow USERS[].lastread_ptr: sysop, Alice, deleted, Jurgen.
    sql = struct.pack("<4I", 7, 3, 0, 5)
    return bytes(sqd), bytes(sqi), sql


def empty_squish() -> tuple[bytes, bytes]:
    base = bytearray(SQBASE_LEN)
    put(base, 0, struct.pack("<HH", SQBASE_LEN, 0))
    put(base, 4, struct.pack("<IIIII", 0, 0, 0, 0, 1))
    put(base, 24, fstr("Msg\\Empty\\EMPTY", 80))
    put(base, 104, struct.pack("<iiiii", 0, 0, 0, 0, SQBASE_LEN))
    put(base, 124, struct.pack("<IHH", 0, 0, SQHDR_LEN))
    return bytes(base), b""


def gen_squish(files: Files) -> None:
    sqd, sqi, sql = build_squish()
    files.add("squish/SYNTH.SQD", sqd,
              "5 live msgs (uids 1,3,5,6,7) + 2 free frames; uid 7 reuses an "
              "earlier frame (physically 2nd, logically last; frame_length > "
              "msg_length with stale slack); uid 5 is >64 KiB; uid 3 replies "
              "to uid 1; CP437 text")
    files.add("squish/SYNTH.SQI", sqi, "5 index entries; uid 3 has the received bit")
    files.add("squish/SYNTH.SQL", sql, "last-read UMSGIDs for user slots 0-3: 7, 3, 0, 5 (slot 4 is past EOF, so 0)")
    sqd, sqi = empty_squish()
    files.add("squish-empty/EMPTY.SQD", sqd, "freshly created base: header only")
    files.add("squish-empty/EMPTY.SQI", sqi, "empty index")
    sqd, sqi, _ = build_squish(corrupt=True)
    files.add("squish-corrupt/BADID.SQD", sqd,
              "same as squish/SYNTH.SQD but the 3rd physical frame (uid 3) "
              "has id 0xDEADBEEF")
    files.add("squish-corrupt/BADID.SQI", sqi, "same as squish/SYNTH.SQI")


# --------------------------------------------------------------------------
# *.MSG (docs/v3-reference/sdm.md)
# --------------------------------------------------------------------------

HWM_NAME = b"-=|\xffSquishMail\xff|=-"


def sdm_msg(frm: bytes | str, to: bytes | str, subj: str, date: str, *,
            dest_node: int = 0, orig_node: int = 106, orig_net: int = 249,
            dest_net: int = 249, written: bytes = ZERO_STAMP,
            arrived: bytes = ZERO_STAMP, reply: int = 0, attr: int = 0,
            up: int = 0, text: bytes = b"\0") -> bytes:
    h = bytearray(190)
    put(h, 0, fstr(frm, 36))
    put(h, 36, fstr(to, 36))
    put(h, 72, fstr(subj, 72))
    put(h, 144, fstr(date, 20))
    put(h, 164, struct.pack("<HhhHhh", 0, dest_node, orig_node, 0, orig_net, dest_net))
    put(h, 176, written)
    put(h, 180, arrived)
    put(h, 184, struct.pack("<HHH", reply, attr, up))
    return bytes(h) + text


def gen_sdm(files: Files) -> None:
    files.add("sdm/1.MSG", sdm_msg(
        HWM_NAME, HWM_NAME, "High wadda' mark", "09 Mar 02  20:00:00",
        written=stamp(2002, 3, 9, 20, 0, 0), arrived=stamp(2002, 3, 9, 20, 0, 0),
        reply=3, attr=MSGPRIVATE | MSGREAD | MSGLOCAL | MSGSENT,
        text=b"\0"), "high-water marker message; HWM = 3")
    files.add("sdm/2.MSG", sdm_msg(
        "Sysop Mike", "All", "First *.MSG message", "05 Jan 01  14:03:22",
        written=stamp(2001, 1, 5, 14, 3, 22), arrived=stamp(2001, 1, 5, 14, 3, 24),
        attr=MSGLOCAL, up=3,
        text=b"\x01MSGID: 1:249/106 5e000002\rHello from SDM.\r\n"
             + "CP437: \u00c9t\u00e9 \u2592\u2593\u2588\r".encode("cp437") + b"\0"),
        "plain echo message, CR and CRLF line ends, CP437 text; up=3")
    files.add("sdm/3.MSG", sdm_msg(
        "Alice Example", "Sysop Mike", "Re: First *.MSG message", "05 Jan 01  15:00:00",
        written=stamp(2001, 1, 5, 15, 0, 0), arrived=stamp(2001, 1, 5, 15, 0, 0),
        reply=2, attr=MSGLOCAL | MSGREAD,
        text=b"Reply body without a trailing NUL\r"),
        "reply to 2; body ends at EOF with no NUL")
    files.add("sdm/5.MSG", sdm_msg(
        "Sysop Mike", "Remote Sysop", "NetMail with kludges", "09 Mar 02  21:15:40",
        dest_node=1, dest_net=1, orig_net=249,
        written=stamp(2002, 3, 9, 21, 15, 40), arrived=stamp(2002, 3, 9, 21, 15, 41),
        attr=MSGPRIVATE | MSGLOCAL | 0x0080,
        text=b"\x01INTL 2:1/1 1:249/106\r\x01FMPT 3\r\x01TOPT 0\rRouted netmail.\r\0"),
        "private kill/sent netmail with INTL/FMPT/TOPT kludges; number gap after 3")
    files.add("sdm/LASTREAD.BBS", struct.pack("<4H", 3, 2, 0, 5),
              "last-read message numbers for user slots 0-3: 3, 2, 0, 5")


# --------------------------------------------------------------------------
# File areas (docs/v3-reference/file-areas.md)
# --------------------------------------------------------------------------

FF_FILE, FF_OFFLINE, FF_NOTIME, FF_DLCTR = 0x01, 0x02, 0x10, 0x40


@dataclass
class FileEntry:
    name: str
    desc: str
    size: int
    date: bytes
    flag: int = FF_FILE
    times_dl: int = 0
    uploader: str | None = None
    path: str | None = None
    acs: str | None = None


FILE_ENTRIES = [
    FileEntry("MAXIMUS.ZIP", "Maximus BBS archive", 1_234_567, stamp(2002, 3, 1, 12, 0, 0),
              flag=FF_FILE | FF_DLCTR, times_dl=12, uploader="Sysop Mike"),
    FileEntry("README.TXT", "Read me first. Explains the synthetic area.", 2048,
              stamp(2001, 1, 5, 14, 2, 0), flag=FF_FILE | FF_NOTIME),
    FileEntry("GONE.ZIP", "Listed but missing from disk", 0, ZERO_STAMP,
              flag=FF_FILE | FF_OFFLINE),
    FileEntry("ELSEWHER.ARC", "Lives in another directory \u2592", 4096,
              stamp(1999, 12, 31, 23, 59, 58), path="D:\\Archive\\", acs="priv>=100"),
]


def files_bbs() -> bytes:
    lines = [
        "-- Synthetic file area \u2550\u2550\u2550",
        "MAXIMUS.ZIP  [12] Maximus BBS archive",
        "README.TXT   /t Read me first.",
        "             | Explains the synthetic area.",
        "GONE.ZIP     Listed but missing from disk",
        "   An indented line without | is a comment, not a continuation",
        "D:\\Archive\\ELSEWHER.ARC Lives in another directory \u2592",
    ]
    return "".join(line + "\r\n" for line in lines).encode("cp437")


def gen_files(files: Files) -> None:
    dmp = bytearray(b"\0\0\0")
    dat = bytearray()
    idx = []

    def dmp_str(s: str) -> int:
        ofs = len(dmp)
        raw = s.encode("cp437") + b"\0"
        dmp.extend(struct.pack("<H", len(raw)) + raw)
        return ofs

    for n, e in enumerate(FILE_ENTRIES):
        desc = dmp_str(e.desc)
        uploader = dmp_str(e.uploader) if e.uploader else 0
        path = dmp_str(e.path) if e.path else 0
        acs = dmp_str(e.acs) if e.acs else 0
        r = bytearray(64)
        put(r, 0, fstr(e.name, 13))
        r[13] = 64
        put(r, 14, struct.pack("<HIHI", e.flag, acs, 0, e.times_dl))
        put(r, 26, e.date)
        put(r, 30, e.date)
        put(r, 34, struct.pack("<IIIII", e.size, uploader, desc, path, 0))
        dat += r
        idx.append(e.name.encode("ascii").ljust(12, b"\0") + struct.pack("<HH", 0, n))

    files.add("files/FILES.BBS", files_bbs(),
              "source listing: header comment, [nn] download counter, /t flag, "
              "| continuation line, indented comment, explicit path, CP437")
    files.add("files/FILES.DAT", bytes(dat),
              "4 FDAT records: DL counter + uploader, NOTIME, OFFLINE, "
              "explicit path + access string")
    files.add("files/FILES.IDX", b"".join(sorted(idx)), "4 FIDX records sorted by name")
    files.add("files/FILES.DMP", bytes(dmp), "string heap: 3 NUL bytes, then length-prefixed strings")


# --------------------------------------------------------------------------
# Callers and statistics (docs/v3-reference/callers-stats.md)
# --------------------------------------------------------------------------


def caller(name: str, city: str, login: bytes, logoff: bytes, task: int, flags: int,
           priv: int, calls: int, read: int, posted: int, added: int) -> bytes:
    r = bytearray(128)
    put(r, 0, fstr(name, 36))
    put(r, 36, fstr(city, 36))
    put(r, 72, login)
    put(r, 76, logoff)
    put(r, 80, struct.pack("<HHHHII", task, flags, priv, priv, 0x101, 0x101))
    put(r, 96, struct.pack("<HHHHHHHHh", 1, 2, 30, 400, calls, read, posted, 0, added))
    return bytes(r)


def gen_callers(files: Files) -> None:
    recs = [
        caller("Sysop Mike", "Ottawa, ON", stamp(2002, 3, 9, 20, 0, 0),
               stamp(2002, 3, 9, 20, 45, 10), 1, 0x8000, 100, 412, 30, 2, 0),
        caller("Alice Example", "Ottawa, ON", stamp(2002, 3, 9, 21, 0, 0),
               stamp(2002, 3, 9, 21, 5, 0), 2, 0x8000 | 0x0001, 30, 17, 5, 1, 10),
        caller("J\u00fcrgen M\u00fcller", "K\u00f6ln", stamp(2002, 3, 9, 22, 0, 0),
               stamp(2002, 3, 9, 22, 1, 0), 1, 0x0080, 30, 3, 0, 0, -5),
    ]
    files.add("callers/CALLERS.BBS", b"".join(recs),
              "3 calls: normal logon; logon + lost carrier; barricade failure "
              "without logon, CP437 name, negative time added")

    st = bytearray(67)
    st[0] = 1
    put(st, 1, struct.pack("<IIIiIIh", 4242, 1337, 99, 978_721_402, 5000, 700, 3))
    put(st, 27, stamp(2002, 3, 9))
    put(st, 31, fstr("Alice Example", 36))
    files.add("callers/bbstat01.bbs", bytes(st), "node 1 statistics (version 1)")
    files.add("callers/bbstat0a.bbs", bytes(st[:-6]),
              "node 10 statistics, truncated by 6 bytes (lower-case hex node name)")
    files.add("callers/lastus01.bbs", user_record(USERS[1]),
              "copy of user record 1 (Alice Example)")


# --------------------------------------------------------------------------
# Output and manifest
# --------------------------------------------------------------------------


class Files:
    def __init__(self) -> None:
        self.entries: dict[str, tuple[bytes, str]] = {}

    def add(self, rel: str, data: bytes, desc: str) -> None:
        assert rel not in self.entries, rel
        self.entries[rel] = (data, desc)

    def manifest(self) -> bytes:
        lines = [
            "# Synthetic Maximus fixtures",
            "",
            "Generated by `scripts/fixtures/gen_synthetic.py` from the layouts in",
            "`docs/v3-reference/`. Do not edit by hand: change the generator and",
            "rerun it. MIT licensed; contains no Maximus material.",
            "",
            "These files show that Imperator matches *our reading* of the Maximus headers. They",
            "are not authentic Maximus output (see `docs/v3-reference/fixture-generation.md`).",
            "",
            "| Path | Size | SHA-256 | Contents |",
            "|---|---|---|---|",
        ]
        for rel in sorted(self.entries):
            data, desc = self.entries[rel]
            digest = hashlib.sha256(data).hexdigest()
            lines.append(f"| `{rel}` | {len(data)} | `{digest}` | {desc} |")
        return ("\n".join(lines) + "\n").encode("utf-8")

    def write(self, root: Path) -> None:
        if root.exists():
            shutil.rmtree(root)
        for rel, (data, _) in self.entries.items():
            p = root / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(data)
        (root / "MANIFEST.md").write_bytes(self.manifest())


def generate() -> Files:
    files = Files()
    gen_users(files)
    gen_squish(files)
    gen_sdm(files)
    gen_files(files)
    gen_callers(files)
    return files


def tree(root: Path) -> dict[str, bytes]:
    return {p.relative_to(root).as_posix(): p.read_bytes() for p in root.rglob("*") if p.is_file()}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--check", action="store_true",
                    help="verify the committed fixtures are up to date")
    args = ap.parse_args()
    files = generate()
    if args.check:
        with tempfile.TemporaryDirectory() as tmp:
            fresh = Path(tmp) / "synthetic"
            files.write(fresh)
            want, have = tree(fresh), tree(OUT) if OUT.exists() else {}
            if want != have:
                stale = sorted(k for k in want.keys() | have.keys() if want.get(k) != have.get(k))
                print("synthetic fixtures are stale; rerun gen_synthetic.py:", file=sys.stderr)
                for k in stale:
                    print(f"  {k}", file=sys.stderr)
                return 1
        print(f"synthetic fixtures up to date ({len(files.entries)} files)")
        return 0
    files.write(OUT)
    print(f"wrote {len(files.entries)} files + MANIFEST.md to {OUT.relative_to(REPO)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
