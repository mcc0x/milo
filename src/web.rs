//! Serves the settings editor on an ephemeral loopback address for this invocation only.

mod assets;
mod http;
#[cfg(unix)]
mod launch;
#[cfg(windows)]
#[path = "web/launch_windows.rs"]
mod launch;
#[cfg(unix)]
mod remote;

use crate::sys::{AsRawFd, SocketFd as _};
use std::ffi::OsStr;
#[cfg(unix)]
use std::fs::File;
use std::io::{self, PipeReader, Read, Write};
#[cfg(unix)]
use std::mem::MaybeUninit;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
#[cfg(unix)]
use std::os::fd::IntoRawFd;
#[cfg(windows)]
use std::os::windows::io::IntoRawHandle as _;
use std::sync::Arc;
#[cfg(unix)]
use std::sync::atomic::AtomicI32;
#[cfg(windows)]
use std::sync::atomic::AtomicIsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

use self::http::{Access, Input, Request, Response, Route};
use self::launch::Launch;
#[cfg(unix)]
use crate::rex;
use crate::rex::Viewers;
use crate::setup::web::Editor;

pub(crate) const DEFAULT_PORT: u16 = 6110;
const IDLE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_CLIENTS: usize = 16;
static STOP: AtomicBool = AtomicBool::new(false);
#[cfg(unix)]
static WAKE_WRITER: AtomicI32 = AtomicI32::new(-1);
#[cfg(windows)]
static WAKE_WRITER: AtomicIsize = AtomicIsize::new(-1);

// Browsers omit the default port in both Host and Origin.
fn http_authority(address: std::net::SocketAddr) -> String {
    if address.port() == 80 { address.ip().to_string() } else { address.to_string() }
}

/// How `milo web` was asked to run.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(windows, allow(dead_code))]
pub(crate) enum Start<'a> {
    /// Serve the editor and open it on this computer.
    Local { open_browser: bool, port: u16 },
    /// Serve the editor for a page that another computer opens at its own
    /// `127.0.0.1:forwarded_port`, through a Rex forward to this one.
    Forwarded { port: u16, forwarded_port: u16 },
    /// Open the editor of another Rex host on this computer.
    Host { host: &'a OsStr, project: Option<&'a OsStr>, open_browser: bool, port: u16 },
}

/// What `milo web --forwarded-port` prints after its link, so that the
/// computer carrying the forward knows which port to carry it to.
pub(crate) const FORWARD_TARGET: &str = "milo web: serving a forward on 127.0.0.1:";

pub(crate) fn run(start: Start<'_>) -> Result<(), String> {
    #[cfg(windows)]
    match start {
        Start::Local { .. } => {}
        Start::Forwarded { .. } => return Err("milo web --forwarded-port is not supported on Windows yet.".into()),
        Start::Host { .. } => return Err("milo web --host is not supported on Windows yet.".into()),
    }
    STOP.store(false, Ordering::Relaxed);
    let wake = WakePipe::open().map_err(|error| format!("could not create a termination pipe: {error}"))?;
    #[cfg(unix)]
    let install =
        |signal| Signal::install(signal).map_err(|error| format!("could not handle termination signals: {error}"));
    #[cfg(unix)]
    let _signals = (install(libc::SIGINT)?, install(libc::SIGTERM)?, install(libc::SIGHUP)?, install(libc::SIGQUIT)?);
    #[cfg(windows)]
    let _control = ConsoleControl::install().map_err(|error| format!("could not handle Ctrl-C: {error}"))?;
    let (open_browser, port, forwarded_port) = match start {
        Start::Local { open_browser, port } => (open_browser, port, None),
        Start::Forwarded { port, forwarded_port } => (false, port, Some(forwarded_port)),
        #[cfg(unix)]
        Start::Host { host, project, open_browser, port } => {
            return remote::run(&remote::Request { host, project, open_browser, port }, &wake.0);
        }
        #[cfg(windows)]
        Start::Host { .. } => unreachable!("refused above"),
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .map_err(|error| format!("could not listen on 127.0.0.1:{port}: {error}; use --port 0 for a free port"))?;
    listener.set_nonblocking(true).map_err(|error| format!("could not configure the listener: {error}"))?;
    let address = listener.local_addr().map_err(|error| format!("could not read the loopback address: {error}"))?;
    // A forwarded page is addressed to the other computer's end of the forward.
    // That one authority is accepted in place of this listener's own, never beside it.
    let host = http_authority(match forwarded_port {
        Some(port) => (Ipv4Addr::LOCALHOST, port).into(),
        None => address,
    });
    let origin = format!("http://{host}");
    let token = random_token().map_err(|error| format!("could not generate a session token: {error}"))?;
    let bearer = format!("Bearer {token}");
    let url = format!("{origin}/#{token}");
    let access = Access { host: &host, origin: &origin, bearer: &bearer };
    {
        let mut stdout = io::stdout().lock();
        writeln!(stdout, "{url}")
            .and_then(|()| match forwarded_port {
                Some(_) => writeln!(stdout, "{FORWARD_TARGET}{}", address.port()),
                None => Ok(()),
            })
            .and_then(|()| stdout.flush())
            .map_err(|error| format!("could not print the editor URL: {error}"))?;
    }
    let mut launcher = None;
    let viewers = if open_browser {
        let checked = open_beside(&wake.0, &mut launcher, viewers);
        let Some(viewers) = checked.map_err(|error| format!("could not check the Rex apps: {error}"))? else {
            return Ok(());
        };
        launcher = launch_browser(&url, viewers);
        viewers
    } else {
        None
    };
    // The listener already holds the browser's connections. None is answered
    // before the editor is whole, and the viewer check need not run twice.
    let opened = open_beside(&wake.0, &mut launcher, move || {
        Editor::open(forwarded_port.is_some(), || if open_browser { viewers } else { self::viewers() })
    });
    let Some(editor) = opened.map_err(|error| format!("could not open the editor: {error}"))? else {
        return Ok(());
    };
    serve(listener, &wake.0, &access, editor, launcher).map_err(|error| format!("settings server: {error}"))
}

/// Which Rex apps could show the page. Milo's Rex integration is not ported to Windows yet, so none is asked there.
fn viewers() -> Option<Viewers> {
    #[cfg(unix)]
    return rex::viewers();
    #[cfg(windows)]
    None
}

fn launch_browser(url: &str, viewers: Option<Viewers>) -> Option<Launch> {
    if STOP.load(Ordering::Relaxed) {
        return None;
    }
    if viewers == Some(Viewers::Elsewhere) {
        // A browser opened here would be on a screen nobody is looking at.
        eprintln!(
            "milo web: no Rex app is open on this computer, so no browser was opened here.\n\
             On the computer you are using, run: milo web --host LABEL\n\
             LABEL is this host's name in `rex hosts`. That opens these settings there through a Rex forward."
        );
        return None;
    }
    match Launch::start(url, true) {
        Ok(launcher) => {
            match launcher.confined() {
                Some(confined) => eprintln!(
                    "milo web: your default browser is a {confined} app, which can't read Milo's private page, \
                     so it was sent a one-time link that only your user account can use."
                ),
                None => eprintln!(
                    "milo web: if your browser says \"File not found\" (a snap or sandboxed browser), paste the URL above into it."
                ),
            }
            Some(launcher)
        }
        Err(error) => {
            eprintln!("milo web: could not open the browser ({error}); open the URL above");
            None
        }
    }
}

/// Runs a startup step off the server loop while keeping the browser handoff
/// in order. Its file must still go when its time is up or Milo is stopped.
/// Returns None when stopped first, leaving the read to the end of the process.
fn open_beside<T: Send + 'static>(
    wake: &PipeReader,
    launcher: &mut Option<Launch>,
    open: impl FnOnce() -> T + Send + 'static,
) -> io::Result<Option<T>> {
    let (ready, done) = io::pipe()?;
    let opening = std::thread::Builder::new().spawn(move || {
        let opened = open();
        // Closing the write end wakes the wait below after the editor is whole.
        drop(done);
        opened
    })?;
    let mut fds =
        [wake, &ready].map(|pipe| crate::sys::pollfd { fd: pipe.as_raw_fd(), events: crate::sys::POLLIN, revents: 0 });
    loop {
        let check = launcher.as_mut().and_then(|launch| launch.poll(Instant::now()));
        if check.is_none() {
            *launcher = None;
        }
        let timeout = check.map_or(-1, |at| crate::term::milliseconds(at.saturating_duration_since(Instant::now())));
        let woken = crate::term::wait_ready(&mut fds, timeout);
        let failed = (woken < 0).then(io::Error::last_os_error);
        if STOP.load(Ordering::Relaxed) || fds[0].revents != 0 {
            *launcher = None;
            return Ok(None);
        }
        match failed {
            Some(error) if error.kind() != io::ErrorKind::Interrupted => return Err(error),
            Some(_) => continue,
            None => {}
        }
        if fds[1].revents != 0 {
            return opening.join().map(Some).map_err(|_| io::Error::other("the startup step failed"));
        }
    }
}

