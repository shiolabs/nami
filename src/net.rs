//! HTTP, set up in one place (ureq): rustls with webpki's roots, no proxy from
//! the environment, a timeout to connect and one per read (a slow download
//! that's moving is never cut off), and errors worded as nami always worded
//! them, since errors.rs and the app read them. Shared with
//! nami-bundle-runtime-net and the app via `#[path]`: ureq and std alone.

use std::fmt;
use std::io::{self, Read};
use std::sync::OnceLock;
use std::time::Duration;

use ureq::http;
use ureq::ResponseExt;

#[derive(Clone)]
pub struct Agent(ureq::Agent);

pub struct AgentBuilder {
    connect: Option<Duration>,
    read: Option<Duration>,
    user_agent: String,
}

/// `nami/<version>`, or the app's `nami-gui/<version>`; never ureq's own.
/// namios.dev counts a `nami/` one as a nami at work (site/worker.js's agentVersion).
fn default_user_agent() -> String {
    format!("{}/{}", env!("CARGO_PKG_NAME"), option_env!("NAMI_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")))
}

impl Default for AgentBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentBuilder {
    pub fn new() -> Self {
        AgentBuilder { connect: Some(Duration::from_secs(30)), read: None, user_agent: default_user_agent() }
    }

    pub fn timeout_connect(mut self, d: Duration) -> Self {
        self.connect = Some(d);
        self
    }

    pub fn timeout_read(mut self, d: Duration) -> Self {
        self.read = Some(d);
        self
    }

    pub fn user_agent(mut self, ua: &str) -> Self {
        self.user_agent = ua.to_string();
        self
    }

    pub fn build(self) -> Agent {
        let c = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(5)
            .save_redirect_history(true)
            // ureq 2's: 100 kB of headers, not 3's 64.
            .max_response_header_size(100 * 1024)
            // A 404 is an answer, not a failure to connect.
            .http_status_as_error(false)
            .timeout_connect(self.connect)
            .timeout_per_read(self.read)
            .user_agent(self.user_agent);
        Agent(c.build().new_agent())
    }
}

impl Agent {
    pub fn get(&self, url: &str) -> Request {
        self.request("GET", url)
    }

    pub fn head(&self, url: &str) -> Request {
        self.request("HEAD", url)
    }

    pub fn post(&self, url: &str) -> Request {
        self.request("POST", url)
    }

    fn request(&self, method: &'static str, url: &str) -> Request {
        Request { agent: self.0.clone(), method, url: url.to_string(), headers: Vec::new(), timeout: None }
    }
}

// `net::get`, `net::head` and a request's own timeout are the app's: nami
// makes an agent for each kind of download.
#[allow(dead_code)]
fn shared() -> &'static Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT.get_or_init(|| AgentBuilder::new().build())
}

#[allow(dead_code)]
pub fn get(url: &str) -> Request {
    shared().get(url)
}

#[allow(dead_code)]
pub fn head(url: &str) -> Request {
    shared().head(url)
}

pub struct Request {
    agent: ureq::Agent,
    method: &'static str,
    url: String,
    headers: Vec<(String, String)>,
    timeout: Option<Duration>,
}

