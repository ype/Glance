//! The mail integration against a small fake IMAP server.

use std::sync::{Arc, Mutex};

use glance::core::{app::App, config::Config, time};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// Answers one session and records the commands it got.
async fn fake_imap(log: Arc<Mutex<Vec<String>>>, accept_login: bool) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (sock, _) = listener.accept().await.unwrap();
        let (r, mut w) = sock.into_split();
        let mut r = BufReader::new(r);
        w.write_all(b"* OK fake IMAP ready\r\n").await.unwrap();
        let mut line = String::new();
        while r.read_line(&mut line).await.unwrap() > 0 {
            let l = line.trim_end().to_string();
            line.clear();
            log.lock().unwrap().push(l.clone());
            let (tag, cmd) = l.split_once(' ').unwrap();
            let reply: String = if cmd.starts_with("LOGIN") {
                if accept_login {
                    format!("{tag} OK logged in\r\n")
                } else {
                    format!("{tag} NO [AUTHENTICATIONFAILED] Invalid credentials\r\n")
                }
            } else if cmd.starts_with("EXAMINE") {
                format!("* 3 EXISTS\r\n{tag} OK [READ-ONLY] done\r\n")
            } else if cmd.starts_with("UID SEARCH") {
                format!("* SEARCH 4 9 12\r\n{tag} OK done\r\n")
            } else if cmd.starts_with("UID FETCH") {
                let h1 = "From: =?UTF-8?B?UHJpeWEgU2jDoWg=?= <p@x.com>\r\nSubject: Agenda for\r\n our 1:1\r\n\r\n";
                let h2 = "Subject: =?iso-8859-1?Q?Caf=E9?=\r\nFrom: sam@example.com\r\n\r\n";
                format!(
                    "* 3 FETCH (UID 12 INTERNALDATE \"17-Nov-2026 09:30:00 +0000\" BODY[HEADER.FIELDS (FROM SUBJECT)] {{{}}}\r\n{h1})\r\n\
                     * 2 FETCH (UID 9 INTERNALDATE \" 7-Nov-2026 08:00:00 +0000\" BODY[HEADER.FIELDS (FROM SUBJECT)] {{{}}}\r\n{h2})\r\n\
                     {tag} OK done\r\n",
                    h1.len(),
                    h2.len()
                )
            } else if cmd.starts_with("LOGOUT") {
                format!("* BYE\r\n{tag} OK bye\r\n")
            } else {
                format!("{tag} BAD what\r\n")
            };
            w.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    port
}

fn app(port: u16, extra: &str) -> Arc<App> {
    let dir = std::env::temp_dir().join(format!("glance-mail-{}-{port}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.yaml");
    std::fs::write(
        &path,
        format!(
            "timezone: Europe/London\nlayout: {{main: [mail], side: [mail.count]}}\nintegrations:\n  - type: mail\n    address: me@example.com\n    password: 'pa\"ss'\n    server: 127.0.0.1\n    port: {port}\n    security: plain\n    show: 2\n{extra}"
        ),
    )
    .unwrap();
    App::new(Config::load(&path).unwrap(), Some(path)).unwrap()
}

fn html(app: &App) -> String {
    let now = time::localize(
        &app.runtime().tz,
        chrono::NaiveDateTime::parse_from_str("2026-11-17T10:00", "%Y-%m-%dT%H:%M").unwrap(),
    );
    app.html(now).unwrap()
}

#[tokio::test]
async fn reads_unread_mail_read_only() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let port = fake_imap(log.clone(), true).await;
    let a = app(port, "");
    a.refresh_all().await;
    let h = html(&a);
    assert!(h.contains("3 unread"), "count missing");
    assert!(
        h.contains("Priya Sháh") && h.contains("Agenda for our 1:1"),
        "decoded first message missing"
    );
    assert!(h.contains("sam@example.com") && h.contains("Café"));
    assert!(h.contains("+1 more unread"));
    assert!(
        h.find("Priya").unwrap() < h.find("sam@example.com").unwrap(),
        "newest first"
    );
    let log = log.lock().unwrap().clone();
    assert!(
        log[0].ends_with(r#"LOGIN "me@example.com" "pa\"ss""#),
        "{log:?}"
    );
    assert!(
        log.iter().any(|l| l.contains("EXAMINE \"INBOX\"")),
        "must open read-only"
    );
    assert!(log.iter().any(|l| l.contains("UID SEARCH UNSEEN")));
    assert!(
        log.iter()
            .any(|l| l.contains("UID FETCH 12,9 ") && l.contains("BODY.PEEK"))
    );
}

#[tokio::test]
async fn refused_login_is_a_clear_warning_without_the_password() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let port = fake_imap(log, false).await;
    let a = app(port, "    subjects: false\n");
    a.refresh_all().await;
    let s = a.statuses().into_iter().find(|s| s.kind == "mail").unwrap();
    let err = s.error.unwrap_or_default();
    assert!(
        err.contains("refused the login") && err.contains("Invalid credentials"),
        "{err}"
    );
    assert!(
        !err.contains("pa\"ss"),
        "password leaked into the error: {err}"
    );
}

#[test]
fn plain_connections_only_to_this_machine() {
    let dir = std::env::temp_dir().join(format!("glance-mail-plain-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.yaml");
    std::fs::write(&path, "integrations:\n  - type: mail\n    address: a@b.c\n    password: x\n    server: mail.example.com\n    security: plain\n").unwrap();
    let err = App::new(Config::load(&path).unwrap(), Some(path))
        .err()
        .unwrap();
    assert!(format!("{err:#}").contains("unencrypted"));
}
