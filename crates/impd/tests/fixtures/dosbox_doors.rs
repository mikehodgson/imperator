use super::{
    native_doors::{account, login},
    *,
};

fn fixture_tool(name: &str) -> std::path::PathBuf {
    let path = std::env::var_os(name).unwrap_or_else(|| panic!("set {name} to the tool path"));
    let path = std::path::PathBuf::from(path);
    path.canonicalize()
        .unwrap_or_else(|error| panic!("{name} ({}): {error}", path.display()))
}

fn install_emulator(root: &Path) -> String {
    let emulator = fixture_tool("MAXIMUS_TEST_DOSBOX");
    let target = root.join("Emulator Files");
    std::fs::create_dir(&target).unwrap();
    let name = format!("dosbox-x{}", std::env::consts::EXE_SUFFIX);
    std::fs::copy(&emulator, target.join(&name)).unwrap();
    #[cfg(windows)]
    for entry in emulator.parent().unwrap().read_dir().unwrap() {
        let entry = entry.unwrap();
        if entry
            .path()
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))
        {
            std::fs::copy(entry.path(), target.join(entry.file_name())).unwrap();
        }
    }
    format!("Emulator Files/{name}")
}

fn assemble(source: &str, output: &Path, defines: &[&str]) {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let source = workspace
        .join("tests")
        .join("fixtures")
        .join("dosbox")
        .join(source);
    let built = Command::new(fixture_tool("MAXIMUS_TEST_NASM"))
        .args(["-f", "bin"])
        .args(defines)
        .arg("-o")
        .arg(output)
        .arg(source)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
}

fn empty_invocation_workspace(root: &Path, node: &str) {
    let workspace = root.join("Temp").join(node);
    assert!(std::fs::read_dir(workspace).unwrap().next().is_none());
}

fn first_invocation(root: &Path, node: &str) -> Option<std::path::PathBuf> {
    let node = root.join("Temp").join(node);
    let entries = match node.read_dir() {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => panic!("{}: {error}", node.display()),
    };
    entries
        .into_iter()
        .next()
        .map(|entry| entry.unwrap().path())
}

fn serial_game(root: &Path, name: &str, port: u8, fossil: bool) {
    let game = root.join(name);
    std::fs::create_dir(&game).unwrap();
    let com = format!("-DCOM={port}");
    let mut defines = vec![com.as_str()];
    if fossil {
        defines.push("-DFOSSIL=1");
    }
    assemble("serial.asm", &game.join("SERIAL.COM"), &defines);
}

async fn serial_ready(stream: &mut (impl AsyncRead + AsyncWrite + Unpin), choice: u8) {
    stream.write_all(&[choice, b'\r']).await.unwrap();
    read_until(stream, "SERIAL-READY").await;
}

async fn serial_echo(stream: &mut (impl AsyncRead + AsyncWrite + Unpin), payload: &[u8]) {
    stream.write_all(payload).await.unwrap();
    let mut reply = vec![0; payload.len()];
    tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut reply))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reply, payload);
}

async fn wait_for_empty_workspaces(root: &Path, nodes: usize) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let entries = root.join("Temp").read_dir().unwrap().collect::<Vec<_>>();
            if entries.len() == nodes
                && entries
                    .into_iter()
                    .all(|entry| entry.unwrap().path().read_dir().unwrap().next().is_none())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("DOSBox invocation workspace was not cleaned"));
}

