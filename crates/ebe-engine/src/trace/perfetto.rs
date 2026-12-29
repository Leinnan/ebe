//! Exports of a recording for other viewers, written as they read so that memory stays flat:
//! Perfetto's protobuf trace format (opened by ui.perfetto.dev at any size its browser tab
//! can hold, and by `trace_processor --httpd` beyond that), and the older Chrome Trace Event
//! JSON for small recordings.

use std::collections::HashMap;
use std::io::{BufReader, Write};
use std::path::Path;

use super::TraceMap;
use super::format::{Event, Events, Item, Marker, Reader, SegmentHeader};
use super::structure::{PendingSpans, Span};

// Field numbers of perfetto/protos/perfetto/trace/*.proto.
const TRACE_PACKET: u32 = 1;
const PACKET_TIMESTAMP: u32 = 8;
const PACKET_SEQUENCE_ID: u32 = 10;
const PACKET_TRACK_EVENT: u32 = 11;
const PACKET_INTERNED_DATA: u32 = 12;
const PACKET_SEQUENCE_FLAGS: u32 = 13;
const PACKET_TRACK_DESCRIPTOR: u32 = 60;
const SEQ_INCREMENTAL_STATE_CLEARED: u64 = 1;
const SEQ_NEEDS_INCREMENTAL_STATE: u64 = 2;
const TRACK_UUID: u32 = 1;
const TRACK_NAME: u32 = 2;
const TRACK_PROCESS: u32 = 3;
const TRACK_THREAD: u32 = 4;
const TRACK_PARENT_UUID: u32 = 5;
const PROCESS_PID: u32 = 1;
const PROCESS_NAME: u32 = 6;
const THREAD_PID: u32 = 1;
const THREAD_TID: u32 = 2;
const THREAD_NAME: u32 = 5;
const EVENT_TYPE: u32 = 9;
const EVENT_NAME: u32 = 23;
const EVENT_DEBUG_ANNOTATION: u32 = 4;
const ANNOTATION_NAME: u32 = 10;
const ANNOTATION_UINT: u32 = 3;
const EVENT_NAME_IID: u32 = 10;
const EVENT_TRACK_UUID: u32 = 11;
const EVENT_CATEGORIES: u32 = 22;
const TYPE_SLICE_BEGIN: u64 = 1;
const TYPE_SLICE_END: u64 = 2;
const INTERNED_EVENT_NAMES: u32 = 2;
const INTERNED_IID: u32 = 1;
const INTERNED_NAME: u32 = 2;

const SEQUENCE: u64 = 1;

fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn key(out: &mut Vec<u8>, field: u32, wire: u8) {
    varint(out, ((field as u64) << 3) | wire as u64);
}

fn uint(out: &mut Vec<u8>, field: u32, v: u64) {
    key(out, field, 0);
    varint(out, v);
}

fn bytes(out: &mut Vec<u8>, field: u32, b: &[u8]) {
    key(out, field, 2);
    varint(out, b.len() as u64);
    out.extend_from_slice(b);
}

/// A process's or thread's track: a stable ID from what it is.
fn track_uuid(pid: u64, tid: Option<u64>) -> u64 {
    hash_track([pid, tid.unwrap_or(u64::MAX), tid.is_some() as u64])
}

fn hash_track(words: impl IntoIterator<Item = u64>) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for v in words {
        for b in v.to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Lane {
    Frame(u64),
    Region(usize),
}

impl Lane {
    fn category(self) -> &'static str {
        match self {
            Self::Frame(_) => "frame",
            Self::Region(_) => "region",
        }
    }

    fn uuid(self, pid: u64, segment: u64) -> u64 {
        match self {
            Self::Frame(stream) => hash_track([pid, segment, 2, stream]),
            Self::Region(depth) => hash_track([pid, segment, 3, depth as u64]),
        }
    }
}

#[derive(Default)]
struct ExportStructure {
    pending: PendingSpans,
    streams: HashMap<u64, String>,
    segment: u64,
}

struct ExportSpan {
    lane: Lane,
    name: String,
    start: u64,
    end: u64,
    args: Vec<(&'static str, u64)>,
}

impl ExportStructure {
    fn marker(&mut self, marker: Marker<'_>) -> Option<Span> {
        if let Marker::Stream { id, name } = marker {
            self.streams.insert(id, String::from_utf8_lossy(name).into_owned());
        }
        self.pending.marker(marker)
    }

