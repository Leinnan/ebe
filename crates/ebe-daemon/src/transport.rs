//! How clients reach the daemon.
//!
//! On Unix the daemon listens on a Unix domain socket in a directory only its user can enter,
//! and checks the user of every peer.
//!
//! On Windows it listens on a loopback TCP port and writes the port with a fresh random secret
//! to an endpoint file in the user's own local application data. Both sides prove they know
//! the secret before anything else is said: the client so that only its user can make the
//! daemon compile, and the daemon so that a stale endpoint file cannot point a client at
//! someone else's program on a recycled port.

use std::io;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::time::Duration;

/// A blocking connection, as clients use it.
#[cfg(unix)]
pub type StdStream = std::os::unix::net::UnixStream;
#[cfg(windows)]
pub type StdStream = std::net::TcpStream;

/// A connection inside the daemon's runtime.
#[cfg(unix)]
pub type Stream = tokio::net::UnixStream;
#[cfg(windows)]
pub type Stream = tokio::net::TcpStream;

/// Where the daemon of compiler build `build_id` serving the workspace at `root` can be found:
/// its socket on Unix, its endpoint file on Windows. Each build has a daemon of its own.
///
/// The name is kept short (Unix socket paths are limited to about 100 bytes) by hashing the
/// workspace root and the build.
pub fn endpoint(root: &Path, build_id: &str) -> PathBuf {
    let key = format!("{}\0{build_id}", root.to_string_lossy());
    let hash = ebe_cache::hex(&ebe_cache::hash(key.as_bytes()));
    let name = &hash[..16];
    endpoint_dir().join(format!("{name}.{ENDPOINT_EXTENSION}"))
}

#[cfg(unix)]
const ENDPOINT_EXTENSION: &str = "sock";
#[cfg(windows)]
const ENDPOINT_EXTENSION: &str = "endpoint";

/// The directory that holds the endpoints and coordination locks of this user's daemons.
///
/// Every command has to compute the same one, whatever started it. A sandboxed agent, an
/// editor or a subshell sets `TMPDIR` and `XDG_RUNTIME_DIR` of its own, and two commands that
/// disagree neither find each other's daemon nor exclude each other's locks. So neither
/// variable chooses it on Unix. `EBE_RUNTIME_DIR` does, for a sandbox that cannot write here.
pub(crate) fn endpoint_dir() -> PathBuf {
    #[cfg(unix)]
    {
        match runtime_override() {
            Some(dir) => dir.join("ebe"),
            None => user_dir(),
        }
    }
    #[cfg(windows)]
    {
        // Local application data belongs to the user alone, and so does the fallback: the
        // temporary directory of a Windows user lives inside their profile.
        match std::env::var_os("LOCALAPPDATA") {
            Some(dir) => PathBuf::from(dir).join("ebe").join("daemons"),
            None => std::env::temp_dir().join("ebe-daemons"),
        }
    }
}

/// The `EBE_RUNTIME_DIR` that says where this user's daemons listen. A relative path would
/// name another directory in every working directory, and is ignored.
#[cfg(unix)]
fn runtime_override() -> Option<PathBuf> {
    std::env::var_os("EBE_RUNTIME_DIR").map(PathBuf::from).filter(|dir| dir.is_absolute())
}

/// The per-user temporary directory as the system knows it, which `TMPDIR` does not change.
#[cfg(target_vendor = "apple")]
fn user_dir() -> PathBuf {
    use std::os::unix::ffi::OsStringExt;

    let mut buffer = vec![0u8; 1024];
    // SAFETY: the buffer is valid for the length that is passed with it.
    let length = unsafe {
        libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, buffer.as_mut_ptr().cast(), buffer.len())
    };
    // the length counts the terminating NUL
    let temporary = if length == 0 || length > buffer.len() {
        PathBuf::from("/tmp")
    } else {
        buffer.truncate(length - 1);
        PathBuf::from(std::ffi::OsString::from_vec(buffer))
    };
    temporary.join(format!("ebe-{}", current_uid()))
}

