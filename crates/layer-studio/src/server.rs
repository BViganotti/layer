//! Loopback HTTP/1.1 and SSE server for the Studio.
//!
//! Binding is restricted to 127.0.0.1. Every route requires the random bearer
//! token (header, cookie, or initial query token). Requests, headers, bodies,
//! JSON depth and job sizes are bounded. Static assets are compiled into the
//! binary. No filesystem serves user content.

use crate::assets;
use crate::json::{self, Limits as JsonLimits, Value};
use layer_engine::job::{Analysis, SliceJob};
use layer_engine::{run_job_with_progress, MeshStats, SliceSettings};
use layer_gcode::parser::Program;
use layer_gcode::profile::{MaterialProfile, PrinterProfile};
use layer_gcode::sim::Simulation;
use layer_geom::vec::Vec2;
use layer_geom::Aabb;
use layer_mesh::repair::health;
use layer_mesh::shapes::{calibration_stack, demo_bracket, demo_knob};
use layer_mesh::{encode_obj, encode_stl_binary, load_mesh_named, LoadLimits, Mesh, MeshFormat};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const MAX_REQUEST_LINE: usize = 4096;
const MAX_HEADER_LINE: usize = 8192;
const MAX_HEADERS: usize = 80;
const MAX_SSE_CLIENTS: usize = 16;
const MAX_UI_TRIANGLES: usize = 40_000;

/// Server configuration.
#[derive(Debug, Clone)]
pub struct StudioConfig {
    pub port: u16,
    /// Fixed token for tests; production should leave this `None`.
    pub token: Option<String>,
    pub max_body: usize,
    pub max_connections: usize,
}

impl Default for StudioConfig {
    fn default() -> Self {
        StudioConfig {
            port: 0,
            token: None,
            max_body: 64 * 1024 * 1024,
            max_connections: 32,
        }
    }
}

/// A running server. Dropping the handle signals the accept loop to stop.
pub struct StudioHandle {
    pub addr: SocketAddr,
    pub token: String,
    shutdown: Arc<AtomicBool>,
    join: Option<thread::JoinHandle<()>>,
}

impl StudioHandle {
    pub fn url(&self) -> String {
        format!(
            "http://127.0.0.1:{}/?token={}",
            self.addr.port(),
            self.token
        )
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }
}

impl Drop for StudioHandle {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Ok(stream) = TcpStream::connect_timeout(&self.addr, Duration::from_millis(80)) {
            drop(stream);
        }
        if let Some(t) = self.join.take() {
            let _ = t.join();
        }
    }
}

/// Start the Studio on 127.0.0.1. Port 0 requests an ephemeral port.
pub fn start(config: StudioConfig) -> io::Result<StudioHandle> {
    let token = config.token.unwrap_or_else(generate_token);
    let listener = TcpListener::bind(("127.0.0.1", config.port))?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?;
    let state = Arc::new(Mutex::new(AppState::new()));
    let bus = Arc::new(EventBus::new());
    let shutdown = Arc::new(AtomicBool::new(false));
    let active = Arc::new(AtomicUsize::new(0));
    let max_connections = config.max_connections.max(2);
    let max_body = config.max_body.max(1024);
    let ttoken = token.clone();
    let tshutdown = shutdown.clone();
    let tstate = state.clone();
    let tbus = bus.clone();
    let join = thread::Builder::new()
        .name("layer-http".into())
        .spawn(move || {
            while !tshutdown.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _peer)) => {
                        let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                        if now > max_connections {
                            active.fetch_sub(1, Ordering::SeqCst);
                            let mut s = stream;
                            let _ = write_simple(
                                &mut s,
                                503,
                                "Service Unavailable",
                                "text/plain; charset=utf-8",
                                b"too many connections\n",
                            );
                            continue;
                        }
                        let token = ttoken.clone();
                        let state = tstate.clone();
                        let bus = tbus.clone();
                        let shutdown = tshutdown.clone();
                        let active2 = active.clone();
                        let _ = thread::Builder::new()
                            .name("layer-conn".into())
                            .spawn(move || {
                                let _ = handle_connection(
                                    stream, &token, state, bus, shutdown, max_body,
                                );
                                active2.fetch_sub(1, Ordering::SeqCst);
                            });
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(8));
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => thread::sleep(Duration::from_millis(20)),
                }
            }
        })?;
    Ok(StudioHandle {
        addr,
        token,
        shutdown,
        join: Some(join),
    })
}

fn generate_token() -> String {
    let mut bytes = [0u8; 16];
    let mut ok = false;
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        ok = f.read_exact(&mut bytes).is_ok();
    }
    if !ok {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x1234_5678);
        let seed = now ^ ((std::process::id() as u64) << 32) ^ 0x9e37_79b9_7f4a_7c15;
        let mut rng = layer_geom::Rng::new(seed);
        for chunk in bytes.chunks_mut(8) {
            let v = rng.next_u64().to_le_bytes();
            for (a, b) in chunk.iter_mut().zip(v.iter()) {
                *a = *b;
            }
        }
    }
    let mut out = String::with_capacity(32);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Idle,
    Loaded,
    Slicing,
    Ready,
    Error,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Idle => "idle",
            Status::Loaded => "loaded",
            Status::Slicing => "slicing",
            Status::Ready => "ready",
            Status::Error => "error",
        }
    }
}

struct MeshInfo {
    name: String,
    format: MeshFormat,
    bytes: usize,
    mesh: Mesh,
    watertight: bool,
    manifold: bool,
    volume: f64,
    bounds: Aabb,
}

impl MeshInfo {
    fn new(name: String, format: MeshFormat, bytes: usize, mesh: Mesh) -> MeshInfo {
        let h = health(&mesh);
        MeshInfo {
            name,
            format,
            bytes,
            bounds: mesh.bounds(),
            watertight: h.watertight,
            manifold: h.manifold,
            volume: mesh.volume(),
            mesh,
        }
    }
}

struct AppState {
    mesh: Option<Arc<MeshInfo>>,
    settings: SliceSettings,
    job: Option<Arc<SliceJob>>,
    status: Status,
    progress: u8,
    message: String,
    error: Option<String>,
    generation: u64,
}

impl AppState {
    fn new() -> AppState {
        AppState {
            mesh: None,
            settings: SliceSettings::default(),
            job: None,
            status: Status::Idle,
            progress: 0,
            message: String::new(),
            error: None,
            generation: 0,
        }
    }
}

struct EventBus {
    clients: Mutex<Vec<(u64, Sender<String>)>>,
    next_id: Mutex<u64>,
}

impl EventBus {
    fn new() -> EventBus {
        EventBus {
            clients: Mutex::new(Vec::new()),
            next_id: Mutex::new(1),
        }
    }