    fn next_segment(&mut self) {
        self.segment += 1;
        self.streams.clear();
    }

    fn lane_name(&self, lane: Lane) -> String {
        match lane {
            Lane::Frame(stream) => self
                .streams
                .get(&stream)
                .cloned()
                .unwrap_or_else(|| format!("Frame stream {stream}")),
            Lane::Region(0) => "Regions".into(),
            Lane::Region(depth) => format!("Regions (depth {})", depth + 1),
        }
    }
}

impl From<Span> for ExportSpan {
    fn from(span: Span) -> Self {
        match span {
            Span::Frame { stream, number, region, start, end, complete, memory } => {
                let mut args = vec![("complete", u64::from(complete)), ("frame", number)];
                if let Some(region) = region {
                    args.push(("region_id", region));
                }
                if let Some(m) = memory {
                    args.extend([
                        ("live_bytes", m.live_bytes),
                        ("peak_bytes", m.peak_bytes),
                        ("allocated_bytes", m.allocated_bytes),
                        ("allocations", m.allocations),
                    ]);
                }
                Self {
                    lane: Lane::Frame(stream),
                    name: format!("Frame {number}"),
                    start,
                    end,
                    args,
                }
            }
            Span::Region { id, parent, name, depth, start, end, complete } => {
                let mut args = vec![("complete", u64::from(complete)), ("region_id", id)];
                if let Some(parent) = parent {
                    args.push(("parent_region_id", parent));
                }
                Self { lane: Lane::Region(depth), name, start, end, args }
            }
        }
    }
}

/// The names the export uses: the map's, or the ID.
struct Names {
    by_id: HashMap<u64, (String, String)>,
}

impl Names {
    fn new(map: &TraceMap) -> Self {
        Self {
            by_id: map
                .functions
                .iter()
                .map(|f| {
                    (
                        f.id,
                        (
                            f.name.clone(),
                            if f.package.is_empty() { "root".into() } else { f.package.clone() },
                        ),
                    )
                })
                .collect(),
        }
    }

