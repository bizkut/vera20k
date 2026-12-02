//! The listener: a WebSocket on a loopback port, one thread a connection, and
//! one thread that owns the [`Session`].
//!
//! A connection thread only reads requests and writes responses. Each request
//! goes to the session thread over a channel with the connection's number and
//! role, and the answer comes back over another: the simulation is touched by
//! one thread, in the order requests arrive.
//!
//! What a browser page can and cannot do decides the handshake (RFC 0002,
//! "Transport"): a page can open a WebSocket to a loopback port but cannot
//! set its headers, and it always sends an `Origin`. So a handshake that
//! carries an `Origin` is refused, the `Host` must be this listener's own
//! loopback name, and the administrator's token travels in the
//! `Authorization` header.

use std::collections::VecDeque;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

use prost::Message as _;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::http::StatusCode;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

use crate::proto;
use crate::session::{
    ConnId, Handled, MAX_MAP_BYTES, ObservationOptions, ObservationView, Session, SessionConfig,
    same_bytes,
};

/// The path a client connects to: `ws://127.0.0.1:<port>/veraapi`.
pub const PATH: &str = "/veraapi";
/// Connections without the administrator's token served at once; one more
/// is refused in its handshake.
pub const MAX_CONNECTIONS: usize = 64;
/// Administrator connections served at once, counted apart so that idle
/// connections without the token cannot keep the launcher out.
pub const MAX_ADMIN_CONNECTIONS: usize = 8;
/// Connections still in their handshake; one more is closed as it arrives.
/// Each has [`HANDSHAKE_TIMEOUT`] at most.
const MAX_HANDSHAKES: usize = 64;
/// How long a new connection has, in all, to finish its handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// A connection that takes no response for this long is dropped.
const WRITE_STALL: Duration = Duration::from_secs(30);
/// How long one wait for a parked answer lasts before the socket is checked
/// for the client closing, and the peek's own wait so a live socket does not
/// slow the poll.
const PARKED_POLL: Duration = Duration::from_millis(50);
const PEER_CHECK_WAIT: Duration = Duration::from_millis(1);
/// The largest request that is not a map upload, and the largest message a
/// connection without the token may send.
const MAX_REQUEST_BYTES: usize = 4 * 1024 * 1024;
/// Room for a map upload's own fields around its 32 MiB of data.
const MAX_MESSAGE_BYTES: usize = MAX_MAP_BYTES + 64 * 1024;

pub struct ServerConfig {
    /// The loopback port to listen on; 0 takes a free one.
    pub port: u16,
    /// The administrator's token. A connection that presents it in its
    /// handshake may create, restart and end matches and shut the server down.
    pub admin_token: String,
    pub session: SessionConfig,
}

/// A bound listener, not yet serving.
pub struct Server {
    listener: TcpListener,
    address: SocketAddr,
    admin_token: Arc<str>,
    session: SessionConfig,
}

/// What a connection thread sends the session thread.
enum Event {
    Request {
        connection: ConnId,
        admin: bool,
        request: proto::Request,
        reply: Sender<proto::Response>,
    },
    /// A message that is not a readable request.
    Unreadable {
        reason: String,
        reply: Sender<proto::Response>,
    },
    Closed(ConnId),
}

/// A realtime observation waiting for its frame in match `generation`.
struct Waiter {
    id: u32,
    game_loop: u64,
    generation: u64,
    options: ObservationOptions,
    /// Whose view the answer takes: a seat's with its reports, or an
    /// observer's with its chat.
    view: ObservationView,
    reply: Sender<proto::Response>,
}

/// A lockstep join or step the session parked until the match settled it.
struct Parked {
    kind: ParkKind,
    id: u32,
    connection: ConnId,
    generation: u64,
    reply: Sender<proto::Response>,
}

#[derive(Clone, Copy)]
enum ParkKind {
    Join,
    Step,
}