impl Request {
    pub fn set(mut self, name: &str, value: &str) -> Self {
        self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    #[allow(dead_code)]
    pub fn timeout(mut self, d: Duration) -> Self {
        self.timeout = Some(d);
        self
    }

    pub fn call(self) -> Result<Response, Error> {
        self.go(())
    }

    pub fn send_string(self, body: &str) -> Result<Response, Error> {
        let body = body.to_string();
        self.go(body)
    }

    fn go(self, body: impl ureq::AsSendBody) -> Result<Response, Error> {
        let url = self.url;
        let uri = parse(&url).map_err(|m| Error::transport(&url, ErrorKind::InvalidUrl, Some(m), None))?;
        let mut req = http::Request::builder().method(self.method).uri(uri);
        for (n, v) in &self.headers {
            req = req.header(n.as_str(), v.as_str());
        }
        let req = req.body(body).map_err(|e| Error::transport(&url, ErrorKind::InvalidUrl, Some(e.to_string()), None))?;
        let req = match self.timeout {
            Some(t) => self.agent.configure_request(req).timeout_global(Some(t)).build(),
            None => req,
        };
        match self.agent.run(req) {
            Ok(r) => {
                let r = Response::of(r);
                if r.status >= 400 {
                    Err(Error::Status(r.status, r))
                } else {
                    Ok(r)
                }
            }
            Err(e) => Err(Error::of(&url, e)),
        }
    }
}

/// What a URL can't have (a space, a quote) %-escaped, as a browser sends it.
fn parse(url: &str) -> Result<http::Uri, String> {
    if let Ok(u) = http::Uri::try_from(url) {
        return Ok(u);
    }
    let mut escaped = String::with_capacity(url.len());
    for b in url.bytes() {
        if b.is_ascii_graphic() && !matches!(b, b'"' | b'<' | b'>' | b'\\' | b'^' | b'`' | b'{' | b'|' | b'}') {
            escaped.push(b as char);
        } else {
            escaped.push_str(&format!("%{b:02X}"));
        }
    }
    http::Uri::try_from(escaped.as_str()).map_err(|e| e.to_string())
}

pub struct Response {
    url: String,
    status: u16,
    redirected_from: Option<String>,
    inner: http::Response<ureq::Body>,
}

impl Response {
    fn of(r: http::Response<ureq::Body>) -> Response {
        let url = r.get_uri().to_string();
        let redirected_from = r.get_redirect_history().filter(|h| h.len() > 1).and_then(|h| h.first()).map(|u| u.to_string());
        Response { url, status: r.status().as_u16(), redirected_from, inner: r }
    }

    #[allow(dead_code)]
    pub fn new(status: u16, url: &str) -> Response {
        let inner = http::Response::builder().status(status).body(ureq::Body::builder().data(Vec::new())).unwrap();
        Response { url: url.to_string(), status, redirected_from: None, inner }
    }

    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn get_url(&self) -> &str {
        &self.url
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.inner.headers().get(name).and_then(|v| v.to_str().ok())
    }

    pub fn into_reader(self) -> Box<dyn Read + Send + Sync + 'static> {
        Box::new(Body(self.inner.into_body().into_reader()))
    }

    pub fn into_string(self) -> io::Result<String> {
        const MOST: u64 = 10 * 1024 * 1024;
        let mut data = Vec::new();
        self.into_reader().take(MOST + 1).read_to_end(&mut data)?;
        if data.len() as u64 > MOST {
            return Err(io::Error::other("response too big for into_string"));
        }
        String::from_utf8(data).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }
}

/// A read that waited too long is `io::ErrorKind::TimedOut`, as the system says one.
struct Body(ureq::BodyReader<'static>);

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf).map_err(|e| match e.get_ref().and_then(|x| x.downcast_ref::<ureq::Error>()) {
            Some(ureq::Error::Timeout(_)) => io::Error::new(io::ErrorKind::TimedOut, "timed out reading response"),
            _ => e,
        })
    }
}

pub enum Error {
    Status(u16, Response),
    Transport(Transport),
}

pub struct Transport {
    url: String,
    kind: ErrorKind,
    message: Option<String>,
    source: Option<io::Error>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    InvalidUrl,
    Dns,
    ConnectionFailed,
    TooManyRedirects,
    Io,
}

impl Transport {
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }
}

impl Error {
    fn transport(url: &str, kind: ErrorKind, message: Option<String>, source: Option<io::Error>) -> Error {
        Error::Transport(Transport { url: url.to_string(), kind, message, source })
    }