    fn get(&self, id: u64) -> (String, String) {
        self.by_id.get(&id).cloned().unwrap_or_else(|| (format!("fn#{id:x}"), "ebe".into()))
    }
}

/// Write the recording at `trace` as a Perfetto protobuf trace. Returns the events written.
pub fn write_perfetto(trace: &Path, map: &TraceMap, out: &mut impl Write) -> Result<u64, String> {
    let file = std::fs::File::open(trace)
        .map_err(|e| format!("cannot read trace `{}`: {e}", trace.display()))?;
    let mut reader = Reader::new(BufReader::with_capacity(1 << 20, file));
    let names = Names::new(map);
    let mut iids: HashMap<u64, u64> = HashMap::new();
    let mut threads: HashMap<(u64, u64), u64> = HashMap::new();
    let mut processes: HashMap<u64, ()> = HashMap::new();
    let mut header = SegmentHeader::default();
    let mut packet = Vec::with_capacity(256);
    let mut inner = Vec::with_capacity(128);
    let mut buf: Vec<u8> = Vec::with_capacity(1 << 20);
    let mut written = 0u64;
    let mut structure = ExportStructure::default();
    let mut structure_tracks = HashMap::new();
    let w = |buf: &mut Vec<u8>, packet: &mut Vec<u8>, out: &mut dyn Write| -> Result<(), String> {
        bytes(buf, TRACE_PACKET, packet);
        packet.clear();
        if buf.len() >= 1 << 20 {
            out.write_all(buf).map_err(|e| e.to_string())?;
            buf.clear();
        }
        Ok(())
    };
    // the sequence starts with its interned state cleared
    uint(&mut packet, PACKET_SEQUENCE_ID, SEQUENCE);
    uint(&mut packet, PACKET_SEQUENCE_FLAGS, SEQ_INCREMENTAL_STATE_CLEARED);
    w(&mut buf, &mut packet, out)?;
    let process_track = |pid: u64,
                         processes: &mut HashMap<u64, ()>,
                         buf: &mut Vec<u8>,
                         packet: &mut Vec<u8>,
                         inner: &mut Vec<u8>,
                         out: &mut dyn Write|
     -> Result<(), String> {
        if processes.insert(pid, ()).is_none() {
            inner.clear();
            uint(inner, TRACK_UUID, track_uuid(pid, None));
            let mut process = Vec::new();
            uint(&mut process, PROCESS_PID, pid);
            bytes(&mut process, PROCESS_NAME, format!("process {pid}").as_bytes());
            bytes(inner, TRACK_PROCESS, &process);
            bytes(packet, PACKET_TRACK_DESCRIPTOR, inner);
            w(buf, packet, out)?;
        }
        Ok(())
    };
    let mut thread_track = |pid: u64,
                            tid: u64,
                            name: &str,
                            processes: &mut HashMap<u64, ()>,
                            buf: &mut Vec<u8>,
                            packet: &mut Vec<u8>,
                            inner: &mut Vec<u8>,
                            out: &mut dyn Write|
     -> Result<u64, String> {
        if let Some(&uuid) = threads.get(&(pid, tid))
            && name.is_empty()
        {
            return Ok(uuid);
        }
        process_track(pid, processes, buf, packet, inner, out)?;
        let uuid = track_uuid(pid, Some(tid));
        inner.clear();
        uint(inner, TRACK_UUID, uuid);
        uint(inner, TRACK_PARENT_UUID, track_uuid(pid, None));
        if !name.is_empty() {
            bytes(inner, TRACK_NAME, name.as_bytes());
        }
        let mut thread = Vec::new();
        uint(&mut thread, THREAD_PID, pid);
        uint(&mut thread, THREAD_TID, tid);
        if !name.is_empty() {
            bytes(&mut thread, THREAD_NAME, name.as_bytes());
        }
        bytes(inner, TRACK_THREAD, &thread);
        bytes(packet, PACKET_TRACK_DESCRIPTOR, inner);
        w(buf, packet, out)?;
        threads.insert((pid, tid), uuid);
        Ok(uuid)
    };
    let mut span_track = |structure: &ExportStructure,
                          header: SegmentHeader,
                          span: Span,
                          processes: &mut HashMap<u64, ()>,
                          buf: &mut Vec<u8>,
                          packet: &mut Vec<u8>,
                          inner: &mut Vec<u8>,
                          out: &mut dyn Write|
     -> Result<u64, String> {
        let span = ExportSpan::from(span);
        let uuid = span.lane.uuid(header.pid, structure.segment);
        if structure_tracks.insert(uuid, ()).is_none() {
            process_track(header.pid, processes, buf, packet, inner, out)?;
            inner.clear();
            uint(inner, TRACK_UUID, uuid);
            uint(inner, TRACK_PARENT_UUID, track_uuid(header.pid, None));
            bytes(inner, TRACK_NAME, structure.lane_name(span.lane).as_bytes());
            bytes(packet, PACKET_TRACK_DESCRIPTOR, inner);
            w(buf, packet, out)?;
        }
        for (tick, ty) in [(span.start, TYPE_SLICE_BEGIN), (span.end, TYPE_SLICE_END)] {
            uint(packet, PACKET_TIMESTAMP, header.ticks_to_ns(tick));
            uint(packet, PACKET_SEQUENCE_ID, SEQUENCE);
            inner.clear();
            uint(inner, EVENT_TYPE, ty);
            uint(inner, EVENT_TRACK_UUID, uuid);
            if ty == TYPE_SLICE_BEGIN {
                bytes(inner, EVENT_NAME, span.name.as_bytes());
                bytes(inner, EVENT_CATEGORIES, span.lane.category().as_bytes());
                let mut annotation = Vec::new();
                for (name, value) in &span.args {
                    annotation.clear();
                    bytes(&mut annotation, ANNOTATION_NAME, name.as_bytes());
                    uint(&mut annotation, ANNOTATION_UINT, *value);
                    bytes(inner, EVENT_DEBUG_ANNOTATION, &annotation);
                }
            }
            bytes(packet, PACKET_TRACK_EVENT, inner);
            w(buf, packet, out)?;
        }
        Ok(2)
    };
    while let Some(item) = reader.next_item()? {
        match item {
            Item::Segment(h) => {
                for span in structure.pending.finish() {
                    written += span_track(
                        &structure,
                        header,
                        span,
                        &mut processes,
                        &mut buf,
                        &mut packet,
                        &mut inner,
                        out,
                    )?;
                }
                structure.next_segment();
                header = h;
            }
            Item::Thread { tid, name } => {
                let name = String::from_utf8_lossy(name).into_owned();
                thread_track(
                    header.pid,
                    tid,
                    &name,
                    &mut processes,
                    &mut buf,
                    &mut packet,
                    &mut inner,
                    out,
                )?;
            }
            Item::Gap { .. } => {}
            Item::End(end) => structure.pending.through(end.end_tick),
            Item::Marker(marker) => {
                if let Some(span) = structure.marker(marker) {
                    written += span_track(
                        &structure,
                        header,
                        span,
                        &mut processes,
                        &mut buf,
                        &mut packet,
                        &mut inner,
                        out,
                    )?;
                }
            }
            Item::Events { tid, first_tick, payload, .. } => {
                let uuid = thread_track(
                    header.pid,
                    tid,
                    "",
                    &mut processes,
                    &mut buf,
                    &mut packet,
                    &mut inner,
                    out,
                )?;
                let mut events = Events::new(payload, first_tick);
                let mut last = first_tick;
                while let Some((tick, event)) = events.next_event()? {
                    last = tick;
                    uint(&mut packet, PACKET_TIMESTAMP, header.ticks_to_ns(tick));
                    uint(&mut packet, PACKET_SEQUENCE_ID, SEQUENCE);
                    uint(&mut packet, PACKET_SEQUENCE_FLAGS, SEQ_NEEDS_INCREMENTAL_STATE);
                    inner.clear();
                    match event {
                        Event::Enter(id) => {
                            let next = iids.len() as u64 + 1;
                            let iid = *iids.entry(id).or_insert(next);
                            let (name, category) = names.get(id);
                            if iid == next {
                                let mut entry = Vec::new();
                                uint(&mut entry, INTERNED_IID, iid);
                                bytes(&mut entry, INTERNED_NAME, name.as_bytes());
                                let mut interned = Vec::new();
                                bytes(&mut interned, INTERNED_EVENT_NAMES, &entry);
                                bytes(&mut packet, PACKET_INTERNED_DATA, &interned);
                            }
                            uint(&mut inner, EVENT_TYPE, TYPE_SLICE_BEGIN);
                            uint(&mut inner, EVENT_NAME_IID, iid);
                            bytes(&mut inner, EVENT_CATEGORIES, category.as_bytes());
                        }
                        Event::Exit => uint(&mut inner, EVENT_TYPE, TYPE_SLICE_END),
                    }
                    uint(&mut inner, EVENT_TRACK_UUID, uuid);
                    bytes(&mut packet, PACKET_TRACK_EVENT, &inner);
                    w(&mut buf, &mut packet, out)?;
                    written += 1;
                }
                structure.pending.through(last);
            }
        }
    }
    for span in structure.pending.finish() {
        written += span_track(
            &structure,
            header,
            span,
            &mut processes,
            &mut buf,
            &mut packet,
            &mut inner,
            out,
        )?;
    }
    out.write_all(&buf).map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())?;
    Ok(written)
}

