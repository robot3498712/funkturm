use base64::{Engine, engine::general_purpose::STANDARD};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::{Arc, LazyLock},
    time::Duration,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The server did not accept the password")]
    WrongPassword,
    #[error("Another DJ is on air here right now")]
    MountInUse,
    #[error("The server does not know this mount point")]
    WrongMount,
    #[error("The server is full")]
    ServerFull,
    #[error("No connection to the server ({0})")]
    Unreachable(#[from] io::Error),
    #[error("The station settings contain characters that are not allowed")]
    InvalidSettings,
    #[error("Server rejected the request (status {0})")]
    Rejected(u16),
}
type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy)]
pub enum Protocol<'a> {
    Icecast { user: &'a str, mount: &'a str },
    Shoutcast,
}
pub struct Station<'a> {
    pub host: &'a str,
    pub port: u16,
    pub protocol: Protocol<'a>,
    pub password: &'a str,
    /// Encrypted connection; the server must offer it on this port.
    pub tls: bool,
}
pub struct StreamInfo<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub genre: &'a str,
    pub website: &'a str,
    pub public: bool,
    pub content_type: &'a str,
    pub kbps: u16,
}

const TIMEOUT: Duration = Duration::from_secs(5);

trait Socket: Read + Write + Send {}
impl<T: Read + Write + Send> Socket for T {}
type Connection = Box<dyn Socket>;

// Marked deprecated for lacking post-quantum key exchange, which a public broadcast can do
// without; the alternative needs a far larger C library.
#[expect(deprecated)]
fn secure(host: &str, socket: TcpStream) -> Result<Connection> {
    static CONFIG: LazyLock<Arc<rustls::ClientConfig>> = LazyLock::new(|| {
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        Arc::new(
            rustls::ClientConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .expect("ring supports the default versions")
            .with_root_certificates(roots)
            .with_no_client_auth(),
        )
    });
    let name = rustls::pki_types::ServerName::try_from(host.to_owned())
        .map_err(|_| Error::InvalidSettings)?;
    let client = rustls::ClientConnection::new(CONFIG.clone(), name).map_err(io::Error::other)?;
    Ok(Box::new(rustls::StreamOwned::new(client, socket)))
}

