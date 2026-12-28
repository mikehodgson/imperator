System Section
    Name My BBS
    SysOp SysOp
    Path System C:\Max\
    Path Misc Misc\
    Path Language Lang\
    Path Temp Temp\
    File Password User
    File Access Access
    Log File Max.Log
    Log Mode Terse
    Task 1

    % Listeners: Telnet defaults to 0.0.0.0:23; RLogin and SSH default off.
    % Listen Telnet 0.0.0.0:23
    % Listen RLogin off
    % Listen SSH [::]:22
    % SSH HostKey Misc\ssh_host_ed25519_key
    % SSH Guest new
    % SSH AutoLogin on
    % RLogin AutoLogin off
    % Proxy Allow 192.0.2.10

    % Optional binkp listener and peer (requires squish.cfg).
    % Binkp Listen 127.0.0.1:24554
    % Binkp Auto-Toss Off
    % Binkp Peer 2:244/1@fidonet mail.example.net:24554 replace-with-session-secret

    % v4 paths and node/session defaults.
    % Path Database Imperator.db
    % Path Remap C:\Max\ /opt/max
    % Nodes 32
    % Idle Timeout 15m
    % Charset Default CP437

    % Optional login-ban policy and local admin endpoint.
    % Ban Attempts 5
    % Ban Window 15m
    % Ban Duration 1h
    % Ban Deny 192.0.2.0/24
    % Ban Allow 192.0.2.10
    % Admin Socket imperator-admin.sock
End System Section

Matrix and EchoMail Section
    Address 1:-1/-1.0
End Matrix and EchoMail Section

Session Section
    Logon Timelimit 10
    First Menu Main
End Session Section
