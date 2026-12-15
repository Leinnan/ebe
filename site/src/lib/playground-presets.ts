/**
 * Curated interactive presets for `/play/` demonstrating real type checking,
 * MIR move checking, exhaustiveness, #[reflect], traits, and formatting.
 */
export interface PlaygroundPreset {
  id: string;
  label: string;
  summary: string;
  code: string;
}

export const PLAYGROUND_PRESETS: PlaygroundPreset[] = [
  {
    id: 'result',
    label: 'Result and ?',
    summary: 'The ? operator puts each error into the AppError variant that holds its type. defer runs on the way out.',
    code: `use core::{fs, io};

enum ParseError { Empty, BadDigit(u8) }
enum AppError { Parse(ParseError), Io(io::Error) }

fn parse_u32(s: str) -> Result<i32, ParseError> {
    if s.len() == 0 {
        return Err(ParseError::Empty);
    }
    let mut n = 0;
    for b in s.bytes() {
        if b < 48 || b > 57 {
            return Err(ParseError::BadDigit(b));
        }
        n = n * 10 + (b - 48) as i32;
    }
    Ok(n)
}

fn main() -> Result<(), AppError> {
    let n = parse_u32("42")?;
    let mut values: Vec<i32> = Vec::new();
    defer println("done with {} values", values.len());
    values.push(n);
    fs::write_str("/tmp/ebe.txt", "ok")?;
    Ok(())
}
`,
  },
  {
    id: 'move-error',
    label: 'Use after move (error)',
    summary: 'This code uses a value after moving it, and the move checker reports it.',
    code: `fn consume(items: Vec<i32>) {
    println("took {} items", items.len());
}

fn main() {
    let mut items: Vec<i32> = Vec::new();
    items.push(7);
    items.push(13);

    consume(items);

    // To fix it, pass &items or call items.clone().
    println("still here? {}", items.len());
}
`,
  },
  {
    id: 'reflect',
    label: '#[reflect] and JSON',
    summary: 'core::json reads and writes a #[reflect] struct through the field table the compiler wrote for it.',
    code: `use core::json;

#[reflect]
struct ServerConfig {
    host: String,
    port: u16,
    workers: i32,
}

fn main() -> Result<(), json::Error> {
    let raw = "{\\"host\\": \\"127.0.0.1\\", \\"port\\": 8080, \\"workers\\": 4}";
    let cfg: ServerConfig = json::from_str(raw)?;
    let encoded = json::to_string(&cfg)?;
    println("{}", encoded);
    Ok(())
}
`,
  },
  {
    id: 'traits',
    label: 'Generics and traits',
    summary: 'Generic functions with trait bounds, and #[copy] structs that are copied instead of moved.',
    code: `trait Area {
    fn area(&self) -> f64;
}

#[copy]
struct Rect { w: f64, h: f64 }

impl Area for Rect {
    fn area(&self) -> f64 {
        self.w * self.h
    }
}

fn total_area<T: Area>(shapes: &Vec<T>) -> f64 {
    let mut sum = 0.0;
    for shape in shapes.iter() {
        sum += shape.area();
    }
    sum
}

fn main() {
    let mut boxes: Vec<Rect> = Vec::new();
    boxes.push(Rect { w: 3.0, h: 4.0 });
    boxes.push(Rect { w: 2.5, h: 6.0 });
    println("total = {}", total_area(&boxes));
}
`,
  },
  {
    id: 'exhaustive',
    label: 'Missing match arm (error)',
    summary: 'This match leaves out an enum variant, and the exhaustiveness check reports it.',
    code: `enum Signal {
    Start,
    Pause(i32),
    Stop,
}

fn describe(sig: Signal) -> str {
    // To fix it, add an arm for Signal::Stop.
    match sig {
        Signal::Start => "running",
        Signal::Pause(secs) => {
            let _ = secs;
            "paused"
        }
    }
}

fn main() {
    println("{}", describe(Signal::Start));
}
`,
  },
  {
    id: 'threads',
    label: 'Threads and channels',
    summary: 'Threads, channels and a shared Arc<Mutex<T>> from core::thread and core::sync.',
    code: `use core::sync::{Arc, Mutex, channel};
use core::thread;

fn main() {
    let (tx, rx) = channel::<i32>();
    let total = Arc::new(Mutex::new(0));
    let shared = total.clone();

    let worker = thread::spawn(|| {
        let _ = tx.send(21 * 2);
        let mut guard = shared.lock();
        *guard += 1;
    });

    match rx.recv() {
        Some(val) => println("received {}", val),
        None => println("closed"),
    }
    worker.join();
}
`,
  },
];