impl Station<'_> {
    fn connect(&self, port: u16) -> Result<Connection> {
        if self.host.chars().any(char::is_whitespace) || self.password.contains(['\r', '\n']) {
            return Err(Error::InvalidSettings);
        }
        let mut last = io::ErrorKind::AddrNotAvailable.into();
        for addr in (self.host, port).to_socket_addrs()? {
            match TcpStream::connect_timeout(&addr, TIMEOUT) {
                Ok(s) => {
                    s.set_read_timeout(Some(TIMEOUT))?;
                    s.set_write_timeout(Some(TIMEOUT))?;
                    return if self.tls {
                        secure(self.host, s)
                    } else {
                        Ok(Box::new(s))
                    };
                }
                Err(e) => last = e,
            }
        }
        Err(last.into())
    }

    fn auth(&self, user: &str) -> String {
        STANDARD.encode(format!("{user}:{}", self.password))
    }

    pub fn open(&self, info: &StreamInfo<'_>) -> Result<impl Write + Send + use<>> {
        let StreamInfo {
            name,
            description,
            genre,
            website,
            public,
            content_type,
            kbps,
        } = info;
        if [name, description, genre, website, content_type]
            .iter()
            .any(|s| s.contains(['\r', '\n']))
        {
            return Err(Error::InvalidSettings);
        }
        match self.protocol {
            Protocol::Icecast { user, mount } => {
                if !mount.starts_with('/')
                    || mount.len() < 2
                    || mount.contains(['?', '#'])
                    || mount.chars().any(char::is_whitespace)
                {
                    return Err(Error::WrongMount);
                }
                for method in ["PUT", "SOURCE"] {
                    let mut socket = self.connect(self.port)?;
                    let expect = if method == "PUT" {
                        "Expect: 100-continue\r\n"
                    } else {
                        ""
                    };
                    write!(
                        socket,
                        "{method} {mount} HTTP/1.1\r\nHost: {}:{}\r\nAuthorization: Basic {}\r\n{expect}Content-Type: {content_type}\r\nIce-Name: {name}\r\nIce-Description: {description}\r\nIce-Genre: {genre}\r\nIce-Url: {website}\r\nIce-Public: {}\r\nIce-Bitrate: {kbps}\r\n\r\n",
                        self.host,
                        self.port,
                        self.auth(user),
                        u8::from(*public)
                    )?;
                    match response(&mut socket, false) {
                        Err(Error::Rejected(0 | 400 | 405 | 501)) if method == "PUT" => continue,
                        other => other?,
                    }
                    return Ok(socket);
                }
                unreachable!()
            }
            Protocol::Shoutcast => {
                let mut socket = self.login()?;
                write!(
                    socket,
                    "icy-name:{name}\r\nicy-description:{description}\r\nicy-genre:{genre}\r\nicy-url:{website}\r\nicy-pub:{}\r\nicy-br:{kbps}\r\nContent-Type: {content_type}\r\n\r\n",
                    u8::from(*public)
                )?;
                Ok(socket)
            }
        }
    }

    /// Checks address and password without touching what is on air.
    pub fn test(&self) -> Result<()> {
        if let Protocol::Shoutcast = self.protocol {
            // Logging in and leaving before sending any audio.
            return self.login().map(drop);
        }
        let Protocol::Icecast { user, mount } = self.protocol else {
            unreachable!()
        };
        let mut socket = self.connect(self.port)?;
        // The server checks the password first and then refuses this unknown request.
        write!(
            socket,
            "GET /admin/metadata?mode=test&mount={} HTTP/1.0\r\nHost: {}:{}\r\nAuthorization: Basic {}\r\nConnection: close\r\n\r\n",
            utf8_percent_encode(mount, NON_ALPHANUMERIC),
            self.host,
            self.port,
            self.auth(user)
        )?;
        match response(socket, true) {
            // Nobody on air at the mount, or an unknown request: either way we were let in.
            Err(Error::WrongMount | Error::Rejected(200 | 400 | 404)) => Ok(()),
            other => other,
        }
    }

    /// From the public status page of an Icecast server, which not every server has.
    pub fn listeners(&self, mount: &str) -> Result<Option<u64>> {
        let mut socket = self.connect(self.port)?;
        write!(
            socket,
            "GET /status-json.xsl HTTP/1.0\r\nHost: {}:{}\r\nConnection: close\r\n\r\n",
            self.host, self.port
        )?;
        let mut page = Vec::new();
        socket.take(512 * 1024).read_to_end(&mut page)?;
        Ok(count_listeners(&String::from_utf8_lossy(&page), mount))
    }

    fn login(&self) -> Result<Connection> {
        let mut socket = self.connect(self.port.checked_add(1).ok_or(Error::InvalidSettings)?)?;
        write!(socket, "{}\r\n", self.password)?;
        let mut line = String::new();
        BufReader::new((&mut socket).take(1024)).read_line(&mut line)?;
        if line.trim() == "OK2" {
            return Ok(socket);
        }
        Err(if line.to_lowercase().contains("full") {
            Error::ServerFull
        } else {
            Error::WrongPassword
        })
    }

    pub fn title(&self, song: &str) -> Result<()> {
        let song = utf8_percent_encode(song, NON_ALPHANUMERIC);
        let mut socket = self.connect(self.port)?;
        let (path, auth) = match self.protocol {
            Protocol::Icecast { user, mount } => (
                format!(
                    "/admin/metadata?mode=updinfo&mount={}&charset=UTF-8&song={song}",
                    utf8_percent_encode(mount, NON_ALPHANUMERIC)
                ),
                format!("Authorization: Basic {}\r\n", self.auth(user)),
            ),
            Protocol::Shoutcast => (
                format!(
                    "/admin.cgi?mode=updinfo&pass={}&song={song}",
                    utf8_percent_encode(self.password, NON_ALPHANUMERIC)
                ),
                String::new(),
            ),
        };
        write!(
            socket,
            "GET {path} HTTP/1.0\r\nHost: {}:{}\r\n{auth}Connection: close\r\n\r\n",
            self.host, self.port
        )?;
        response(socket, true)
    }
}

