//! Unread email from Gmail (or any IMAP mailbox): how many, and who from.
//!
//! Gmail: turn on 2-Step Verification, create an app password at
//! <https://myaccount.google.com/apppasswords>, and use it here. Google's
//! simpler "sign in on a TV" flow doesn't allow mail access, and full OAuth
//! would need your own Google Cloud project, so IMAP with an app password is
//! the practical way. Other providers (Fastmail, iCloud, Outlook, a local
//! Proton Bridge…) work the same with their own `server:`.
//!
//! The mailbox is opened read-only: nothing is marked as read.
//!
//! Panels: `inbox` (the count and the newest unread), `count` (just the count).

use std::sync::Arc;

use anyhow::{Context, bail};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

use crate::core::config::expand_env;
use crate::core::prelude::*;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailConfig {
    /// Your email address (the IMAP login).
    pub address: String,
    /// An app password. Use `${ENV_VAR}` to keep it out of the file.
    pub password: String,
    /// IMAP server; Gmail's by default.
    #[serde(default = "default_server")]
    pub server: String,
    #[serde(default = "default_port")]
    pub port: u16,
    /// `tls` (default), or `plain` for a bridge on this machine
    /// (only allowed for localhost).
    #[serde(default)]
    pub security: Security,
    #[serde(default = "default_mailbox")]
    pub mailbox: String,
    /// Gmail only: which mail counts, in Gmail's search syntax.
    #[serde(default = "default_search")]
    pub search: String,
    /// How many of the newest to list.
    #[serde(default = "default_show")]
    pub show: usize,
    /// Show subjects, or just who each email is from.
    #[serde(default = "yes")]
    pub subjects: bool,
    #[serde(default = "default_title")]
    pub title: String,
    #[serde(default = "default_refresh")]
    pub refresh_minutes: u64,
}

#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    #[default]
    Tls,
    Plain,
}

fn default_server() -> String {
    "imap.gmail.com".into()
}
fn default_port() -> u16 {
    993
}
fn default_mailbox() -> String {
    "INBOX".into()
}
fn default_search() -> String {
    "is:unread in:inbox category:primary".into()
}
fn default_show() -> usize {
    5
}
fn yes() -> bool {
    true
}
fn default_title() -> String {
    "Email".into()
}
fn default_refresh() -> u64 {
    5
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Message {
    pub from: String,
    pub subject: String,
    pub epoch: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MailData {
    pub unread: usize,
    /// Newest first.
    pub messages: Vec<Message>,
}

pub struct Mail {
    cfg: MailConfig,
}

impl Source for Mail {
    const KIND: &'static str = "mail";
    const DESCRIPTION: &'static str = "Unread email from Gmail (with an app password) or any IMAP mailbox: the count and who it's from. Read-only. Panels: inbox, count.";
    const EXAMPLE: &'static str = r#"- type: mail
  address: you@gmail.com
  password: ${GMAIL_APP_PASSWORD}   # myaccount.google.com/apppasswords
  # search: "is:unread is:important"  # Gmail search syntax
  # subjects: false                   # only show who it's from
  # server: imap.fastmail.com         # other providers"#;
    const TEMPLATES: &'static [(&'static str, &'static str)] = &[
        (
            "mail/inbox.html",
            include_str!("../../templates/panels/mail/inbox.html"),
        ),
        (
            "mail/count.html",
            include_str!("../../templates/panels/mail/count.html"),
        ),
    ];
    const CSS: &'static str = include_str!("../../templates/panels/mail/style.css");

    type Config = MailConfig;
    type Data = MailData;

    fn new(mut cfg: MailConfig, core: &Config) -> anyhow::Result<Self> {
        cfg.address = expand_env(&cfg.address)?;
        // Demo mode shows sample data, so a missing password is fine there.
        cfg.password = match expand_env(&cfg.password) {
            Ok(p) => p,
            Err(_) if core.demo => String::new(),
            Err(e) => return Err(e),
        };
        if cfg.security == Security::Plain
            && !matches!(cfg.server.as_str(), "localhost" | "127.0.0.1" | "::1")
        {
            bail!(
                "security: plain would send your password unencrypted; it's only allowed for a server on this machine"
            );
        }
        for s in [&cfg.address, &cfg.password, &cfg.mailbox, &cfg.search] {
            if s.chars().any(|c| c.is_control()) {
                bail!("mail settings can't contain control characters");
            }
        }
        Ok(Self { cfg })
    }

    fn refresh_every(&self) -> Duration {
        Duration::from_secs(self.cfg.refresh_minutes.max(1) * 60)
    }

    async fn fetch(&self, ctx: &FetchCtx) -> anyhow::Result<MailData> {
        tokio::time::timeout(Duration::from_secs(40), self.check(ctx.tz))
            .await
            .context("the mail server took too long")?
    }

    fn demo(&self, now: DateTime<Tz>) -> Option<MailData> {
        let hour = day_start(now) + ChronoDuration::hours(now.hour() as i64);
        let m = |from: &str, subject: &str, mins: i64| Message {
            from: from.into(),
            subject: subject.into(),
            epoch: (hour - ChronoDuration::minutes(mins)).timestamp(),
        };
        Some(MailData {
            unread: 4,
            messages: vec![
                m("Priya Shah", "Agenda for our 1:1", 12),
                m("Mum", "Sunday lunch?", 95),
                m("Octopus Energy", "Your December statement", 240),
                m("Sam", "Dishoom at 12:30 still good?", 600),
            ],
        })
    }

    fn panels(&self, d: &MailData, _ctx: &RenderCtx) -> Vec<Panel> {
        #[derive(Serialize)]
        struct View<'a> {
            title: &'a str,
            unread: usize,
            messages: &'a [Message],
            subjects: bool,
        }
        let view = |messages| View {
            title: &self.cfg.title,
            unread: d.unread,
            messages,
            subjects: self.cfg.subjects,
        };
        vec![
            Panel::new("inbox", "mail/inbox.html", view(&d.messages)).grow(),
            Panel::new("count", "mail/count.html", view(&[])),
        ]
    }
}