    fn subscribe(&self) -> Option<(u64, Receiver<String>)> {
        let mut id = self.next_id.lock().ok()?;
        let my = *id;
        *id += 1;
        let mut clients = self.clients.lock().ok()?;
        if clients.len() >= MAX_SSE_CLIENTS {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        clients.push((my, tx));
        Some((my, rx))
    }

    fn unsubscribe(&self, id: u64) {
        if let Ok(mut c) = self.clients.lock() {
            c.retain(|(cid, _)| *cid != id);
        }
    }

    fn broadcast(&self, msg: &str) {
        if let Ok(mut c) = self.clients.lock() {
            c.retain(|(_, tx)| tx.send(msg.to_string()).is_ok());
        }
    }
}

// ---------------------------------------------------------------------------
// HTTP request parsing
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Request {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    head_only: bool,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn query_get(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn cookie(&self, name: &str) -> Option<&str> {
        let raw = self.header("cookie")?;
        for part in raw.split(';') {
            let part = part.trim();
            if let Some((k, v)) = part.split_once('=') {
                if k.trim() == name {
                    return Some(v.trim());
                }
            }
        }
        None
    }
}

#[derive(Debug)]
struct HttpError {
    code: u16,
    _reason: &'static str,
    message: String,
}

impl HttpError {
    fn new(code: u16, reason: &'static str, message: impl Into<String>) -> HttpError {
        HttpError {
            code,
            _reason: reason,
            message: message.into(),
        }
    }
}

fn read_line_bounded<R: BufRead>(r: &mut R, limit: usize) -> Result<String, HttpError> {
    let mut out: Vec<u8> = Vec::new();
    loop {
        let buf = r
            .fill_buf()
            .map_err(|_| HttpError::new(400, "Bad Request", "read error"))?;
        if buf.is_empty() {
            break;
        }
        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            out.extend_from_slice(&buf[..=pos]);
            r.consume(pos + 1);
            break;
        }
        let n = buf.len();
        out.extend_from_slice(buf);
        r.consume(n);
        if out.len() > limit {
            return Err(HttpError::new(414, "URI Too Long", "request line too long"));
        }
    }
    if out.len() > limit {
        return Err(HttpError::new(
            431,
            "Request Header Fields Too Large",
            "header too long",
        ));
    }
    while out.last() == Some(&b'\n') || out.last() == Some(&b'\r') {
        out.pop();
    }
    String::from_utf8(out).map_err(|_| HttpError::new(400, "Bad Request", "request is not UTF-8"))
}

fn parse_request(reader: &mut BufReader<TcpStream>, max_body: usize) -> Result<Request, HttpError> {
    let line = read_line_bounded(reader, MAX_REQUEST_LINE)?;
    if line.is_empty() {
        return Err(HttpError::new(400, "Bad Request", "empty request"));
    }
    let parts: Vec<&str> = line.split_ascii_whitespace().collect();
    if parts.len() != 3 {
        return Err(HttpError::new(400, "Bad Request", "malformed request line"));
    }
    let method = parts[0].to_ascii_uppercase();
    if !matches!(method.as_str(), "GET" | "HEAD" | "POST") {
        return Err(HttpError::new(
            405,
            "Method Not Allowed",
            "method not allowed",
        ));
    }
    let target = parts[1];
    if target.len() > MAX_REQUEST_LINE || !parts[2].starts_with("HTTP/1.") {
        return Err(HttpError::new(400, "Bad Request", "bad target or version"));
    }
    let (path, query) = parse_target(target)?;
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut host_seen = false;
    let mut length_seen = false;
    loop {
        let h = read_line_bounded(reader, MAX_HEADER_LINE)?;
        if h.is_empty() {
            break;
        }
        if headers.len() >= MAX_HEADERS {
            return Err(HttpError::new(
                431,
                "Request Header Fields Too Large",
                "too many headers",
            ));
        }
        let (name, value) = h
            .split_once(':')
            .ok_or_else(|| HttpError::new(400, "Bad Request", "malformed header"))?;
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim().to_string();
        if name.is_empty() || name.len() > 64 || value.len() > MAX_HEADER_LINE {
            return Err(HttpError::new(400, "Bad Request", "invalid header"));
        }
        if name == "host" {
            if host_seen {
                return Err(HttpError::new(400, "Bad Request", "duplicate Host"));
            }
            host_seen = true;
        }
        if name == "content-length" {
            if length_seen {
                return Err(HttpError::new(
                    400,
                    "Bad Request",
                    "duplicate Content-Length",
                ));
            }
            length_seen = true;
        }
        headers.push((name, value));
    }
    if !host_seen {
        return Err(HttpError::new(400, "Bad Request", "missing Host"));
    }
    if let Some(te) = headers.iter().find(|(k, _)| k == "transfer-encoding") {
        return Err(HttpError::new(
            400,
            "Bad Request",
            format!("unsupported transfer encoding: {}", te.1),
        ));
    }
    let mut body_len = 0usize;
    if let Some((_, v)) = headers.iter().find(|(k, _)| k == "content-length") {
        body_len = v
            .parse::<usize>()
            .map_err(|_| HttpError::new(400, "Bad Request", "invalid Content-Length"))?;
        if body_len > max_body {
            return Err(HttpError::new(
                413,
                "Payload Too Large",
                format!("body exceeds {} bytes", max_body),
            ));
        }
    }
    if method == "POST" && body_len > 0 {
        if let Some(expect) = headers.iter().find(|(k, _)| k == "expect") {
            if expect.1.eq_ignore_ascii_case("100-continue") {
                let _ = reader.get_mut().write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
            }
        }
    }
    let mut body = Vec::with_capacity(body_len.min(1024 * 1024));
    if body_len > 0 {
        reader
            .get_mut()
            .set_read_timeout(Some(Duration::from_secs(10)))
            .ok();
        body.resize(body_len, 0);
        reader
            .read_exact(&mut body)
            .map_err(|_| HttpError::new(400, "Bad Request", "truncated body"))?;
    }
    let head_only = method == "HEAD";
    let method = if head_only { "GET".to_string() } else { method };
    Ok(Request {
        method,
        path,
        query,
        headers,
        body,
        head_only,
    })
}

fn parse_target(target: &str) -> Result<(String, Vec<(String, String)>), HttpError> {
    if !target.starts_with('/') {
        return Err(HttpError::new(
            400,
            "Bad Request",
            "target must be an absolute path",
        ));
    }
    let (path, q) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };
    if path.len() > MAX_REQUEST_LINE || path.contains('\0') {
        return Err(HttpError::new(400, "Bad Request", "invalid path"));
    }
    let mut query = Vec::new();
    if !q.is_empty() {
        if q.len() > 2048 {
            return Err(HttpError::new(414, "URI Too Long", "query too long"));
        }
        for pair in q.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            if query.len() >= 32 {
                return Err(HttpError::new(
                    400,
                    "Bad Request",
                    "too many query parameters",
                ));
            }
            query.push((percent_decode(k)?, percent_decode(v)?));
        }
    }
    Ok((path.to_string(), query))
}

fn percent_decode(s: &str) -> Result<String, HttpError> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                if i + 2 >= bytes.len() {
                    return Err(HttpError::new(400, "Bad Request", "invalid escape"));
                }
                let hi = hex(bytes[i + 1])
                    .ok_or_else(|| HttpError::new(400, "Bad Request", "invalid escape"))?;
                let lo = hex(bytes[i + 2])
                    .ok_or_else(|| HttpError::new(400, "Bad Request", "invalid escape"))?;
                out.push(hi * 16 + lo);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).map_err(|_| HttpError::new(400, "Bad Request", "invalid UTF-8 escape"))
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Responses
// ---------------------------------------------------------------------------

fn security_headers(extra: &mut Vec<(String, String)>) {
    extra.push(("X-Content-Type-Options".into(), "nosniff".into()));
    extra.push(("Referrer-Policy".into(), "no-referrer".into()));
    extra.push(("X-Frame-Options".into(), "DENY".into()));
    extra.push((
        "Content-Security-Policy".into(),
        "default-src 'self'; img-src 'self' data:; style-src 'self'; script-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'".into(),
    ));
}

fn write_response(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
    extra: Vec<(String, String)>,
    head_only: bool,
) -> io::Result<()> {
    let mut headers = vec![
        ("Content-Type".to_string(), content_type.to_string()),
        ("Content-Length".to_string(), body.len().to_string()),
        ("Cache-Control".to_string(), "no-store".to_string()),
        ("Connection".to_string(), "close".to_string()),
    ];
    headers.extend(extra);
    security_headers(&mut headers);
    let mut out = Vec::with_capacity(body.len() + 256);
    out.extend_from_slice(format!("HTTP/1.1 {code} {reason}\r\n").as_bytes());
    for (k, v) in headers {
        out.extend_from_slice(k.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(v.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");
    if !head_only {
        out.extend_from_slice(body);
    }
    stream.write_all(&out)?;
    stream.flush()
}

fn write_simple(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) -> io::Result<()> {
    write_response(stream, code, reason, content_type, body, Vec::new(), false)
}

fn send_json(stream: &mut TcpStream, code: u16, value: &Value, head: bool) -> io::Result<()> {
    let body = value.to_json();
    write_response(
        stream,
        code,
        reason(code),
        "application/json; charset=utf-8",
        body.as_bytes(),
        Vec::new(),
        head,
    )
}

fn send_error(stream: &mut TcpStream, code: u16, message: &str) -> io::Result<()> {
    let v = object(vec![("error", Value::from(message))]);
    send_json(stream, code, &v, false)
}

fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        303 => "See Other",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

// ---------------------------------------------------------------------------
// Routing
// ---------------------------------------------------------------------------

fn host_allowed(req: &Request) -> bool {
    let host = match req.header("host") {
        Some(h) => h,
        None => return false,
    };
    let host = host.to_ascii_lowercase();
    let bare = host.split(':').next().unwrap_or("");
    matches!(bare, "127.0.0.1" | "localhost" | "[::1]")
}

fn token_ok(req: &Request, token: &str) -> bool {
    req.header("x-layer-token")
        .map(|v| v == token)
        .unwrap_or(false)
        || req
            .cookie("layer_token")
            .map(|v| v == token)
            .unwrap_or(false)
        || req.query_get("token").map(|v| v == token).unwrap_or(false)
}

fn cookie_ok(req: &Request, token: &str) -> bool {
    req.cookie("layer_token")
        .map(|v| v == token)
        .unwrap_or(false)
}

fn handle_connection(
    stream: TcpStream,
    token: &str,
    state: Arc<Mutex<AppState>>,
    bus: Arc<EventBus>,
    shutdown: Arc<AtomicBool>,
    max_body: usize,
) -> io::Result<()> {
    let mut stream = stream;
    // On BSD/macOS an accepted socket can inherit the listener's non-blocking
    // flag; force blocking I/O so large G-code responses are written in full.
    let _ = stream.set_nonblocking(false);
    stream.set_read_timeout(Some(Duration::from_secs(8))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(60))).ok();
    stream.set_nodelay(true).ok();
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(e) => return Err(e),
    });
    let req = match parse_request(&mut reader, max_body) {
        Ok(r) => r,
        Err(e) => {
            let _ = send_error(&mut stream, e.code, &e.message);
            return Ok(());
        }
    };
    drop(reader);
    if !host_allowed(&req) {
        let _ = send_error(&mut stream, 400, "Host must be 127.0.0.1 or localhost");
        return Ok(());
    }
    if !token_ok(&req, token) {
        if req.path.starts_with("/api/") {
            let _ = send_error(&mut stream, 401, "authorization token required");
        } else {
            let _ = write_simple(
                &mut stream,
                401,
                "Unauthorized",
                "text/plain; charset=utf-8",
                b"Layer: authorization required. Open the URL printed by the launcher.\n",
            );
        }
        return Ok(());
    }
    // The initial browser navigation carries ?token=; set the cookie so asset
    // requests can load without the token in each URL.
    if req.path == "/" && req.query_get("token").is_some() && !cookie_ok(&req, token) {
        let cookie = format!("layer_token={token}; HttpOnly; SameSite=Strict; Path=/");
        let _ = write_response(
            &mut stream,
            303,
            "See Other",
            "text/plain; charset=utf-8",
            b"",
            vec![
                ("Location".into(), "/".into()),
                ("Set-Cookie".into(), cookie),
            ],
            false,
        );
        return Ok(());
    }
    if req.path == "/api/events" {
        if req.method != "GET" {
            let _ = send_error(&mut stream, 405, "SSE requires GET");
            return Ok(());
        }
        return serve_events(stream, &state, &bus, shutdown);
    }
    route(&mut stream, &req, &state, &bus);
    Ok(())
}

