//! The binary `.ebetrace` format, version 1: what `core/trace.ebe` writes, read here and
//! written by [Writer] for tests and benchmarks. `docs/trace-format.md` describes it.
//!
//! A file is a series of segments, one for each recorded process: a 48-byte header followed
//! by blocks. A block is a kind byte, a little-endian `u32` payload length, and the payload.
//! A file whose last block was cut short (the program was killed while writing it) reads up
//! to the block before; [Reader::truncated] says so.

use std::io::{self, Read, Write};

use ebe_inspect_model::TraceFrameMemory;

pub const MAGIC: &[u8; 8] = b"EBETRACE";
pub const VERSION: u32 = 1;
pub const HEADER_LEN: usize = 48;

pub const KIND_THREAD: u8 = 1;
pub const KIND_EVENTS: u8 = 2;
pub const KIND_GAP: u8 = 3;
pub const KIND_END: u8 = 4;
const KIND_STREAM: u8 = 5;
const KIND_FRAME_BEGIN: u8 = 6;
const KIND_FRAME_END: u8 = 7;
const KIND_REGION_BEGIN: u8 = 8;
const KIND_REGION_END: u8 = 9;

/// Slots of the table an events block refers to functions through.
pub const SLOTS: usize = 254;
const DEFINE: u8 = 255;

const NOT_A_TRACE: &str = "not an Ebe trace: it does not start with `EBETRACE`. Traces recorded by an older ebe cannot be read: record it again";

/// The bytes before the events of an events block: thread, first tick, event count.
pub const EVENTS_PREFIX: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SegmentHeader {
    pub pid: u64,
    /// A tick lasts `tick_num / tick_den` nanoseconds.
    pub tick_num: u64,
    pub tick_den: u64,
    pub start_tick: u64,
}

impl SegmentHeader {
    pub fn ticks_to_ns(&self, ticks: u64) -> u64 {
        if self.tick_num == self.tick_den || self.tick_den == 0 {
            return ticks;
        }
        ((ticks as u128 * self.tick_num as u128) / self.tick_den as u128) as u64
    }

    fn encode(&self) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        out[..8].copy_from_slice(MAGIC);
        out[8..12].copy_from_slice(&VERSION.to_le_bytes());
        out[16..24].copy_from_slice(&self.pid.to_le_bytes());
        out[24..32].copy_from_slice(&self.tick_num.to_le_bytes());
        out[32..40].copy_from_slice(&self.tick_den.to_le_bytes());
        out[40..48].copy_from_slice(&self.start_tick.to_le_bytes());
        out
    }
}