// ---------------------------------------------------------------------------
// A small read-only IMAP client: log in, open the mailbox read-only, search,
// fetch the senders and subjects of the newest few, log out.

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

impl Mail {
    fn is_gmail(&self) -> bool {
        let s = self.cfg.server.to_ascii_lowercase();
        s.ends_with("gmail.com") || s.ends_with("googlemail.com")
    }

    async fn connect(&self) -> anyhow::Result<Box<dyn Stream>> {
        let tcp = tokio::net::TcpStream::connect((self.cfg.server.as_str(), self.cfg.port))
            .await
            .with_context(|| format!("couldn't reach {}:{}", self.cfg.server, self.cfg.port))?;
        if self.cfg.security == Security::Plain {
            return Ok(Box::new(tcp));
        }
        let tls = tokio_rustls::TlsConnector::from(Arc::new(crate::core::http::tls_config()?));
        let name = rustls::pki_types::ServerName::try_from(self.cfg.server.clone())?;
        Ok(Box::new(
            tls.connect(name, tcp)
                .await
                .context("secure connection failed")?,
        ))
    }

    async fn check(&self, tz: Tz) -> anyhow::Result<MailData> {
        let mut imap = Imap::new(self.connect().await?);
        imap.greeting().await?;
        imap.run(&format!("LOGIN {} {}", quote(&self.cfg.address), quote(&self.cfg.password)))
            .await
            .map_err(|e| {
                if self.is_gmail() {
                    e.context("Gmail refused the login: use an app password (myaccount.google.com/apppasswords), not your normal password")
                } else {
                    e.context("the mail server refused the login")
                }
            })?;
        imap.run(&format!("EXAMINE {}", quote(&self.cfg.mailbox)))
            .await?;
        let search = if self.is_gmail() {
            format!("UID SEARCH X-GM-RAW {}", quote(&self.cfg.search))
        } else {
            "UID SEARCH UNSEEN".to_string()
        };
        let mut uids: Vec<u64> = imap
            .run(&search)
            .await?
            .iter()
            .filter_map(|r| r.text.strip_prefix("* SEARCH"))
            .flat_map(|rest| rest.split_whitespace().filter_map(|n| n.parse().ok()))
            .collect();
        uids.sort_unstable();
        let unread = uids.len();
        let newest: Vec<String> = uids
            .iter()
            .rev()
            .take(self.cfg.show.min(20))
            .map(u64::to_string)
            .collect();
        let mut messages = Vec::new();
        if !newest.is_empty() {
            let cmd = format!(
                "UID FETCH {} (UID INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)])",
                newest.join(",")
            );
            for r in imap.run(&cmd).await? {
                if r.text.starts_with("* ") && r.text.contains(" FETCH ") {
                    messages.push(parse_fetch(&r, tz));
                }
            }
        }
        let _ = imap.run("LOGOUT").await;
        messages.sort_by_key(|m| std::cmp::Reverse(m.epoch));
        Ok(MailData { unread, messages })
    }
}