fn route(stream: &mut TcpStream, req: &Request, state: &Arc<Mutex<AppState>>, bus: &Arc<EventBus>) {
    let method = req.method.as_str();
    let path = req.path.as_str();
    if !path.starts_with("/api/") {
        if method != "GET" {
            let _ = send_error(stream, 405, "only GET is supported for assets");
            return;
        }
        match assets::get(path) {
            Some(a) => {
                let _ = write_response(
                    stream,
                    200,
                    "OK",
                    a.mime,
                    a.bytes,
                    Vec::new(),
                    req.head_only,
                );
            }
            None => {
                let _ = send_error(stream, 404, "not found");
            }
        }
        return;
    }

    match (method, path) {
        ("GET", "/api/status") | ("HEAD", "/api/status") => {
            let guard = lock(state);
            let v = status_value(&guard);
            let _ = send_json(stream, 200, &v, req.head_only);
        }
        ("GET", "/api/profiles") => {
            let _ = send_json(stream, 200, &profiles_value(), req.head_only);
        }
        ("POST", "/api/settings") => match parse_settings_body(req) {
            Ok(v) => {
                let mut guard = lock(state);
                match merge_settings(&guard.settings, &v) {
                    Ok(s) => {
                        guard.settings = s;
                        guard.message = "settings updated".into();
                        let out = object(vec![("settings", settings_value(&guard.settings))]);
                        drop(guard);
                        broadcast_status(state, bus);
                        let _ = send_json(stream, 200, &out, false);
                    }
                    Err(e) => {
                        drop(guard);
                        let _ = send_error(stream, 400, &e);
                    }
                }
            }
            Err(e) => {
                let _ = send_error(stream, 400, &e);
            }
        },
        ("POST", "/api/mesh") => {
            let name = req
                .query_get("name")
                .unwrap_or("upload")
                .chars()
                .filter(|c| !c.is_control())
                .take(90)
                .collect::<String>();
            if req.body.is_empty() {
                let _ = send_error(stream, 400, "empty mesh body");
                return;
            }
            {
                let g = lock(state);
                if g.status == Status::Slicing {
                    drop(g);
                    let _ = send_error(stream, 409, "a slice is already running");
                    return;
                }
            }
            let limits = LoadLimits {
                max_bytes: req.body.len().min(64 * 1024 * 1024),
                max_triangles: 1_500_000,
                ..Default::default()
            };
            match load_mesh_named(&name, &req.body, limits) {
                Ok((mesh, format)) => {
                    let info = Arc::new(MeshInfo::new(
                        if name.is_empty() {
                            "upload".into()
                        } else {
                            name
                        },
                        format,
                        req.body.len(),
                        mesh,
                    ));
                    let mut g = lock(state);
                    g.mesh = Some(info.clone());
                    g.job = None;
                    g.generation += 1;
                    g.status = Status::Loaded;
                    g.progress = 0;
                    g.message = "model loaded".into();
                    g.error = None;
                    let out = mesh_summary(&info);
                    drop(g);
                    broadcast_status(state, bus);
                    let _ = send_json(stream, 200, &out, false);
                }
                Err(e) => {
                    let _ = send_error(stream, 400, &format!("could not load mesh: {e}"));
                }
            }
        }
        ("POST", "/api/slice") => {
            let (mesh, settings) = {
                let g = lock(state);
                if g.status == Status::Slicing {
                    drop(g);
                    let _ = send_error(stream, 409, "a slice is already running");
                    return;
                }
                let Some(m) = g.mesh.clone() else {
                    drop(g);
                    let _ = send_error(stream, 409, "load a mesh first");
                    return;
                };
                (m, g.settings)
            };
            start_job(state, bus, mesh.mesh.clone(), settings);
            let guard = lock(state);
            let v = status_value(&guard);
            drop(guard);
            let _ = send_json(stream, 200, &v, false);
        }
        ("POST", "/api/demo") => {
            let which = req
                .query_get("which")
                .unwrap_or("bracket")
                .to_ascii_lowercase();
            let mesh = match which.as_str() {
                "knob" => demo_knob(16.0, 26.0),
                "stack" => calibration_stack(),
                _ => demo_bracket(30.0, 20.0, 30.0, 8.0),
            };
            let format = MeshFormat::StlBinary;
            let info = Arc::new(MeshInfo::new(format!("demo-{which}"), format, 0, mesh));
            let mut settings = {
                let g = lock(state);
                if g.status == Status::Slicing {
                    drop(g);
                    let _ = send_error(stream, 409, "a slice is already running");
                    return;
                }
                g.settings
            };
            if !settings.validate().is_ok() {
                settings = SliceSettings::for_printer(settings.printer);
            }
            settings.layer_height = settings.layer_height.clamp(0.18, 0.3);
            settings.first_layer_height = settings.layer_height;
            settings.wall_count = settings.wall_count.max(2);
            settings.top_layers = settings.top_layers.max(2);
            settings.bottom_layers = settings.bottom_layers.max(2);
            settings.infill_density = settings.infill_density.clamp(0.1, 0.25);
            settings.infill_pattern = layer_fill::infill::InfillPattern::Lines;
            settings.support_enabled = which != "knob";
            settings.support_angle_deg = 55.0;
            settings.skirt_loops = settings.skirt_loops.max(1);
            settings.brim_width = 0.0;
            settings.center_on_bed = true;
            if settings.validate().is_err() {
                settings = SliceSettings::default();
            }
            {
                let mut g = lock(state);
                g.mesh = Some(info.clone());
                g.job = None;
                g.generation += 1;
                g.settings = settings;
                g.error = None;
            }
            start_job(state, bus, info.mesh.clone(), settings);
            let guard = lock(state);
            let v = status_value(&guard);
            drop(guard);
            let _ = send_json(stream, 200, &v, false);
        }
        ("GET", "/api/mesh") | ("HEAD", "/api/mesh") => {
            let g = lock(state);
            let mesh = if let Some(job) = &g.job {
                Some(&job.mesh)
            } else {
                g.mesh.as_ref().map(|m| &m.mesh)
            };
            let Some(mesh) = mesh else {
                drop(g);
                let _ = send_error(stream, 404, "no mesh loaded");
                return;
            };
            let v = mesh_geometry_value(mesh);
            drop(g);
            let _ = send_json(stream, 200, &v, req.head_only);
        }
        ("GET", "/api/stats") | ("HEAD", "/api/stats") => {
            let g = lock(state);
            let Some(job) = &g.job else {
                drop(g);
                let _ = send_error(stream, 404, "no slice job");
                return;
            };
            let v = stats_value(job);
            drop(g);
            let _ = send_json(stream, 200, &v, req.head_only);
        }
        ("GET", "/api/layers") | ("HEAD", "/api/layers") => {
            let g = lock(state);
            let Some(job) = &g.job else {
                drop(g);
                let _ = send_error(stream, 404, "no slice job");
                return;
            };
            let v = layers_value(job);
            drop(g);
            let _ = send_json(stream, 200, &v, req.head_only);
        }
        ("GET", "/api/layer") | ("HEAD", "/api/layer") => {
            let idx = match req.query_get("i").unwrap_or("0").parse::<usize>() {
                Ok(v) => v,
                Err(_) => {
                    let _ = send_error(stream, 400, "invalid layer index");
                    return;
                }
            };
            let g = lock(state);
            let Some(job) = &g.job else {
                drop(g);
                let _ = send_error(stream, 404, "no slice job");
                return;
            };
            if idx >= job.layers.len() {
                drop(g);
                let _ = send_error(stream, 404, "layer index out of range");
                return;
            }
            let v = layer_value(job, idx);
            drop(g);
            let _ = send_json(stream, 200, &v, req.head_only);
        }
        ("GET", "/api/export/stl") | ("HEAD", "/api/export/stl") => {
            let g = lock(state);
            let mesh = if let Some(job) = &g.job {
                Some(&job.mesh)
            } else {
                g.mesh.as_ref().map(|m| &m.mesh)
            };
            let Some(mesh) = mesh else {
                drop(g);
                let _ = send_error(stream, 404, "no mesh loaded");
                return;
            };
            let body = encode_stl_binary(mesh);
            drop(g);
            let _ = write_response(
                stream,
                200,
                "OK",
                "model/stl",
                &body,
                vec![(
                    "Content-Disposition".into(),
                    "attachment; filename=layer-model.stl".into(),
                )],
                req.head_only,
            );
        }
        ("GET", "/api/export/obj") | ("HEAD", "/api/export/obj") => {
            let g = lock(state);
            let mesh = if let Some(job) = &g.job {
                Some(&job.mesh)
            } else {
                g.mesh.as_ref().map(|m| &m.mesh)
            };
            let Some(mesh) = mesh else {
                drop(g);
                let _ = send_error(stream, 404, "no mesh loaded");
                return;
            };
            let body = encode_obj(mesh);
            drop(g);
            let _ = write_response(
                stream,
                200,
                "OK",
                "model/obj; charset=utf-8",
                body.as_bytes(),
                vec![(
                    "Content-Disposition".into(),
                    "attachment; filename=layer-model.obj".into(),
                )],
                req.head_only,
            );
        }
        ("GET", "/api/gcode") | ("HEAD", "/api/gcode") => {
            let g = lock(state);
            let Some(job) = &g.job else {
                drop(g);
                let _ = send_error(stream, 404, "no slice job");
                return;
            };
            let download = req.query_get("download").is_some();
            let mut extra = Vec::new();
            if download {
                extra.push((
                    "Content-Disposition".into(),
                    "attachment; filename=layer-print.gcode".into(),
                ));
            }
            if let Err(e) = write_response(
                stream,
                200,
                "OK",
                "text/plain; charset=utf-8",
                job.gcode.as_bytes(),
                extra,
                req.head_only,
            ) {
                eprintln!("layer: gcode response error: {e}");
            }
        }
        _ => {
            let _ = send_error(stream, 404, "unknown endpoint");
        }
    }
}