impl Server {
    /// Bind the loopback port. Nothing is served before [`Self::run`].
    pub fn bind(config: ServerConfig) -> io::Result<Self> {
        let listener = TcpListener::bind((IpAddr::V4(Ipv4Addr::LOCALHOST), config.port))?;
        let address = listener.local_addr()?;
        Ok(Self {
            listener,
            address,
            admin_token: config.admin_token.into(),
            session: config.session,
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn url(&self) -> String {
        format!("ws://{}{PATH}", self.address)
    }

    /// Serve until a `quit` request. Returns false when the server stopped
    /// for another reason: its session failed.
    pub fn run(self) -> bool {
        let (events, inbox) = mpsc::channel();
        let stopping = Arc::new(AtomicBool::new(false));
        let acceptor = {
            let stopping = Arc::clone(&stopping);
            let admin_token = Arc::clone(&self.admin_token);
            let address = self.address;
            let listener = self.listener;
            std::thread::Builder::new()
                .name("api-accept".to_owned())
                .spawn(move || accept(listener, address, admin_token, events, stopping))
                .expect("start the accept thread")
        };
        // A map load's frames hold whole copies of the rules and the world:
        // the session runs on the stack the game gives its simulation thread.
        let config = self.session;
        let session = std::thread::Builder::new()
            .name("api-session".to_owned())
            .stack_size(vera20k_core::util::GAME_STACK_BYTES)
            .spawn(move || serve_session(Session::new(config), inbox))
            .expect("start the session thread");
        let quit = session.join().unwrap_or_else(|_| {
            log::error!("the session thread failed; the server stops");
            false
        });
        // Wake the accept loop so it sees the flag and ends.
        stopping.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.address);
        let _ = acceptor.join();
        quit
    }
}

/// The session thread: answer requests in arrival order, run a realtime
/// match's frames between them, and settle the requests a lockstep match
/// parked. Returns true once a `quit` was answered.
fn serve_session(mut session: Session, inbox: Receiver<Event>) -> bool {
    let mut waiters: Vec<Waiter> = Vec::new();
    let mut parked: Vec<Parked> = Vec::new();
    let mut next_frame: Option<Instant> = None;
    loop {
        // A realtime match owes a frame at `next_frame`, and a lockstep
        // barrier owes a seat its step timeout; until the first of them, the
        // thread sleeps on the inbox.
        let event = match session.realtime_frame() {
            None => {
                next_frame = None;
                match session.seat_deadline() {
                    Some(deadline) => {
                        let wait = deadline.saturating_duration_since(Instant::now());
                        match inbox.recv_timeout(wait) {
                            Ok(event) => Some(event),
                            Err(RecvTimeoutError::Timeout) => None,
                            Err(RecvTimeoutError::Disconnected) => return false,
                        }
                    }
                    None => match inbox.recv() {
                        Ok(event) => Some(event),
                        Err(_) => return false,
                    },
                }
            }
            Some(frame) => {
                let due = *next_frame.get_or_insert_with(|| Instant::now() + frame);
                let now = Instant::now();
                if now < due {
                    match inbox.recv_timeout(due - now) {
                        Ok(event) => Some(event),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => return false,
                    }
                } else {
                    // Late: run the frame, but answer what is waiting first.
                    match inbox.try_recv() {
                        Ok(event) => Some(event),
                        Err(TryRecvError::Empty) => None,
                        Err(TryRecvError::Disconnected) => return false,
                    }
                }
            }
        };
        let mut closed: Option<ConnId> = None;
        match event {
            Some(Event::Request {
                connection,
                admin,
                request,
                reply,
            }) => match session.handle(connection, admin, request) {
                Handled::Reply(response) => {
                    let _ = reply.send(response);
                }
                Handled::AwaitLoop {
                    id,
                    game_loop,
                    generation,
                    options,
                    view,
                } => waiters.push(Waiter {
                    id,
                    game_loop,
                    generation,
                    options,
                    view,
                    reply,
                }),
                Handled::AwaitJoin {
                    id,
                    connection,
                    generation,
                } => parked.push(Parked {
                    kind: ParkKind::Join,
                    id,
                    connection,
                    generation,
                    reply,
                }),
                Handled::AwaitStep {
                    id,
                    connection,
                    generation,
                } => parked.push(Parked {
                    kind: ParkKind::Step,
                    id,
                    connection,
                    generation,
                    reply,
                }),
            },
            Some(Event::Unreadable { reason, reply }) => {
                let _ = reply.send(session.unreadable(reason));
            }
            Some(Event::Closed(connection)) => {
                session.connection_closed(connection);
                closed = Some(connection);
            }
            None => {}
        }
        // A connection that closed takes its parked answers with it.
        if let Some(connection) = closed {
            parked.retain(|parked| parked.connection != connection);
            waiters.retain(|waiter| waiter.view.observer != Some(connection));
        }
        if let (Some(frame), Some(due)) = (session.realtime_frame(), next_frame)
            && Instant::now() >= due
        {
            if let Err(error) = session.advance_realtime_frame() {
                log::error!("{error}");
            }
            // A match that fell behind does not run a burst to catch up: the
            // next frame is one frame from now at the earliest.
            next_frame = Some((due + frame).max(Instant::now()));
        }
        // A lockstep seat that owed its step for too long is detached; the
        // seats that wait for it go on without it.
        session.detach_due_seats(Instant::now());
        // Answer the parked joins and steps the match settled.
        parked.retain(|parked| {
            let answer = match parked.kind {
                ParkKind::Join => {
                    session.parked_join(parked.id, parked.connection, parked.generation)
                }
                ParkKind::Step => {
                    session.parked_step(parked.id, parked.connection, parked.generation)
                }
            };
            if let Some(response) = answer {
                let _ = parked.reply.send(response);
                false
            } else {
                true
            }
        });
        // Answer the observations whose frame has come, and all of them once
        // nothing advances any more (the match stopped, or is gone) or the
        // match is no longer the one they wait for.
        let reached = session.game_loop();
        let running = session.realtime_frame().is_some();
        let generation = session.generation();
        waiters.retain(|waiter| {
            let ready = !running
                || waiter.generation != generation
                || reached.is_none_or(|frame| frame >= waiter.game_loop);
            if ready {
                let _ = waiter.reply.send(session.observation(
                    waiter.id,
                    waiter.generation,
                    waiter.options,
                    waiter.view,
                ));
            }
            !ready
        });
        if session.quitting() {
            return true;
        }
    }
}

fn accept(
    listener: TcpListener,
    address: SocketAddr,
    admin_token: Arc<str>,
    events: Sender<Event>,
    stopping: Arc<AtomicBool>,
) {
    let slots = Arc::new(Slots::default());
    let mut next_id: ConnId = 1;
    for stream in listener.incoming() {
        if stopping.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else { continue };
        let Some(handshake) = Slot::take(&slots, SlotKind::Handshake) else {
            continue;
        };
        let connection = next_id;
        next_id += 1;
        let events = events.clone();
        let admin_token = Arc::clone(&admin_token);
        // A thread that does not start drops its slot with the closure.
        let _ = std::thread::Builder::new()
            .name(format!("api-conn-{connection}"))
            .spawn(move || {
                let served = serve(
                    stream,
                    connection,
                    address,
                    &admin_token,
                    &events,
                    handshake,
                );
                if let Err(error) = served {
                    log::debug!("connection {connection} closed: {error}");
                }
                let _ = events.send(Event::Closed(connection));
            });
    }
}

/// The listener's connection counts, one for each [`SlotKind`].
#[derive(Default)]
struct Slots {
    handshakes: AtomicUsize,
    plain: AtomicUsize,
    admin: AtomicUsize,
}

#[derive(Clone, Copy)]
enum SlotKind {
    /// A connection still in its handshake.
    Handshake,
    /// A connection without the administrator's token.
    Plain,
    Admin,
}

/// One place in one of [`Slots`]' counts, given back when dropped.
struct Slot {
    slots: Arc<Slots>,
    kind: SlotKind,
}

impl Slots {
    fn count(&self, kind: SlotKind) -> (&AtomicUsize, usize) {
        match kind {
            SlotKind::Handshake => (&self.handshakes, MAX_HANDSHAKES),
            SlotKind::Plain => (&self.plain, MAX_CONNECTIONS),
            SlotKind::Admin => (&self.admin, MAX_ADMIN_CONNECTIONS),
        }
    }
}

impl Slot {
    fn take(slots: &Arc<Slots>, kind: SlotKind) -> Option<Self> {
        let (count, limit) = slots.count(kind);
        count
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |held| {
                (held < limit).then_some(held + 1)
            })
            .ok()
            .map(|_| Self {
                slots: Arc::clone(slots),
                kind,
            })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.slots.count(self.kind).0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A connection's stream with an overall deadline on reads, so a handshake
/// that trickles in a byte at a time still ends on time. With no deadline
/// it is the plain stream.
struct DeadlineStream {
    stream: TcpStream,
    deadline: Option<Instant>,
}

impl io::Read for DeadlineStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(deadline) = self.deadline {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.stream.set_read_timeout(Some(left))?;
        }
        self.stream.read(buf)
    }
}

impl io::Write for DeadlineStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.stream.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

fn refusal(status: StatusCode, reason: &str) -> ErrorResponse {
    let mut response = ErrorResponse::new(Some(reason.to_owned()));
    *response.status_mut() = status;
    response
}

/// Check a handshake and say whether it is the administrator's.
fn admit(request: &Request, address: SocketAddr, admin_token: &str) -> Result<bool, ErrorResponse> {
    if request.uri().path() != PATH {
        return Err(refusal(StatusCode::NOT_FOUND, "the API is at /veraapi"));
    }
    let headers = request.headers();
    // A page of any site can reach a loopback port; a program has no Origin.
    if headers.contains_key("origin") {
        return Err(refusal(
            StatusCode::FORBIDDEN,
            "handshakes that carry an Origin are refused",
        ));
    }
    // A name that resolves to loopback (DNS rebinding) is not this listener's.
    let port = address.port();
    let host = headers.get("host").and_then(|host| host.to_str().ok());
    let own = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !host.is_some_and(|host| own.iter().any(|name| name.eq_ignore_ascii_case(host))) {
        return Err(refusal(
            StatusCode::FORBIDDEN,
            "the Host header is not this listener's loopback address",
        ));
    }
    match headers.get("authorization") {
        None => Ok(false),
        Some(value) => {
            let presented = value
                .to_str()
                .ok()
                .and_then(|value| value.strip_prefix("Bearer "));
            if presented.is_some_and(|token| same_bytes(token.as_bytes(), admin_token.as_bytes())) {
                Ok(true)
            } else {
                Err(refusal(
                    StatusCode::UNAUTHORIZED,
                    "the Authorization header is not the administrator's token",
                ))
            }
        }
    }
}

/// True for the requests that may carry a map or replay file, up to the
/// message limit ([`MAX_MESSAGE_BYTES`]) rather than [`MAX_REQUEST_BYTES`];
/// the session checks each file against its own 32 MiB.
fn carries_upload(request: &proto::Request) -> bool {
    use proto::replay_source::Replay;
    use proto::request::Request as Kind;
    use proto::request_create_game::Map;
    let replay_data = |source: &Option<proto::ReplaySource>| {
        matches!(
            source.as_ref().and_then(|source| source.replay.as_ref()),
            Some(Replay::ReplayData(_))
        )
    };
    match &request.request {
        Some(Kind::SaveMap(_)) => true,
        Some(Kind::CreateGame(create)) => matches!(create.map, Some(Map::MapData(_))),
        Some(Kind::StartReplay(start)) => replay_data(&start.replay) || start.map_data.is_some(),
        Some(Kind::ReplayInfo(info)) => replay_data(&info.replay),
        _ => false,
    }
}

fn serve(
    stream: TcpStream,
    connection: ConnId,
    address: SocketAddr,
    admin_token: &str,
    events: &Sender<Event>,
    handshake: Slot,
) -> Result<(), String> {
    let text = |error: &dyn std::fmt::Display| error.to_string();
    stream.set_nodelay(true).map_err(|error| text(&error))?;
    stream
        .set_write_timeout(Some(WRITE_STALL))
        .map_err(|error| text(&error))?;
    let stream = DeadlineStream {
        stream,
        deadline: Some(Instant::now() + HANDSHAKE_TIMEOUT),
    };
    let mut admin = false;
    // Held for as long as the connection is served.
    let mut _slot = None;
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES));
    let accepted = tungstenite::accept_hdr_with_config(
        stream,
        |request: &Request, response: Response| {
            admin = admit(request, address, admin_token)?;
            let kind = if admin {
                SlotKind::Admin
            } else {
                SlotKind::Plain
            };
            _slot = Some(Slot::take(&handshake.slots, kind).ok_or_else(|| {
                refusal(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "the server serves no more connections of this kind",
                )
            })?);
            Ok(response)
        },
        Some(config),
    );
    let mut socket = accepted.map_err(|error| text(&error))?;
    // The handshake is over: its place goes back for the next one.
    drop(handshake);
    // Only the administrator sends maps.
    if !admin {
        socket.set_config(|config| {
            config.max_message_size = Some(MAX_REQUEST_BYTES);
            config.max_frame_size = Some(MAX_REQUEST_BYTES);
        });
    }
    // A client may think for as long as it likes between requests.
    socket.get_mut().deadline = None;
    socket
        .get_ref()
        .stream
        .set_read_timeout(None)
        .map_err(|error| text(&error))?;

    // A request that reached the socket while an answer was parked, kept in
    // arrival order; it is handled before reading another frame.
    let mut pending: VecDeque<Message> = VecDeque::new();
    loop {
        let message = match pending.pop_front() {
            Some(message) => message,
            None => socket.read().map_err(|error| text(&error))?,
        };
        let bytes = match message {
            Message::Binary(bytes) => bytes,
            Message::Close(_) => return Ok(()),
            // tungstenite answers a ping itself; a pong needs no answer.
            Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => continue,
            Message::Text(_) => {
                exchange(&mut socket, events, &mut pending, connection, |reply| {
                    Event::Unreadable {
                        reason: "requests are binary protobuf messages, not text".to_owned(),
                        reply,
                    }
                })?;
                continue;
            }
        };
        let event = match proto::Request::decode(bytes.as_ref()) {
            Err(error) => {
                let reason = format!("the message is not a Request: {error}");
                exchange(&mut socket, events, &mut pending, connection, |reply| {
                    Event::Unreadable { reason, reply }
                })?
            }
            Ok(request) if bytes.len() > MAX_REQUEST_BYTES && !carries_upload(&request) => {
                let reason = format!("the request is larger than {MAX_REQUEST_BYTES} bytes");
                exchange(&mut socket, events, &mut pending, connection, |reply| {
                    Event::Unreadable { reason, reply }
                })?
            }
            Ok(request) => exchange(&mut socket, events, &mut pending, connection, |reply| {
                Event::Request {
                    connection,
                    admin,
                    request,
                    reply,
                }
            })?,
        };
        if event == proto::Status::Quit {
            let _ = socket.close(None);
            let _ = socket.flush();
            return Ok(());
        }
    }
}

