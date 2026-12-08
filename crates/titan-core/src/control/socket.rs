//! A unix socket that takes one JSON line per connection and answers with
//! one (Swift's `LineSocketServer` and `LocalSocket`): `control.sock` for
//! `titan do`, `browser.sock` for the agent tools. Only this user may
//! connect: the socket is 0600 from the moment it exists, in a folder only
//! this user can enter, and a peer of another uid is turned away.

use std::ffi::CString;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use super::peer::SocketPeer;

/// How long a client has to send its request line, and the most it may
/// send: a browser call's script is the largest thing in one.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
pub const MAX_REQUEST: usize = 4 * 1024 * 1024;
/// The longest path a unix socket can have (sockaddr_un's sun_path, less
/// its NUL).
pub const MAX_PATH: usize = 103;

/// Listen at `path`, which only this user can connect to from the moment
/// it exists: bound in a new folder beside it that only this user can enter
/// (mkdtemp makes it 0700), made 0600, then moved into place, replacing the
/// socket file of a Titan that is gone.
pub fn listen(path: &Path) -> std::io::Result<UnixListener> {
    let folder = path.parent().ok_or_else(|| std::io::Error::other("no folder"))?;
    std::fs::create_dir_all(folder)?;
    // A folder made earlier, with the default mode, is closed to others too.
    std::fs::set_permissions(folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    let template = CString::new(format!("{}/.sock-XXXXXX", folder.display())).map_err(std::io::Error::other)?;
    let mut raw = template.into_bytes_with_nul();
    // SAFETY: a NUL-terminated template mkdtemp fills in.
    if unsafe { libc::mkdtemp(raw.as_mut_ptr().cast()) }.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    raw.pop();
    let staging = PathBuf::from(String::from_utf8_lossy(&raw).into_owned());
    let temporary = staging.join("s");
    let result = (|| {
        if temporary.as_os_str().len() > MAX_PATH || path.as_os_str().len() > MAX_PATH {
            return Err(std::io::Error::other(format!("{} is too long for a socket", path.display())));
        }
        let listener = UnixListener::bind(&temporary)?;
        std::fs::set_permissions(&temporary, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        std::fs::rename(&temporary, path)?;
        Ok(listener)
    })();
    let _ = std::fs::remove_file(&temporary);
    let _ = std::fs::remove_dir(&staging);
    result
}

/// Who connected: its uid and process.
pub fn peer(stream: &UnixStream) -> Option<SocketPeer> {
    let fd = stream.as_raw_fd();
    #[cfg(target_os = "macos")]
    {
        let (mut uid, mut gid) = (0, 0);
        // SAFETY: plain out-parameters.
        if unsafe { libc::getpeereid(fd, &mut uid, &mut gid) } != 0 {
            return None;
        }
        let mut pid: libc::pid_t = 0;
        let mut size = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
        // SAFETY: pid is a pid_t of the size given.
        if unsafe { libc::getsockopt(fd, libc::SOL_LOCAL, libc::LOCAL_PEERPID, (&mut pid as *mut libc::pid_t).cast(), &mut size) } != 0 {
            pid = 0;
        }
        Some(SocketPeer { uid, pid, ..Default::default() })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
        let mut size = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: credentials is a ucred of the size given.
        if unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, (&mut credentials as *mut libc::ucred).cast(), &mut size) } != 0 {
            return None;
        }
        Some(SocketPeer { uid: credentials.uid, pid: credentials.pid, ..Default::default() })
    }
}

/// Only this user: the socket file's mode says so already, and this holds
/// even if something loosened it.
pub fn accepts(peer: Option<&SocketPeer>) -> bool {
    // SAFETY: getuid cannot fail.
    peer.is_some_and(|p| p.uid == unsafe { libc::getuid() })
}

/// What answers one request line: the line (without its newline) and who
/// sent it; the reply, without a newline. Runs on a thread of its own per
/// connection, so it may block (waiting for the person, say).
pub type Answer = Arc<dyn Fn(Vec<u8>, SocketPeer) -> Vec<u8> + Send + Sync>;