fn lock(state: &Arc<Mutex<AppState>>) -> std::sync::MutexGuard<'_, AppState> {
    match state.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

// ---------------------------------------------------------------------------
// Job execution and events
// ---------------------------------------------------------------------------

fn start_job(
    state: &Arc<Mutex<AppState>>,
    bus: &Arc<EventBus>,
    mesh: Mesh,
    settings: SliceSettings,
) {
    {
        let mut g = lock(state);
        g.status = Status::Slicing;
        g.progress = 1;
        g.message = "starting".into();
        g.error = None;
        g.job = None;
    }
    broadcast_status(state, bus);
    let state2 = state.clone();
    let bus2 = bus.clone();
    let _ = thread::Builder::new()
        .name("layer-job".into())
        .spawn(move || {
            let progress_state = state2.clone();
            let progress_bus = bus2.clone();
            let result = run_job_with_progress(mesh, settings, move |pct, msg| {
                {
                    let mut g = lock(&progress_state);
                    g.progress = pct.min(100);
                    g.message = msg.to_string();
                }
                broadcast_status(&progress_state, &progress_bus);
            });
            let mut g = lock(&state2);
            match result {
                Ok(job) => {
                    g.job = Some(Arc::new(job));
                    g.status = Status::Ready;
                    g.progress = 100;
                    g.message = "ready".into();
                    g.error = None;
                }
                Err(e) => {
                    g.status = Status::Error;
                    g.error = Some(e.to_string());
                    g.message = e.to_string();
                }
            }
            drop(g);
            broadcast_status(&state2, &bus2);
        });
}

fn broadcast_status(state: &Arc<Mutex<AppState>>, bus: &Arc<EventBus>) {
    let v = {
        let g = lock(state);
        let mut v = status_value(&g);
        if let Value::Object(ref mut o) = v {
            o.insert(0, ("type".into(), Value::from("status")));
        }
        v
    };
    bus.broadcast(&v.to_json());
}