    fn of(url: &str, e: ureq::Error) -> Error {
        use ureq::Error as E;
        let timed_out = |what: &str| Some(io::Error::new(io::ErrorKind::TimedOut, what.to_string()));
        let connect = Some("Connect error".to_string());
        match e {
            E::Io(io) if io.to_string().starts_with("failed to lookup address") => Error::transport(url, ErrorKind::Dns, Some(format!("resolve dns name '{}'", host_port(url))), Some(io)),
            E::Io(io) if matches!(io.kind(), io::ErrorKind::ConnectionRefused | io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkUnreachable | io::ErrorKind::NetworkDown | io::ErrorKind::AddrNotAvailable) => {
                Error::transport(url, ErrorKind::ConnectionFailed, connect, Some(io))
            }
            // An answer that isn't HTTP is a Protocol error: a broken one here is TLS's.
            E::Io(io) if io.kind() == io::ErrorKind::InvalidData => Error::transport(url, ErrorKind::ConnectionFailed, Some("tls connection init failed".into()), Some(io)),
            E::Io(io) => Error::transport(url, ErrorKind::Io, None, Some(io)),
            E::HostNotFound => Error::transport(url, ErrorKind::Dns, Some(format!("No ip address for {}", host_port(url).rsplit_once(':').map_or(url, |(h, _)| h))), None),
            E::ConnectionFailed => Error::transport(url, ErrorKind::ConnectionFailed, connect, None),
            E::Timeout(ureq::Timeout::Connect | ureq::Timeout::Resolve) => Error::transport(url, ErrorKind::ConnectionFailed, connect, timed_out("connection timed out")),
            E::Timeout(_) => Error::transport(url, ErrorKind::Io, None, timed_out("timed out reading response")),
            E::TooManyRedirects => Error::transport(url, ErrorKind::TooManyRedirects, Some("reached max redirects (5)".into()), None),
            E::BadUri(m) => Error::transport(url, ErrorKind::InvalidUrl, Some(m), None),
            e => Error::transport(url, ErrorKind::Io, Some(e.to_string()), None),
        }
    }
}

fn host_port(url: &str) -> String {
    match parse(url) {
        Ok(u) => {
            let port = u.port_u16().unwrap_or(if u.scheme_str() == Some("http") { 80 } else { 443 });
            format!("{}:{port}", u.host().unwrap_or_default())
        }
        Err(_) => url.to_string(),
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ErrorKind::InvalidUrl => "Bad URL",
            ErrorKind::Dns => "Dns Failed",
            ErrorKind::ConnectionFailed => "Connection Failed",
            ErrorKind::TooManyRedirects => "Too Many Redirects",
            ErrorKind::Io => "Network Error",
        })
    }
}

impl fmt::Display for Transport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.url, self.kind)?;
        if let Some(m) = &self.message {
            write!(f, ": {m}")?;
        }
        if let Some(s) = &self.source {
            write!(f, ": {s}")?;
        }
        Ok(())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Status(code, r) => {
                write!(f, "{}: status code {code}", r.url)?;
                if let Some(from) = &r.redirected_from {
                    write!(f, " (redirected from {from})")?;
                }
                Ok(())
            }
            Error::Transport(t) => t.fmt(f),
        }
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl fmt::Debug for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Response({}, {})", self.status, self.url)
    }
}

impl fmt::Debug for Transport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

// errors.rs reads a refused connection or a time-out as the network's.
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Transport(t) => t.source.as_ref().map(|s| s as _),
            Error::Status(..) => None,
        }
    }
}

impl std::error::Error for Transport {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source.as_ref().map(|s| s as _)
    }
}

/// Whether the computer has a way out to the internet at all: a default route (IPv4's or
/// IPv6's) through a device that isn't loopback, as the kernel's tables say. Some(false) means
/// surely offline (nothing here goes through a proxy from the environment); None, it can't be
/// told this way (not Linux). A route says nothing of a captive portal: NetworkManager does.
#[allow(dead_code)]
pub fn way_out() -> Option<bool> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let v4 = std::fs::read_to_string("/proc/net/route").ok();
    let v6 = std::fs::read_to_string("/proc/net/ipv6_route").ok();
    if v4.is_none() && v6.is_none() {
        return None;
    }
    Some(has_default_route(v4.as_deref().unwrap_or_default(), v6.as_deref().unwrap_or_default()))
}