/// Write the recording at `trace` as Chrome Trace Event JSON. Returns the events written.
pub fn write_chrome_json(
    trace: &Path,
    map: &TraceMap,
    out: &mut impl Write,
) -> Result<u64, String> {
    let file = std::fs::File::open(trace)
        .map_err(|e| format!("cannot read trace `{}`: {e}", trace.display()))?;
    let mut reader = Reader::new(BufReader::with_capacity(1 << 20, file));
    let names = Names::new(map);
    let mut quoted: HashMap<u64, String> = HashMap::new();
    let mut header = SegmentHeader::default();
    let mut base: Option<u64> = None;
    let mut trace_start = None;
    let mut written = 0u64;
    let mut structure = ExportStructure::default();
    let mut tracks = HashMap::new();
    let io = |e: std::io::Error| e.to_string();
    let mut span_event = |structure: &ExportStructure,
                          header: SegmentHeader,
                          base: u64,
                          span: Span,
                          written: &mut u64,
                          out: &mut dyn Write|
     -> Result<(), String> {
        let span = ExportSpan::from(span);
        let key = (structure.segment, span.lane);
        let next = -(tracks.len() as i64) - 1;
        let tid = *tracks.entry(key).or_insert(next);
        if *written > 0 {
            out.write_all(b",").map_err(io)?;
        }
        if tid == next {
            let name = serde_json::to_string(&structure.lane_name(span.lane))
                .map_err(|e| e.to_string())?;
            write!(out, "{{\"ph\":\"M\",\"name\":\"thread_name\",\"pid\":{},\"tid\":{tid},\"args\":{{\"name\":{name}}}}},", header.pid).map_err(io)?;
            *written += 1;
        }
        let start = header.ticks_to_ns(span.start);
        let ts = (start as i128 - base as i128) as f64 / 1000.0;
        let dur = header.ticks_to_ns(span.end).saturating_sub(start) as f64 / 1000.0;
        let name = serde_json::to_string(&span.name).map_err(|e| e.to_string())?;
        let args = serde_json::to_string(
            &span.args.into_iter().collect::<std::collections::BTreeMap<_, _>>(),
        )
        .map_err(|e| e.to_string())?;
        write!(out, "{{\"ph\":\"X\",\"name\":{name},\"cat\":\"{}\",\"ts\":{ts},\"dur\":{dur},\"pid\":{},\"tid\":{tid},\"args\":{args}}}",
            span.lane.category(), header.pid).map_err(io)?;
        *written += 1;
        Ok(())
    };
    out.write_all(b"{\"traceEvents\":[").map_err(io)?;
    while let Some(item) = reader.next_item()? {
        match item {
            Item::Segment(h) => {
                for span in structure.pending.finish() {
                    span_event(&structure, header, base.unwrap_or(0), span, &mut written, out)?;
                }
                structure.next_segment();
                header = h;
                trace_start.get_or_insert(header.ticks_to_ns(header.start_tick));
            }
            Item::Thread { tid, name } => {
                let name =
                    serde_json::to_string(&String::from_utf8_lossy(name)).unwrap_or_default();
                if written > 0 {
                    out.write_all(b",").map_err(io)?;
                }
                write!(out, "{{\"ph\":\"M\",\"name\":\"thread_name\",\"pid\":{},\"tid\":{tid},\"args\":{{\"name\":{name}}}}}", header.pid).map_err(io)?;
                written += 1;
            }
            Item::Gap { .. } => {}
            Item::End(end) => structure.pending.through(end.end_tick),
            Item::Marker(marker) => {
                if marker.tick().is_some() {
                    // A marker may precede the first buffered call block in the file.
                    base.get_or_insert(trace_start.unwrap_or(0));
                }
                if let Some(span) = structure.marker(marker) {
                    span_event(&structure, header, base.unwrap_or(0), span, &mut written, out)?;
                }
            }
            Item::Events { tid, first_tick, payload, .. } => {
                let mut events = Events::new(payload, first_tick);
                let mut last = first_tick;
                while let Some((tick, event)) = events.next_event()? {
                    last = tick;
                    let ns = header.ticks_to_ns(tick);
                    let base = *base.get_or_insert(ns);
                    let ts = (ns as i128 - base as i128) as f64 / 1000.0;
                    if written > 0 {
                        out.write_all(b",").map_err(io)?;
                    }
                    match event {
                        Event::Enter(id) => {
                            let name = quoted.entry(id).or_insert_with(|| {
                                let (name, category) = names.get(id);
                                format!(
                                    "{},\"cat\":{}",
                                    serde_json::to_string(&name).unwrap_or_default(),
                                    serde_json::to_string(&category).unwrap_or_default()
                                )
                            });
                            write!(out, "{{\"ph\":\"B\",\"name\":{name},\"ts\":{ts},\"pid\":{},\"tid\":{tid}}}", header.pid).map_err(io)?;
                        }
                        Event::Exit => {
                            write!(
                                out,
                                "{{\"ph\":\"E\",\"ts\":{ts},\"pid\":{},\"tid\":{tid}}}",
                                header.pid
                            )
                            .map_err(io)?;
                        }
                    }
                    written += 1;
                }
                structure.pending.through(last);
            }
        }
    }
    for span in structure.pending.finish() {
        span_event(&structure, header, base.unwrap_or(0), span, &mut written, out)?;
    }
    out.write_all(b"]}\n").map_err(io)?;
    out.flush().map_err(io)?;
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::super::TracedFn;
    use super::super::format::{EndInfo, Writer};
    use super::*;

    fn sample(dir: &Path) -> (std::path::PathBuf, TraceMap) {
        let path = dir.join("t.ebetrace");
        let mut w = Writer::new(Vec::new());
        w.segment(&SegmentHeader { pid: 9, tick_num: 1, tick_den: 1, start_tick: 0 }).unwrap();
        w.thread(5, "worker").unwrap();
        w.events(
            5,
            &[
                (100, Event::Enter(1)),
                (150, Event::Enter(2)),
                (170, Event::Exit),
                (200, Event::Exit),
            ],
        )
        .unwrap();
        w.end(&EndInfo::default()).unwrap();
        std::fs::write(&path, w.into_inner()).unwrap();
        let map = TraceMap {
            functions: vec![
                TracedFn {
                    id: 1,
                    symbol: "main".into(),
                    name: "main".into(),
                    package: "".into(),
                    file: "src/main.ebe".into(),
                    line: 1,
                },
                TracedFn {
                    id: 2,
                    symbol: "work::leaf".into(),
                    name: "leaf".into(),
                    package: "work".into(),
                    file: "src/work/work.ebe".into(),
                    line: 3,
                },
            ],
            excluded: Vec::new(),
        };
        (path, map)
    }

    /// Read a protobuf message into (field, wire, value or bytes) entries.
    fn fields(mut b: &[u8]) -> Vec<(u32, Result<u64, Vec<u8>>)> {
        fn varint(b: &mut &[u8]) -> u64 {
            let mut v = 0u64;
            let mut shift = 0;
            loop {
                let byte = b[0];
                *b = &b[1..];
                v |= ((byte & 0x7f) as u64) << shift;
                if byte < 0x80 {
                    return v;
                }
                shift += 7;
            }
        }
        let mut out = Vec::new();
        while !b.is_empty() {
            let key = varint(&mut b);
            let field = (key >> 3) as u32;
            match key & 7 {
                0 => out.push((field, Ok(varint(&mut b)))),
                2 => {
                    let len = varint(&mut b) as usize;
                    out.push((field, Err(b[..len].to_vec())));
                    b = &b[len..];
                }
                wire => panic!("unexpected wire type {wire}"),
            }
        }
        out
    }

    #[test]
    fn perfetto_packets_decode() {
        let dir = std::env::temp_dir().join(format!("ebe-perfetto-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, map) = sample(&dir);
        let mut out = Vec::new();
        assert_eq!(write_perfetto(&path, &map, &mut out).unwrap(), 4);
        let packets: Vec<Vec<u8>> = fields(&out)
            .into_iter()
            .map(|(f, v)| {
                assert_eq!(f, TRACE_PACKET);
                v.unwrap_err()
            })
            .collect();
        let mut begins = 0;
        let mut ends = 0;
        let mut names = Vec::new();
        let mut thread_named = false;
        for p in &packets {
            for (field, value) in fields(p) {
                match (field, value) {
                    (PACKET_TRACK_EVENT, Err(ev)) => {
                        for (f, v) in fields(&ev) {
                            if f == EVENT_TYPE {
                                match v.unwrap() {
                                    TYPE_SLICE_BEGIN => begins += 1,
                                    TYPE_SLICE_END => ends += 1,
                                    other => panic!("type {other}"),
                                }
                            }
                        }
                    }
                    (PACKET_INTERNED_DATA, Err(data)) => {
                        for (_, entry) in fields(&data) {
                            for (f, v) in fields(&entry.unwrap_err()) {
                                if f == INTERNED_NAME {
                                    names.push(String::from_utf8(v.unwrap_err()).unwrap());
                                }
                            }
                        }
                    }
                    (PACKET_TRACK_DESCRIPTOR, Err(desc)) => {
                        thread_named |= fields(&desc).iter().any(|(f, v)| {
                            *f == TRACK_NAME
                                && v.as_ref().err().map(|b| b.as_slice()) == Some(&b"worker"[..])
                        });
                    }
                    _ => {}
                }
            }
        }
        assert_eq!((begins, ends), (2, 2));
        assert_eq!(names, ["main", "leaf"]);
        assert!(thread_named);

        let mut json = Vec::new();
        write_chrome_json(&path, &map, &mut json).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&json).unwrap();
        let events = value["traceEvents"].as_array().unwrap();
        assert_eq!(events.len(), 5);
        assert_eq!(events[2]["name"], "leaf");
        assert_eq!(events[2]["ts"], 0.05);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
