//! `core::signal`: signals read from a `Signals`, on a thread or through a `Poller`.

mod common;

use common::run;

#[cfg(unix)]
#[test]
fn signals_arrive_where_they_are_asked_for() {
    let out = run(
        r#"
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
"#,
    );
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
    let out = run(
        r#"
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
"#,
    );
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, "None\nSIGUSR1\nSome(SIGINT)\nNone\ntrue\n");
}

#[cfg(unix)]
#[test]
fn dropping_the_last_signals_gives_the_default_back() {
    let out = run(
        r#"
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
"#,
    );
    assert_eq!(out.stderr, "caught SIGUSR2\ndropped\n");
    assert_ne!(out.code, 0);
}
