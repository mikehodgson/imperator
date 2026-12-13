; SPDX-License-Identifier: MIT
; Maximus v4 original starter configuration.
System Section
    Name {name}
    Sysop {sysop}
    Path System .
    Path Misc Misc
    Path Language Lang
    Path Temp Temp
    Path Database {database}
    Nodes {nodes}
End System Section

{listeners}
Include access.ctl
Include msgarea.ctl
Include filearea.ctl
Include menus.ctl

Language Section
    Language english
End Language Section