/// One untagged or tagged response: its text, with any literals (`{n}`)
/// collected separately.
#[derive(Debug, Default)]
struct Response {
    text: String,
    literals: Vec<String>,
}

struct Imap {
    io: BufReader<Box<dyn Stream>>,
    tag: u32,
}

impl Imap {
    fn new(s: Box<dyn Stream>) -> Self {
        Self {
            io: BufReader::new(s),
            tag: 0,
        }
    }

    async fn read_response(&mut self) -> anyhow::Result<Response> {
        let mut r = Response::default();
        loop {
            let mut line = Vec::new();
            let n = tokio::io::AsyncReadExt::take(&mut self.io, 64 * 1024)
                .read_until(b'\n', &mut line)
                .await?;
            if n == 0 {
                bail!("the mail server closed the connection");
            }
            let line = String::from_utf8_lossy(&line)
                .trim_end_matches(['\r', '\n'])
                .to_string();
            // A literal: `{123}` at the end of the line, then that many bytes.
            let literal = line
                .strip_suffix('}')
                .and_then(|l| l.rfind('{').map(|i| (i, &l[i + 1..])))
                .and_then(|(i, n)| n.parse::<usize>().ok().map(|n| (i, n)));
            r.text.push_str(&line);
            match literal {
                Some((_, len)) if len <= 1 << 20 => {
                    let mut buf = vec![0u8; len];
                    tokio::io::AsyncReadExt::read_exact(&mut self.io, &mut buf).await?;
                    r.literals.push(String::from_utf8_lossy(&buf).into_owned());
                }
                Some(_) => bail!("the mail server sent too much"),
                None => return Ok(r),
            }
        }
    }

    async fn greeting(&mut self) -> anyhow::Result<()> {
        let g = self.read_response().await?;
        if !g.text.starts_with("* OK") && !g.text.starts_with("* PREAUTH") {
            bail!("unexpected greeting from the mail server: {}", g.text);
        }
        Ok(())
    }

    /// Send a command; return its untagged responses once it completes OK.
    async fn run(&mut self, cmd: &str) -> anyhow::Result<Vec<Response>> {
        self.tag += 1;
        let tag = format!("g{}", self.tag);
        self.io
            .get_mut()
            .write_all(format!("{tag} {cmd}\r\n").as_bytes())
            .await?;
        self.io.get_mut().flush().await?;
        let mut out = Vec::new();
        loop {
            let r = self.read_response().await?;
            if let Some(rest) = r.text.strip_prefix(&format!("{tag} ")) {
                if rest.starts_with("OK") {
                    return Ok(out);
                }
                // Never echo the LOGIN line back: it holds the password.
                let what = cmd.split(' ').next().unwrap_or("");
                bail!("{what} failed: {rest}");
            }
            out.push(r);
        }
    }
}

