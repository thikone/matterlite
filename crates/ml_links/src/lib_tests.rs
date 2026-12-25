// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::mpsc;

use super::*;

#[test]
fn links_are_recognised_in_any_case() {
    assert!(is_link("mmauth://callback?MMAUTHTOKEN=x"));
    assert!(is_link("MMAuth://callback"));
    assert!(is_link("mmauthbeta://callback"));
    assert!(!is_link("mmauth"));
    assert!(!is_link("https://example.com"));
    assert!(!is_link("mmauthx://callback"));
    let args = ["--flag", "mmauth://callback?a=1"].map(OsString::from);
    assert_eq!(link_in_args(args).as_deref(), Some("mmauth://callback?a=1"));
    assert_eq!(link_in_args([OsString::from("plain")]), None);
}

#[test]
fn descriptions_leave_out_the_token() {
    assert_eq!(
        describe("mmauth://callback?MMAUTHTOKEN=secret&srv=x"),
        "mmauth://callback"
    );
    assert_eq!(describe("mmauth://callback"), "mmauth://callback");
}

#[test]
fn a_links_debug_hides_the_token() {
    let link = Link::new("mmauth://callback?MMAUTHTOKEN=secret".to_owned());
    assert_eq!(format!("{link:?}"), "Link(mmauth://callback…)");
    assert!(link.expose().contains("secret"));
}

#[test]
fn a_link_reaches_the_running_instance() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state").join("links");
    let (sender, receiver) = mpsc::channel();
    Listener::bind(&file)
        .unwrap()
        .run(move |message| sender.send(message).unwrap())
        .unwrap();

    assert!(forward(
        &file,
        "mmauth://callback?MMAUTHTOKEN=t&srv=https%3A%2F%2Fchat"
    ));
    assert_eq!(
        receiver.recv_timeout(Duration::from_secs(5)).unwrap(),
        Message::Link("mmauth://callback?MMAUTHTOKEN=t&srv=https%3A%2F%2Fchat".to_owned())
    );
    assert!(!forward(&file, "https://not-a-link"), "only our links");
    assert!(show(&file));
    assert_eq!(
        receiver.recv_timeout(Duration::from_secs(5)).unwrap(),
        Message::Show
    );
}

#[test]
fn one_process_holds_the_instance_lock() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state").join("instance.lock");
    let first = lock_instance(&file).unwrap();
    assert!(first.is_some());
    assert!(lock_instance(&file).unwrap().is_none(), "held by the first");
    drop(first);
    assert!(lock_instance(&file).unwrap().is_some(), "free again");
}

#[test]
fn a_wrong_secret_or_no_instance_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("links");
    let (sender, receiver) = mpsc::channel::<Message>();
    Listener::bind(&file)
        .unwrap()
        .run(move |message| sender.send(message).unwrap())
        .unwrap();
    let published = std::fs::read_to_string(&file).unwrap();
    let parts: Vec<&str> = published.split_whitespace().collect();
    let forged = dir.path().join("forged");
    // Knowing the port and the instance's secret isn't enough without the client's.
    let forged_text = format!("{} {} {}\n", parts[0], parts[1], "0".repeat(32));
    std::fs::write(&forged, forged_text).unwrap();
    assert!(!forward(&forged, "mmauth://callback"));
    assert!(!show(&forged));
    assert!(receiver.recv_timeout(Duration::from_millis(300)).is_err());

    assert!(!forward(&dir.path().join("missing"), "mmauth://callback"));
}

#[test]
fn a_link_isnt_given_to_whoever_took_the_port() {
    // The instance stopped; something else listens on its port now.
    let dir = tempfile::tempdir().unwrap();
    let squatter = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = squatter.local_addr().unwrap().port();
    let file = dir.path().join("links");
    let published = format!("{port} {} {}\n", "1".repeat(32), "2".repeat(32));
    std::fs::write(&file, published).unwrap();
    let thief = std::thread::spawn(move || {
        let (mut stream, _) = squatter.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream.write_all(b"a guess\n").unwrap();
        let mut got = String::new();
        let _ = stream.read_to_string(&mut got);
        got
    });
    assert!(!forward(&file, "mmauth://callback?MMAUTHTOKEN=secret"));
    assert!(
        !thief.join().unwrap().contains("MMAUTHTOKEN"),
        "nothing was sent"
    );
}

#[test]
fn an_app_bundles_program_is_told_from_a_bare_one() {
    let bundled = |path: &str| in_app_bundle(Path::new(path));
    assert!(bundled(
        "/Applications/MatterLite.app/Contents/MacOS/matterlite"
    ));
    assert!(!bundled("/Users/a/matterlite-v0.1.0/matterlite"));
    assert!(!bundled("/Users/a/MatterLite.app/matterlite"));
    assert!(!bundled("/Users/a/Contents/MacOS/matterlite"));
    assert!(!bundled("matterlite"));
}

#[cfg(target_os = "linux")]
#[test]
fn the_desktop_entry_quotes_the_path() {
    assert_eq!(
        linux::quote_exec("/opt/Matter Lite/matterlite"),
        "\"/opt/Matter Lite/matterlite\""
    );
    assert_eq!(linux::quote_exec("/a$b"), "\"/a\\\\$b\"");
    let entry = linux::desktop_entry(Path::new("/opt/ml/matterlite"));
    assert!(entry.contains("Exec=\"/opt/ml/matterlite\" %u\n"));
    assert!(entry.contains("MimeType=x-scheme-handler/mmauth;x-scheme-handler/mmauthbeta;\n"));
}