/// How many of the accept thread's half-second wakes pass between looks at
/// whether its socket file is still there: about two seconds.
const LOOK_EVERY: u32 = 4;

/// Which file a path is now: its device and inode.
fn identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

/// A listening socket and its accept thread. Dropping it (or `stop`) stops
/// listening and takes the socket file away, so a client can tell nothing
/// is there, but only its own file: another Titan may listen at the same
/// path since (it replaces the file), and its file stays. While it runs, a
/// file taken away (by a Titan that quit, a test run) is made again within
/// about two seconds; one another live Titan made is left to it.
pub struct LineServer {
    pub path: PathBuf,
    stopped: Arc<AtomicBool>,
    /// The file it made, so it never takes away another's.
    ours: Arc<Mutex<Option<(u64, u64)>>>,
    /// Connections turned away for their uid.
    pub refused: Arc<AtomicU64>,
}

impl LineServer {
    pub fn start(path: &Path, answer: Answer) -> std::io::Result<Self> {
        let mut listener = listen(path)?;
        let stopped = Arc::new(AtomicBool::new(false));
        let refused = Arc::new(AtomicU64::new(0));
        let ours = Arc::new(Mutex::new(identity(path)));
        let (stop, turned_away, mine) = (stopped.clone(), refused.clone(), ours.clone());
        let at = path.to_path_buf();
        // SAFETY: getpid cannot fail.
        let titan = unsafe { libc::getpid() };
        std::thread::Builder::new().name(format!("socket {}", path.file_name().unwrap_or_default().to_string_lossy())).spawn(move || {
            let mut wakes: u32 = 0;
            loop {
                // Woken twice a second to notice `stop`; accept only once a
                // client is there, so it never blocks past that.
                let mut poll = libc::pollfd { fd: listener.as_raw_fd(), events: libc::POLLIN, revents: 0 };
                // SAFETY: one pollfd.
                let ready = unsafe { libc::poll(&mut poll, 1, 500) };
                if stop.load(Ordering::Acquire) {
                    break;
                }
                wakes = wakes.wrapping_add(1);
                // Its file taken away: listen there again, so its clients
                // find it. A file there that isn't its own is another
                // Titan's, which it doesn't fight over.
                if wakes.is_multiple_of(LOOK_EVERY) && !at.exists() {
                    if let Ok(again) = listen(&at) {
                        *mine.lock().unwrap_or_else(|e| e.into_inner()) = identity(&at);
                        listener = again;
                    }
                    continue;
                }
                if ready <= 0 {
                    continue;
                }
                let Ok((stream, _)) = listener.accept() else { continue };
                let peer = peer(&stream);
                if !accepts(peer.as_ref()) {
                    turned_away.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let mut peer = peer.unwrap_or_default();
                let answer = answer.clone();
                let _ = std::thread::Builder::new().name("socket client".into()).spawn(move || {
                    let Some(line) = read_line(&stream) else { return };
                    peer.find_agent(titan);
                    let mut reply = answer(line, peer);
                    reply.push(b'\n');
                    let _ = (&stream).write_all(&reply);
                });
            }
            // Made again just as it stopped: not left behind.
            if identity(&at).is_some() && identity(&at) == *mine.lock().unwrap_or_else(|e| e.into_inner()) {
                let _ = std::fs::remove_file(&at);
            }
        })?;
        Ok(Self { path: path.to_path_buf(), stopped, ours, refused })
    }

    /// Whether the file at its path is the one it made.
    fn owns_file(&self) -> bool {
        identity(&self.path).is_some_and(|now| Some(now) == *self.ours.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::AcqRel) {
            return;
        }
        // The accept thread sees the flag within half a second and closes
        // the listener. Only its own file goes: a Titan started since has
        // put its own there.
        if self.owns_file() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

impl Drop for LineServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The one request line, or none for a caller that never finishes it or
/// sends far more than any call is.
fn read_line(stream: &UnixStream) -> Option<Vec<u8>> {
    stream.set_read_timeout(Some(REQUEST_TIMEOUT)).ok()?;
    let mut reader = BufReader::new(stream.take(MAX_REQUEST as u64 + 1));
    let mut line = Vec::new();
    reader.read_until(b'\n', &mut line).ok()?;
    if line.len() > MAX_REQUEST || line.is_empty() {
        return None;
    }
    if line.last() == Some(&b'\n') {
        line.pop();
    }
    Some(line)
}

/// Send one request and wait for the answer; none when nothing answered.
pub fn call(socket: &Path, request: &[u8], timeout: Duration) -> Option<Vec<u8>> {
    call_process(socket, request, timeout, None)
}

/// `call`, sent only if process `server` is the one listening, when given.
pub fn call_process(socket: &Path, request: &[u8], timeout: Duration, server: Option<i32>) -> Option<Vec<u8>> {
    let mut stream = UnixStream::connect(socket).ok()?;
    if server.is_some_and(|pid| peer(&stream).is_none_or(|p| p.pid != pid)) {
        return None;
    }
    stream.set_read_timeout(Some(timeout)).ok()?;
    let mut line = request.to_vec();
    line.push(b'\n');
    stream.write_all(&line).ok()?;
    let mut answer = Vec::new();
    BufReader::new(&stream).read_until(b'\n', &mut answer).ok()?;
    if answer.last() != Some(&b'\n') {
        return None;
    }
    answer.pop();
    Some(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn answers_one_line_and_keeps_the_socket_private() {
        let dir = PathBuf::from(format!("/tmp/titan-sock-{}", std::process::id()));
        let path = dir.join("t.sock");
        let server = LineServer::start(
            &path,
            Arc::new(|line, peer| {
                let mut reply = format!("pid={} ", peer.pid > 0).into_bytes();
                reply.extend(line);
                reply
            }),
        )
        .unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        let answer = call(&path, b"{\"a\":1}", Duration::from_secs(5)).unwrap();
        assert_eq!(String::from_utf8(answer).unwrap(), "pid=true {\"a\":1}");
        // Sent only to the process meant.
        let me = std::process::id() as i32;
        assert!(call_process(&path, b"x", Duration::from_secs(5), Some(me)).is_some());
        assert!(call_process(&path, b"x", Duration::from_secs(5), Some(me + 1)).is_none());
        // A second Titan's socket replaces a stale file.
        server.stop();
        assert!(!path.exists());
        assert!(call(&path, b"x", Duration::from_secs(1)).is_none());
        let again = LineServer::start(&path, Arc::new(|l, _| l)).unwrap();
        assert_eq!(call(&path, b"x", Duration::from_secs(5)).unwrap(), b"x");
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stopping_leaves_a_newer_servers_socket() {
        let dir = PathBuf::from(format!("/tmp/titan-sock-newer-{}", std::process::id()));
        let path = dir.join("t.sock");
        let older = LineServer::start(&path, Arc::new(|_, _| b"older".to_vec())).unwrap();
        let newer = LineServer::start(&path, Arc::new(|_, _| b"newer".to_vec())).unwrap();
        assert_eq!(call(&path, b"x", Duration::from_secs(5)).unwrap(), b"newer");
        // The older Titan quits: the newer one's socket stays, and answers.
        older.stop();
        drop(older);
        std::thread::sleep(Duration::from_millis(700));
        assert!(path.exists());
        assert_eq!(call(&path, b"x", Duration::from_secs(5)).unwrap(), b"newer");
        drop(newer);
        assert!(!path.exists(), "its own goes when it stops");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn listens_again_when_its_file_is_taken_away() {
        let dir = PathBuf::from(format!("/tmp/titan-sock-again-{}", std::process::id()));
        let path = dir.join("t.sock");
        let server = LineServer::start(&path, Arc::new(|l, _| l)).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(call(&path, b"x", Duration::from_secs(1)).is_none());
        let back = (0..40).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            path.exists()
        });
        assert!(back, "made again within about two seconds");
        assert_eq!(call(&path, b"x", Duration::from_secs(5)).unwrap(), b"x");
        drop(server);
        std::thread::sleep(Duration::from_millis(700));
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