/// What the end block of a segment says about the recording.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EndInfo {
    /// Events the threads recorded and the writer saw.
    pub seen: u64,
    /// Events written to the file.
    pub kept: u64,
    /// Events the threads dropped because the writer was behind or memory ran out.
    pub dropped: u64,
    /// Returns without their call.
    pub unmatched: u64,
    /// Whether the recording stopped at its size limit.
    pub capped: bool,
    pub end_tick: u64,
    /// The functions called most, by ID, with how many calls were written.
    pub top: Vec<(u64, u64)>,
    pub structure_lost: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Enter(u64),
    /// A return from the innermost open call.
    Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameEnd {
    Incomplete,
    Complete(Option<TraceFrameMemory>),
    Discard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker<'a> {
    Stream { id: u64, name: &'a [u8] },
    FrameBegin { stream: u64, number: u64, tick: u64, region: u64 },
    FrameEnd { stream: u64, number: u64, tick: u64, status: FrameEnd },
    RegionBegin { id: u64, parent: u64, tick: u64, name: &'a [u8] },
    RegionEnd { id: u64, tick: u64, complete: bool },
}

impl Marker<'_> {
    pub fn tick(self) -> Option<u64> {
        match self {
            Self::Stream { .. } => None,
            Self::FrameBegin { tick, .. }
            | Self::FrameEnd { tick, .. }
            | Self::RegionBegin { tick, .. }
            | Self::RegionEnd { tick, .. } => Some(tick),
        }
    }
}

#[derive(Debug)]
pub enum Item<'a> {
    Segment(SegmentHeader),
    Thread {
        tid: u64,
        name: &'a [u8],
    },
    /// `offset` is where the payload starts in the file.
    Events {
        tid: u64,
        first_tick: u64,
        count: u32,
        payload: &'a [u8],
        offset: u64,
    },
    Gap {
        tid: u64,
        dropped: u64,
    },
    Marker(Marker<'a>),
    End(EndInfo),
}

/// Reads the segments and blocks of a trace one at a time.
pub struct Reader<R: Read> {
    input: R,
    buf: Vec<u8>,
    offset: u64,
    started: bool,
    truncated: bool,
    peeked: Option<u8>,
}

impl<R: Read> Reader<R> {
    pub fn new(input: R) -> Self {
        Self { input, buf: Vec::new(), offset: 0, started: false, truncated: false, peeked: None }
    }

    /// Bytes read so far.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Whether the file ended inside a header or block.
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// Fill `out` completely; `Ok(false)` when the input ends first.
    fn fill(&mut self, out: &mut [u8]) -> io::Result<bool> {
        let mut done = 0;
        if let Some(byte) = self.peeked.take()
            && !out.is_empty()
        {
            out[0] = byte;
            done = 1;
        }
        while done < out.len() {
            match self.input.read(&mut out[done..]) {
                Ok(0) => return Ok(false),
                Ok(n) => done += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    }

    pub fn next_item(&mut self) -> Result<Option<Item<'_>>, String> {
        let mut first = [0u8; 1];
        match self.fill(&mut first) {
            Ok(true) => {}
            Ok(false) => return Ok(None),
            Err(e) => return Err(format!("cannot read the trace: {e}")),
        }
        if first[0] == MAGIC[0] {
            let mut header = [0u8; HEADER_LEN];
            header[0] = first[0];
            let complete =
                self.fill(&mut header[1..]).map_err(|e| format!("cannot read the trace: {e}"))?;
            if !self.started && (!complete || &header[..8] != MAGIC) {
                return Err(NOT_A_TRACE.into());
            }
            if !complete {
                self.truncated = true;
                return Ok(None);
            }
            if &header[..8] != MAGIC {
                return Err(format!("not an Ebe trace (at byte {})", self.offset));
            }
            let version = u32::from_le_bytes(header[8..12].try_into().unwrap());
            if version != VERSION {
                return Err(format!(
                    "trace format version {version} is not supported; this ebe reads version {VERSION}"
                ));
            }
            self.offset += HEADER_LEN as u64;
            self.started = true;
            let le = |at: usize| u64::from_le_bytes(header[at..at + 8].try_into().unwrap());
            return Ok(Some(Item::Segment(SegmentHeader {
                pid: le(16),
                tick_num: le(24),
                tick_den: le(32),
                start_tick: le(40),
            })));
        }
        if !self.started {
            return Err(NOT_A_TRACE.into());
        }
        let kind = first[0];
        let mut len = [0u8; 4];
        match self.fill(&mut len) {
            Ok(true) => {}
            Ok(false) => {
                self.truncated = true;
                return Ok(None);
            }
            Err(e) => return Err(format!("cannot read the trace: {e}")),
        }
        let len = u32::from_le_bytes(len) as usize;
        let mut buf = std::mem::take(&mut self.buf);
        buf.resize(len, 0);
        let complete = self.fill(&mut buf).map_err(|e| format!("cannot read the trace: {e}"))?;
        self.buf = buf;
        if !complete {
            self.truncated = true;
            return Ok(None);
        }
        let payload_at = self.offset + 5;
        self.offset += 5 + len as u64;
        if !(KIND_THREAD..=KIND_REGION_END).contains(&kind) {
            // a kind a later version added: skipped
            return self.next_item();
        }
        let p = &self.buf[..];
        let malformed =
            || format!("malformed trace block of kind {kind} at byte {}", payload_at - 5);
        let u64_at = |at: usize| -> Result<u64, String> {
            p.get(at..at + 8)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                .ok_or_else(malformed)
        };
        Ok(Some(match kind {
            KIND_THREAD => Item::Thread { tid: u64_at(0)?, name: &p[8.min(p.len())..] },
            KIND_EVENTS => {
                if p.len() < EVENTS_PREFIX {
                    return Err(malformed());
                }
                Item::Events {
                    tid: u64_at(0)?,
                    first_tick: u64_at(8)?,
                    count: u32::from_le_bytes(p[16..20].try_into().unwrap()),
                    payload: &p[EVENTS_PREFIX..],
                    offset: payload_at + EVENTS_PREFIX as u64,
                }
            }
            KIND_GAP => Item::Gap { tid: u64_at(0)?, dropped: u64_at(8)? },
            KIND_END => {
                let mut end = EndInfo {
                    seen: u64_at(0)?,
                    kept: u64_at(8)?,
                    dropped: u64_at(16)?,
                    unmatched: u64_at(24)?,
                    capped: *p.get(32).ok_or_else(malformed)? != 0,
                    end_tick: u64_at(33)?,
                    top: Vec::new(),
                    structure_lost: false,
                };
                let n = *p.get(41).ok_or_else(malformed)? as usize;
                for i in 0..n {
                    end.top.push((u64_at(42 + i * 16)?, u64_at(50 + i * 16)?));
                }
                end.structure_lost = p.get(42 + n * 16).is_some_and(|flags| flags & 1 != 0);
                Item::End(end)
            }
            KIND_STREAM => Item::Marker(Marker::Stream { id: u64_at(0)?, name: &p[8..] }),
            KIND_FRAME_BEGIN => Item::Marker(Marker::FrameBegin {
                stream: u64_at(0)?,
                number: u64_at(8)?,
                tick: u64_at(16)?,
                region: u64_at(24)?,
            }),
            KIND_FRAME_END => {
                let status = match p.get(56).ok_or_else(malformed)? {
                    0 => FrameEnd::Incomplete,
                    1 => FrameEnd::Complete(None),
                    2 => FrameEnd::Complete(Some(TraceFrameMemory {
                        live_bytes: u64_at(24)?,
                        peak_bytes: u64_at(32)?,
                        allocated_bytes: u64_at(40)?,
                        allocations: u64_at(48)?,
                    })),
                    3 => FrameEnd::Discard,
                    _ => return Err(malformed()),
                };
                Item::Marker(Marker::FrameEnd {
                    stream: u64_at(0)?,
                    number: u64_at(8)?,
                    tick: u64_at(16)?,
                    status,
                })
            }
            KIND_REGION_BEGIN => Item::Marker(Marker::RegionBegin {
                id: u64_at(0)?,
                parent: u64_at(8)?,
                tick: u64_at(16)?,
                name: &p[24..],
            }),
            KIND_REGION_END => Item::Marker(Marker::RegionEnd {
                id: u64_at(0)?,
                tick: u64_at(8)?,
                complete: *p.get(16).ok_or_else(malformed)? != 0,
            }),
            _ => unreachable!(),
        }))
    }
}

/// Decodes the events of one events block.
pub struct Events<'a> {
    data: &'a [u8],
    pos: usize,
    tick: u64,
    slots: [u64; SLOTS],
}

impl<'a> Events<'a> {
    pub fn new(payload: &'a [u8], first_tick: u64) -> Self {
        Self { data: payload, pos: 0, tick: first_tick, slots: [0; SLOTS] }
    }

    fn byte(&mut self) -> Result<u8, String> {
        let b = *self.data.get(self.pos).ok_or("an events block ends inside an event")?;
        self.pos += 1;
        Ok(b)
    }

    fn varint(&mut self) -> Result<u64, String> {
        let mut value = 0u64;
        let mut shift = 0;
        loop {
            let b = self.byte()?;
            if shift < 64 {
                value |= ((b & 0x7f) as u64) << shift;
            }
            if b < 0x80 {
                return Ok(value);
            }
            shift += 7;
        }
    }

    /// The next event and its tick, or `None` at the end of the block.
    pub fn next_event(&mut self) -> Result<Option<(u64, Event)>, String> {
        if self.pos >= self.data.len() {
            return Ok(None);
        }
        let v = self.varint()?;
        self.tick = self.tick.wrapping_add(v >> 2);
        match v & 3 {
            0 => {
                let r = self.byte()?;
                let id = if r == DEFINE {
                    let slot = self.byte()? as usize;
                    let bytes = self
                        .data
                        .get(self.pos..self.pos + 8)
                        .ok_or("an events block ends inside an event")?;
                    self.pos += 8;
                    let id = u64::from_le_bytes(bytes.try_into().unwrap());
                    *self.slots.get_mut(slot).ok_or("an event refers to a slot out of range")? = id;
                    id
                } else {
                    *self.slots.get(r as usize).ok_or("an event refers to a slot out of range")?
                };
                Ok(Some((self.tick, Event::Enter(id))))
            }
            1 => Ok(Some((self.tick, Event::Exit))),
            kind => Err(format!("unknown event kind {kind}")),
        }
    }
}

/// Writes the format: what the recorder in `core/trace.ebe` does, for tests and benchmarks.
pub struct Writer<W: Write> {
    out: W,
    block: Vec<u8>,
}

impl<W: Write> Writer<W> {
    pub fn new(out: W) -> Self {
        Self { out, block: Vec::new() }
    }

    pub fn segment(&mut self, header: &SegmentHeader) -> io::Result<()> {
        self.out.write_all(&header.encode())
    }

    fn emit(&mut self, kind: u8) -> io::Result<()> {
        self.out.write_all(&[kind])?;
        self.out.write_all(&(self.block.len() as u32).to_le_bytes())?;
        self.out.write_all(&self.block)?;
        self.block.clear();
        Ok(())
    }

    pub fn thread(&mut self, tid: u64, name: &str) -> io::Result<()> {
        self.block.extend_from_slice(&tid.to_le_bytes());
        self.block.extend_from_slice(name.as_bytes());
        self.emit(KIND_THREAD)
    }

    /// One events block of `(tick, event)` in order. Exits must close the innermost open call.
    pub fn events(&mut self, tid: u64, events: &[(u64, Event)]) -> io::Result<()> {
        let Some(&(first, _)) = events.first() else { return Ok(()) };
        self.block.extend_from_slice(&tid.to_le_bytes());
        self.block.extend_from_slice(&first.to_le_bytes());
        self.block.extend_from_slice(&(events.len() as u32).to_le_bytes());
        let mut slots = [0u64; SLOTS];
        let mut prev = first;
        for &(tick, event) in events {
            let delta = tick.saturating_sub(prev);
            prev = tick;
            let kind = match event {
                Event::Enter(_) => 0,
                Event::Exit => 1,
            };
            let mut v = (delta << 2) | kind;
            while v >= 0x80 {
                self.block.push((v as u8 & 0x7f) | 0x80);
                v >>= 7;
            }
            self.block.push(v as u8);
            if let Event::Enter(id) = event {
                let slot = (id % SLOTS as u64) as usize;
                if slots[slot] == id {
                    self.block.push(slot as u8);
                } else {
                    slots[slot] = id;
                    self.block.push(DEFINE);
                    self.block.push(slot as u8);
                    self.block.extend_from_slice(&id.to_le_bytes());
                }
            }
        }
        self.emit(KIND_EVENTS)
    }

    pub fn gap(&mut self, tid: u64, dropped: u64) -> io::Result<()> {
        self.block.extend_from_slice(&tid.to_le_bytes());
        self.block.extend_from_slice(&dropped.to_le_bytes());
        self.emit(KIND_GAP)
    }

    pub fn end(&mut self, end: &EndInfo) -> io::Result<()> {
        for v in [end.seen, end.kept, end.dropped, end.unmatched] {
            self.block.extend_from_slice(&v.to_le_bytes());
        }
        self.block.push(end.capped as u8);
        self.block.extend_from_slice(&end.end_tick.to_le_bytes());
        self.block.push(end.top.len().min(255) as u8);
        for &(id, calls) in end.top.iter().take(255) {
            self.block.extend_from_slice(&id.to_le_bytes());
            self.block.extend_from_slice(&calls.to_le_bytes());
        }
        if end.structure_lost {
            self.block.push(1);
        }
        self.emit(KIND_END)
    }

    pub fn into_inner(self) -> W {
        self.out
    }
}

/// What a recording's end blocks say, found by reading only the block headers: for the line
/// `ebe run --trace` prints after the program ends.
#[derive(Debug, Clone, Default)]
pub struct Recording {
    pub bytes: u64,
    pub segments: usize,
    /// One for each segment that finished.
    pub ends: Vec<EndInfo>,
    /// Nanoseconds from the start of the first segment to the last end tick.
    pub duration_ns: u64,
    pub truncated: bool,
}

pub fn scan(path: &std::path::Path) -> Result<Recording, String> {
    use std::io::{BufReader, Seek, SeekFrom};
    let file = std::fs::File::open(path)
        .map_err(|e| format!("cannot read trace `{}`: {e}", path.display()))?;
    let bytes = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut input = BufReader::new(file);
    let mut out = Recording { bytes, ..Recording::default() };
    let mut offset = 0u64;
    let mut header: Option<SegmentHeader> = None;
    let mut first_start: Option<u64> = None;
    loop {
        let mut kind = [0u8; 1];
        if input.read(&mut kind).map_err(|e| e.to_string())? == 0 {
            break;
        }
        if kind[0] == MAGIC[0] {
            let mut rest = [0u8; HEADER_LEN - 1];
            if input.read_exact(&mut rest).is_err() {
                out.truncated = true;
                break;
            }
            let mut whole = [0u8; HEADER_LEN];
            whole[0] = kind[0];
            whole[1..].copy_from_slice(&rest);
            let mut reader = Reader::new(&whole[..]);
            if let Some(Item::Segment(h)) = reader.next_item()? {
                let start = h.ticks_to_ns(h.start_tick);
                first_start = Some(first_start.map_or(start, |s: u64| s.min(start)));
                header = Some(h);
            }
            out.segments += 1;
            offset += HEADER_LEN as u64;
            continue;
        }
        let mut len = [0u8; 4];
        if input.read_exact(&mut len).is_err() {
            out.truncated = true;
            break;
        }
        let len = u32::from_le_bytes(len) as u64;
        if offset + 5 + len > bytes {
            out.truncated = true;
            break;
        }
        if kind[0] == KIND_END {
            let mut payload = vec![0u8; len as usize];
            input.read_exact(&mut payload).map_err(|e| e.to_string())?;
            let mut block = vec![KIND_END];
            block.extend_from_slice(&(len as u32).to_le_bytes());
            block.extend_from_slice(&payload);
            let mut whole = header.unwrap_or_default().encode().to_vec();
            whole.extend_from_slice(&block);
            let mut reader = Reader::new(&whole[..]);
            reader.next_item()?;
            if let Some(Item::End(end)) = reader.next_item()? {
                if let (Some(h), Some(start)) = (header, first_start) {
                    out.duration_ns =
                        out.duration_ns.max(h.ticks_to_ns(end.end_tick).saturating_sub(start));
                }
                out.ends.push(end);
            }
        } else {
            input.seek(SeekFrom::Current(len as i64)).map_err(|e| e.to_string())?;
        }
        offset += 5 + len;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_truncation() {
        let mut w = Writer::new(Vec::new());
        w.segment(&SegmentHeader { pid: 7, tick_num: 125, tick_den: 3, start_tick: 1000 }).unwrap();
        w.thread(1, "main").unwrap();
        let events = [
            (1000, Event::Enter(42)),
            (1010, Event::Enter(u64::MAX >> 1)),
            (1500, Event::Exit),
            (1_000_000_000, Event::Enter(42 + SLOTS as u64)),
            (1_000_000_001, Event::Exit),
            (1_000_000_002, Event::Enter(42)),
            (1_000_000_003, Event::Exit),
            (1_000_000_009, Event::Exit),
        ];
        w.events(1, &events).unwrap();
        w.gap(1, 4096).unwrap();
        w.end(&EndInfo { seen: 8, kept: 8, top: vec![(42, 2)], ..EndInfo::default() }).unwrap();
        let bytes = w.into_inner();

        let mut r = Reader::new(&bytes[..]);
        let mut decoded = Vec::new();
        let mut items = 0;
        while let Some(item) = r.next_item().unwrap() {
            items += 1;
            match item {
                Item::Segment(h) => assert_eq!((h.pid, h.ticks_to_ns(3)), (7, 125)),
                Item::Thread { tid, name } => assert_eq!((tid, name), (1, &b"main"[..])),
                Item::Events { first_tick, count, payload, .. } => {
                    assert_eq!(count, 8);
                    let mut ev = Events::new(payload, first_tick);
                    while let Some(e) = ev.next_event().unwrap() {
                        decoded.push(e);
                    }
                }
                Item::Gap { dropped, .. } => assert_eq!(dropped, 4096),
                Item::Marker(_) => panic!("unexpected marker"),
                Item::End(end) => assert_eq!(end.top, vec![(42, 2)]),
            }
        }
        assert_eq!(items, 5);
        assert_eq!(decoded, events);
        assert!(!r.truncated());

        // cut inside the end block: everything before it still reads
        let cut = &bytes[..bytes.len() - 3];
        let mut r = Reader::new(cut);
        let mut kinds = 0;
        while r.next_item().unwrap().is_some() {
            kinds += 1;
        }
        assert_eq!(kinds, 4);
        assert!(r.truncated());

        // two files one after the other are one trace of two processes
        let mut both = bytes.clone();
        both.extend_from_slice(&bytes);
        let mut r = Reader::new(&both[..]);
        let mut segments = 0;
        while let Some(item) = r.next_item().unwrap() {
            if matches!(item, Item::Segment(_)) {
                segments += 1;
            }
        }
        assert_eq!(segments, 2);
    }

    #[test]
    fn text_traces_are_refused() {
        let mut r = Reader::new(&b"E 1 2 3\n"[..]);
        let err = r.next_item().unwrap_err();
        assert!(err.contains("record it again"), "{err}");
    }

    #[test]
    fn scan_reads_the_end_block() {
        let dir = std::env::temp_dir().join(format!("ebe-trace-scan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.ebetrace");
        let mut w = Writer::new(Vec::new());
        w.segment(&SegmentHeader { pid: 1, tick_num: 1, tick_den: 1, start_tick: 0 }).unwrap();
        w.events(1, &[(5, Event::Enter(3)), (2_000_000_000, Event::Exit)]).unwrap();
        w.end(&EndInfo {
            seen: 2,
            kept: 2,
            capped: true,
            end_tick: 2_000_000_000,
            ..EndInfo::default()
        })
        .unwrap();
        std::fs::write(&path, w.into_inner()).unwrap();
        let rec = scan(&path).unwrap();
        assert_eq!(rec.ends.len(), 1);
        assert!(rec.ends[0].capped);
        assert_eq!(rec.duration_ns, 2_000_000_000);
        assert!(!rec.truncated);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
