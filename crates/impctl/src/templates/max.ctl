; SPDX-License-Identifier: MIT
; Imperator original starter configuration.
System Section
    Name {name}
    Sysop {sysop}
    Path System .
    Path Misc Misc
    Path Language Lang
    Path Temp Temp
    Path Database {database}
    Nodes {nodes}
    {listeners}
End System Section

Include access.ctl
Include msgarea.ctl
Include filearea.ctl
Include menus.ctl
Include protocol.ctl

Session Section
    Check RIP
    First Menu MAIN
    Logon Level Normal
    Comment Area SYSOP
    Uses Logo Misc\Logo
    Uses Welcome Misc\Welcome
    Uses Application Misc\Applic
    Uses NewUser1 Misc\NewUser1
    Uses NewUser2 Misc\NewUser2
    Uses ByeBye Misc\ByeBye
    Uses DayLimit Misc\DayLimit
    Uses TimeWarn Misc\TimeWarn
    Uses BadLogon Misc\Bad_Pwd
    Uses NotFound Misc\NotFound
    Uses ContentsHelp Hlp\Contents
    Uses BoredHelp Hlp\1stEdit
    Uses MaxedHelp Hlp\FSED
End Session Section

Reader Section
    Packet Name IMPERATR
End Reader Section

Include language.ctl