#[tokio::test]
#[ignore = "requires DOSBox-X SDL2 and NASM (see docs/v3-reference/dosbox-serial.md)"]
async fn dosbox_door_loads_guest_drop_file_and_preserves_saves() {
    let root = system();
    let emulator = install_emulator(root.path());
    let game = root.path().join("Door Data");
    std::fs::create_dir(&game).unwrap();
    assemble("drop.asm", &game.join("DROP.COM"), &[]);
    let invalid = format!("broken{}", std::env::consts::EXE_SUFFIX);
    std::fs::write(root.path().join(&invalid), "not an executable").unwrap();
    std::fs::write(
        root.path().join("max.ctl"),
        format!(
            r#"{MAX_CTL}
Door Profile good dosbox door.sys "{emulator}" "Door Data" 2 DROP.COM "%{{dropfile}}"
Door Profile missing dosbox door.sys absent.exe "Door Data" 2 DROP.COM "%{{dropfile}}"
Door Profile mount dosbox door.sys "{emulator}" "Door Data/DROP.COM" 2 DROP.COM "%{{dropfile}}"
Door Profile process dosbox door.sys "{invalid}" "Door Data" 2 DROP.COM "%{{dropfile}}"
Menu Main
 Xtern_Run @good "" "D Door"
 Xtern_Run @missing "" "M Missing"
 Xtern_Run @mount "" "I Invalid mount"
 Xtern_Run @process "" "P Invalid process"
End Menu
"#,
        ),
    )
    .unwrap();
    account(root.path(), "Ada Lovelace").await;
    let daemon = Daemon::start(root.path()).await.unwrap();
    let socket = TcpStream::connect(daemon.address(Transport::Telnet).unwrap())
        .await
        .unwrap();
    let mut stream = telnet_data(socket);
    login(&mut stream, "Ada Lovelace").await;
    read_until(&mut stream, "Select an option: ").await;
    for input in [b"m\r", b"i\r", b"p\r"] {
        stream.write_all(input).await.unwrap();
        let text = read_until(&mut stream, "Select an option: ").await;
        assert!(
            text.contains("The external program could not complete."),
            "{text}"
        );
        empty_invocation_workspace(root.path(), "node-1");
    }
    for expected in [b"+".as_slice(), b"++".as_slice()] {
        stream.write_all(b"d\r").await.unwrap();
        let text = read_until(&mut stream, "Select an option: ").await;
        assert!(
            !text.contains("The external program could not complete."),
            "{text}"
        );
        let seen = std::fs::read_to_string(game.join("SEEN.SYS")).unwrap();
        assert_eq!(
            seen.lines().take(4).collect::<Vec<_>>(),
            ["COM2:", "38400", "8", "1"]
        );
        assert_eq!(std::fs::read(game.join("SAVED.DAT")).unwrap(), expected);
        empty_invocation_workspace(root.path(), "node-1");
    }
    drop(stream);
    daemon.shutdown("Done", Duration::from_secs(2)).await;
}

fn serial_system(settings: &str) -> tempfile::TempDir {
    let root = system();
    let emulator = install_emulator(root.path());
    serial_game(root.path(), "Uart", 1, false);
    serial_game(root.path(), "Fossil", 2, true);
    std::fs::copy(
        fixture_tool("MAXIMUS_TEST_FOSSIL"),
        root.path().join("wwivfoss.exe"),
    )
    .unwrap();
    std::fs::write(
        root.path().join("max.ctl"),
        format!(
            r#"{MAX_CTL}
{settings}
Door Profile uart dosbox door.sys "{emulator}" Uart 1 SERIAL.COM
Door Profile fossil dosbox door.sys "{emulator}" Fossil 2 SERIAL.COM
Door Fossil fossil wwivfoss.exe
Menu Main
 Xtern_Run @uart "" "U UART"
 Xtern_Run @fossil "" "F FOSSIL"
End Menu
"#,
        ),
    )
    .unwrap();
    root
}