fn response(stream: impl Read, metadata: bool) -> Result<()> {
    let mut reader = BufReader::new(stream.take(32768));
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let status = line
        .split_whitespace()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .ok_or(Error::Rejected(0))?;
    if !metadata && matches!(status, 100 | 200) {
        return Ok(());
    }
    let mut body = Vec::new();
    reader.read_to_end(&mut body)?;
    let text = format!("{line}{}", String::from_utf8_lossy(&body)).to_ascii_lowercase();
    match status {
        200 if !text.contains("<return>0</return>") => Ok(()),
        401 => Err(Error::WrongPassword),
        403 | 409 if text.contains("in use") => Err(Error::MountInUse),
        403 | 503
            if text.contains("limit") || text.contains("full") || text.contains("too many") =>
        {
            Err(Error::ServerFull)
        }
        404 | 400 | 403 if status == 404 || text.contains("mount") => Err(Error::WrongMount),
        _ => Err(Error::Rejected(status)),
    }
}

/// Searches instead of parsing: some Icecast versions write JSON with stray commas.
fn count_listeners(page: &str, mount: &str) -> Option<u64> {
    let mut found = None;
    for part in page.split("\"listeners\":").skip(1) {
        let digits = part.trim_start();
        let end = digits
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(digits.len());
        let Ok(count) = digits[..end].parse::<u64>() else {
            continue;
        };
        let url = part
            .split_once("\"listenurl\":")
            .and_then(|(_, rest)| rest.trim_start().strip_prefix('"')?.split('"').next())
            .map(|url| url.replace("\\/", "/"));
        let path = url.as_deref().and_then(|u| {
            let rest = u.split_once("://")?.1;
            Some(&rest[rest.find('/')?..])
        });
        if path == Some(mount) {
            found = Some(found.unwrap_or(0) + count);
        }
    }
    found
}

#[test]
fn listeners_from_untidy_json() {
    let page = r#"{"icestats":{"source":[{"genre":"x","listener_peak":7,"listeners":3,"listenurl":"http://a:8000/radio","title":"A - \"listeners\" B",},
        {"listeners":12,"listenurl":"http:\/\/a:8000\/radio2"}]}}"#;
    assert_eq!(count_listeners(page, "/radio"), Some(3));
    assert_eq!(count_listeners(page, "/radio2"), Some(12));
    assert_eq!(count_listeners(page, "/dj"), None);
    assert_eq!(count_listeners("HTTP/1.0 404 Not Found", "/radio"), None);
}

#[test]
fn classify_rejections() {
    let response_for = |line: &'static str| response(line.as_bytes(), false);
    assert!(matches!(
        response_for("HTTP/1.0 403 Forbidden\r\n\r\nMountpoint in use"),
        Err(Error::MountInUse)
    ));
    assert!(matches!(
        response_for("HTTP/1.0 403 Forbidden\r\n\r\ntoo many sources connected"),
        Err(Error::ServerFull)
    ));
    assert!(matches!(
        response_for("HTTP/1.1 404 Not Found\r\n\r\n"),
        Err(Error::WrongMount)
    ));
    assert!(matches!(
        response_for("HTTP/1.0 401 Unauthorized\r\n\r\n"),
        Err(Error::WrongPassword)
    ));
    assert!(matches!(
        response_for("HTTP/1.0 405 Method Not Allowed\r\n\r\n"),
        Err(Error::Rejected(405))
    ));
}