fn serve_events(
    mut stream: TcpStream,
    state: &Arc<Mutex<AppState>>,
    bus: &Arc<EventBus>,
    shutdown: Arc<AtomicBool>,
) -> io::Result<()> {
    let Some((id, rx)) = bus.subscribe() else {
        return send_error(&mut stream, 503, "too many live-update clients");
    };
    stream.set_write_timeout(Some(Duration::from_secs(15))).ok();
    let head = "HTTP/1.1 200 OK\r\n\
                Content-Type: text/event-stream; charset=utf-8\r\n\
                Cache-Control: no-cache\r\n\
                Connection: keep-alive\r\n\
                Transfer-Encoding: chunked\r\n\
                X-Content-Type-Options: nosniff\r\n\
                \r\n";
    if stream.write_all(head.as_bytes()).is_err() {
        bus.unsubscribe(id);
        return Ok(());
    }
    let initial = {
        let g = lock(state);
        let mut v = status_value(&g);
        if let Value::Object(ref mut o) = v {
            o.insert(0, ("type".into(), Value::from("status")));
        }
        format!("data: {}\n\n", v.to_json())
    };
    if write_chunk(&mut stream, &initial).is_err() {
        bus.unsubscribe(id);
        return Ok(());
    }
    loop {
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(msg) => {
                let data = format!("data: {msg}\n\n");
                if write_chunk(&mut stream, &data).is_err() {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if write_chunk(&mut stream, ": ping\n\n").is_err() {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let _ = stream.write_all(b"0\r\n\r\n");
    bus.unsubscribe(id);
    Ok(())
}

fn write_chunk(stream: &mut TcpStream, data: &str) -> io::Result<()> {
    stream.write_all(format!("{:X}\r\n", data.len()).as_bytes())?;
    stream.write_all(data.as_bytes())?;
    stream.write_all(b"\r\n")?;
    stream.flush()
}

// ---------------------------------------------------------------------------
// JSON building
// ---------------------------------------------------------------------------

fn object(pairs: Vec<(&str, Value)>) -> Value {
    Value::Object(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn strings(v: &[String]) -> Value {
    Value::Array(v.iter().map(|s| Value::from(s.as_str())).collect())
}

fn bounds_value(b: &Aabb) -> Value {
    if b.is_empty() {
        return Value::Null;
    }
    object(vec![
        (
            "min",
            Value::Array(vec![
                Value::from(b.min.x),
                Value::from(b.min.y),
                Value::from(b.min.z),
            ]),
        ),
        (
            "max",
            Value::Array(vec![
                Value::from(b.max.x),
                Value::from(b.max.y),
                Value::from(b.max.z),
            ]),
        ),
    ])
}

fn settings_value(s: &SliceSettings) -> Value {
    object(vec![
        ("printerId", Value::from(s.printer.id)),
        ("layerHeight", Value::from(s.layer_height)),
        ("firstLayerHeight", Value::from(s.first_layer_height)),
        ("lineWidth", Value::from(s.line_width)),
        ("rotationXDeg", Value::from(s.rotation_x_deg)),
        ("rotationYDeg", Value::from(s.rotation_y_deg)),
        ("rotationZDeg", Value::from(s.rotation_z_deg)),
        ("scalePercent", Value::from(s.scale_percent)),
        ("wallCount", Value::from(s.wall_count)),
        ("topLayers", Value::from(s.top_layers)),
        ("bottomLayers", Value::from(s.bottom_layers)),
        ("infillDensity", Value::from(s.infill_density)),
        ("infillPattern", Value::from(s.infill_pattern.as_str())),
        ("infillAngleDeg", Value::from(s.infill_angle_deg)),
        ("supportEnabled", Value::from(s.support_enabled)),
        ("supportAngleDeg", Value::from(s.support_angle_deg)),
        ("supportDensity", Value::from(s.support_density)),
        ("supportMargin", Value::from(s.support_margin)),
        ("supportClearance", Value::from(s.support_clearance)),
        ("bridgeMaxSpan", Value::from(s.bridge_max_span)),
        ("skirtLoops", Value::from(s.skirt_loops)),
        ("skirtGap", Value::from(s.skirt_gap)),
        ("brimWidth", Value::from(s.brim_width)),
        ("perimeterSpeed", Value::from(s.perimeter_speed)),
        ("infillSpeed", Value::from(s.infill_speed)),
        ("supportSpeed", Value::from(s.support_speed)),
        ("travelSpeed", Value::from(s.travel_speed)),
        ("firstLayerSpeed", Value::from(s.first_layer_speed)),
        ("nozzleTemp", Value::from(s.nozzle_temp)),
        ("bedTemp", Value::from(s.bed_temp)),
        ("fanPercent", Value::from(s.fan_percent)),
        ("retractionLength", Value::from(s.retraction_length)),
        ("retractionSpeed", Value::from(s.retraction_speed)),
        ("centerOnBed", Value::from(s.center_on_bed)),
        ("optimizeTravel", Value::from(s.optimize_travel)),
        ("maxLayers", Value::from(s.max_layers)),
    ])
}

fn printer_value(p: &PrinterProfile) -> Value {
    object(vec![
        ("id", Value::from(p.id)),
        ("name", Value::from(p.name)),
        ("buildX", Value::from(p.build_x)),
        ("buildY", Value::from(p.build_y)),
        ("buildZ", Value::from(p.build_z)),
        ("nozzleDiameter", Value::from(p.nozzle_diameter)),
        ("filamentDiameter", Value::from(p.filament_diameter)),
        ("maxFeedrate", Value::from(p.max_feedrate)),
        ("maxAccel", Value::from(p.max_accel)),
        ("retractionLength", Value::from(p.retraction_length)),
        ("retractionSpeed", Value::from(p.retraction_speed)),
        ("nozzleTemp", Value::from(p.nozzle_temp)),
        ("bedTemp", Value::from(p.bed_temp)),
        ("fanPercent", Value::from(p.fan_percent)),
    ])
}

fn material_value(m: &MaterialProfile) -> Value {
    object(vec![
        ("id", Value::from(m.id)),
        ("name", Value::from(m.name)),
        ("nozzleTemp", Value::from(m.nozzle_temp)),
        ("bedTemp", Value::from(m.bed_temp)),
        ("fanPercent", Value::from(m.fan_percent)),
        ("density", Value::from(m.density)),
        ("maxVolumetricSpeed", Value::from(m.max_volumetric_speed)),
    ])
}

fn profiles_value() -> Value {
    object(vec![
        (
            "printers",
            Value::Array(PrinterProfile::all().iter().map(printer_value).collect()),
        ),
        (
            "materials",
            Value::Array(MaterialProfile::all().iter().map(material_value).collect()),
        ),
    ])
}

fn mesh_summary(info: &MeshInfo) -> Value {
    object(vec![
        ("name", Value::from(info.name.as_str())),
        ("format", Value::from(info.format.name())),
        ("bytes", Value::from(info.bytes)),
        ("triangles", Value::from(info.mesh.triangles.len())),
        ("vertices", Value::from(info.mesh.vertices.len())),
        ("watertight", Value::from(info.watertight)),
        ("manifold", Value::from(info.manifold)),
        ("volume", Value::from(info.volume)),
        ("bounds", bounds_value(&info.bounds)),
    ])
}

fn status_value(g: &AppState) -> Value {
    let job = g.job.as_ref().map(|j| {
        object(vec![
            ("layers", Value::from(j.layers.len())),
            ("timeS", Value::from(j.analysis.estimated_time_s)),
            ("filamentG", Value::from(j.analysis.filament_mass_g)),
            (
                "gcodeHash",
                Value::from(format!("{:016x}", j.analysis.gcode_hash)),
            ),
        ])
    });
    object(vec![
        ("status", Value::from(g.status.as_str())),
        ("progress", Value::from(g.progress)),
        ("message", Value::from(g.message.as_str())),
        (
            "error",
            match &g.error {
                Some(e) => Value::from(e.as_str()),
                None => Value::Null,
            },
        ),
        ("meshId", Value::from(g.generation)),
        ("hasJob", Value::from(g.job.is_some())),
        (
            "mesh",
            g.mesh
                .as_ref()
                .map(|m| mesh_summary(m))
                .unwrap_or(Value::Null),
        ),
        ("settings", settings_value(&g.settings)),
        ("job", job.unwrap_or(Value::Null)),
    ])
}

fn mesh_health_value(stats: &MeshStats) -> Value {
    object(vec![
        ("watertight", Value::from(stats.watertight)),
        ("manifold", Value::from(stats.manifold)),
        ("triangles", Value::from(stats.triangles)),
        ("vertices", Value::from(stats.vertices)),
        ("volume", Value::from(stats.volume)),
        ("surfaceArea", Value::from(stats.surface_area)),
        ("bounds", bounds_value(&stats.bounds)),
        ("inputTriangles", Value::from(stats.input_triangles)),
        ("inputVertices", Value::from(stats.input_vertices)),
    ])
}

fn analysis_value(a: &Analysis) -> Value {
    object(vec![
        ("layerCount", Value::from(a.layer_count)),
        ("heightMm", Value::from(a.height_mm)),
        ("meshVolume", Value::from(a.mesh_volume)),
        ("sliceVolume", Value::from(a.slice_volume)),
        ("extrusionVolume", Value::from(a.extrusion_volume)),
        ("volumeErrorPct", Value::from(a.volume_error_pct)),
        ("extrusionErrorPct", Value::from(a.extrusion_error_pct)),
        ("surfaceArea", Value::from(a.surface_area)),
        ("filamentLength", Value::from(a.filament_length)),
        ("filamentMassG", Value::from(a.filament_mass_g)),
        ("estimatedTimeS", Value::from(a.estimated_time_s)),
        ("extrusionTimeS", Value::from(a.extrusion_time_s)),
        ("travelTimeS", Value::from(a.travel_time_s)),
        ("travelLength", Value::from(a.travel_length)),
        ("extrusionPathLength", Value::from(a.extrusion_path_length)),
        ("pathCount", Value::from(a.path_count)),
        ("perimeterLength", Value::from(a.perimeter_length)),
        ("infillLength", Value::from(a.infill_length)),
        ("supportLength", Value::from(a.support_length)),
        ("supportVolume", Value::from(a.support_volume)),
        ("bridgeCount", Value::from(a.bridge_count)),
        ("gcodeBytes", Value::from(a.gcode_bytes)),
        ("gcodeLines", Value::from(a.gcode_lines)),
        ("gcodeHash", Value::from(format!("{:016x}", a.gcode_hash))),
        ("sliceHash", Value::from(format!("{:016x}", a.slice_hash))),
        ("outOfBounds", Value::from(a.out_of_bounds)),
        ("watertight", Value::from(a.watertight)),
        ("manifold", Value::from(a.manifold)),
        ("firstLayerTimeS", Value::from(a.first_layer_time_s)),
        ("longestLayerTimeS", Value::from(a.longest_layer_time_s)),
        ("bounds", bounds_value(&a.bounds)),
    ])
}

fn stats_value(job: &SliceJob) -> Value {
    object(vec![
        ("analysis", analysis_value(&job.analysis)),
        ("mesh", mesh_health_value(&job.mesh_stats)),
        (
            "meshInfo",
            object(vec![
                ("triangles", Value::from(job.mesh.triangles.len())),
                ("vertices", Value::from(job.mesh.vertices.len())),
                ("bounds", bounds_value(&job.mesh_stats.bounds)),
            ]),
        ),
        ("warnings", strings(&job.warnings)),
        ("settings", settings_value(&job.settings)),
        ("printer", printer_value(&job.settings.printer)),
        (
            "timing",
            object(vec![
                ("totalMs", Value::from(job.timing.total_ms)),
                ("sliceMs", Value::from(job.timing.repair_slice_ms)),
                ("fillMs", Value::from(job.timing.fill_ms)),
                ("gcodeMs", Value::from(job.timing.gcode_ms)),
                ("simulateMs", Value::from(job.timing.parse_simulate_ms)),
            ]),
        ),
        ("program", program_summary(&job.program)),
        ("simulation", simulation_summary(&job.simulation)),
    ])
}

fn program_summary(p: &Program) -> Value {
    object(vec![
        ("moves", Value::from(p.moves.len())),
        ("layers", Value::from(p.layer_heights.len())),
        ("unknownCommands", Value::from(p.unknown_commands)),
        ("warnings", strings(&p.warnings)),
    ])
}

fn simulation_summary(s: &Simulation) -> Value {
    object(vec![
        ("timeS", Value::from(s.total_time_s)),
        ("layerTimes", Value::from(s.layers.len())),
        ("outOfBounds", Value::from(s.out_of_bounds)),
        ("warnings", strings(&s.warnings)),
    ])
}

fn layers_value(job: &SliceJob) -> Value {
    let layers = job
        .layers
        .iter()
        .map(|l| {
            object(vec![
                ("index", Value::from(l.index)),
                ("z", Value::from(l.z)),
                ("area", Value::from(l.area)),
                ("pathCount", Value::from(l.paths.len())),
                ("perimeterLength", Value::from(l.perimeter_length)),
                ("infillLength", Value::from(l.infill_length)),
                ("supportLength", Value::from(l.support_length)),
                ("bridgeLength", Value::from(l.bridge_length)),
                ("solid", Value::from(l.solid)),
            ])
        })
        .collect();
    object(vec![
        ("count", Value::from(job.layers.len())),
        ("height", Value::from(job.analysis.height_mm)),
        ("layers", Value::Array(layers)),
    ])
}

fn round3(v: f64) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    (v * 1000.0).round() / 1000.0
}

fn point_value(p: Vec2) -> Value {
    Value::Array(vec![Value::from(round3(p.x)), Value::from(round3(p.y))])
}

fn points_value(points: &[Vec2]) -> Value {
    Value::Array(points.iter().map(|&p| point_value(p)).collect())
}

fn layer_value(job: &SliceJob, index: usize) -> Value {
    use layer_gcode::writer::PathRole;
    let jl = &job.layers[index];
    let ml = &job.model.layers[index];
    let contours: Vec<Value> = ml
        .contours
        .iter()
        .map(|c| {
            object(vec![
                ("points", points_value(&c.points)),
                ("hole", Value::from(c.is_hole())),
                ("area", Value::from(c.area)),
            ])
        })
        .collect();
    let mut budget = 400_000usize;
    let mut truncated = false;
    let mut paths = Vec::new();
    for p in &jl.paths {
        if budget < p.points.len() {
            truncated = true;
            break;
        }
        budget -= p.points.len();
        let role = match p.role {
            PathRole::Skirt => "skirt",
            PathRole::Brim => "brim",
            PathRole::Perimeter => "perimeter",
            PathRole::SolidInfill => "solid",
            PathRole::Infill => "infill",
            PathRole::Support => "support",
            PathRole::Bridge => "bridge",
        };
        paths.push(object(vec![
            ("role", Value::from(role)),
            ("points", points_value(&p.points)),
            ("closed", Value::from(p.closed)),
            ("width", Value::from(p.width)),
        ]));
    }
    object(vec![
        ("index", Value::from(index)),
        ("z", Value::from(ml.z)),
        ("zBottom", Value::from(ml.z_bottom)),
        ("zTop", Value::from(ml.z_top)),
        ("area", Value::from(jl.area)),
        ("solid", Value::from(jl.solid)),
        ("contours", Value::Array(contours)),
        ("paths", Value::Array(paths)),
        ("truncated", Value::from(truncated)),
    ])
}

fn mesh_geometry_value(mesh: &Mesh) -> Value {
    let stride = ((mesh.triangles.len() + MAX_UI_TRIANGLES - 1) / MAX_UI_TRIANGLES).max(1);
    let mut tris = Vec::with_capacity(mesh.triangles.len() / stride + 1);
    for (i, t) in mesh.triangles.iter().enumerate() {
        if i % stride != 0 {
            continue;
        }
        tris.push(Value::Array(vec![
            Value::from(t[0]),
            Value::from(t[1]),
            Value::from(t[2]),
        ]));
    }
    let vertices: Vec<Value> = mesh
        .vertices
        .iter()
        .map(|v| {
            Value::Array(vec![
                Value::from(round3(v.x)),
                Value::from(round3(v.y)),
                Value::from(round3(v.z)),
            ])
        })
        .collect();
    object(vec![
        ("vertices", Value::Array(vertices)),
        ("triangles", Value::Array(tris)),
        ("sampled", Value::from(stride > 1)),
        ("stride", Value::from(stride)),
        ("bounds", bounds_value(&mesh.bounds())),
    ])
}

// ---------------------------------------------------------------------------
// Settings JSON
// ---------------------------------------------------------------------------

fn parse_settings_body(req: &Request) -> Result<Value, String> {
    if req.body.len() > 512 * 1024 {
        return Err("settings body too large".into());
    }
    let text = std::str::from_utf8(&req.body).map_err(|_| "settings must be UTF-8")?;
    let limits = JsonLimits {
        max_input: 512 * 1024,
        ..Default::default()
    };
    json::parse_with(text, limits).map_err(|e| format!("invalid settings JSON: {e}"))
}

fn merge_settings(current: &SliceSettings, v: &Value) -> Result<SliceSettings, String> {
    let Value::Object(obj) = v else {
        return Err("settings must be a JSON object".into());
    };
    let find = |key: &str| -> Option<&Value> { obj.iter().find(|(k, _)| k == key).map(|(_, v)| v) };
    let mut s = *current;
    if let Some(pid) = find("printerId") {
        let id = pid.as_str().ok_or("printerId must be a string")?;
        let p = PrinterProfile::get(id).ok_or_else(|| format!("unknown printer '{id}'"))?;
        if p.id != current.printer.id {
            s = SliceSettings::for_printer(p);
        }
    }
    macro_rules! num {
        ($json:literal, $field:ident) => {
            if let Some(v) = find($json) {
                s.$field = v.as_f64().ok_or(concat!($json, " must be a number"))?;
            }
        };
    }
    macro_rules! integer {
        ($json:literal, $field:ident) => {
            if let Some(v) = find($json) {
                s.$field = v
                    .as_usize()
                    .ok_or(concat!($json, " must be a non-negative integer"))?;
            }
        };
    }
    macro_rules! boolean {
        ($json:literal, $field:ident) => {
            if let Some(v) = find($json) {
                s.$field = v.as_bool().ok_or(concat!($json, " must be a boolean"))?;
            }
        };
    }
    num!("layerHeight", layer_height);
    num!("firstLayerHeight", first_layer_height);
    num!("lineWidth", line_width);
    num!("rotationXDeg", rotation_x_deg);
    num!("rotationYDeg", rotation_y_deg);
    num!("rotationZDeg", rotation_z_deg);
    num!("scalePercent", scale_percent);
    integer!("wallCount", wall_count);
    integer!("topLayers", top_layers);
    integer!("bottomLayers", bottom_layers);
    num!("infillDensity", infill_density);
    if let Some(v) = find("infillPattern") {
        let p = v.as_str().ok_or("infillPattern must be a string")?;
        s.infill_pattern = layer_fill::infill::InfillPattern::parse(p)
            .ok_or_else(|| format!("unknown infill pattern '{p}'"))?;
    }
    num!("infillAngleDeg", infill_angle_deg);
    boolean!("supportEnabled", support_enabled);
    num!("supportAngleDeg", support_angle_deg);
    num!("supportDensity", support_density);
    num!("supportMargin", support_margin);
    num!("supportClearance", support_clearance);
    num!("bridgeMaxSpan", bridge_max_span);
    integer!("skirtLoops", skirt_loops);
    num!("skirtGap", skirt_gap);
    num!("brimWidth", brim_width);
    num!("perimeterSpeed", perimeter_speed);
    num!("infillSpeed", infill_speed);
    num!("supportSpeed", support_speed);
    num!("travelSpeed", travel_speed);
    num!("firstLayerSpeed", first_layer_speed);
    num!("nozzleTemp", nozzle_temp);
    num!("bedTemp", bed_temp);
    num!("fanPercent", fan_percent);
    num!("retractionLength", retraction_length);
    num!("retractionSpeed", retraction_speed);
    boolean!("centerOnBed", center_on_bed);
    boolean!("optimizeTravel", optimize_travel);
    integer!("maxLayers", max_layers);
    s.validate()?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_has_no_obvious_pattern() {
        let a = generate_token();
        let b = generate_token();
        assert_eq!(a.len(), 32);
        assert_eq!(b.len(), 32);
        assert_ne!(a, b);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn merge_settings_roundtrip() {
        let base = SliceSettings::default();
        let v = json::parse(
            r#"{
                "layerHeight": 0.3,
                "wallCount": 3,
                "infillPattern": "gyroid",
                "infillDensity": 0.35,
                "supportEnabled": true,
                "printerId": "voron-0.2"
            }"#,
        )
        .unwrap();
        let s = merge_settings(&base, &v).unwrap();
        assert!((s.layer_height - 0.3).abs() < 1e-9);
        assert_eq!(s.wall_count, 3);
        assert_eq!(s.infill_pattern, layer_fill::infill::InfillPattern::Gyroid);
        assert!(s.support_enabled);
        assert_eq!(s.printer.id, "voron-0.2");
    }

    #[test]
    fn merge_settings_rejects_bad_values() {
        let base = SliceSettings::default();
        for body in [
            r#"{"layerHeight": "x"}"#,
            r#"{"wallCount": -1}"#,
            r#"{"infillPattern": "hex"}"#,
            r#"{"printerId": "nope"}"#,
            r#"{"layerHeight": 99}"#,
            r#"{"supportEnabled": 1}"#,
            r#"[]"#,
        ] {
            let v = json::parse(body).unwrap();
            assert!(merge_settings(&base, &v).is_err(), "{body}");
        }
    }

    #[test]
    fn settings_json_uses_camel_case() {
        let v = settings_value(&SliceSettings::default());
        assert!(v.get("layerHeight").is_some());
        assert!(v.get("infillPattern").is_some());
        assert!(v.get("printerId").is_some());
        assert!(v.get("rotationZDeg").is_some());
        assert_eq!(v.get("scalePercent").and_then(|v| v.as_f64()), Some(100.0));
        assert_eq!(
            v.get("optimizeTravel").and_then(|v| v.as_bool()),
            Some(true)
        );
    }

    #[test]
    fn host_allowlist() {
        let req = Request {
            method: "GET".into(),
            path: "/".into(),
            query: vec![],
            headers: vec![("host".into(), "127.0.0.1:1234".into())],
            body: vec![],
            head_only: false,
        };
        assert!(host_allowed(&req));
        let req = Request {
            headers: vec![("host".into(), "evil.example:1234".into())],
            ..req
        };
        assert!(!host_allowed(&req));
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(percent_decode("a%20b").unwrap(), "a b");
        assert_eq!(percent_decode("a+b").unwrap(), "a b");
        assert!(percent_decode("%zz").is_err());
        assert!(percent_decode("%2").is_err());
    }

    #[test]
    fn request_parsing_limits_are_sane() {
        let limits = LoadLimits::default();
        assert!(limits.max_triangles > 0);
        assert!(JsonLimits::default().max_depth > 4);
    }

    #[test]
    fn round_trip_analysis_json() {
        // A small job exercises every JSON builder without a live server.
        let mesh = Mesh::cube(10.0);
        let mut s = SliceSettings::default();
        s.layer_height = 0.5;
        s.first_layer_height = 0.5;
        let job = layer_engine::run_job(mesh, s).unwrap();
        let stats = stats_value(&job);
        assert!(stats.get("analysis").is_some());
        assert!(stats.get("mesh").is_some());
        assert!(stats.get("simulation").is_some());
        let layers = layers_value(&job);
        assert_eq!(
            layers.get("count").and_then(|v| v.as_usize()),
            Some(job.layers.len())
        );
        let layer = layer_value(&job, 0);
        assert!(layer.get("paths").is_some());
        let geom = mesh_geometry_value(&job.mesh);
        assert!(geom.get("vertices").is_some());
        let status_json = status_value(&{
            let mut g = AppState::new();
            g.job = Some(Arc::new(job));
            g.status = Status::Ready;
            g
        });
        assert_eq!(
            status_json.get("status").and_then(|v| v.as_str()),
            Some("ready")
        );
    }
}

#[cfg(test)]
mod http_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};

    struct Client {
        addr: SocketAddr,
        token: String,
    }

    fn read_response(stream: &mut TcpStream) -> (u16, Vec<(String, String)>, Vec<u8>) {
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let mut buf: Vec<u8> = Vec::new();
        let mut tmp = [0u8; 8192];
        let header_end;
        loop {
            if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
                header_end = pos + 4;
                break;
            }
            let n = stream.read(&mut tmp).unwrap_or(0);
            if n == 0 {
                header_end = buf.len();
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            if buf.len() > 16 * 1024 * 1024 {
                panic!("response header too large");
            }
        }
        let text = String::from_utf8_lossy(&buf[..header_end.saturating_sub(4)]).to_string();
        let mut lines = text.split("\r\n");
        let status = lines
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        let mut headers = Vec::new();
        for l in lines {
            if let Some((k, v)) = l.split_once(':') {
                headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
            }
        }
        let length = headers
            .iter()
            .find(|(k, _)| k == "content-length")
            .and_then(|(_, v)| v.parse::<usize>().ok())
            .unwrap_or(0);
        while buf.len() < header_end + length {
            let n = stream.read(&mut tmp).unwrap_or(0);
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            if buf.len() > header_end + length + 1024 {
                break;
            }
        }
        let body = buf[header_end..(header_end + length).min(buf.len())].to_vec();
        (status, headers, body)
    }

    fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
        hay.windows(needle.len()).position(|w| w == needle)
    }

    fn send_raw(client: &Client, raw: &[u8]) -> (u16, Vec<(String, String)>, Vec<u8>) {
        let mut s = TcpStream::connect_timeout(&client.addr, Duration::from_secs(2)).unwrap();
        s.write_all(raw).unwrap();
        read_response(&mut s)
    }

    fn request(
        client: &Client,
        method: &str,
        path: &str,
        body: &[u8],
        auth: bool,
        cookie: bool,
        extra: &str,
    ) -> (u16, Vec<(String, String)>, Vec<u8>) {
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n",
            client.addr.port()
        );
        if auth {
            req.push_str(&format!("X-Layer-Token: {}\r\n", client.token));
        }
        if cookie {
            req.push_str(&format!("Cookie: layer_token={}\r\n", client.token));
        }
        if !body.is_empty() {
            req.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        req.push_str(extra);
        if !req.ends_with("\r\n\r\n") {
            req.push_str("\r\n");
        }
        let mut raw = req.into_bytes();
        raw.extend_from_slice(body);
        send_raw(client, &raw)
    }

    fn json_body(body: &[u8]) -> Value {
        json::parse(std::str::from_utf8(body).unwrap()).unwrap()
    }

    #[test]
    fn full_http_slice_flow() {
        let handle = start(StudioConfig {
            port: 0,
            token: Some("test-token".into()),
            ..Default::default()
        })
        .unwrap();
        let client = Client {
            addr: handle.addr,
            token: handle.token.clone(),
        };
        // Unauthorized.
        let (code, _, _) = request(&client, "GET", "/api/status", b"", false, false, "");
        assert_eq!(code, 401);
        let (code, _, _) = request(&client, "GET", "/", b"", false, false, "");
        assert_eq!(code, 401);
        // Token navigation sets the cookie and redirects.
        let (code, headers, _) =
            request(&client, "GET", "/?token=test-token", b"", false, false, "");
        assert_eq!(code, 303);
        assert!(headers
            .iter()
            .any(|(k, v)| k == "set-cookie" && v.contains("layer_token")));
        // Cookie-authenticated assets.
        let (code, headers, body) = request(&client, "GET", "/", b"", false, true, "");
        assert_eq!(code, 200);
        assert!(headers.iter().any(|(k, _)| k == "content-security-policy"));
        assert!(String::from_utf8_lossy(&body).contains("Layer"));
        let (code, _, js) = request(&client, "GET", "/app.js", b"", false, true, "");
        assert_eq!(code, 200);
        assert!(String::from_utf8_lossy(&js).contains("EventSource"));
        // Host allowlist.
        let raw = b"GET / HTTP/1.1\r\nHost: evil.example\r\n\r\n";
        let (code, _, _) = send_raw(&client, raw);
        assert_eq!(code, 400);
        // Status with header auth.
        let (code, _, body) = request(&client, "GET", "/api/status", b"", true, false, "");
        assert_eq!(code, 200);
        let v = json_body(&body);
        assert_eq!(v.get("status").and_then(|v| v.as_str()), Some("idle"));
        assert_eq!(v.get("meshId").and_then(|v| v.as_usize()), Some(0));
        // Profiles.
        let (code, _, body) = request(&client, "GET", "/api/profiles", b"", true, false, "");
        assert_eq!(code, 200);
        let v = json_body(&body);
        assert_eq!(
            v.get("printers")
                .and_then(|v| v.as_array())
                .map(|a| a.len()),
            Some(5)
        );
        // Upload a cube.
        let stl = layer_mesh::encode_stl_binary(&Mesh::cube(20.0));
        let (code, _, body) = request(
            &client,
            "POST",
            "/api/mesh?name=cube.stl",
            &stl,
            true,
            false,
            "Content-Type: application/octet-stream\r\n",
        );
        assert_eq!(code, 200, "{}", String::from_utf8_lossy(&body));
        let v = json_body(&body);
        assert_eq!(v.get("triangles").and_then(|v| v.as_usize()), Some(12));
        assert!(v.get("watertight").and_then(|v| v.as_bool()).unwrap());
        // Invalid settings.
        let (code, _, _) = request(
            &client,
            "POST",
            "/api/settings",
            br#"{"layerHeight": -1}"#,
            true,
            false,
            "Content-Type: application/json\r\n",
        );
        assert_eq!(code, 400);
        // Settings.
        let (code, _, body) = request(
            &client,
            "POST",
            "/api/settings",
            br#"{"layerHeight": 0.4, "firstLayerHeight": 0.4, "wallCount": 2, "infillDensity": 0.2, "skirtLoops": 0}"#,
            true,
            false,
            "Content-Type: application/json\r\n",
        );
        assert_eq!(code, 200, "{}", String::from_utf8_lossy(&body));
        // Slice.
        let (code, _, body) = request(&client, "POST", "/api/slice", b"", true, false, "");
        assert_eq!(code, 200);
        let v = json_body(&body);
        assert_eq!(v.get("status").and_then(|v| v.as_str()), Some("slicing"));
        // Poll.
        let start = Instant::now();
        let mut ready = false;
        while start.elapsed() < Duration::from_secs(60) {
            let (code, _, body) = request(&client, "GET", "/api/status", b"", true, false, "");
            assert_eq!(code, 200);
            let v = json_body(&body);
            let st = v.get("status").and_then(|v| v.as_str()).unwrap_or("");
            if st == "ready" {
                ready = true;
                break;
            }
            if st == "error" {
                panic!("slice error: {:?}", v.get("message"));
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert!(ready, "job did not finish");
        // Stats.
        let (code, _, body) = request(&client, "GET", "/api/stats", b"", true, false, "");
        assert_eq!(code, 200);
        let v = json_body(&body);
        let a = v.get("analysis").unwrap();
        assert!(a.get("layerCount").and_then(|v| v.as_usize()).unwrap() > 0);
        assert!(a.get("gcodeHash").and_then(|v| v.as_str()).unwrap().len() >= 8);
        // Layers and a layer.
        let (code, _, body) = request(&client, "GET", "/api/layers", b"", true, false, "");
        assert_eq!(code, 200);
        let v = json_body(&body);
        let count = v.get("count").and_then(|v| v.as_usize()).unwrap();
        assert!(count > 10);
        let (code, _, body) = request(&client, "GET", "/api/layer?i=1", b"", true, false, "");
        assert_eq!(code, 200);
        let v = json_body(&body);
        assert!(!v
            .get("paths")
            .and_then(|v| v.as_array())
            .unwrap()
            .is_empty());
        // Mesh preview.
        let (code, _, body) = request(&client, "GET", "/api/mesh", b"", true, false, "");
        assert_eq!(code, 200);
        let v = json_body(&body);
        assert!(!v
            .get("vertices")
            .and_then(|v| v.as_array())
            .unwrap()
            .is_empty());
        // G-code.
        let (code, headers, body) = request(&client, "GET", "/api/gcode", b"", true, false, "");
        assert_eq!(code, 200);
        assert!(headers
            .iter()
            .any(|(k, v)| k == "content-type" && v.starts_with("text/plain")));
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("G28"));
        assert!(text.contains("M84"));
        assert!(text.contains(";TYPE:PERIMETER"));
        // Download header.
        let (code, headers, _) = request(
            &client,
            "GET",
            "/api/gcode?download=1",
            b"",
            true,
            false,
            "",
        );
        assert_eq!(code, 200);
        assert!(headers
            .iter()
            .any(|(k, v)| k == "content-disposition" && v.contains("attachment")));
        // Mesh export round-trips.
        let (code, headers, stl) = request(&client, "GET", "/api/export/stl", b"", true, false, "");
        assert_eq!(code, 200);
        assert!(headers
            .iter()
            .any(|(k, v)| k == "content-disposition" && v.contains(".stl")));
        let (exported, fmt) =
            layer_mesh::load_mesh_named("export.stl", &stl, Default::default()).unwrap();
        assert_eq!(fmt, layer_mesh::MeshFormat::StlBinary);
        assert!(exported.is_watertight());
        assert!(exported.volume() > 1.0);
        let (code, headers, obj) = request(&client, "GET", "/api/export/obj", b"", true, false, "");
        assert_eq!(code, 200);
        assert!(headers
            .iter()
            .any(|(k, v)| k == "content-disposition" && v.contains(".obj")));
        let (exported, fmt) =
            layer_mesh::load_mesh_named("export.obj", &obj, Default::default()).unwrap();
        assert_eq!(fmt, layer_mesh::MeshFormat::Obj);
        assert!(exported.is_watertight());
        // Bad layer.
        let (code, _, _) = request(&client, "GET", "/api/layer?i=99999", b"", true, false, "");
        assert_eq!(code, 404);
        // Unknown endpoint.
        let (code, _, _) = request(&client, "GET", "/api/nope", b"", true, false, "");
        assert_eq!(code, 404);
        // Method not allowed on assets.
        let (code, _, _) = request(&client, "POST", "/app.js", b"x", true, false, "");
        assert_eq!(code, 405);
        // SSE handshake.
        let mut s = TcpStream::connect_timeout(&client.addr, Duration::from_secs(2)).unwrap();
        let req = format!(
            "GET /api/events HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Layer-Token: {}\r\n\r\n",
            client.addr.port(),
            client.token
        );
        s.write_all(req.as_bytes()).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut buf = [0u8; 4096];
        let n = s.read(&mut buf).unwrap_or(0);
        let text = String::from_utf8_lossy(&buf[..n]);
        assert!(text.contains("text/event-stream"));
    }

    #[test]
    fn api_edge_cases_and_auth_sources() {
        let handle = start(StudioConfig {
            port: 0,
            token: Some("edge-token".into()),
            ..Default::default()
        })
        .unwrap();
        let client = Client {
            addr: handle.addr,
            token: handle.token.clone(),
        };
        // Query-token auth works for API calls.
        let (code, _, body) = request(
            &client,
            "GET",
            "/api/status?token=edge-token",
            b"",
            false,
            false,
            "",
        );
        assert_eq!(code, 200);
        assert!(String::from_utf8_lossy(&body).contains("\"idle\""));
        // Wrong token.
        let raw = format!(
            "GET /api/status HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Layer-Token: wrong\r\n\r\n",
            client.addr.port()
        );
        let (code, _, _) = send_raw(&client, raw.as_bytes());
        assert_eq!(code, 401);
        // HEAD has headers but no body.
        let (code, headers, body) = request(&client, "HEAD", "/api/status", b"", true, false, "");
        assert_eq!(code, 200);
        assert!(body.is_empty());
        assert!(headers
            .iter()
            .any(|(k, v)| k == "content-length" && v.parse::<usize>().unwrap() > 0));
        // Malformed settings JSON.
        let (code, _, _) = request(
            &client,
            "POST",
            "/api/settings",
            b"{\"layerHeight\":",
            true,
            false,
            "Content-Type: application/json\r\n",
        );
        assert_eq!(code, 400);
        // Unknown-but-valid settings fields are ignored.
        let (code, _, body) = request(
            &client,
            "POST",
            "/api/settings",
            br#"{"unknownField": 42, "layerHeight": 0.35}"#,
            true,
            false,
            "Content-Type: application/json\r\n",
        );
        assert_eq!(code, 200, "{}", String::from_utf8_lossy(&body));
        let v = json_body(&body);
        assert_eq!(
            v.get("settings")
                .and_then(|s| s.get("layerHeight"))
                .and_then(|v| v.as_f64()),
            Some(0.35)
        );
        // Changing the printer resets profile defaults first.
        let (code, _, body) = request(
            &client,
            "POST",
            "/api/settings",
            br#"{"printerId":"voron-0.2","layerHeight":0.3}"#,
            true,
            false,
            "Content-Type: application/json\r\n",
        );
        assert_eq!(code, 200);
        let v = json_body(&body);
        let s = v.get("settings").unwrap();
        assert_eq!(
            s.get("printerId").and_then(|v| v.as_str()),
            Some("voron-0.2")
        );
        assert_eq!(s.get("layerHeight").and_then(|v| v.as_f64()), Some(0.3));
        // Slice before a mesh exists.
        let (code, _, _) = request(&client, "POST", "/api/slice", b"", true, false, "");
        assert_eq!(code, 409);
        // Empty and malformed mesh bodies.
        let (code, _, _) = request(
            &client,
            "POST",
            "/api/mesh?name=x.stl",
            b"",
            true,
            false,
            "Content-Type: application/octet-stream\r\n",
        );
        assert_eq!(code, 400);
        let (code, _, _) = request(
            &client,
            "POST",
            "/api/mesh?name=x.stl",
            b"not a mesh",
            true,
            false,
            "Content-Type: application/octet-stream\r\n",
        );
        assert_eq!(code, 400);
        // Oversized Content-Length is rejected before a body is read.
        let raw = format!(
            "POST /api/mesh HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Layer-Token: edge-token\r\nContent-Length: 999999999\r\n\r\n",
            client.addr.port()
        );
        let (code, _, _) = send_raw(&client, raw.as_bytes());
        assert_eq!(code, 413);
        // Unknown method.
        let raw = format!(
            "PUT /api/status HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Layer-Token: edge-token\r\n\r\n",
            client.addr.port()
        );
        let (code, _, _) = send_raw(&client, raw.as_bytes());
        assert_eq!(code, 405);
    }

    #[test]
    fn sse_streams_job_progress() {
        let handle = start(StudioConfig {
            port: 0,
            token: Some("sse-token".into()),
            ..Default::default()
        })
        .unwrap();
        let client = Client {
            addr: handle.addr,
            token: handle.token.clone(),
        };
        let mut stream = TcpStream::connect_timeout(&client.addr, Duration::from_secs(2)).unwrap();
        let req = format!(
            "GET /api/events HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Layer-Token: sse-token\r\n\r\n",
            client.addr.port()
        );
        stream.write_all(req.as_bytes()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(15)))
            .unwrap();
        let mut bytes: Vec<u8> = Vec::new();
        let mut tmp = [0u8; 4096];
        // Handshake plus the initial status.
        let n = stream.read(&mut tmp).unwrap_or(0);
        bytes.extend_from_slice(&tmp[..n]);
        let start = String::from_utf8_lossy(&bytes);
        assert!(start.contains("text/event-stream"), "{start}");
        // The handshake and the first status chunk may arrive in separate TCP
        // reads. Wait for the initial data event before triggering a job.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !String::from_utf8_lossy(&bytes).contains("data:") {
            if Instant::now() > deadline {
                panic!("no initial SSE data: {}", String::from_utf8_lossy(&bytes));
            }
            let n = stream.read(&mut tmp).unwrap_or(0);
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&tmp[..n]);
        }
        // Trigger the demo and wait for a progress/status event.
        let (code, _, _) = request(
            &client,
            "POST",
            "/api/demo?which=knob",
            b"",
            true,
            false,
            "",
        );
        assert_eq!(code, 200);
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let n = stream.read(&mut tmp).unwrap_or(0);
            if n > 0 {
                bytes.extend_from_slice(&tmp[..n]);
                if bytes.len() > 256 * 1024 {
                    bytes.drain(..128 * 1024);
                }
                let text = String::from_utf8_lossy(&bytes);
                if text.contains("\"status\":\"slicing\"") || text.contains("\"status\":\"ready\"")
                {
                    break;
                }
            }
            if Instant::now() > deadline {
                panic!("no status event; got: {}", String::from_utf8_lossy(&bytes));
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn demo_starts_and_finishes() {
        let handle = start(StudioConfig {
            port: 0,
            token: Some("demo-token".into()),
            ..Default::default()
        })
        .unwrap();
        let client = Client {
            addr: handle.addr,
            token: handle.token.clone(),
        };
        let (code, _, body) = request(
            &client,
            "POST",
            "/api/demo?which=knob",
            b"",
            true,
            false,
            "",
        );
        assert_eq!(code, 200);
        let v = json_body(&body);
        assert_eq!(v.get("status").and_then(|v| v.as_str()), Some("slicing"));
        let start = Instant::now();
        let mut ready = false;
        while start.elapsed() < Duration::from_secs(90) {
            let (code, _, body) = request(&client, "GET", "/api/status", b"", true, false, "");
            assert_eq!(code, 200);
            let v = json_body(&body);
            let st = v.get("status").and_then(|v| v.as_str()).unwrap_or("");
            if st == "ready" {
                ready = true;
                break;
            }
            if st == "error" {
                panic!("demo error: {:?}", v.get("message"));
            }
            thread::sleep(Duration::from_millis(80));
        }
        assert!(ready, "demo did not finish");
        let (code, _, body) = request(&client, "GET", "/api/stats", b"", true, false, "");
        assert_eq!(code, 200);
        let v = json_body(&body);
        let a = v.get("analysis").unwrap();
        assert!(
            a.get("layerCount").and_then(|v| v.as_usize()).unwrap()
                >= (26.0f64 / 0.3).ceil() as usize - 3
        );
        // Regression: a G-code body larger than the socket send buffer must be
        // delivered completely. (Accepted sockets once inherited non-blocking
        // mode on macOS and truncated at ~327 KB.)
        let (code, headers, gcode) = request(&client, "GET", "/api/gcode", b"", true, false, "");
        assert_eq!(code, 200);
        assert!(
            gcode.len() > 100_000,
            "demo G-code only {} bytes",
            gcode.len()
        );
        let expected: usize = headers
            .iter()
            .find(|(k, _)| k == "content-length")
            .and_then(|(_, v)| v.parse().ok())
            .unwrap();
        assert_eq!(gcode.len(), expected);
        let text = String::from_utf8_lossy(&gcode);
        assert!(text.contains("M84 ; steppers off"), "missing footer");
    }
}