/// Hand one event to the session thread and write its answer back. Returns
/// the status the answer carried.
///
/// A lockstep join or step parks its answer until the match settles it, which
/// may be long: the wait keeps reading the socket so a client that goes away
/// is reported at once. Otherwise its seat stays taken until the connection
/// thread notices the close only after `serve` returns. A request that
/// arrives meanwhile is queued for `serve` to handle after this answer.
fn exchange(
    socket: &mut WebSocket<DeadlineStream>,
    events: &Sender<Event>,
    pending: &mut VecDeque<Message>,
    connection: ConnId,
    event: impl FnOnce(Sender<proto::Response>) -> Event,
) -> Result<proto::Status, String> {
    let (reply, answer) = mpsc::channel();
    events
        .send(event(reply))
        .map_err(|_| "the server is shutting down".to_owned())?;
    let response = loop {
        match answer.recv_timeout(PARKED_POLL) {
            Ok(response) => break response,
            Err(RecvTimeoutError::Timeout) => match read_while_parked(socket)? {
                ParkedRead::Waiting => {}
                ParkedRead::Message(message) => pending.push_back(message),
                ParkedRead::Closed => {
                    // The session frees the seat and drops the parked answer.
                    let _ = events.send(Event::Closed(connection));
                    return Err("the client closed while its answer was parked".to_owned());
                }
            },
            Err(RecvTimeoutError::Disconnected) => {
                return Err("the server is shutting down".to_owned());
            }
        }
    };
    let status = response.status();
    socket
        .send(Message::Binary(response.encode_to_vec().into()))
        .map_err(|error| error.to_string())?;
    Ok(status)
}