fn random_token() -> io::Result<String> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut bytes = [0; 32];
    #[cfg(unix)]
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    #[cfg(windows)]
    crate::sys::random(&mut bytes)?;
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        token.push(char::from(HEX[usize::from(byte >> 4)]));
        token.push(char::from(HEX[usize::from(byte & 15)]));
    }
    Ok(token)
}

#[cfg(unix)]
extern "C" fn stop(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
    close_wake_writer();
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
}

/// Ctrl-C, Ctrl-Break, closing the console, logging off and shutting down stop the server
/// the way termination signals do on Unix. The handler runs on a thread of its own.
#[cfg(windows)]
unsafe extern "system" fn on_control(_event: u32) -> i32 {
    STOP.store(true, Ordering::Relaxed);
    close_wake_writer();
    1
}

#[cfg(windows)]
struct ConsoleControl;

#[cfg(windows)]
impl ConsoleControl {
    fn install() -> io::Result<Self> {
        // SAFETY: The handler only stores an atomic and closes a handle it takes from that atomic,
        // and it lives for the whole program.
        if unsafe { SetConsoleCtrlHandler(Some(on_control), 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self)
    }
}

#[cfg(windows)]
impl Drop for ConsoleControl {
    fn drop(&mut self) {
        // SAFETY: This removes the handler that `install` added.
        unsafe { SetConsoleCtrlHandler(Some(on_control), 0) };
    }
}

struct WakePipe(PipeReader);

impl WakePipe {
    fn open() -> io::Result<Self> {
        let (reader, writer) = io::pipe()?;
        #[cfg(unix)]
        WAKE_WRITER.store(writer.into_raw_fd(), Ordering::Relaxed);
        #[cfg(windows)]
        WAKE_WRITER.store(writer.into_raw_handle() as isize, Ordering::Relaxed);
        Ok(Self(reader))
    }
}

impl Drop for WakePipe {
    fn drop(&mut self) {
        close_wake_writer();
    }
}

fn close_wake_writer() {
    // Whichever path takes the writer owns it. Closing it wakes poll with POLLHUP,
    // even for a signal delivered on a different thread or just before poll starts.
    let fd = WAKE_WRITER.swap(-1, Ordering::Relaxed);
    if fd >= 0 {
        // SAFETY: The atomic holds the sole write end of the pipe, and close is async-signal-safe.
        #[cfg(unix)]
        unsafe {
            libc::close(fd)
        };
        // SAFETY: The atomic holds the sole write end of the pipe, which nothing else closes.
        #[cfg(windows)]
        unsafe {
            CloseHandle(fd as *mut std::ffi::c_void)
        };
    }
}

#[cfg(unix)]
struct Signal(libc::c_int, libc::sigaction);

#[cfg(unix)]
impl Signal {
    fn install(number: libc::c_int) -> io::Result<Self> {
        // SAFETY: Zeroed flags and a mask initialized by sigemptyset are valid for sigaction.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = stop as *const () as usize;
        // SAFETY: sa_mask is writable storage for the empty signal set.
        unsafe { libc::sigemptyset(&mut action.sa_mask) };
        let mut previous = MaybeUninit::uninit();
        // SAFETY: action is set up for the real handler; previous points to writable storage.
        if unsafe { libc::sigaction(number, &action, previous.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: sigaction succeeded and wrote the previous action into the provided storage.
        Ok(Self(number, unsafe { previous.assume_init() }))
    }
}

#[cfg(unix)]
impl Drop for Signal {
    fn drop(&mut self) {
        // SAFETY: The saved action came from sigaction for the same signal number.
        unsafe { libc::sigaction(self.0, &self.1, std::ptr::null_mut()) };
    }
}

fn serve(
    listener: TcpListener,
    wake: &PipeReader,
    access: &Access<'_>,
    mut editor: Editor,
    launcher: Option<Launch>,
) -> io::Result<()> {
    let snapshot = Arc::new(editor.state());
    let (send, jobs) = mpsc::sync_channel::<EditorJob>(1);
    let (replies, receive) = mpsc::sync_channel(1);
    let (ready, mut notify) = io::pipe()?;
    let mut worker = EditorWorker { send, receive, ready };

    let thread = std::thread::Builder::new().spawn(move || {
        let mut hosted = Vec::new();
        while let Ok(job) = jobs.recv() {
            if STOP.load(Ordering::Relaxed) {
                break;
            }
            let reply = job.apply(&mut editor, &mut hosted);
            if replies.send(reply).is_err() || notify.write_all(&[0]).is_err() {
                break;
            }
        }
    })?;
    let result = serve_clients(listener, wake, access, snapshot, &mut worker, launcher);
    // Pending requests belong to the socket loop and have already been dropped.
    // Finish only the admitted job, then let the editor undo any active trial.
    drop(worker.send);
    thread.join().map_err(|_| io::Error::other("editor worker panicked"))?;
    result
}

struct EditorWorker {
    send: SyncSender<EditorJob>,
    receive: Receiver<Completion>,
    ready: PipeReader,
}

impl EditorWorker {
    fn submit(&self, job: EditorJob) -> io::Result<()> {
        // The poll loop submits only when no other job is in flight.
        self.send.try_send(job).map_err(|_| io::Error::other("editor worker could not accept a job"))
    }

    fn complete(&mut self) -> io::Result<Completion> {
        self.ready.read_exact(&mut [0])?;
        self.receive.try_recv().map_err(|_| io::Error::other("editor worker did not return a result"))
    }
}

fn serve_clients(
    listener: TcpListener,
    wake: &PipeReader,
    access: &Access<'_>,
    mut snapshot: Arc<String>,
    worker: &mut EditorWorker,
    mut launcher: Option<Launch>,
) -> io::Result<()> {
    let mut clients: Vec<Client> = Vec::with_capacity(MAX_CLIENTS);
    let mut fds = [crate::sys::pollfd { fd: -1, events: crate::sys::POLLIN, revents: 0 }; MAX_CLIENTS + 3];
    fds[1].fd = wake.as_raw_fd();
    fds[2].fd = worker.ready.as_raw_fd();
    let mut active: Option<Client> = None;
    let mut pending: Option<(Client, EditorJob)> = None;
    let mut last_activity = Instant::now();
    let mut closing = false;
    while !STOP.load(Ordering::Relaxed) && last_activity.elapsed() < IDLE_TIMEOUT {
        let now = Instant::now();
        clients.retain(|client| client.deadline > now);
        if closing && clients.is_empty() {
            break;
        }
        let mut deadline = last_activity + IDLE_TIMEOUT;
        if let Some((client, _)) = &pending {
            deadline = deadline.min(client.deadline);
        }
        if let Some(launch) = &mut launcher {
            if let Some(check) = launch.poll(now) {
                deadline = deadline.min(check);
            } else {
                launcher = None;
            }
        }
        let polled_clients = clients.len();
        let sockets = polled_clients + usize::from(active.is_some()) + usize::from(pending.is_some());
        fds[0].fd = if closing || sockets == MAX_CLIENTS { -1 } else { listener.socket_fd() };
        for (fd, client) in fds[3..].iter_mut().zip(&clients) {
            deadline = deadline.min(client.deadline);
            *fd = crate::sys::pollfd { fd: client.socket.socket_fd(), events: client.interest(), revents: 0 };
        }
        let timeout = crate::term::milliseconds(deadline.saturating_duration_since(Instant::now()));
        let ready = crate::term::wait_ready(&mut fds[..polled_clients + 3], timeout);
        if STOP.load(Ordering::Relaxed) || fds[1].revents != 0 {
            break;
        }
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if pending.as_ref().is_some_and(|(client, _)| client.deadline <= Instant::now()) {
            let (mut client, _) = pending.take().expect("expired pending request");
            client.reply(Response::busy());
            clients.push(client);
        }
        if ready == 0 {
            continue;
        }
        if fds[2].revents != 0 {
            let completion = worker.complete()?;
            let mut client = active.take().expect("completion follows a job");
            client.reply(completion.response);
            last_activity = Instant::now();
            if completion.close {
                // Only flush the close response; never submit another job.
                clients.clear();
                clients.push(client);
                pending = None;
                closing = true;
                continue;
            }
            if let Some(state) = completion.snapshot {
                snapshot = state;
            }
            clients.push(client);
            if let Some((client, job)) = pending.take()
                && !STOP.load(Ordering::Relaxed)
            {
                worker.submit(job)?;
                active = Some(client);
            }
        }
        // A tail entry moved by swap_remove was either already visited or appended after poll.
        for index in (0..polled_clients).rev() {
            if STOP.load(Ordering::Relaxed) {
                break;
            }
            if fds[index + 3].revents == 0 {
                continue;
            }
            if clients[index].deadline <= Instant::now() {
                clients.swap_remove(index);
                continue;
            }
            let progress = clients[index].step(access, &snapshot);
            if matches!(progress, Ok(Progress::Reply { authenticated: true } | Progress::Job(_))) {
                last_activity = Instant::now();
                if let Some(launcher) = &mut launcher {
                    launcher.connected();
                }
            }
            match progress {
                Ok(Progress::Wait | Progress::Reply { .. }) => {}
                Ok(Progress::Handoff(nonce)) => {
                    let client = &mut clients[index];
                    let location = match (&mut launcher, client.socket.peer_addr(), client.socket.local_addr()) {
                        (Some(launch), Ok(peer), Ok(server)) => launch.redeem(&nonce, peer, server, Instant::now()),
                        _ => None,
                    };
                    client
                        .reply(location.map_or_else(Response::handoff_gone, |location| Response::see_other(&location)));
                }
                Ok(Progress::Job(job)) => {
                    if active.is_none() {
                        worker.submit(job)?;
                        active = Some(clients.swap_remove(index));
                    } else if pending.is_none() {
                        // One queued job leaves space for independent asset and state reads.
                        let mut client = clients.swap_remove(index);
                        client.deadline = Instant::now() + IO_TIMEOUT;
                        pending = Some((client, job));
                    } else {
                        clients[index].reply(Response::busy());
                    }
                }
                Ok(Progress::Done) | Err(_) => {
                    clients.swap_remove(index);
                }
            }
        }
        if !closing && !STOP.load(Ordering::Relaxed) && fds[0].revents != 0 {
            match listener.accept() {
                Ok((socket, peer)) if peer.ip().is_loopback() => clients.push(Client::new(socket)?),
                Ok(_) => {}
                Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

struct Client {
    socket: TcpStream,
    exchange: Exchange,
    deadline: Instant,
}

enum Exchange {
    Reading(Request),
    Writing(Response),
}

enum Progress {
    Wait,
    Reply {
        authenticated: bool,
    },
    /// A one-time link, answered by whoever holds the browser handoff.
    Handoff(http::Nonce),
    Job(EditorJob),
    Done,
}

impl Client {
    fn new(socket: TcpStream) -> io::Result<Self> {
        socket.set_nonblocking(true)?;
        Ok(Self { socket, exchange: Exchange::Reading(Request::default()), deadline: Instant::now() + IO_TIMEOUT })
    }

    fn interest(&self) -> libc::c_short {
        match self.exchange {
            Exchange::Reading(_) => crate::sys::POLLIN,
            Exchange::Writing(_) => crate::sys::POLLOUT,
        }
    }

    fn step(&mut self, access: &Access<'_>, snapshot: &Arc<String>) -> io::Result<Progress> {
        let (response, authenticated) = match &mut self.exchange {
            Exchange::Reading(input) => match input.read_from(&mut self.socket, access)? {
                Input::Wait => return Ok(Progress::Wait),
                Input::Disconnected => return Ok(Progress::Done),
                Input::Rejected(rejection) => (rejection.response(), false),
                Input::Ready(Route::Handoff(nonce)) => return Ok(Progress::Handoff(nonce)),
                Input::Ready(
                    route @ (Route::Action
                    | Route::MenuIndicator
                    | Route::Close
                    | Route::TelegramChats
                    | Route::HostedConnect
                    | Route::Transfer),
                ) => {
                    return Ok(Progress::Job(EditorJob { route, request: std::mem::take(input) }));
                }
                Input::Ready(route) => {
                    let authenticated = route.authenticated();
                    (respond_read(route, snapshot), authenticated)
                }
            },
            Exchange::Writing(output) => {
                return Ok(if output.write_to(&mut self.socket)? { Progress::Done } else { Progress::Wait });
            }
        };
        self.reply(response);
        Ok(Progress::Reply { authenticated })
    }

    fn reply(&mut self, response: Response) {
        self.exchange = Exchange::Writing(response);
        self.deadline = Instant::now() + IO_TIMEOUT;
    }
}

fn respond_read(route: Route, snapshot: &Arc<String>) -> Response {
    match route {
        Route::Static(asset) => asset.response(),
        Route::State => Response::json(Arc::clone(snapshot)),
        Route::Action
        | Route::MenuIndicator
        | Route::Close
        | Route::TelegramChats
        | Route::HostedConnect
        | Route::Transfer => unreachable!("route runs on the editor worker"),
        Route::Handoff(_) => unreachable!("the browser handoff answers its own link"),
    }
}

struct EditorJob {
    route: Route,
    request: Request,
}

struct Completion {
    response: Response,
    snapshot: Option<Arc<String>>,
    close: bool,
}

impl EditorJob {
    fn apply(self, editor: &mut Editor, hosted: &mut Vec<HostedReceipt>) -> Completion {
        let body = self.request.body();
        if cfg!(windows) && matches!(self.route, Route::TelegramChats | Route::HostedConnect) {
            let response = Response::bad_request("Alerts are not supported on Windows yet.");
            return Completion { response, snapshot: None, close: false };
        }
        if self.route == Route::MenuIndicator {
            // The committed draft snapshot can be served while the worker is busy.
            // Only this explicit menu read needs to observe another client's save.
            let response = Response::json(Arc::new(editor.menu_indicator().to_string()));
            return Completion { response, snapshot: None, close: false };
        }
        if self.route == Route::Close {
            let (response, close) = respond_close(body, editor);
            return Completion { response, snapshot: None, close };
        }
        if self.route == Route::TelegramChats {
            return Completion { response: respond_telegram_chats(body, editor), snapshot: None, close: false };
        }
        if self.route == Route::HostedConnect {
            return respond_hosted_connect(body, editor, hosted);
        }
        if self.route == Route::Transfer {
            return respond_transfer(body, editor);
        }
        let (response, snapshot) = match editor.action(body) {
            Ok(state) => {
                let snapshot = Arc::new(state);
                (Response::json(Arc::clone(&snapshot)), snapshot)
            }
            // A failed action may still change what the editor reports.
            Err(error) => (Response::bad_request(&error), Arc::new(editor.state())),
        };
        Completion { response, snapshot: Some(snapshot), close: false }
    }
}

fn respond_close(body: &[u8], editor: &mut Editor) -> (Response, bool) {
    use crate::setup::web::CloseError;

    let Some(version) = http::close_version(body) else {
        return (Response::bad_request("Invalid draft version. Refresh the editor state and try Done again."), false);
    };
    let response = match editor.close(version) {
        Ok(()) => return (Response::no_content(), true),
        Err(CloseError::Stale) => Response::conflict(
            "The draft changed in another request. Refresh the editor state and review it before trying Done again.",
        ),
        Err(CloseError::Trial(why)) => Response::conflict(&format!(
            "The editor is still open. {why} Check the original Rex tab before trying Done again."
        )),
    };
    (response, false)
}

/// A preview or an export answers with its own data and leaves the editor
/// as it was. An import or its undo answers with the editor's new state.
fn respond_transfer(body: &[u8], editor: &mut Editor) -> Completion {
    use crate::setup::web::TransferReply::{Changed, Data, Refused, Stale};

    let unchanged = |response| Completion { response, snapshot: None, close: false };
    match editor.transfer(body) {
        Data(data) => unchanged(Response::json_owned(data)),
        Changed(state) => {
            let snapshot = Arc::new(state);
            Completion { response: Response::json(Arc::clone(&snapshot)), snapshot: Some(snapshot), close: false }
        }
        Stale(why) => unchanged(Response::conflict(&why)),
        Refused(why) => unchanged(Response::bad_request(&why)),
    }
}

fn respond_telegram_chats(body: &[u8], editor: &Editor) -> Response {
    use crate::alerts::TelegramChatsError::{InvalidToken, Unavailable};

    match http::telegram_token(body).ok_or(InvalidToken).and_then(|token| editor.telegram_chats(&token)) {
        Ok(chats) => Response::json_owned(chats),
        Err(InvalidToken) => Response::bad_request("Enter a valid Telegram bot token from BotFather."),
        Err(Unavailable) => Response::bad_gateway(
            "Could not look up Telegram chats. Check the bot token or enter the chat ID manually.",
        ),
    }
}

struct HostedReceipt {
    key: String,
    end: Instant,
    outcome: HostedOutcome,
}

#[derive(Clone, Copy)]
enum HostedOutcome {
    Saved,
    Discarded { cleanup_confirmed: bool },
}

fn respond_hosted_connect(body: &[u8], editor: &mut Editor, receipts: &mut Vec<HostedReceipt>) -> Completion {
    use crate::alerts::relay::{ConnectError, Connected, ConnectionRequest};
    use crate::setup::web::HostedSaveError;

    let plain = |response| Completion { response, snapshot: None, close: false };
    let request = match ConnectionRequest::parse(body) {
        Ok(request) => request,
        Err(error) => return plain(hosted_error(error)),
    };
    let Some((version, key)) = request.save() else {
        if request.provider() == crate::alerts::Destination::Telegram
            && let Err(error) = editor.check_telegram_reconnect()
        {
            return Completion {
                response: Response::conflict(&error),
                snapshot: Some(Arc::new(editor.state())),
                close: false,
            };
        }
        return plain(match request.run() {
            Ok(Connected::Ready(reply)) => Response::json_owned(reply),
            Ok(Connected::Pending) => Response::pairing_pending(),
            Ok(Connected::Claimed(_)) => hosted_error(ConnectError::Invalid),
            Err(error) => hosted_error(error),
        });
    };
    // A retry after a lost local response must not apply the same change twice,
    // or re-save a Discord webhook deleted after a failed local write.
    let now = Instant::now();
    if let Some(reply) = hosted_replay(receipts, key, now, editor) {
        return reply;
    }
    let outcome = match editor.save_hosted_connection(version, &request) {
        Ok(state) => (HostedOutcome::Saved, hosted_saved(state)),
        Err(HostedSaveError::Pending) => return plain(Response::pairing_pending()),
        Err(HostedSaveError::Stale) => {
            return plain(Response::conflict("Settings changed. Review the destination and try Save again."));
        }
        Err(HostedSaveError::Relay(error)) => return plain(hosted_error(error)),
        Err(HostedSaveError::Local(error)) => {
            return Completion {
                response: Response::error("500 Internal Server Error", &error),
                snapshot: Some(Arc::new(editor.state())),
                close: false,
            };
        }
        Err(HostedSaveError::Discarded { cleanup_confirmed }) => (
            HostedOutcome::Discarded { cleanup_confirmed },
            Completion {
                response: Response::pairing_discarded(cleanup_confirmed),
                snapshot: Some(Arc::new(editor.state())),
                close: false,
            },
        ),
    };
    // This covers the entire relay receipt lifetime, which began before Save.
    let (outcome, reply) = outcome;
    receipts.push(HostedReceipt { key: key.into(), end: now + Duration::from_secs(600), outcome });
    reply
}

fn hosted_replay(receipts: &mut Vec<HostedReceipt>, key: &str, now: Instant, editor: &Editor) -> Option<Completion> {
    receipts.retain(|receipt| receipt.end > now);
    let receipt = receipts.iter().find(|receipt| receipt.key == key)?;
    Some(match receipt.outcome {
        HostedOutcome::Saved => hosted_saved(editor.state()),
        HostedOutcome::Discarded { cleanup_confirmed } => {
            Completion { response: Response::pairing_discarded(cleanup_confirmed), snapshot: None, close: false }
        }
    })
}

fn hosted_saved(state: String) -> Completion {
    let snapshot = Arc::new(state);
    Completion { response: Response::json(Arc::clone(&snapshot)), snapshot: Some(snapshot), close: false }
}

fn hosted_error(error: crate::alerts::relay::ConnectError) -> Response {
    use crate::alerts::relay::ConnectError;

    match error {
        ConnectError::Invalid => Response::bad_request("Invalid hosted connection request."),
        ConnectError::Proof => Response::bad_request("The finish code did not match. Check the code and try again."),
        ConnectError::Expired => Response::error("404 Not Found", "This connection expired or was already claimed."),
        ConnectError::Busy => {
            Response::error("429 Too Many Requests", "Too many connection requests. Try again shortly.")
        }
        // The relay answers 503 for a provider it has switched off, and equally for a passing
        // limit: Telegram still catching up, or too many pairings waiting.
        ConnectError::Disabled => Response::error(
            "503 Service Unavailable",
            "Milo's connection service cannot set up this provider right now. Try again later.",
        ),
        ConnectError::Unavailable => Response::bad_gateway("Could not reach Milo's connection service."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::Fixture;

    fn close(editor: &mut Editor, body: &[u8], status: &[u8], should_close: bool) -> Vec<u8> {
        let (mut response, close) = respond_close(body, editor);
        let mut wire = Vec::new();
        while !response.write_to(&mut wire).unwrap() {}
        assert!(wire.starts_with(status), "{}", String::from_utf8_lossy(&wire));
        assert_eq!(close, should_close);
        wire
    }

    #[test]
    fn hosted_save_replays_are_terminal_and_expire() {
        let fixture = Fixture::folder();
        let editor = Editor::test_outside(&fixture);
        let now = Instant::now();
        let end = now + Duration::from_secs(600);
        let mut receipts = vec![
            HostedReceipt { key: "saved".into(), end, outcome: HostedOutcome::Saved },
            HostedReceipt {
                key: "discarded".into(),
                end,
                outcome: HostedOutcome::Discarded { cleanup_confirmed: true },
            },
        ];
        let saved = hosted_replay(&mut receipts, "saved", now, &editor).unwrap();
        assert!(saved.snapshot.is_some());
        let discarded = hosted_replay(&mut receipts, "discarded", now, &editor).unwrap();
        assert!(discarded.snapshot.is_none());
        let mut response = discarded.response;
        let mut wire = Vec::new();
        while !response.write_to(&mut wire).unwrap() {}
        assert!(wire.starts_with(b"HTTP/1.1 410 Gone\r\n"));
        assert!(wire.ends_with(br#"{"cleanupConfirmed":true}"#));
        assert!(hosted_replay(&mut receipts, "discarded", end, &editor).is_none());
        assert!(receipts.is_empty());
    }

    #[test]
    fn a_relay_503_is_reported_as_temporary_not_as_a_provider_switched_off() {
        use crate::alerts::relay::ConnectError;

        // The relay also answers 503 while Telegram catches up or pairings are at their limit.
        let mut response = hosted_error(ConnectError::Disabled);
        let mut wire = Vec::new();
        while !response.write_to(&mut wire).unwrap() {}
        let reply = String::from_utf8(wire).unwrap();
        assert!(reply.starts_with("HTTP/1.1 503 Service Unavailable\r\n"), "{reply}");
        let body = reply.split_once("\r\n\r\n").unwrap().1.to_ascii_lowercase();
        assert!(body.contains("try again"), "{body}");
        for claim in ["not enabled", "disabled", "not configured", "unconfigured"] {
            assert!(!body.contains(claim), "{body}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn forwards_and_other_hosts_are_not_supported_on_windows_yet() {
        assert_eq!(
            run(Start::Forwarded { port: 0, forwarded_port: 80 }),
            Err("milo web --forwarded-port is not supported on Windows yet.".into())
        );
        let host = Start::Host { host: OsStr::new("example"), project: None, open_browser: false, port: 0 };
        assert_eq!(run(host), Err("milo web --host is not supported on Windows yet.".into()));
    }

    #[test]
    fn a_save_over_http_is_there_after_the_server_restarts() {
        const BEARER: &str = "Bearer restart";
        let folder = Fixture::folder();

        fn exchange(address: std::net::SocketAddr, method: &str, path: &str, body: &str) -> String {
            let mut socket = TcpStream::connect(address).unwrap();
            socket.set_read_timeout(Some(IO_TIMEOUT * 2)).unwrap();
            write!(
                socket,
                "{method} {path} HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\nAuthorization: {BEARER}\r\n\
                 Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            let mut reply = String::new();
            socket.read_to_string(&mut reply).unwrap();
            reply
        }

        // One server's whole life: what `visit` does with its address, then Done.
        let session = |visit: &dyn Fn(std::net::SocketAddr) -> u64| {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            listener.set_nonblocking(true).unwrap();
            let address = listener.local_addr().unwrap();
            let host = address.to_string();
            let origin = format!("http://{host}");
            let access = Access { host: &host, origin: &origin, bearer: BEARER };
            let (wake, running) = io::pipe().unwrap();
            std::thread::scope(|scope| {
                let server = scope.spawn(|| serve(listener, &wake, &access, Editor::test_outside(&folder), None));
                // A failed check stops the server instead of leaving it to wait for Done.
                let _stop_on_failure = running;
                let version = visit(address);
                let done = exchange(address, "POST", "/api/close", &format!(r#"{{"version":{version}}}"#));
                assert!(done.starts_with("HTTP/1.1 204 No Content\r\n"), "{done}");
                server.join().unwrap().unwrap();
            });
        };

        session(&|address| {
            let state = exchange(address, "GET", "/api/state", "");
            assert!(state.contains(r#""appearance":{"icons":"plain""#), "{state}");
            let set = r#"{"version":1,"action":"set","field":"appearance.icons","value":"off"}"#;
            assert!(exchange(address, "POST", "/api/action", set).starts_with("HTTP/1.1 200 OK\r\n"));
            let save = r#"{"version":2,"action":"save","group":"preferences","scope":"global"}"#;
            let saved = exchange(address, "POST", "/api/action", save);
            assert!(saved.starts_with("HTTP/1.1 200 OK\r\n") && saved.contains(r#""dirty":false"#), "{saved}");
            3
        });
        session(&|address| {
            let state = exchange(address, "GET", "/api/state", "");
            assert!(state.contains(r#""appearance":{"icons":"off""#), "the save was lost on restart: {state}");
            1
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_confined_browser_follows_its_one_time_link_to_the_session_once() {
        let folder = Fixture::folder();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let host = address.to_string();
        let origin = format!("http://{host}");
        let url = format!("{origin}/#0123456789abcdef");
        let access = Access { host: &host, origin: &origin, bearer: "Bearer 0123456789abcdef" };
        let mut opener = std::process::Command::new("/bin/sh");
        opener.args(["-c", r#"printf '%s' "$1" > link"#, "opener"]).current_dir(&folder.root);
        let launch = Launch::link(opener, &url, launch::Confinement::Snap).unwrap();
        let link = folder.root.join("link");
        let until = Instant::now() + IO_TIMEOUT;
        while std::fs::read_to_string(&link).map_or(true, |link| link.is_empty()) {
            assert!(Instant::now() < until, "the opener was not given the link");
            std::thread::sleep(Duration::from_millis(5));
        }
        let path = std::fs::read_to_string(&link).unwrap().strip_prefix(&origin).unwrap().to_owned();

        let get = |path: &str, host: &str| {
            let mut socket = TcpStream::connect(address).unwrap();
            socket.set_read_timeout(Some(IO_TIMEOUT * 2)).unwrap();
            write!(socket, "GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
            let mut reply = String::new();
            socket.read_to_string(&mut reply).unwrap();
            reply
        };
        let (wake, running) = io::pipe().unwrap();
        std::thread::scope(|scope| {
            let server = scope.spawn(|| serve(listener, &wake, &access, Editor::test_outside(&folder), Some(launch)));
            let _stop_on_failure = running;
            let rebound = get(&path, "rebound.example");
            assert!(rebound.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{rebound}");
            let wrong = get(&format!("/open/{}", "0".repeat(64)), &host);
            assert!(wrong.starts_with("HTTP/1.1 410 Gone\r\n"), "{wrong}");

            let opened = get(&path, &host);
            assert!(opened.starts_with("HTTP/1.1 303 See Other\r\n"), "{opened}");
            assert!(opened.contains(&format!("\r\nLocation: {url}\r\n")), "{opened}");
            let again = get(&path, &host);
            assert!(again.starts_with("HTTP/1.1 410 Gone\r\n") && !again.contains("0123456789abcdef"), "{again}");

            let mut socket = TcpStream::connect(address).unwrap();
            write!(
                socket,
                "POST /api/close HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nAuthorization: {}\r\n\
                 Content-Type: application/json\r\nContent-Length: 13\r\n\r\n{{\"version\":1}}",
                access.bearer
            )
            .unwrap();
            let mut done = String::new();
            socket.read_to_string(&mut done).unwrap();
            assert!(done.starts_with("HTTP/1.1 204 No Content\r\n"), "{done}");
            server.join().unwrap().unwrap();
        });
    }

    #[test]
    fn session_authority_matches_browser_origin_serialization() {
        assert_eq!(http_authority((Ipv4Addr::LOCALHOST, 80).into()), "127.0.0.1");
        assert_eq!(http_authority((Ipv4Addr::LOCALHOST, 6110).into()), "127.0.0.1:6110");
    }

    #[cfg(unix)]
    /// A browser handoff made by an opener that runs `script`, and a count of the files left of it.
    fn handoff(folder: &Fixture, script: &str) -> (Option<Launch>, impl Fn() -> usize) {
        let mut opener = std::process::Command::new("/bin/sh");
        opener.args(["-c", script]);
        let launch = Launch::spawn(&folder.root, opener, "http://127.0.0.1:6110/#0123456789abcdef").unwrap();
        let root = folder.root.clone();
        (Some(launch), move || std::fs::read_dir(&root).unwrap().count())
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_handoff_is_removed_while_the_editor_is_still_opening() {
        let folder = Fixture::folder();
        let (mut launcher, left) = handoff(&folder, "exit 1");
        let (wake, _running) = io::pipe().unwrap();
        let (release, gate) = mpsc::channel::<()>();
        std::thread::scope(|scope| {
            let opening = scope.spawn(|| open_beside(&wake, &mut launcher, move || gate.recv().is_ok()));
            let until = Instant::now() + IO_TIMEOUT * 4;
            while left() != 0 {
                assert!(Instant::now() < until, "the handoff outlived its opener while Rex was still asked");
                std::thread::sleep(Duration::from_millis(5));
            }
            release.send(()).unwrap();
            assert_eq!(opening.join().unwrap().unwrap(), Some(true));
        });
        assert!(launcher.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn stopping_while_the_editor_opens_removes_the_handoff_without_waiting_for_it() {
        let folder = Fixture::folder();
        let (mut launcher, left) = handoff(&folder, "exit 0");
        let (wake, stop) = io::pipe().unwrap();
        // Rex never answers: the opening is still waiting when the test ends.
        let (_never, gate) = mpsc::channel::<()>();
        std::thread::scope(|scope| {
            let opening = scope.spawn(|| open_beside(&wake, &mut launcher, move || gate.recv().is_ok()));
            assert_eq!(left(), 1);
            drop(stop);
            assert_eq!(opening.join().unwrap().unwrap(), None);
        });
        assert_eq!(left(), 0);
        assert!(launcher.is_none());
    }

    #[test]
    fn expired_queued_actions_receive_busy_without_being_submitted() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let host = address.to_string();
        let origin = format!("http://{host}");
        let access = Access { host: &host, origin: &origin, bearer: "Bearer test" };
        let (wake, stop) = io::pipe().unwrap();
        let (ready, _notify) = io::pipe().unwrap();
        let (send, jobs) = mpsc::sync_channel(1);
        let (_replies, receive) = mpsc::sync_channel(1);
        let mut worker = EditorWorker { send, receive, ready };
        std::thread::scope(|scope| {
            let server = scope.spawn(|| serve_clients(listener, &wake, &access, Arc::default(), &mut worker, None));
            let _stop_on_exit = stop;
            let request = || {
                let mut socket = TcpStream::connect(address).unwrap();
                write!(socket, "POST /api/action HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nAuthorization: Bearer test\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}").unwrap();
                socket
            };
            let _active = request();
            jobs.recv_timeout(IO_TIMEOUT).unwrap();
            let mut pending = request();
            pending.set_read_timeout(Some(IO_TIMEOUT * 2)).unwrap();
            let mut reply = String::new();
            pending.read_to_string(&mut reply).unwrap();
            assert!(reply.starts_with("HTTP/1.1 503 Service Unavailable\r\n"), "{reply}");
            assert!(jobs.try_recv().is_err());
            drop(_stop_on_exit);
            server.join().unwrap().unwrap();
        });
    }

    #[test]
    fn only_the_current_draft_version_can_close_the_session() {
        let folder = Fixture::folder();
        let mut editor = Editor::test_outside(&folder);
        let seen = editor.version();
        let edit = format!(r#"{{"version":{seen},"action":"set","field":"layout.width","value":0.41}}"#);
        let newer_draft = editor.action(edit.as_bytes()).unwrap();
        assert!(newer_draft.contains(r#""dirty":true"#));

        close(&mut editor, b"{}", b"HTTP/1.1 400 Bad Request\r\n", false);
        let stale = format!(r#"{{"version":{seen}}}"#);
        let conflict = close(&mut editor, stale.as_bytes(), b"HTTP/1.1 409 Conflict\r\n", false);
        assert!(String::from_utf8_lossy(&conflict).contains("Refresh the editor state"));
        assert_eq!(editor.state(), newer_draft);

        let current = format!(r#"{{"version":{}}}"#, editor.version());
        close(&mut editor, current.as_bytes(), b"HTTP/1.1 204 No Content\r\n", true);
    }

    #[cfg(unix)]
    #[test]
    fn close_waits_for_the_active_trial_to_undo() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt as _;

        // Give the Rex CLI probe an isolated environment without changing it for other tests.
        const CHILD: &str = "MILO_TEST_WEB_TRIAL_CLOSE";
        if std::env::var_os(CHILD).is_none() {
            let folder = Fixture::folder();
            // Beside the folder Milo is run in, never in it: Milo runs no `rex` from there.
            let rex = folder.root.join("bin/rex");
            fs::create_dir(folder.root.join("bin")).unwrap();
            fs::write(
                &rex,
                concat!(
                    "#!/bin/sh\n/bin/cat >/dev/null\n",
                    "for arg do case \"$arg\" in\n",
                    "milo_operation=context) printf 'window:test\\nok - 120 40\\n'; exit;;\n",
                    "milo_operation=trial) echo 'ok window:test tiled outline=block:test'; exit;;\n",
                    "milo_operation=undo) echo undo >> undo.log; if [ -f allow-undo ]; then echo ok; ",
                    "else echo blocked; fi; exit;;\n",
                    "esac; done\nexit 1\n",
                ),
            )
            .unwrap();
            fs::set_permissions(rex, fs::Permissions::from_mode(0o700)).unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "web::tests::close_waits_for_the_active_trial_to_undo", "--nocapture"])
                .env(CHILD, "1")
                .env("HOME", &folder.root)
                .env("XDG_CONFIG_HOME", folder.root.join("config"))
                .env("XDG_STATE_HOME", folder.root.join("state"))
                .env("PATH", folder.root.join("bin"))
                .env("REX_CONFIG", folder.root.join("init.lua"))
                .env("TERM", "xterm-rex")
                .env_remove("TERM_PROGRAM")
                .env("REX_SESSION", "session:test")
                .env("REX_BLOCK", "block:shell")
                .current_dir(&folder.root)
                .output()
                .unwrap();
            assert!(
                output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
            return;
        }

        let mut editor = Editor::open(false, || None);
        let seen = editor.version();
        let request = format!(r#"{{"version":{seen},"action":"try"}}"#);
        let active = editor.action(request.as_bytes()).unwrap();
        assert!(active.contains(r#""trial":true"#));

        let stale = format!(r#"{{"version":{seen}}}"#);
        close(&mut editor, stale.as_bytes(), b"HTTP/1.1 409 Conflict\r\n", false);
        assert!(matches!(fs::metadata("undo.log"), Err(error) if error.kind() == io::ErrorKind::NotFound));

        let current = format!(r#"{{"version":{}}}"#, editor.version());
        let rejected = close(&mut editor, current.as_bytes(), b"HTTP/1.1 409 Conflict\r\n", false);
        assert!(String::from_utf8_lossy(&rejected).contains("The editor is still open. Could not undo every pane"));
        assert_eq!(editor.state(), active);
        assert_eq!(fs::read_to_string("undo.log").unwrap(), "undo\n");

        fs::write("allow-undo", "").unwrap();
        close(&mut editor, current.as_bytes(), b"HTTP/1.1 204 No Content\r\n", true);
        assert_eq!(fs::read_to_string("undo.log").unwrap(), "undo\nundo\n");
        drop(editor);
        assert_eq!(fs::read_to_string("undo.log").unwrap(), "undo\nundo\n");
    }

    #[cfg(unix)]
    #[test]
    fn reads_serve_the_committed_snapshot_while_an_action_waits_for_rex() {
        use std::fs;
        use std::net::SocketAddr;
        use std::os::unix::fs::PermissionsExt as _;
        use std::thread;

        const TEST: &str = "web::tests::reads_serve_the_committed_snapshot_while_an_action_waits_for_rex";
        const CHILD: &str = "MILO_TEST_WEB_SLOW_ACTION";
        if std::env::var_os(CHILD).is_none() {
            let folder = Fixture::folder();
            let rex = folder.root.join("bin/rex");
            folder.write(
                "bin/rex",
                concat!(
                    "#!/bin/sh\n/bin/cat >/dev/null\n",
                    "for arg do case \"$arg\" in\n",
                    "milo_operation=context)\n",
                    "if [ -f pause-context ]; then\n",
                    "  : > context-entered\n",
                    "  retries=200\n",
                    "  until [ -f release-context ]; do\n",
                    "    [ \"$retries\" -gt 0 ] || exit 1\n",
                    "    retries=$((retries - 1))\n",
                    "    /bin/sleep 0.05\n",
                    "  done\n",
                    "fi\n",
                    "printf 'window:test\\nok - 120 40\\n'; exit;;\n",
                    "esac; done\nexit 1\n",
                ),
            );
            fs::set_permissions(rex, fs::Permissions::from_mode(0o700)).unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST, "--nocapture"])
                .env(CHILD, "1")
                .env("HOME", &folder.root)
                .env("XDG_CONFIG_HOME", folder.root.join("config"))
                .env("XDG_STATE_HOME", folder.root.join("state"))
                .env("PATH", folder.root.join("bin"))
                .env("REX_CONFIG", folder.root.join("init.lua"))
                .env("TERM", "xterm-rex")
                .env_remove("TERM_PROGRAM")
                .env("REX_SESSION", "session:test")
                .env("REX_BLOCK", "block:shell")
                .current_dir(&folder.root)
                .output()
                .unwrap();
            assert!(
                output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
            return;
        }

        const TEST_WAIT: Duration = Duration::from_secs(2);
        const BEARER: &str = "Bearer gated-doctor";

        fn request(address: SocketAddr, method: &str, path: &str, body: &str) -> TcpStream {
            let mut socket = TcpStream::connect_timeout(&address, TEST_WAIT).unwrap();
            socket.set_read_timeout(Some(TEST_WAIT)).unwrap();
            socket.set_write_timeout(Some(TEST_WAIT)).unwrap();
            write!(
                socket,
                "{method} {path} HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\nAuthorization: {BEARER}\r\n\
                 Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            socket
        }

        fn reply(mut socket: TcpStream, status: &str) -> String {
            let mut wire = String::new();
            socket.read_to_string(&mut wire).unwrap();
            assert!(wire.starts_with(status), "{wire}");
            wire.split_once("\r\n\r\n").unwrap().1.to_owned()
        }

        let editor = Editor::open(false, || None);
        let version = editor.version();
        let original = editor.state();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let host = address.to_string();
        let origin = format!("http://{host}");
        let access = Access { host: &host, origin: &origin, bearer: BEARER };
        let (wake, writer) = io::pipe().unwrap();
        thread::scope(|scope| {
            let browser = scope.spawn(move || {
                let _stop_on_exit = writer;
                fs::write("pause-context", "").unwrap();
                let doctor = format!(r#"{{"version":{version},"action":"doctor"}}"#);
                let active = request(address, "POST", "/api/action", &doctor);
                let deadline = Instant::now() + TEST_WAIT;
                while !std::path::Path::new("context-entered").exists() {
                    assert!(Instant::now() < deadline, "Doctor did not reach the Rex gate");
                    thread::sleep(Duration::from_millis(10));
                }
                // Both reads must complete before the Rex probe is allowed to finish.
                let state = || reply(request(address, "GET", "/api/state", ""), "HTTP/1.1 200 OK\r\n");
                assert_eq!(state(), original);
                let index = reply(request(address, "GET", "/", ""), "HTTP/1.1 200 OK\r\n");
                assert!(index.contains("Milo"));

                let stale = format!(r#"{{"version":{version}}}"#);
                let a = request(address, "POST", "/api/close", &stale);
                let b = request(address, "POST", "/api/close", &stale);
                let mut fds = [&a, &b].map(|socket| crate::sys::pollfd {
                    fd: socket.as_raw_fd(),
                    events: crate::sys::POLLIN,
                    revents: 0,
                });
                let ready = crate::term::wait_ready(&mut fds, crate::term::milliseconds(TEST_WAIT));
                assert_eq!(ready, 1, "only an overflow request may finish while Doctor is gated");
                let (busy, pending) = if fds[0].revents != 0 { (a, b) } else { (b, a) };
                reply(busy, "HTTP/1.1 503 Service Unavailable\r\n");

                fs::write("release-context", "").unwrap();
                let updated = reply(active, "HTTP/1.1 200 OK\r\n");
                assert_ne!(updated, original);
                assert_eq!(state(), updated);
                reply(pending, "HTTP/1.1 409 Conflict\r\n");
                let current = format!(r#"{{"version":{}}}"#, version + 1);
                reply(request(address, "POST", "/api/close", &current), "HTTP/1.1 204 No Content\r\n");
            });
            let result = serve(listener, &wake, &access, editor, None);
            browser.join().unwrap();
            result.unwrap();
        });
    }
}
