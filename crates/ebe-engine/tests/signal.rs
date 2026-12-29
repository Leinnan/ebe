//! `core::signal`: signals read from a `Signals`, on a thread or through a `Poller`.

mod common;

use common::run;
use ebe_engine::{Backend, BuildOptions};

#[cfg(unix)]
#[test]
fn signals_arrive_where_they_are_asked_for() {
    let out = run(r#"
use core::io;
use core::io::{Event, Interest, Poller};
use core::signal;
use core::signal::{Signal, Signals};
use core::sync::Atomic;
use core::thread;
use core::time;
use core::time::Duration;

static HANDLED: Atomic<bool> = Atomic::new(false);

fn main() -> Result<(), io::Error> {
    println("{} {} {}", Signal::Int, Signal::Usr1.number() > 0, Signal::from_number(15));
    println("{}", Signal::Other(40));
    let mut first = Signals::new([Signal::Usr1, Signal::Usr2].as_slice())?;
    println("{}", first.try_next());
    signal::raise(Signal::Usr1)?;
    println("{}", first.wait());
    let mut second = Signals::new([Signal::Usr1].as_slice())?;
    signal::raise(Signal::Usr1)?;
    println("{} {}", first.wait(), second.wait());
    signal::raise(Signal::Usr2)?;
    println("{} {}", first.wait_timeout(Duration::from_secs(1)), second.try_next());
    println("{}", second.wait_timeout(Duration::from_millis(20)));

    // a signal from another thread wakes a Poller
    let poller = Poller::new()?;
    poller.add(&first, 7, Interest::readable())?;
    let sender = thread::spawn(|| {
        time::sleep(Duration::from_millis(20));
        signal::raise(Signal::Usr2).unwrap();
    });
    let mut events: Vec<Event> = Vec::new();
    poller.wait(&mut events, Some(Duration::from_secs(5)))?;
    println("event key {}", events[0].key);
    println("{}", first.try_next());
    sender.join();
    drop_both(first, second);

    println("{}", Signals::new([Signal::Kill].as_slice()).err().unwrap());

    signal::ignore(Signal::Usr1)?;
    signal::raise(Signal::Usr1)?;
    println("ignored");
    signal::reset(Signal::Usr1)?;

    signal::on_interrupt(|| HANDLED.store(true))?;
    signal::raise(Signal::Int)?;
    let mut waited = 0;
    while !HANDLED.load() && waited < 500 {
        time::sleep(Duration::from_millis(10));
        waited += 1;
    }
    println("handled {}", HANDLED.load());
    print("about to be interrupted again");
    signal::raise(Signal::Term)?;
    time::sleep(Duration::from_secs(5));
    println("not reached");
    Ok(())
}

fn drop_both(_a: Signals, _b: Signals) {}
"#);
    assert_eq!(out.code, 130, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "SIGINT true SIGTERM
SIG40
None
SIGUSR1
SIGUSR1 SIGUSR1
Some(SIGUSR2) None
None
event key 7
Some(SIGUSR2)
SIGKILL cannot be asked for: invalid input
ignored
handled true
about to be interrupted again"
    );
}

/// On Windows a `Signals` sees what `raise` sends it, and the console's events.
#[cfg(windows)]
#[test]
fn signals_are_raised_on_windows() {
    let out = run(r#"
use core::io;
use core::signal;
use core::signal::{Signal, Signals};
use core::time::Duration;

fn main() -> Result<(), io::Error> {
    let mut signals = Signals::new([Signal::Int, Signal::Usr1].as_slice())?;
    println("{:?}", signals.try_next());
    signal::raise(Signal::Usr1)?;
    println("{}", signals.wait());
    signal::raise(Signal::Int)?;
    println("{:?}", signals.wait_timeout(Duration::from_secs(5)));
    println("{:?}", signals.wait_timeout(Duration::from_millis(20)));
    println("{}", Signals::new([Signal::Kill].as_slice()).is_err());
    signal::ignore(Signal::Pipe)?;
    Ok(())
}
"#);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, "None\nSIGUSR1\nSome(SIGINT)\nNone\ntrue\n");
}

#[cfg(unix)]
#[test]
fn dropping_the_last_signals_gives_the_default_back() {
    let out = run(r#"
use core::signal;
use core::signal::{Signal, Signals};

fn main() {
    {
        let mut signals = Signals::new([Signal::Usr2].as_slice()).unwrap();
        signal::raise(Signal::Usr2).unwrap();
        eprintln("caught {}", signals.wait());
    }
    // what println gathered would be lost with the program: standard error is not gathered
    eprintln("dropped");
    signal::raise(Signal::Usr2).unwrap();
    eprintln("not reached");
}
"#);
    assert_eq!(out.stderr, "caught SIGUSR2\ndropped\n");
    assert_ne!(out.code, 0);
}

/// Signals that end the program that gets them: each case runs in a child, which is this
/// program again, and the parent says how the child ended. A child signals only itself, or
/// is signaled by the parent that started it.
#[cfg(unix)]
#[test]
fn what_a_signal_does_to_a_program_that_no_longer_asks_for_it() {
    let out = run(r#"
use core::env;
use core::io;
use core::process::Command;
use core::signal;
use core::signal::{Signal, Signals};
use core::time::Duration;

fn release(_signals: Signals) {}

/// The last listener is dropped.
fn dropped() -> Result<(), io::Error> {
    let first = Signals::new([Signal::Usr1].as_slice())?;
    let mut second = Signals::new([Signal::Usr1].as_slice())?;
    release(first);
    signal::raise(Signal::Usr1)?;
    eprintln("caught {}", second.wait());
    release(second);
    signal::raise(Signal::Usr1)?;
    eprintln("not reached");
    Ok(())
}

/// An ignored signal is given its default back.
fn reset() -> Result<(), io::Error> {
    signal::ignore(Signal::Usr2)?;
    signal::raise(Signal::Usr2)?;
    eprintln("ignored");
    signal::reset(Signal::Usr2)?;
    signal::raise(Signal::Usr2)?;
    eprintln("not reached");
    Ok(())
}

fn main(args: Vec<String>) -> Result<(), io::Error> {
    if args.len() > 1 {
        return if args[1].as_str() == "dropped" { dropped() } else { reset() };
    }
    for case in ["dropped", "reset"] {
        let exe = env::current_exe()?;
        let child = Command::new(exe.as_str()).arg(case).timeout(Duration::from_secs(60)).output()?;
        println("{} {:?}", String::from_utf8_lossy(child.stderr.as_slice()).replace("\n", ";"), child.status.signal());
    }
    Ok(())
}
"#);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, "caught SIGUSR1; Some(SIGUSR1)\nignored; Some(SIGUSR2)\n");
}

#[cfg(unix)]
#[test]
fn a_second_interrupt_ends_a_program_that_is_still_cleaning_up() {
    let out = run(r#"
use core::env;
use core::io;
use core::io::Read;
use core::process::{Child, Command, Stdio};
use core::signal;
use core::signal::Signal;
use core::time;
use core::time::Duration;

/// A program whose cleanup takes too long.
fn child() -> Result<(), io::Error> {
    let message = String::from("cleaning up");
    signal::on_interrupt(|| {
        println("printed by the handler");
        eprintln("{}", message);
        time::sleep(Duration::from_secs(60));
    })?;
    eprintln("ready");
    time::sleep(Duration::from_secs(60));
    Ok(())
}

/// Reads what the child writes to standard error until `marker` is in it. The child ends
/// by itself after a minute, so this does.
fn read_until(child: &mut Child, seen: &mut String, marker: str) -> Result<(), io::Error> {
    let mut chunk: [u8; 256] = [0; 256];
    while !seen.contains(marker) {
        let count = match &mut child.stderr {
            Some(stderr) => stderr.read(chunk.as_mut_slice())?,
            None => unreachable(),
        };
        if count == 0 {
            panic("the child ended early: {}", seen);
        }
        seen.push_str(String::from_utf8_lossy(chunk.as_slice()[0..count]).as_str());
    }
    Ok(())
}

fn main(args: Vec<String>) -> Result<(), io::Error> {
    if args.len() > 1 {
        return child();
    }
    for (first, second) in [(Signal::Int, Signal::Int), (Signal::Term, Signal::Int), (Signal::Int, Signal::Term)] {
        let exe = env::current_exe()?;
        let mut child = Command::new(exe.as_str()).arg("child").stdout(Stdio::Pipe).stderr(Stdio::Pipe).spawn()?;
        let mut seen = String::new();
        read_until(&mut child, &mut seen, "ready\n")?;
        child.signal(first)?;
        read_until(&mut child, &mut seen, "cleaning up\n")?;
        child.signal(second)?;
        let ended = child.wait_with_output()?;
        seen.push_str(String::from_utf8_lossy(ended.stderr.as_slice()).as_str());
        print("{}", seen);
        print("{}", String::from_utf8_lossy(ended.stdout.as_slice()));
        println("{:?}", ended.status.code());
    }
    Ok(())
}
"#);
    assert_eq!(out.code, 0, "{}", out.stderr);
    // nothing else on standard error: no report of what the program still held
    assert_eq!(out.stdout, "ready\ncleaning up\nprinted by the handler\nSome(130)\n".repeat(3));
}

/// The search for leaks at exit stops the other threads, on Linux with a signal: it runs,
/// and finds what was lost, while listeners wait for signals. It takes a real-time signal
/// that nothing handles, which a `Signals` may hold too.
#[test]
fn a_program_with_listeners_is_checked_for_leaks_at_exit() {
    let ws = common::Workspace::single(
        r#"
use core::env;
use core::io;
use core::process::Command;
use core::signal;
use core::signal::{Signal, Signals};
use core::sync::{Atomic, channel};
use core::thread;
use core::time::Duration;

static CALLED: Atomic<bool> = Atomic::new(false);

/// The signal the search would take first on Linux (`SIGRTMAX - 4`), elsewhere another.
#[cfg(os = "linux")]
const HELD: Signal = Signal::Other(60);
#[cfg(not(os = "linux"))]
const HELD: Signal = Signal::Usr2;

fn lose() {
    for _ in 0..32 {
        let mut lost: Vec<u8> = Vec::new();
        lost.resize(100, 1);
        forget(lost);
    }
}

fn child(lost: bool) -> Result<(), io::Error> {
    signal::on_interrupt(|| CALLED.store(true))?;
    let held = Signals::new([HELD].as_slice())?;
    let (ready, waiting) = channel::<()>();
    let listener = thread::spawn(|| {
        let mut held = held;
        let _ = ready.send(());
        held.wait();
    });
    listener.detach();
    let _ = waiting.recv();
    if lost {
        lose();
    }
    eprintln("leaving");
    Ok(())
}

fn main(args: Vec<String>) -> Result<(), io::Error> {
    if args.len() > 1 {
        return child(args[1].as_str() == "lost");
    }
    for case in ["kept", "lost"] {
        let exe = env::current_exe()?;
        let child = Command::new(exe.as_str()).arg(case).timeout(Duration::from_secs(60)).output()?;
        let said = String::from_utf8_lossy(child.stderr.as_slice());
        let reported = said.contains("were still allocated and nothing referred to them");
        println("{}: {:?}, reported {}", case, child.status.code(), reported);
        if case == "kept" {
            print("{}", said);
        }
    }
    Ok(())
}
"#,
    );
    // release builds report no leaks, so only development builds are run
    let mut builds = vec![BuildOptions::default()];
    if cfg!(feature = "llvm") {
        builds.push(BuildOptions { backend: Backend::Llvm, ..BuildOptions::default() });
    }
    for options in builds {
        let out = common::run_built(&ws, options);
        assert_eq!(out.code, 0, "{options:?}: {}", out.stderr);
        assert_eq!(
            out.stdout, "kept: Some(0), reported false\nleaving\nlost: Some(0), reported true\n",
            "{options:?}"
        );
    }
}
