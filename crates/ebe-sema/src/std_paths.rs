//! What Ebe has for the paths of Rust's `std`, `alloc` and `core`, so that a `use` or a path
//! of them is reported once, with what to write instead.

/// What stands for a path of Rust's library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instead {
    /// A name that every file has, spelled as in Rust.
    Prelude(&'static str),
    /// A collection that every file has under a name of its own.
    Renamed(&'static str),
    /// The path in `core`.
    At(&'static str),
    /// Nothing that a path can name, and what to do.
    Note(&'static str),
}

use Instead::{At, Note, Prelude, Renamed};

/// Rust's paths without the name of the library.
pub const TABLE: &[(&str, Instead)] = &[
    ("boxed", Note("`Box` is in scope in every file")),
    ("boxed::Box", Prelude("Box")),
    ("cell", Note("a value that changes through `&` is a `core::Cell`")),
    ("cell::Cell", At("core::Cell")),
    (
        "cell::RefCell",
        Note("a value that changes through `&` is a `core::Cell`, and a `Cell` checks no borrows"),
    ),
    ("clone::Clone", Prelude("Clone")),
    (
        "cmp",
        Note(
            "`Ordering` and `Reverse` are in scope in every file, as are `core::min` and `core::max`",
        ),
    ),
    ("cmp::Eq", Prelude("Eq")),
    ("cmp::Ord", Prelude("Ord")),
    ("cmp::Ordering", Prelude("Ordering")),
    ("cmp::Reverse", Prelude("Reverse")),
    ("cmp::max", At("core::max")),
    ("cmp::min", At("core::min")),
    (
        "collections",
        Note(
            "`Map`, `Set`, `SortedMap`, `SortedSet`, `Deque` and `Heap` are in scope in every file",
        ),
    ),
    ("collections::BTreeMap", Renamed("SortedMap")),
    ("collections::BTreeSet", Renamed("SortedSet")),
    ("collections::BinaryHeap", Renamed("Heap")),
    ("collections::HashMap", Renamed("Map")),
    ("collections::HashSet", Renamed("Set")),
    ("collections::VecDeque", Renamed("Deque")),
    ("default::Default", Prelude("Default")),
    ("env", At("core::env")),
    ("env::current_dir", At("core::env::current_dir")),
    ("env::set_var", At("core::env::set_var")),
    ("env::temp_dir", At("core::env::temp_dir")),
    ("env::var", At("core::env::var")),
    ("f32::consts", At("core::math")),
    ("f64::consts", At("core::math")),
    (
        "fmt",
        Note(
            "`{}` formats every type, and `Fmt`, in scope in every file, is the trait to format your own",
        ),
    ),
    ("fmt::Debug", Note("`{:?}` formats every type, and `Fmt` is the trait to format your own")),
    ("fmt::Display", Note("the trait is `Fmt`, in scope in every file")),
    ("fs", At("core::fs")),
    ("fs::File", At("core::fs::File")),
    ("fs::Metadata", At("core::fs::Metadata")),
    ("fs::OpenOptions", At("core::fs::OpenOptions")),
    ("fs::create_dir_all", At("core::fs::create_dir_all")),
    ("fs::read", At("core::fs::read")),
    ("fs::read_dir", At("core::fs::read_dir")),
    ("fs::read_to_string", At("core::fs::read_to_string")),
    ("fs::remove_file", At("core::fs::remove_file")),
    ("fs::write", At("core::fs::write")),
    ("hash::Hash", Prelude("Hash")),
    ("io", At("core::io")),
    ("io::BufRead", At("core::io::BufRead")),
    ("io::BufReader", At("core::io::BufReader")),
    ("io::BufWriter", At("core::io::BufWriter")),
    ("io::Cursor", At("core::io::Cursor")),
    ("io::Error", At("core::io::Error")),
    ("io::ErrorKind", At("core::io::ErrorKind")),
    ("io::Read", At("core::io::Read")),
    ("io::Seek", At("core::io::Seek")),
    ("io::SeekFrom", At("core::io::SeekFrom")),
    ("io::Stderr", At("core::io::Stderr")),
    ("io::Stdin", At("core::io::Stdin")),
    ("io::Stdout", At("core::io::Stdout")),
    ("io::Write", At("core::io::Write")),
    ("io::stderr", At("core::io::stderr")),
    ("io::stdin", At("core::io::stdin")),
    ("io::stdout", At("core::io::stdout")),
    ("iter", Note("`Iterator` and `FromIterator` are in scope in every file")),
    ("iter::FromIterator", Prelude("FromIterator")),
    ("iter::Iterator", Prelude("Iterator")),
    ("marker::Send", Prelude("Send")),
    ("marker::Sync", Prelude("Sync")),
    ("mem", Note("`core::swap` and `core::replace` exchange values")),
    ("mem::replace", At("core::replace")),
    ("mem::swap", At("core::swap")),
    ("net", At("core::net")),
    ("net::IpAddr", At("core::net::IpAddr")),
    ("net::Ipv4Addr", At("core::net::Ipv4Addr")),
    ("net::Ipv6Addr", At("core::net::Ipv6Addr")),
    ("net::SocketAddr", At("core::net::SocketAddr")),
    ("net::TcpListener", At("core::net::TcpListener")),
    ("net::TcpStream", At("core::net::TcpStream")),
    ("net::UdpSocket", At("core::net::UdpSocket")),
    ("num::ParseFloatError", At("core::ParseFloatError")),
    ("num::ParseIntError", At("core::ParseIntError")),
    ("ops::Add", Prelude("Add")),
    ("ops::Deref", Prelude("Deref")),
    ("ops::DerefMut", Prelude("DerefMut")),
    ("ops::Div", Prelude("Div")),
    ("ops::Drop", Prelude("Drop")),
    ("ops::Index", Prelude("Index")),
    ("ops::IndexMut", Prelude("IndexMut")),
    ("ops::Mul", Prelude("Mul")),
    ("ops::Range", At("core::Range")),
    ("ops::RangeInclusive", At("core::RangeInclusive")),
    ("ops::Rem", Prelude("Rem")),
    ("ops::Sub", Prelude("Sub")),
    ("option::Option", Prelude("Option")),
    ("path", At("core::path")),
    ("path::Path", At("core::path::Path")),
    ("path::PathBuf", At("core::path::PathBuf")),
    ("process", At("core::process")),
    ("process::Child", At("core::process::Child")),
    ("process::Command", At("core::process::Command")),
    ("process::ExitCode", At("core::process::ExitCode")),
    ("process::ExitStatus", At("core::process::ExitStatus")),
    ("process::Output", At("core::process::Output")),
    ("process::Stdio", At("core::process::Stdio")),
    ("process::abort", At("core::process::abort")),
    ("process::exit", At("core::process::exit")),
    ("rc::Rc", Note("a value has one owner: share it by reference, or with `core::sync::Arc`")),
    ("rc::Weak", At("core::sync::Weak")),
    ("result::Result", Prelude("Result")),
    ("str", Note("the methods of `str` are there without an import")),
    ("string", Note("`String` is in scope in every file")),
    ("string::String", Prelude("String")),
    ("sync", At("core::sync")),
    ("sync::Arc", At("core::sync::Arc")),
    ("sync::Condvar", At("core::sync::Condvar")),
    ("sync::Mutex", At("core::sync::Mutex")),
    ("sync::MutexGuard", At("core::sync::MutexGuard")),
    ("sync::Once", At("core::sync::Once")),
    ("sync::RwLock", At("core::sync::RwLock")),
    ("sync::Weak", At("core::sync::Weak")),
    ("sync::atomic", Note("an atomic number is a `core::sync::Atomic<T>`")),
    ("sync::mpsc", Note("channels are made by `core::sync::channel`")),
    ("sync::mpsc::Receiver", At("core::sync::Receiver")),
    ("sync::mpsc::Sender", At("core::sync::Sender")),
    ("sync::mpsc::channel", At("core::sync::channel")),
    ("thread", At("core::thread")),
    ("thread::JoinHandle", At("core::thread::JoinHandle")),
    ("thread::available_parallelism", At("core::thread::available_parallelism")),
    ("thread::spawn", At("core::thread::spawn")),
    ("thread::yield_now", At("core::thread::yield_now")),
    ("time", At("core::time")),
    ("time::Duration", At("core::time::Duration")),
    ("time::Instant", At("core::time::Instant")),
    ("time::SystemTime", At("core::time::SystemTime")),
    ("vec", Note("`Vec` is in scope in every file")),
    ("vec::Vec", Prelude("Vec")),
];

/// One path of Rust's library, and what Ebe has for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advice {
    pub message: String,
    /// What the `use` of it is to be: empty when none is needed. `None` when no `use`
    /// stands for it.
    pub import: Option<String>,
    /// How many of the path's segments, from the first, `write` takes the place of.
    pub taken: usize,
    /// What to write for them in code, where no `use` has to be added for it.
    pub write: Option<String>,
}

/// The entry for `path`, or for the longest start of it, and how many segments that takes.
fn lookup(path: &[&str]) -> Option<(Instead, usize)> {
    (1..=path.len()).rev().find_map(|n| {
        let key = path[..n].join("::");
        TABLE.iter().find(|(k, _)| *k == key).map(|(_, i)| (*i, n))
    })
}

/// What to say of `path`, which starts with `std`, `alloc` or `core` and names nothing. With
/// `whole`, as for a `use`, an entry has to be for all of it. `None` when there is nothing to
/// add to what is said of any path: `core` is a package of Ebe.
pub fn advice(path: &[String], whole: bool) -> Option<Advice> {
    let (root, rest) = path.split_first()?;
    let root = root.as_str();
    if !matches!(root, "std" | "alloc" | "core") {
        return None;
    }
    let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
    let found = lookup(&rest).filter(|(_, n)| !whole || *n == rest.len());
    let Some((instead, n)) = found else {
        return (root != "core").then(|| Advice {
            message: format!("Ebe has no `{root}`; the standard library is `core`"),
            import: None,
            taken: 0,
            write: None,
        });
    };
    let taken = n + 1;
    let named = path[..taken].join("::");
    // the path of `core` as it is: nothing differs
    if root == "core" && matches!(instead, At(to) if named == to) {
        return None;
    }
    let no = if root == "core" {
        format!("Ebe has no `{named}`")
    } else {
        format!("Ebe has no `{root}`")
    };
    let last = rest[n - 1];
    let (message, import, write) = match instead {
        Prelude(name) => (
            format!("{no}; `{name}` is in scope in every file, without a `use`"),
            Some(String::new()),
            Some(name.to_string()),
        ),
        Renamed(name) => (
            format!("{no}; `{last}` is `{name}` here, in scope in every file without a `use`"),
            // the alias keeps the code that says the other name
            Some(format!("use core::{name} as {last};")),
            Some(name.to_string()),
        ),
        Note(note) => (format!("{no}; {note}"), None, None),
        At(to) => {
            let segments: Vec<&str> = to.split("::").collect();
            // `core::Cell` needs no `use`; `core::fs::File` needs one of its package
            let (message, write) = if segments.len() == 2
                && segments[1].starts_with(char::is_uppercase)
                || matches!(to, "core::swap" | "core::replace" | "core::min" | "core::max")
            {
                (format!("{no}; write `{to}`"), Some(to.to_string()))
            } else if whole {
                (format!("{no}; write `use {to};`"), None)
            } else {
                let package = segments[..2].join("::");
                (
                    format!(
                        "{no}; import `use {package};` and write `{}`",
                        segments[1..].join("::")
                    ),
                    None,
                )
            };
            (message, Some(format!("use {to};")), write)
        }
    };
    Some(Advice { message, import, taken, write })
}
