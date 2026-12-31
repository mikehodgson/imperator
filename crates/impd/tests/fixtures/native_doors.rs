use super::*;
use tokio::io::AsyncWrite;

pub(super) fn driver(root: &Path, name: &str) -> String {
    let executable = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let path = Path::new(env!("CARGO_BIN_EXE_impd")).with_file_name(&executable);
    std::fs::copy(&path, root.join(&executable)).unwrap_or_else(|error| {
        panic!(
            "build workspace test drivers first ({}): {error}",
            path.display()
        )
    });
    executable
}

pub(super) async fn account(root: &Path, name: &str) {
    std::fs::create_dir_all(root.join("data")).unwrap();
    let db = imp_store::Database::open(root.join("data").join("max.db")).unwrap();
    let user = User::new(
        name,
        PasswordHash::hash("analytical-engine").unwrap(),
        "2026-01-01T00:00:00".parse().unwrap(),
    );
    db.write_async(move |db| users::insert(db, &user))
        .await
        .unwrap();
}

pub(super) async fn login<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S, name: &str) {
    read_until(stream, "Name: ").await;
    stream
        .write_all(format!("{name}\r").as_bytes())
        .await
        .unwrap();
    read_until(stream, "Password: ").await;
    stream.write_all(b"analytical-engine\r").await.unwrap();
}

async fn socket_door<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S, option: &str) {
    let (mut input, mut output) = tokio::io::split(stream);
    transfer_menu(
        &mut input,
        &mut output,
        &[("Select an option: ", option), ("door ready", "")],
    )
    .await;
    let mut reply = [0; 5];
    output.write_all(b"P\0\xff").await.unwrap();
    tokio::time::timeout(Duration::from_secs(8), input.read_exact(&mut reply))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&reply, b"\r\nR\0\xff");
    read_until(&mut input, "Select an option: ").await;
}

#[tokio::test]
async fn native_socket_doors_round_trip_over_each_network_transport() {
    let root = system();
    let program = driver(root.path(), "imp-door-testdriver");
    for name in ["Ada Lovelace", "Alan Turing", "Grace Hopper"] {
        account(root.path(), name).await;
    }
    let config = format!(
        "{MAX_CTL}\n\
         Door Profile framed telnet doordrop.ini {program} socket %{{dropfile}} --ready\n\
         Door Profile raw socket bbsdev.drp {program} socket %{{dropfile}} --ready\n\
         Door Profile door32 telnet door32.sys {program} socket %{{dropfile}} --ready\n\
         Menu Main\n\
         Xtern_Run @framed \"\" \"F Framed\"\n\
         Xtern_Run @raw \"\" \"R Raw\"\n\
         Xtern_Run @door32 \"\" \"D Door32\"\n\
         End Menu\n",
    );
    std::fs::write(root.path().join("max.ctl"), config).unwrap();
    let (_daemon, addresses) = spawn(root.path());
    let telnet = async {
        let socket = TcpStream::connect(addresses["Telnet"]).await.unwrap();
        let mut stream = telnet_data(socket);
        login(&mut stream, "Ada Lovelace").await;
        socket_door(&mut stream, "f\r").await;
    };
    let rlogin = async {
        let mut stream = TcpStream::connect(addresses["RLogin"]).await.unwrap();
        stream
            .write_all(b"\0client\0Alan Turing\0ansi/38400\0")
            .await
            .unwrap();
        read_until(&mut stream, "Name: Alan Turing").await;
        stream.write_all(b"\r").await.unwrap();
        read_until(&mut stream, "Password: ").await;
        stream.write_all(b"analytical-engine\r").await.unwrap();
        socket_door(&mut stream, "r\r").await;
    };
    let ssh = async {
        let mut client = ssh_connect(addresses["SSH"]).await;
        assert!(
            client
                .authenticate_password("Grace Hopper", "analytical-engine")
                .await
                .unwrap()
                .success()
        );
        let mut stream = ssh_shell(&client).await.into_stream();
        socket_door(&mut stream, "d\r").await;
    };
    tokio::join!(telnet, rlogin, ssh);
    let temp = root.path().join("Temp");
    for entry in std::fs::read_dir(temp).unwrap() {
        assert_eq!(std::fs::read_dir(entry.unwrap().path()).unwrap().count(), 0);
    }
}

#[tokio::test]
async fn native_hooks_and_actions_preserve_arguments_and_chain_ends_only_the_call() {
    let root = system();
    let program = driver(root.path(), "imp-door-testdriver");
    account(root.path(), "Ada Lovelace").await;
    let config = MAX_CTL.replace("End System Section", &format!(
        "Task 10\nEvent Action 19 named shared command {program} menu-line \"%n\" %% %K\nEnd System Section"
    ));
    std::fs::write(root.path().join("max.ctl"), format!(
        "{config}\n\
         Door Profile before stdio none {program} menu-line leaving\n\
         Door Profile after stdio none {program} menu-line returning\n\
         Door Profile chain stdio none {program} menu-line chain\n\
         Session Section\nUses Leaving Door @before\nUses Returning Door @after\nEnd Session Section\n\
         Menu Main\nXtern_Erlvl 19 \"\" \"A Action\"\nXtern_Chain @chain \"\" \"C Chain\"\n\
         Xtern_Dos {program}_menu-line_direct \"\" \"D Direct\"\nEnd Menu\n",
    )).unwrap();
    let (_daemon, addresses) = spawn(root.path());
    let mut stream = telnet_data(TcpStream::connect(addresses["Telnet"]).await.unwrap());
    login(&mut stream, "Ada Lovelace").await;
    read_until(&mut stream, "Select an option: ").await;
    stream.write_all(b"a\r").await.unwrap();
    let output = read_until(&mut stream, "Select an option: ").await;
    let leaving = output.find(r#"door argv: ["leaving"]"#).unwrap();
    let action = output
        .find(r#"door argv: ["Ada Lovelace", "%", "0a"]"#)
        .unwrap();
    let returning = output.find(r#"door argv: ["returning"]"#).unwrap();
    assert!(leaving < action && action < returning, "{output:?}");
    stream.write_all(b"d\r").await.unwrap();
    let output = read_until(&mut stream, "Select an option: ").await;
    assert!(output.contains(r#"door argv: ["direct"]"#), "{output:?}");
    stream.write_all(b"c\r").await.unwrap();
    let output = read_until(&mut stream, "Goodbye!").await;
    assert!(output.contains(r#"door argv: ["chain"]"#), "{output:?}");
    assert!(
        !output.contains(r#"door argv: ["returning"]"#),
        "{output:?}"
    );
    telnet_logo(addresses["Telnet"]).await;
}
