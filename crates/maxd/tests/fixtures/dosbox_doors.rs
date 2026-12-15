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