/// What one read from a socket awaiting a parked answer found.
enum ParkedRead {
    /// No complete frame yet; a partial one stays buffered in the socket.
    Waiting,
    /// A frame the connection must handle after the parked answer.
    Message(Message),
    /// The client closed the connection, gracefully or not.
    Closed,
}

/// Read one frame while an answer is parked. A read that has nothing to take
/// yet is not an error, and tungstenite keeps a partially read frame for the
/// next call; a close frame, EOF, or any other failure ends the connection.
fn read_while_parked(socket: &mut WebSocket<DeadlineStream>) -> Result<ParkedRead, String> {
    let stream = &socket.get_ref().stream;
    let previous = stream.read_timeout().ok().flatten();
    stream
        .set_read_timeout(Some(PEER_CHECK_WAIT))
        .map_err(|error| error.to_string())?;
    let read = socket.read();
    let _ = socket.get_ref().stream.set_read_timeout(previous);
    Ok(match read {
        Ok(Message::Close(_)) => ParkedRead::Closed,
        // tungstenite answers a ping itself; a pong needs no answer.
        Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => ParkedRead::Waiting,
        Ok(message) => ParkedRead::Message(message),
        Err(tungstenite::Error::Io(error))
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
            ) =>
        {
            ParkedRead::Waiting
        }
        // EOF without a close frame, a reset, or a protocol failure: gone.
        Err(_) => ParkedRead::Closed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tungstenite::client::IntoClientRequest;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    /// A server on a free port, serving on a thread of its own.
    fn serve_on_a_thread() -> (SocketAddr, std::thread::JoinHandle<bool>) {
        let server = Server::bind(ServerConfig {
            port: 0,
            admin_token: TOKEN.to_owned(),
            session: SessionConfig {
                data_dir: "/nonexistent".into(),
                maps_dir: std::env::temp_dir()
                    .join(format!("vera20k-api-tests-maps-{}", std::process::id())),
            },
        })
        .unwrap();
        let address = server.address();
        (address, std::thread::spawn(move || server.run()))
    }

    /// Open a WebSocket with the given extra headers.
    fn connect(
        address: SocketAddr,
        headers: &[(&'static str, &str)],
    ) -> Result<
        WebSocket<TcpStream>,
        tungstenite::HandshakeError<tungstenite::ClientHandshake<TcpStream>>,
    > {
        let mut request = format!("ws://{address}{PATH}")
            .into_client_request()
            .unwrap();
        for (name, value) in headers {
            request.headers_mut().insert(*name, value.parse().unwrap());
        }
        let stream = TcpStream::connect(address).unwrap();
        tungstenite::client(request, stream).map(|(socket, _)| socket)
    }

    fn ask(socket: &mut WebSocket<TcpStream>, kind: proto::request::Request) -> proto::Response {
        let request = proto::Request {
            id: 5,
            request: Some(kind),
        };
        socket
            .send(Message::Binary(request.encode_to_vec().into()))
            .unwrap();
        match socket.read().unwrap() {
            Message::Binary(bytes) => proto::Response::decode(bytes.as_ref()).unwrap(),
            other => panic!("the server answered with {other:?}"),
        }
    }

    fn ping(socket: &mut WebSocket<TcpStream>) -> proto::ResponsePing {
        let response = ask(socket, proto::request::Request::Ping(proto::RequestPing {}));
        assert_eq!(response.id, 5);
        match response.response {
            Some(proto::response::Response::Ping(ping)) => ping,
            other => panic!("ping was answered with {other:?}"),
        }
    }

    /// A server serving a retail install, on a thread of its own.
    fn serve_retail_on_a_thread() -> (SocketAddr, std::thread::JoinHandle<bool>) {
        let data_dir = std::path::PathBuf::from(std::env::var_os("RA2_DIR").expect("set RA2_DIR"));
        let server = Server::bind(ServerConfig {
            port: 0,
            admin_token: TOKEN.to_owned(),
            session: SessionConfig {
                data_dir,
                maps_dir: std::env::temp_dir()
                    .join(format!("vera20k-api-tests-maps-{}", std::process::id())),
            },
        })
        .unwrap();
        let address = server.address();
        (address, std::thread::spawn(move || server.run()))
    }

    /// A two-participant lockstep match on a stock map; its seat tokens.
    fn create_lockstep(socket: &mut WebSocket<TcpStream>) -> Vec<String> {
        let participant = || proto::PlayerSetup {
            r#type: proto::PlayerType::Participant as i32,
            ..Default::default()
        };
        let response = ask(
            socket,
            proto::request::Request::CreateGame(proto::RequestCreateGame {
                map: Some(proto::request_create_game::Map::InstalledMap(
                    "XMP29U2.MAP".to_owned(),
                )),
                player_setup: vec![participant(), participant()],
                random_seed: Some(37),
                allow_debug: true,
                topology: proto::Topology::Lockstep as i32,
                action_delay_frames: 8,
                ..Default::default()
            }),
        );
        let Some(proto::response::Response::CreateGame(created)) = response.response else {
            panic!("create_game was answered with {:?}", response.response);
        };
        assert_eq!(created.error_details, "");
        assert_eq!(created.seat_tokens.len(), 2);
        created.seat_tokens
    }

    /// Send a join and wait `wait` for its answer; `None` when it parks.
    fn join_or_park(
        socket: &mut WebSocket<TcpStream>,
        token: &str,
        wait: Duration,
    ) -> Option<proto::Response> {
        let request = proto::Request {
            id: 11,
            request: Some(proto::request::Request::JoinGame(proto::RequestJoinGame {
                seat_token: token.to_owned(),
                interface: None,
            })),
        };
        socket
            .send(Message::Binary(request.encode_to_vec().into()))
            .unwrap();
        socket.get_ref().set_read_timeout(Some(wait)).unwrap();
        let read = socket.read();
        socket.get_ref().set_read_timeout(None).unwrap();
        match read {
            Ok(Message::Binary(bytes)) => Some(proto::Response::decode(bytes.as_ref()).unwrap()),
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                None
            }
            other => panic!("join_game was answered with {other:?}"),
        }
    }

    /// Join `token` until the session has freed the seat and the join parks.
    /// While the closed client's seat is still taken the join is refused.
    fn join_until_parked(socket: &mut WebSocket<TcpStream>, token: &str) {
        for _ in 0..100 {
            match join_or_park(socket, token, Duration::from_millis(500)) {
                None => return,
                Some(response) => {
                    let Some(proto::response::Response::JoinGame(joined)) = response.response
                    else {
                        panic!("join_game was answered with {:?}", response.response);
                    };
                    assert_eq!(
                        joined.error(),
                        proto::response_join_game::Error::SeatTaken,
                        "{}",
                        joined.error_details
                    );
                    // Give the session a moment to notice the close.
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
        panic!("the closed client's seat stayed taken");
    }

    /// The answer a parked join owes, once the match starts.
    fn read_answer(socket: &mut WebSocket<TcpStream>) -> proto::Response {
        socket
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let read = socket.read();
        socket.get_ref().set_read_timeout(None).unwrap();
        match read {
            Ok(Message::Binary(bytes)) => proto::Response::decode(bytes.as_ref()).unwrap(),
            other => panic!("no join answer: {other:?}"),
        }
    }

    /// A client that goes away while its join is parked frees its seat at
    /// once; another connection takes it with the same token, and the match
    /// still starts.
    #[test]
    #[ignore = "requires the retail install: joins two seats of a stock map"]
    fn a_parked_join_whose_client_disconnects_frees_its_seat() {
        let (address, server) = serve_retail_on_a_thread();
        let bearer = format!("Bearer {TOKEN}");
        let mut admin = connect(address, &[("authorization", &bearer)]).unwrap();
        let tokens = create_lockstep(&mut admin);

        // The first client takes seat 0; its join parks until seat 1 joins,
        // and the client goes away without reading the answer.
        let mut first = connect(address, &[]).unwrap();
        let request = proto::Request {
            id: 10,
            request: Some(proto::request::Request::JoinGame(proto::RequestJoinGame {
                seat_token: tokens[0].clone(),
                interface: None,
            })),
        };
        first
            .send(Message::Binary(request.encode_to_vec().into()))
            .unwrap();
        drop(first);

        // The seat is free again: a new connection with the same token takes
        // it and parks.
        let mut second = connect(address, &[]).unwrap();
        join_until_parked(&mut second, &tokens[0]);
        // A request pipelined while the join is parked is answered after it,
        // in order.
        let request = proto::Request {
            id: 12,
            request: Some(proto::request::Request::Ping(proto::RequestPing {})),
        };
        second
            .send(Message::Binary(request.encode_to_vec().into()))
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));

        // The last seat starts the match, and both joins are answered.
        let mut third = connect(address, &[]).unwrap();
        let started = join_or_park(&mut third, &tokens[1], Duration::from_secs(10))
            .expect("the last join starts the match");
        let Some(proto::response::Response::JoinGame(started)) = started.response else {
            panic!("join_game was answered with {:?}", started.response);
        };
        assert_eq!(started.error_details, "");
        let parked_answer = read_answer(&mut second);
        assert_eq!(parked_answer.id, 11);
        assert_eq!(parked_answer.status(), proto::Status::InGame);
        let joined = match parked_answer.response {
            Some(proto::response::Response::JoinGame(joined)) => joined,
            other => panic!("the parked join was answered with {other:?}"),
        };
        assert_eq!(joined.error_details, "");
        assert_ne!(joined.player_id, started.player_id);
        let pipelined = read_answer(&mut second);
        assert_eq!(pipelined.id, 12);
        assert!(matches!(
            pipelined.response,
            Some(proto::response::Response::Ping(_))
        ));

        let quit = ask(
            &mut admin,
            proto::request::Request::Quit(proto::RequestQuit {}),
        );
        assert_eq!(quit.status(), proto::Status::Quit);
        assert!(server.join().unwrap());
    }

    /// The same, for a client that closes the WebSocket gracefully: the Close
    /// frame is left for the parked wait, not an abrupt FIN.
    #[test]
    #[ignore = "requires the retail install: joins two seats of a stock map"]
    fn a_parked_join_whose_client_closes_gracefully_frees_its_seat() {
        let (address, server) = serve_retail_on_a_thread();
        let bearer = format!("Bearer {TOKEN}");
        let mut admin = connect(address, &[("authorization", &bearer)]).unwrap();
        let tokens = create_lockstep(&mut admin);

        let mut first = connect(address, &[]).unwrap();
        let request = proto::Request {
            id: 10,
            request: Some(proto::request::Request::JoinGame(proto::RequestJoinGame {
                seat_token: tokens[0].clone(),
                interface: None,
            })),
        };
        first
            .send(Message::Binary(request.encode_to_vec().into()))
            .unwrap();
        first.close(None).unwrap();
        drop(first);

        let mut second = connect(address, &[]).unwrap();
        join_until_parked(&mut second, &tokens[0]);

        let mut third = connect(address, &[]).unwrap();
        let started = join_or_park(&mut third, &tokens[1], Duration::from_secs(10))
            .expect("the last join starts the match");
        let Some(proto::response::Response::JoinGame(started)) = started.response else {
            panic!("join_game was answered with {:?}", started.response);
        };
        assert_eq!(started.error_details, "");
        let parked_answer = read_answer(&mut second);
        assert_eq!(parked_answer.status(), proto::Status::InGame);
        let joined = match parked_answer.response {
            Some(proto::response::Response::JoinGame(joined)) => joined,
            other => panic!("the parked join was answered with {other:?}"),
        };
        assert_eq!(joined.error_details, "");
        assert_ne!(joined.player_id, started.player_id);

        let quit = ask(
            &mut admin,
            proto::request::Request::Quit(proto::RequestQuit {}),
        );
        assert_eq!(quit.status(), proto::Status::Quit);
        assert!(server.join().unwrap());
    }

    #[test]
    fn the_handshake_decides_who_is_the_administrator_and_refuses_browsers() {
        let (address, server) = serve_on_a_thread();

        // A page's handshake carries an Origin; a rebound name is not ours.
        assert!(connect(address, &[("origin", "http://example.com")]).is_err());
        assert!(connect(address, &[("host", "example.com")]).is_err());
        assert!(connect(address, &[("authorization", "Bearer wrong")]).is_err());

        let mut seat = connect(address, &[]).unwrap();
        assert!(!ping(&mut seat).admin);
        // Without the token, the server cannot be shut down.
        let refused = ask(
            &mut seat,
            proto::request::Request::Quit(proto::RequestQuit {}),
        );
        assert!(refused.response.is_none() && !refused.error.is_empty());
        // A message that is not a Request is answered, not dropped.
        seat.send(Message::Binary(vec![0xff, 0xff, 0xff].into()))
            .unwrap();
        let Message::Binary(bytes) = seat.read().unwrap() else {
            panic!("no answer to an unreadable message");
        };
        let unreadable = proto::Response::decode(bytes.as_ref()).unwrap();
        assert!(!unreadable.error.is_empty());
        assert_eq!(unreadable.status(), proto::Status::Launched);

        let bearer = format!("Bearer {TOKEN}");
        let mut admin = connect(address, &[("authorization", &bearer)]).unwrap();
        assert!(ping(&mut admin).admin);
        let quit = ask(
            &mut admin,
            proto::request::Request::Quit(proto::RequestQuit {}),
        );
        assert_eq!(quit.status(), proto::Status::Quit);
        // `run` returns once the quit was answered, and says it was a quit.
        assert!(server.join().unwrap());
    }
}
