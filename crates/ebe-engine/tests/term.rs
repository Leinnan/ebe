//! `core::term`: styles, widths, keys, raw mode and passwords, driven through a
//! pseudo-terminal.
// Pseudo-terminals are not available on Windows yet.
#![cfg(unix)]

mod common;

use common::run;

#[test]
fn a_program_on_a_pseudo_terminal() {
    let out = run(
        r#"
use core::env;
use core::io;
use core::io::{Event, Interest, Poller, Read, Write};
use core::process::{Command, Stdio};
use core::term;
use core::term::{Color, Key, Keys, Pty, RawMode, Size, Style};
use core::time;
use core::time::{Duration, Instant};

fn child() -> Result<(), io::Error> {
    println("tty {} {}", term::stdin_is_terminal(), term::stdout_is_terminal());
    let size = term::size().unwrap();
    println("size {}x{}", size.cols, size.rows);
    {
        let _raw = RawMode::enable()?;
        println("ready");
        let mut keys = Keys::new();
        let mut i = 0;
        while i < 9 {
            let key = keys.next()?;
            println("key {}", key);
            i += 1;
        }
    }
    let secret = term::read_password("pw: ")?;
    println("got {}", secret);
    Ok(())
}

/// Read what the terminal shows until `marker` has appeared.
fn read_until(pty: &mut Pty, seen: &mut String, marker: str) -> Result<(), io::Error> {
    let poller = Poller::new()?;
    poller.add(pty, 0, Interest::readable())?;
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut events: Vec<Event> = Vec::new();
    let mut chunk: [u8; 256] = [0; 256];
    while !seen.contains(marker) {
        let left = deadline.remaining();
        if left.is_zero() || poller.wait(&mut events, Some(left))? == 0 {
            return Err(io::Error::new(io::ErrorKind::TimedOut, format("waiting for {:?} after {:?}", marker, seen).as_str()));
        }
        let n = pty.read(chunk.as_mut_slice())?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, format("waiting for {:?} after {:?}", marker, seen).as_str()));
        }
        seen.push_str(String::from_utf8_lossy(chunk.as_slice()[0..n]).as_str());
    }
    Ok(())
}

fn main(args: Vec<String>) -> Result<(), io::Error> {
    if args.len() > 1 {
        return child();
    }
    println("{}", Style::new().bold().fg(Color::Red).prefix());
    println("[{}]", Style::new().prefix());
    println("{}", Style::new().underline().bg(Color::Ansi256(208)).fg(Color::Rgb(1, 2, 3)).prefix());
    println("[{}]", Color::Green.paint("plain when not a terminal"));
    println("{} {} {}", term::display_width("abc"), term::display_width("日本語"), term::display_width("👍x"));
    println("{}", term::wrap("the quick brown fox jumps over the lazy dog", 10));
    println("{}", term::wrap("a verylongwordindeed b\nsecond", 6));
    println("[{}]", term::pad("ab", 5));
    let sequences = ["\x1b[A", "\x1b[1;5C", "\x1bOP", "\x1b[15~", "\x1b[3~", "\x1b[Z", "\x03", "\x1bx", "é", "\x7f", "\r"];
    for sequence in sequences {
        let (key, used) = term::decode_key(sequence.bytes());
        print("{}/{} ", key, used == sequence.len());
    }
    println("");
    println("{}", term::move_to(0, 0).len());

    let mut pty = Pty::open()?;
    pty.set_size(Size { cols: 100, rows: 30 })?;
    let tty = pty.open_terminal()?;
    let exe = env::current_exe()?;
    let mut child = Command::new(exe.as_str())
        .arg("child")
        .stdin(Stdio::File(tty.try_clone()?))
        .stdout(Stdio::File(tty.try_clone()?))
        .stderr(Stdio::File(tty))
        .spawn()?;
    let mut seen = String::new();
    read_until(&mut pty, &mut seen, "ready")?;
    let typed = ["a", "\x1b[A", "\x03", "\x1bOP", "\x1b[3~", "é", "\x1b", "\x1b[6~", "\r"];
    for keys in typed {
        pty.write_str(keys)?;
        time::sleep(Duration::from_millis(60));
    }
    read_until(&mut pty, &mut seen, "pw: ")?;
    pty.write_str("hunter2\r")?;
    read_until(&mut pty, &mut seen, "got hunter2")?;
    let status = child.wait()?;
    let shown = seen.replace("\r", "");
    for line in shown.as_str().lines() {
        println("child: {}", line);
    }
    let after_prompt = shown.as_str().split_once("pw: ").unwrap().1;
    println("echoed: {}", after_prompt.split_once("got").unwrap().0.contains("hunter2"));
    println("{}", status);
    Ok(())
}
"#,
    );
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, EXPECTED);
}

const EXPECTED: &str = "\
\x1b[1;31m
[]
\x1b[4;38;2;1;2;3;48;5;208m
[plain when not a terminal]
3 6 3
[the quick, brown fox, jumps over, the lazy, dog]
[a, verylo, ngword, indeed, b, second]
[ab   ]
Up/true Right/true F1/true F5/true Delete/true Shift+Tab/true Ctrl+C/true Alt+x/true é/true Backspace/true Enter/true 
6
child: tty true true
child: size 100x30
child: ready
child: key a
child: key Up
child: key Ctrl+C
child: key F1
child: key Delete
child: key é
child: key Esc
child: key PageDown
child: key Enter
child: pw: 
child: got hunter2
echoed: false
exit status 0
";