/// A default route in the kernel's tables: IPv4's (`wlan0  00000000  0102A8C0 ...`, the
/// destination and its mask 0), or IPv6's (`::/0` not through `lo`, which is the one for
/// nowhere).
fn has_default_route(v4: &str, v6: &str) -> bool {
    let four = v4.lines().skip(1).any(|line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        matches!(f[..], [device, "00000000", _, _, _, _, _, "00000000", ..] if device != "lo")
    });
    let six = v6.lines().any(|line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        f.len() >= 10 && f[0].bytes().all(|b| b == b'0') && f[1] == "00" && f[9] != "lo"
    });
    four || six
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    fn server(answers: Vec<String>) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for a in answers {
                let Ok((mut s, _)) = l.accept() else { return };
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                if let Some(wait) = a.strip_prefix("WAIT ") {
                    let (secs, rest) = wait.split_once(' ').unwrap();
                    let _ = s.write_all(rest.as_bytes());
                    std::thread::sleep(Duration::from_millis(secs.parse().unwrap()));
                    continue;
                }
                let _ = s.write_all(a.as_bytes());
            }
        });
        at
    }

    fn answer(status: &str, headers: &str, body: &str) -> String {
        format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}", body.len())
    }

    #[test]
    fn errors_are_said_as_before() {
        let e = get("http://127.0.0.1:9/abc.narinfo").call().unwrap_err();
        assert!(e.to_string().starts_with("http://127.0.0.1:9/abc.narinfo: Connection Failed: Connect error: Connection refused"), "{e}");
        assert!(matches!(&e, Error::Transport(t) if t.kind() == ErrorKind::ConnectionFailed));
        let io = std::error::Error::source(&e).and_then(|s| s.downcast_ref::<io::Error>()).unwrap();
        assert_eq!(io.kind(), io::ErrorKind::ConnectionRefused);

        let e = get("http://no-such-host.invalid/x").call().unwrap_err();
        assert!(matches!(&e, Error::Transport(t) if t.kind() == ErrorKind::Dns), "{e}");
        assert!(e.to_string().starts_with("http://no-such-host.invalid/x: Dns Failed: resolve dns name 'no-such-host.invalid:80'"), "{e}");

        let at = server(vec![answer("404 Not Found", "", "no such thing")]);
        match get(&format!("{at}/gone")).call() {
            Err(e @ Error::Status(404, _)) => {
                assert_eq!(e.to_string(), format!("{at}/gone: status code 404"));
                let Error::Status(_, r) = e else { unreachable!() };
                assert_eq!(r.into_string().unwrap(), "no such thing");
            }
            _ => panic!("not a 404"),
        }
    }

    #[test]
    fn answers_redirects_and_headers() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let to = format!("{at}/there");
        std::thread::spawn(move || {
            for a in [answer("302 Found", &format!("Location: {to}\r\n"), ""), answer("200 OK", "X-Thing: yes\r\n", "hello")] {
                let (mut s, _) = l.accept().unwrap();
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                s.write_all(a.as_bytes()).unwrap();
            }
        });
        let r = get(&format!("{at}/here")).call().unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(r.get_url(), format!("{at}/there"));
        assert_eq!(r.header("x-thing"), Some("yes"));
        assert_eq!(r.header("Content-Length"), Some("5"));
        assert_eq!(r.into_string().unwrap(), "hello");
    }

    #[test]
    fn a_read_that_waits_too_long_times_out() {
        let at = server(vec!["WAIT 3000 HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc".to_string()]);
        let agent = AgentBuilder::new().timeout_read(Duration::from_secs(1)).build();
        let mut data = Vec::new();
        let e = agent.get(&at).call().unwrap().into_reader().read_to_end(&mut data).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        let at = server(vec!["WAIT 3000 ".to_string()]);
        let e = agent.get(&at).call().unwrap_err();
        assert!(e.to_string().contains("timed out"), "{e}");
        let io = std::error::Error::source(&e).and_then(|s| s.downcast_ref::<io::Error>()).unwrap();
        assert_eq!(io.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn what_a_request_sends() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let asked = std::thread::spawn(move || {
            let mut said = Vec::new();
            for _ in 0..4 {
                let (mut s, _) = l.accept().unwrap();
                s.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
                let mut got = Vec::new();
                let mut buf = [0u8; 4096];
                while let Ok(n @ 1..) = s.read(&mut buf) {
                    got.extend_from_slice(&buf[..n]);
                }
                said.push(String::from_utf8_lossy(&got).to_lowercase());
                s.write_all(answer("200 OK", "", "").as_bytes()).unwrap();
            }
            said
        });
        let agent = AgentBuilder::new().user_agent("nami/1.2.3").build();
        agent.get(&format!("{at}/a")).set("Range", "bytes=0-9").call().unwrap();
        agent.post(&format!("{at}/b")).set("Content-Type", "application/json").send_string("{}").unwrap();
        agent.get(&format!("{at}/c")).set("User-Agent", "curl/8.7.1").call().unwrap();
        get(&format!("{at}/d")).call().unwrap();
        let said = asked.join().unwrap();
        assert!(said[0].starts_with("get /a http/1.1\r\n") && said[0].contains("\r\nuser-agent: nami/1.2.3\r\n") && said[0].contains("\r\nrange: bytes=0-9\r\n"), "{}", said[0]);
        assert!(!said[0].contains("accept-encoding"), "{}", said[0]);
        assert!(said[1].starts_with("post /b http/1.1\r\n") && said[1].contains("\r\ncontent-type: application/json\r\n") && said[1].contains("\r\ncontent-length: 2\r\n") && said[1].ends_with("\r\n\r\n{}"), "{}", said[1]);
        assert!(said[2].contains("\r\nuser-agent: curl/8.7.1\r\n") && said[2].matches("user-agent").count() == 1, "{}", said[2]);
        assert!(said[3].contains(&format!("\r\nuser-agent: {}\r\n", default_user_agent())) && !said[3].contains("ureq"), "{}", said[3]);
        assert!(default_user_agent().starts_with(concat!(env!("CARGO_PKG_NAME"), "/")));
    }

    #[test]
    fn no_proxy_from_the_environment() {
        assert!(shared().0.config().proxy().is_none());
        assert_eq!(shared().0.config().max_redirects(), 5);
    }

    #[test]
    fn a_url_with_a_space_is_escaped() {
        assert_eq!(parse("https://x.org/a b/c\"d").unwrap().to_string(), "https://x.org/a%20b/c%22d");
        assert_eq!(parse("https://x.org/a%20b?q=1").unwrap().to_string(), "https://x.org/a%20b?q=1");
    }
    #[test]
    fn a_way_out_is_a_default_route_not_through_loopback() {
        let head = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n";
        let wifi = format!("{head}wlan0\t00000000\t0102A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\nwlan0\t0002A8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n");
        assert!(has_default_route(&wifi, ""));
        // Only the local network's: no way out.
        let local = format!("{head}wlan0\t0002A8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n");
        assert!(!has_default_route(&local, ""));
        assert!(!has_default_route(head, ""));
        // IPv6's ::/0, and the one for nowhere through lo.
        let six = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 fe800000000000000000000000000001 00000400 00000001 00000000 00000003 enp1s0\n";
        assert!(has_default_route(head, six));
        let nowhere = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 00000000000000000000000000000000 ffffffff 00000001 00000000 00200200 lo\n";
        assert!(!has_default_route(head, nowhere));
    }
}