/// An IMAP quoted string.
fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn parse_fetch(r: &Response, tz: Tz) -> Message {
    let header = r.literals.first().map(String::as_str).unwrap_or("");
    let mut from = String::new();
    let mut subject = String::new();
    // Unfold continuation lines, then pick the two fields.
    let mut fields: Vec<String> = Vec::new();
    for line in header.lines() {
        if line.starts_with([' ', '\t']) {
            if let Some(last) = fields.last_mut() {
                last.push(' ');
                last.push_str(line.trim());
            }
        } else if !line.is_empty() {
            fields.push(line.to_string());
        }
    }
    for f in fields {
        if let Some((name, value)) = f.split_once(':') {
            match name.trim().to_ascii_lowercase().as_str() {
                "from" => from = sender_name(&decode_words(value.trim())),
                "subject" => subject = decode_words(value.trim()),
                _ => {}
            }
        }
    }
    let epoch = r
        .text
        .split_once("INTERNALDATE \"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .and_then(|(d, _)| chrono::DateTime::parse_from_str(d.trim(), "%d-%b-%Y %H:%M:%S %z").ok())
        .map_or(0, |d| d.with_timezone(&tz).timestamp());
    Message {
        from: if from.is_empty() {
            "(unknown)".into()
        } else {
            from
        },
        subject: if subject.is_empty() {
            "(no subject)".into()
        } else {
            subject
        },
        epoch,
    }
}

/// `"Priya Shah" <priya@x.com>` → `Priya Shah`; a bare address stays as it is.
fn sender_name(from: &str) -> String {
    match from.split_once('<') {
        Some((name, addr)) => {
            let name = name.trim().trim_matches('"').trim();
            if name.is_empty() {
                addr.trim_end_matches('>').trim().to_string()
            } else {
                name.to_string()
            }
        }
        None => from.trim().to_string(),
    }
}

/// Decode RFC 2047 encoded words (`=?UTF-8?B?…?=`, `=?ISO-8859-1?Q?…?=`).
fn decode_words(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    let mut last_was_word = false;
    while let Some(start) = rest.find("=?") {
        let before = &rest[..start];
        let Some(word) = parse_word(&rest[start..]) else {
            out.push_str(&rest[..start + 2]);
            rest = &rest[start + 2..];
            last_was_word = false;
            continue;
        };
        // Whitespace between two encoded words is dropped.
        if !(last_was_word && before.trim().is_empty()) {
            out.push_str(before);
        }
        out.push_str(&word.0);
        rest = &rest[start + word.1..];
        last_was_word = true;
    }
    out.push_str(rest);
    out
}

/// One encoded word at the start of `s`: (decoded text, length consumed).
fn parse_word(s: &str) -> Option<(String, usize)> {
    let body = s.strip_prefix("=?")?;
    let (charset, body) = body.split_once('?')?;
    let (enc, body) = body.split_once('?')?;
    let end = body.find("?=")?;
    let text = &body[..end];
    let bytes = match enc.to_ascii_uppercase().as_str() {
        "B" => base64(text)?,
        "Q" => {
            let mut b = Vec::new();
            let t = text.as_bytes();
            let mut i = 0;
            while i < t.len() {
                match t[i] {
                    b'_' => b.push(b' '),
                    b'=' if i + 2 < t.len() => {
                        b.push(
                            u8::from_str_radix(std::str::from_utf8(&t[i + 1..i + 3]).ok()?, 16)
                                .ok()?,
                        );
                        i += 2;
                    }
                    c => b.push(c),
                }
                i += 1;
            }
            b
        }
        _ => return None,
    };
    let decoded = match charset.to_ascii_lowercase().split('*').next()? {
        "utf-8" | "utf8" | "us-ascii" => String::from_utf8_lossy(&bytes).into_owned(),
        // Latin-1 maps byte for byte; windows-1252 is close enough for names.
        "iso-8859-1" | "latin1" | "windows-1252" | "iso-8859-15" => {
            bytes.iter().map(|&b| b as char).collect()
        }
        _ => String::from_utf8_lossy(&bytes).into_owned(),
    };
    Some((decoded, 2 + charset.len() + 1 + enc.len() + 1 + end + 2))
}

fn base64(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let clean: Vec<u8> = s
        .bytes()
        .filter(|&c| c != b'=' && !c.is_ascii_whitespace())
        .collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= val(c)? << (18 - 6 * i);
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..chunk.len().saturating_sub(1)]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoded_words() {
        assert_eq!(decode_words("=?UTF-8?B?Q2Fmw6k=?= order"), "Café order");
        assert_eq!(
            decode_words("=?iso-8859-1?Q?J=F6rg_M=FCller?="),
            "Jörg Müller"
        );
        assert_eq!(decode_words("=?UTF-8?Q?a?= =?UTF-8?Q?b?="), "ab");
        assert_eq!(decode_words("plain =? text"), "plain =? text");
        assert_eq!(base64("aGVsbG8gd29ybGQ=").unwrap(), b"hello world");
    }

    #[test]
    fn senders() {
        assert_eq!(sender_name("\"Priya Shah\" <p@x.com>"), "Priya Shah");
        assert_eq!(sender_name("<p@x.com>"), "p@x.com");
        assert_eq!(sender_name("p@x.com"), "p@x.com");
    }

    #[test]
    fn quoting() {
        assert_eq!(quote(r#"a"b\c"#), r#""a\"b\\c""#);
    }
}