/// The runtime directory of the user's session where the system keeps one, else `/tmp`.
#[cfg(all(unix, not(target_vendor = "apple")))]
fn user_dir() -> PathBuf {
    use std::os::unix::fs::MetadataExt;

    let uid = current_uid();
    let session = PathBuf::from(format!("/run/user/{uid}"));
    if std::fs::metadata(&session).is_ok_and(|meta| meta.is_dir() && meta.uid() == uid) {
        session.join("ebe")
    } else {
        PathBuf::from(format!("/tmp/ebe-{uid}"))
    }
}

/// Where an earlier `ebe` put endpoints, chosen by the variables of the command.
#[cfg(unix)]
fn earlier_dirs() -> Vec<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(|dir| PathBuf::from(dir).join("ebe"));
    let temporary = std::env::temp_dir().join(format!("ebe-{}", current_uid()));
    runtime.into_iter().chain([temporary]).filter(|dir| is_private_dir(dir)).collect()
}

/// The endpoints of every daemon of this user, of any workspace and compiler build; some
/// may be left over from a daemon that is gone. Without `EBE_RUNTIME_DIR` they include those
/// of daemons that an earlier `ebe` started, which an installer stops before replacing it.
pub fn endpoints() -> Vec<PathBuf> {
    #[cfg_attr(windows, allow(unused_mut))]
    let mut dirs = vec![endpoint_dir()];
    #[cfg(unix)]
    if runtime_override().is_none() {
        dirs.extend(earlier_dirs());
    }
    dirs.sort();
    dirs.dedup();
    let mut found: Vec<PathBuf> = dirs
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == ENDPOINT_EXTENSION))
        .collect();
    found.sort();
    found
}

/// The user this process acts as.
#[cfg(unix)]
pub fn current_uid() -> u32 {
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// Whether `dir` is a directory of this user's that nobody else can enter.
#[cfg(unix)]
fn is_private_dir(dir: &Path) -> bool {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    std::fs::symlink_metadata(dir).is_ok_and(|meta| {
        meta.is_dir() && meta.uid() == current_uid() && meta.permissions().mode() & 0o077 == 0
    })
}

/// Refuse an endpoint from a daemon's record that no daemon of this user can have made. The
/// record is a file in the project, which may come from anyone.
#[cfg(unix)]
pub(crate) fn check_recorded(endpoint: &Path) -> io::Result<()> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    let meta = std::fs::symlink_metadata(endpoint)?;
    if meta.file_type().is_socket()
        && meta.uid() == current_uid()
        && endpoint.parent().is_some_and(is_private_dir)
    {
        Ok(())
    } else {
        Err(io::Error::other("not a socket of yours in a private directory"))
    }
}

/// Make sure the directory of a daemon endpoint exists, belongs to this user and is closed to
/// everyone else.
///
/// On Unix the directory may sit in a place other users can write to. Whoever controls it
/// controls which daemon a client talks to, and a client runs the program its daemon says it
/// built.
pub fn secure_dir(endpoint: &Path) -> Result<(), String> {
    let Some(dir) = endpoint.parent() else { return Ok(()) };
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};

        if std::fs::symlink_metadata(dir).is_err() {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|e| {
                format!(
                    "cannot create {}: {e}. Set EBE_RUNTIME_DIR to a directory you can write to",
                    dir.display()
                )
            })?;
        }
        let meta = std::fs::symlink_metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        if !meta.is_dir() || meta.uid() != current_uid() {
            return Err(format!(
                "{} is not a directory of yours; refusing to use it for the daemon socket. Remove \
                 it, or set EBE_RUNTIME_DIR to a directory only you can write to",
                dir.display()
            ));
        }
        if meta.permissions().mode() & 0o077 != 0 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
                .map_err(|e| format!("cannot restrict {}: {e}", dir.display()))?;
        }
    }
    #[cfg(windows)]
    {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        if !std::fs::symlink_metadata(dir).map(|m| m.is_dir()).unwrap_or(false) {
            return Err(format!(
                "{} is not a directory; refusing to use it for the daemon",
                dir.display()
            ));
        }
    }
    Ok(())
}