#[tokio::test]
#[ignore = "requires DOSBox-X SDL2, NASM, and WWIVFOSS"]
async fn dosbox_door_isolates_uart_and_fossil_and_signals_carrier_loss() {
    let root = serial_system("");
    account(root.path(), "Ada Lovelace").await;
    account(root.path(), "Alan Turing").await;
    let daemon = Daemon::start(root.path()).await.unwrap();
    let address = daemon.address(Transport::Telnet).unwrap();
    let mut first = telnet_data(TcpStream::connect(address).await.unwrap());
    login(&mut first, "Ada Lovelace").await;
    read_until(&mut first, "Select an option: ").await;
    let mut second = telnet_data(TcpStream::connect(address).await.unwrap());
    login(&mut second, "Alan Turing").await;
    read_until(&mut second, "Select an option: ").await;
    tokio::join!(
        serial_ready(&mut first, b'u'),
        serial_ready(&mut second, b'f')
    );
    for (node, port) in [("node-1", "COM1:"), ("node-2", "COM2:")] {
        let workspace = first_invocation(root.path(), node).unwrap();
        let drop = std::fs::read_to_string(workspace.join("DOOR.SYS")).unwrap();
        assert_eq!(drop.lines().next(), Some(port));
    }
    tokio::join!(
        serial_echo(&mut first, b"A\0\x82\xff\r\n"),
        serial_echo(&mut second, b"B\0\xff\x9e\r\n"),
    );
    tokio::join!(
        serial_echo(&mut first, b"~"),
        serial_echo(&mut second, b"~")
    );
    drop((first, second));
    wait_for_empty_workspaces(root.path(), 2).await;
    for mode in ["Uart", "Fossil"] {
        assert!(
            root.path().join(mode).join("CARRIER.OK").is_file(),
            "{mode} missed DCD loss"
        );
    }
    daemon.shutdown("Done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn dosbox_door_reaps_an_emulator_that_never_connects() {
    let root = system();
    let program = native_doors::driver(root.path(), "imp-door-testdriver");
    let game = root.path().join("Game");
    std::fs::create_dir(&game).unwrap();
    std::fs::write(game.join("DOOR.COM"), []).unwrap();
    std::fs::write(
        root.path().join("max.ctl"),
        format!(
            r#"{MAX_CTL}
Door Profile stalled dosbox door.sys {program} Game 1 DOOR.COM
Menu Main
 Xtern_Run @stalled "" "D Door"
End Menu
"#,
        ),
    )
    .unwrap();
    account(root.path(), "Ada Lovelace").await;
    let daemon = Daemon::start(root.path()).await.unwrap();
    let address = daemon.address(Transport::Telnet).unwrap();
    let mut stream = telnet_data(TcpStream::connect(address).await.unwrap());
    login(&mut stream, "Ada Lovelace").await;
    read_until(&mut stream, "Select an option: ").await;
    stream.write_all(b"d\r").await.unwrap();
    let (process_port, serial_port) = tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            if let Some(dir) = first_invocation(root.path(), "node-1") {
                match std::fs::read_to_string(dir.join("STALLED.PORT")) {
                    Ok(process_port) if !process_port.is_empty() => {
                        let config = std::fs::read_to_string(dir.join("MAXDOOR.CONF")).unwrap();
                        let serial = config
                            .split_once("server:127.0.0.1 port:")
                            .unwrap()
                            .1
                            .split_whitespace()
                            .next()
                            .unwrap();
                        break (
                            process_port.parse::<u16>().unwrap(),
                            serial.parse::<u16>().unwrap(),
                        );
                    }
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => panic!("{error}"),
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let process_address = (std::net::Ipv4Addr::LOCALHOST, process_port);
    assert!(TcpStream::connect(process_address).await.is_ok());
    let text = tokio::time::timeout(
        Duration::from_secs(8),
        read_until(&mut stream, "Select an option: "),
    )
    .await
    .unwrap();
    assert!(
        text.contains("The external program could not complete."),
        "{text}"
    );
    assert!(
        TcpStream::connect(process_address).await.is_err(),
        "emulator still running"
    );
    assert!(
        TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, serial_port))
            .await
            .is_err()
    );
    empty_invocation_workspace(root.path(), "node-1");
    daemon.shutdown("Done", Duration::from_secs(2)).await;
}

async fn serial_return(stream: &mut (impl AsyncRead + AsyncWrite + Unpin)) {
    stream.write_all(b"!").await.unwrap();
    let menu = read_until(stream, "Select an option: ").await;
    assert!(
        !menu.contains("The external program could not complete."),
        "{menu}"
    );
}

async fn serial_round_trip(stream: &mut (impl AsyncRead + AsyncWrite + Unpin)) {
    read_until(stream, "Select an option: ").await;
    for &choice in b"uf" {
        serial_ready(stream, choice).await;
        serial_echo(stream, b"\x00\x82\xff\xff\r\n").await;
        serial_return(stream).await;
    }
}

#[tokio::test]
#[ignore = "requires DOSBox-X SDL2, NASM, and WWIVFOSS"]
async fn dosbox_door_returns_to_menu_on_telnet_rlogin_and_ssh() {
    let root = serial_system("");
    for name in ["Ada Lovelace", "Alan Turing", "Grace Hopper"] {
        account(root.path(), name).await;
    }
    let daemon = Daemon::start(root.path()).await.unwrap();
    let address = |transport| daemon.address(transport).unwrap();
    {
        let mut telnet = telnet_data(
            TcpStream::connect(address(Transport::Telnet))
                .await
                .unwrap(),
        );
        login(&mut telnet, "Ada Lovelace").await;
        serial_round_trip(&mut telnet).await;
    }
    {
        let mut rlogin = TcpStream::connect(address(Transport::RLogin))
            .await
            .unwrap();
        rlogin
            .write_all(b"\0client\0Alan Turing\0ansi/38400\0")
            .await
            .unwrap();
        read_until(&mut rlogin, "Name: Alan Turing").await;
        rlogin.write_all(b"\r").await.unwrap();
        read_until(&mut rlogin, "Password: ").await;
        rlogin.write_all(b"analytical-engine\r").await.unwrap();
        serial_round_trip(&mut rlogin).await;
    }
    {
        let mut client = ssh_connect(address(Transport::Ssh)).await;
        assert!(
            client
                .authenticate_password("Grace Hopper", "analytical-engine")
                .await
                .unwrap()
                .success()
        );
        let mut ssh = ssh_shell(&client).await.into_stream();
        serial_round_trip(&mut ssh).await;
    }
    for node in root.path().join("Temp").read_dir().unwrap() {
        assert!(node.unwrap().path().read_dir().unwrap().next().is_none());
    }
    daemon.shutdown("Done", Duration::from_secs(2)).await;
}

#[tokio::test]
#[ignore = "requires DOSBox-X SDL2, NASM, and WWIVFOSS and waits for a one-minute call deadline"]
async fn dosbox_door_reaps_at_the_call_deadline_then_relaunches() {
    let root = serial_system("Access Caller\n Level 0\n Time 1\n Cume 2\nEnd Access\n");
    account(root.path(), "Ada Lovelace").await;
    account(root.path(), "Alan Turing").await;
    let daemon = Daemon::start(root.path()).await.unwrap();
    let address = daemon.address(Transport::Telnet).unwrap();
    let mut first = telnet_data(TcpStream::connect(address).await.unwrap());
    login(&mut first, "Ada Lovelace").await;
    read_until(&mut first, "Select an option: ").await;
    serial_ready(&mut first, b'u').await;
    let save = root.path().join("Uart").join("SAVE.DAT");
    std::fs::write(&save, b"saved before the timeout").unwrap();
    let mut tail = Vec::new();
    tokio::time::timeout(Duration::from_secs(65), first.read_to_end(&mut tail))
        .await
        .unwrap()
        .unwrap();
    let tail = String::from_utf8_lossy(&tail);
    assert!(
        tail.contains("Your call time limit has been reached."),
        "{tail}"
    );
    wait_for_empty_workspaces(root.path(), 1).await;
    assert!(!root.path().join("Uart").join("CARRIER.OK").exists());
    drop(first);

    let mut next = telnet_data(TcpStream::connect(address).await.unwrap());
    login(&mut next, "Alan Turing").await;
    serial_round_trip(&mut next).await;
    assert_eq!(std::fs::read(save).unwrap(), b"saved before the timeout");
    daemon.shutdown("Done", Duration::from_secs(2)).await;
}