/// Connect to the daemon at `endpoint` and prove to each other who is talking.
pub fn connect(endpoint: &Path) -> io::Result<StdStream> {
    #[cfg(unix)]
    {
        StdStream::connect(endpoint)
    }
    #[cfg(windows)]
    {
        let (port, secret) = read_endpoint(endpoint)?;
        let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let mut stream = StdStream::connect_timeout(&address, Duration::from_secs(1))?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        client_proof(&mut stream, &secret)?;
        stream.set_read_timeout(None)?;
        stream.set_write_timeout(None)?;
        Ok(stream)
    }
}

/// A listener bound before the runtime starts, so that a failure to bind is reported at once.
pub struct Bound {
    #[cfg(unix)]
    listener: std::os::unix::net::UnixListener,
    #[cfg(windows)]
    listener: std::net::TcpListener,
    #[cfg(windows)]
    secret: Secret,
}

/// Start listening at `endpoint`, replacing whatever a previous daemon left there.
pub fn bind(endpoint: &Path) -> Result<Bound, String> {
    let _ = std::fs::remove_file(endpoint);
    #[cfg(unix)]
    {
        let listener = std::os::unix::net::UnixListener::bind(endpoint).map_err(|e| {
            format!(
                "cannot listen on {}: {e}. Set EBE_RUNTIME_DIR to a directory you can write to",
                endpoint.display()
            )
        })?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        Ok(Bound { listener })
    }
    #[cfg(windows)]
    {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
            .map_err(|e| format!("cannot listen on the loopback interface: {e}"))?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let secret =
            random_secret().map_err(|e| format!("cannot make the daemon's secret: {e}"))?;
        // Written whole under another name and renamed, so a client never reads half of it.
        let partial = endpoint.with_extension("partial");
        std::fs::write(&partial, format!("{port} {}\n", hex(&secret)))
            .and_then(|()| std::fs::rename(&partial, endpoint))
            .map_err(|e| format!("cannot write {}: {e}", endpoint.display()))?;
        Ok(Bound { listener, secret })
    }
}

/// Stop advertising the daemon at `endpoint`.
pub fn unbind(endpoint: &Path) {
    let _ = std::fs::remove_file(endpoint);
}

/// The daemon's side of the endpoint, inside its runtime.
pub struct Listener {
    #[cfg(unix)]
    listener: tokio::net::UnixListener,
    #[cfg(windows)]
    listener: tokio::net::TcpListener,
    gate: Gate,
}

/// What a connection has to pass before the daemon serves it.
#[derive(Clone)]
pub struct Gate {
    #[cfg(windows)]
    secret: Secret,
}

impl Listener {
    /// Must be called inside the runtime.
    pub fn new(bound: Bound) -> io::Result<Self> {
        #[cfg(unix)]
        {
            Ok(Listener {
                listener: tokio::net::UnixListener::from_std(bound.listener)?,
                gate: Gate {},
            })
        }
        #[cfg(windows)]
        {
            Ok(Listener {
                listener: tokio::net::TcpListener::from_std(bound.listener)?,
                gate: Gate { secret: bound.secret },
            })
        }
    }

    pub async fn accept(&self) -> io::Result<Stream> {
        self.listener.accept().await.map(|(stream, _)| stream)
    }

    pub fn gate(&self) -> Gate {
        self.gate.clone()
    }
}

impl Gate {
    /// Whether the peer may use the daemon: the same user on Unix, someone who knows the
    /// secret on Windows. The daemon compiles and formats on behalf of whoever connects.
    pub async fn admit(&self, stream: &mut Stream) -> bool {
        #[cfg(unix)]
        {
            stream.peer_cred().map(|cred| cred.uid()).ok() == Some(current_uid())
        }
        #[cfg(windows)]
        {
            matches!(
                tokio::time::timeout(Duration::from_secs(2), server_proof(stream, &self.secret))
                    .await,
                Ok(Ok(true))
            )
        }
    }
}

// --- Windows: the shared secret ---------------------------------------------------------------

#[cfg(windows)]
type Secret = [u8; 32];

#[cfg(windows)]
fn random_secret() -> io::Result<Secret> {
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    let mut secret = [0u8; 32];
    // SAFETY: the buffer is valid for its length, and no algorithm handle is needed with the
    // system-preferred generator.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            secret.as_mut_ptr(),
            secret.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status != 0 {
        return Err(io::Error::other(format!("BCryptGenRandom failed with status {status:#x}")));
    }
    Ok(secret)
}

#[cfg(windows)]
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(windows)]
fn unhex(text: &str) -> Option<Secret> {
    let text = text.trim();
    if text.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

#[cfg(windows)]
fn read_endpoint(endpoint: &Path) -> io::Result<(u16, Secret)> {
    let text = std::fs::read_to_string(endpoint)?;
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid daemon endpoint {}", endpoint.display()),
        )
    };
    let (port, secret) = text.trim().split_once(' ').ok_or_else(invalid)?;
    Ok((port.parse().map_err(|_| invalid())?, unhex(secret).ok_or_else(invalid)?))
}

/// What only a holder of the secret can say about a challenge.
#[cfg(windows)]
fn proof(secret: &Secret, role: &str, challenge: &Secret) -> String {
    let mut bytes = Vec::with_capacity(80);
    bytes.extend_from_slice(secret);
    bytes.extend_from_slice(role.as_bytes());
    bytes.extend_from_slice(challenge);
    ebe_cache::hex(&ebe_cache::hash(&bytes))
}

/// Same length, compared without stopping at the first difference.
#[cfg(windows)]
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The client sends a challenge, checks the daemon's proof and answers the daemon's challenge.
#[cfg(windows)]
fn client_proof(stream: &mut StdStream, secret: &Secret) -> io::Result<()> {
    use std::io::{Read, Write};

    let mine = random_secret()?;
    stream.write_all(format!("{}\n", hex(&mine)).as_bytes())?;
    // One line: the daemon's proof and its own challenge.
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while line.len() < 256 {
        if stream.read(&mut byte)? == 0 || byte[0] == b'\n' {
            break;
        }
        line.push(byte[0]);
    }
    let line = String::from_utf8_lossy(&line);
    let refused = || {
        io::Error::new(io::ErrorKind::PermissionDenied, "the daemon could not prove it is yours")
    };
    let (their_proof, theirs) = line.trim().split_once(' ').ok_or_else(refused)?;
    if !same(their_proof, &proof(secret, "daemon", &mine)) {
        return Err(refused());
    }
    let theirs = unhex(theirs).ok_or_else(refused)?;
    stream.write_all(format!("{}\n", proof(secret, "client", &theirs)).as_bytes())
}

#[cfg(windows)]
async fn server_proof(stream: &mut Stream, secret: &Secret) -> io::Result<bool> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn line(stream: &mut Stream) -> io::Result<String> {
        let mut line = Vec::new();
        loop {
            let byte = stream.read_u8().await?;
            if byte == b'\n' || line.len() > 256 {
                break;
            }
            line.push(byte);
        }
        Ok(String::from_utf8_lossy(&line).into_owned())
    }

    let Some(theirs) = unhex(&line(stream).await?) else { return Ok(false) };
    let mine = random_secret()?;
    stream
        .write_all(format!("{} {}\n", proof(secret, "daemon", &theirs), hex(&mine)).as_bytes())
        .await?;
    let answer = line(stream).await?;
    Ok(same(answer.trim(), &proof(secret, "client", &mine)))
}
