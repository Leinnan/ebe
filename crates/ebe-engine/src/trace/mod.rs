//! Runtime call traces: the map of traced functions a build writes, the `.ebetrace` reader
//! ([format]), the aggregation `ebe inspect` shows (flame graph, function table, package
//! sequence, dynamic edges, timeline), the Perfetto export ([perfetto]), and the coverage
//! overlay loader.
//!
//! [Trace::open] reads a recording once, in a single pass that keeps only integers: a call
//! tree, totals per function, and an index of the file's blocks for the timeline. Strings are
//! made only for what is shown, so recordings of hundreds of millions of events load in
//! seconds.

use std::collections::{BTreeMap, BinaryHeap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use ebe_inspect_model::{
    CoverageOverlay, DynamicCallEdge, FlameNode, FunctionStat, RecordingInfo, SequenceStep,
    TimelineCall, TraceFrame, TracePage, TraceRegion, TraceReport, TraceThreadInfo, TraceTimeline,
    WorkspaceGraph,
};
use serde::{Deserialize, Serialize};

pub mod format;
pub mod perfetto;
mod structure;
pub use structure::PageQuery as TracePageQuery;

use format::{Event, Events, Item, Reader, SegmentHeader};

/// The metadata map written beside an executable compiled with `Instrument::Trace`.
pub const MAP_FILE: &str = "trace-map.json";

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceMap {
    pub functions: Vec<TracedFn>,
    /// Functions of the project left out of the trace by `--trace-exclude`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TracedFn {
    /// Deterministic 63-bit ID passed to `core::trace_enter` / `core::trace_exit`.
    pub id: u64,
    /// Linker symbol.
    pub symbol: String,
    /// Human-readable function name.
    pub name: String,
    /// Logical package path (`""` for root, `"store"`, etc.).
    pub package: String,
    /// Logical source file (`src/main.ebe`).
    pub file: String,
    /// Start line of the function.
    pub line: u32,
}

/// Whether `--trace-exclude` `patterns` leave out function `name` of `package` (`""` for the
/// root): a pattern is a glob over `package::name`, or over `name` alone, where `*` matches
/// any run of characters.
pub fn excluded(patterns: &[String], package: &str, name: &str) -> bool {
    let qualified =
        if package.is_empty() { name.to_string() } else { format!("{package}::{name}") };
    patterns
        .iter()
        .any(|p| glob(p.as_bytes(), qualified.as_bytes()) || glob(p.as_bytes(), name.as_bytes()))
}

fn glob(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == b'*' {
            star = Some((p, t));
            p += 1;
        } else if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if let Some((sp, st)) = star {
            p = sp + 1;
            t = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == b'*')
}

/// Find the map of a trace: `map_path` when given, else `<trace>.map.json` or
/// `trace-map.json` beside it. `None` when there is none.
pub fn find_map(trace_path: &Path, map_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = map_path {
        return Some(p.to_path_buf());
    }
    let sibling = trace_path.with_extension("map.json");
    if sibling.exists() {
        return Some(sibling);
    }
    let beside = trace_path.parent().unwrap_or_else(|| Path::new(".")).join(MAP_FILE);
    beside.exists().then_some(beside)
}

pub fn read_map(trace_path: &Path, map_path: Option<&Path>) -> Result<TraceMap, String> {
    let Some(path) = find_map(trace_path, map_path) else { return Ok(TraceMap::default()) };
    let bytes = std::fs::read(&path)
        .map_err(|e| format!("cannot read trace map `{}`: {e}", path.display()))?;
    let map: TraceMap = serde_json::from_slice(&bytes)
        .map_err(|e| format!("invalid trace map `{}`: {e}", path.display()))?;
    let mut ids: Vec<u64> = map.functions.iter().map(|f| f.id).collect();
    ids.sort_unstable();
    if ids.windows(2).any(|w| w[0] == w[1]) {
        return Err("trace map contains duplicate function IDs".into());
    }
    Ok(map)
}

/// A hasher for keys that are already well mixed integers.
#[derive(Default)]
struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ b as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(n as u64);
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

type IdMap<K, V> = HashMap<K, V, BuildHasherDefault<IdHasher>>;

const NO_NODE: u32 = u32::MAX;
/// The node of calls nested deeper than [MAX_DEPTH]: counted in no node of the tree.
const DEEP: u32 = u32::MAX - 1;
const MAX_DEPTH: usize = 512;
/// Calls at least this long are kept for the zoomed-out timeline, one list per threshold.
const LOD_NS: [u64; 3] = [1_000_000, 100_000, 10_000];
/// A timeline window with at most this many events is read from the file.
const WINDOW_EVENTS: u64 = 300_000;
/// The most calls a timeline answer holds.
const WINDOW_CALLS: usize = 20_000;
/// Package sequence steps kept, and cross-package calls looked at to find them.
const SEQUENCE_STEPS: usize = 400;
const SEQUENCE_CANDIDATES: usize = 100_000;

struct FnInfo {
    symbol: String,
    name: String,
    package: String,
    file: String,
    line: u32,
}

#[derive(Clone, Copy)]
struct Node {
    parent: u32,
    func: u32,
    calls: u64,
    incl: u64,
    child: u64,
}

#[derive(Clone, Copy, Default)]
struct FnStat {
    calls: u64,
    incl: u64,
    self_ns: u64,
    max: u64,
}

#[derive(Clone, Copy)]
struct Frame {
    node: u32,
    func: u32,
    start: u64,
    child: u64,
}

/// A finished call kept for the zoomed-out timeline, in absolute nanoseconds.
#[derive(Clone, Copy)]
struct Span {
    start: u64,
    end: u64,
    func: u32,
}

/// An events block of a thread, for reading a window of the timeline.
struct BlockRef {
    offset: u64,
    len: u32,
    first_tick: u64,
    count: u32,
    first_ns: u64,
    last_ns: u64,
    /// The calls open when the block starts: function and start.
    stack: Box<[(u32, u64)]>,
}

struct ThreadData {
    pid: u64,
    tid: u64,
    name: String,
    segment: usize,
    events: u64,
    start_ns: u64,
    end_ns: u64,
    blocks: Vec<BlockRef>,
    /// For each threshold of [LOD_NS], the calls at least that long, by depth.
    lod: [Vec<Vec<Span>>; 3],
    // while reading
    stack: Vec<Frame>,
    active: Vec<u32>,
    /// The open calls of each call edge (caller, callee) that has had a call inside another
    /// of its calls.
    nested: HashMap<(u32, u32), u32>,
}

/// A loaded recording.
pub struct Trace {
    path: PathBuf,
    fns: Vec<FnInfo>,
    fn_index: IdMap<u64, u32>,
    segments: Vec<SegmentHeader>,
    threads: Vec<ThreadData>,
    nodes: Vec<Node>,
    children: Vec<Vec<u32>>,
    roots: Vec<u32>,
    stats: Vec<FnStat>,
    edges: IdMap<(u32, u32), (u64, u64)>,
    sequence: Vec<SequenceStep>,
    base_ns: u64,
    end_ns: u64,
    events: u64,
    warnings: Vec<String>,
    recording: RecordingInfo,
    structure: structure::Structure,
}

/// The state of [Trace::open] while it reads.
struct Loader {
    fns: Vec<FnInfo>,
    fn_index: IdMap<u64, u32>,
    map: HashMap<u64, TracedFn>,
    segments: Vec<SegmentHeader>,
    threads: Vec<ThreadData>,
    thread_index: IdMap<(u64, u64), usize>,
    nodes: Vec<Node>,
    tree: IdMap<(u32, u32), u32>,
    stats: Vec<FnStat>,
    edges: IdMap<(u32, u32), (u64, u64)>,
    candidates: Vec<(u64, u32, u32, u64)>,
    omitted: u64,
    events: u64,
    unknown: u64,
    closed_open: u64,
    gaps: u64,
}

impl Loader {
    fn intern(&mut self, id: u64) -> u32 {
        if let Some(&index) = self.fn_index.get(&id) {
            return index;
        }
        let index = self.fns.len() as u32;
        let info = match self.map.remove(&id) {
            Some(f) => FnInfo {
                symbol: f.symbol,
                name: f.name,
                package: f.package,
                file: f.file,
                line: f.line,
            },
            None => {
                self.unknown += 1;
                let symbol = format!("fn#{id:x}");
                FnInfo {
                    name: symbol.clone(),
                    symbol,
                    package: String::new(),
                    file: String::new(),
                    line: 0,
                }
            }
        };
        self.fns.push(info);
        self.stats.push(FnStat::default());
        self.fn_index.insert(id, index);
        index
    }

    fn thread(&mut self, segment: usize, tid: u64) -> usize {
        let pid = self.segments[segment].pid;
        if let Some(&t) = self.thread_index.get(&(pid, tid)) {
            return t;
        }
        let t = self.threads.len();
        self.threads.push(ThreadData {
            pid,
            tid,
            name: String::new(),
            segment,
            events: 0,
            start_ns: u64::MAX,
            end_ns: 0,
            blocks: Vec::new(),
            lod: [Vec::new(), Vec::new(), Vec::new()],
            stack: Vec::new(),
            active: Vec::new(),
            nested: HashMap::new(),
        });
        self.thread_index.insert((pid, tid), t);
        t
    }

    fn enter(&mut self, t: usize, func: u32, ns: u64) {
        let thread = &mut self.threads[t];
        let parent = thread.stack.last().map_or(NO_NODE, |f| f.node);
        let node = if parent == DEEP || thread.stack.len() >= MAX_DEPTH {
            DEEP
        } else {
            let next = self.nodes.len() as u32;
            let node = *self.tree.entry((parent, func)).or_insert(next);
            if node == next {
                self.nodes.push(Node { parent, func, calls: 0, incl: 0, child: 0 });
            }
            node
        };
        let f = func as usize;
        if thread.active.len() <= f {
            thread.active.resize(f + 1, 0);
        }
        // a call of a function that is already running may be inside the same call edge:
        // count the calls of the edge that are open, so that its time is added once
        if thread.active[f] > 0
            && let Some(caller) = thread.stack.last().map(|frame| frame.func)
        {
            let open = thread.nested.entry((caller, func)).or_insert_with(|| {
                thread
                    .stack
                    .windows(2)
                    .filter(|pair| pair[0].func == caller && pair[1].func == func)
                    .count() as u32
            });
            *open += 1;
        }
        thread.stack.push(Frame { node, func, start: ns, child: 0 });
        thread.active[f] += 1;
    }

    fn exit(&mut self, t: usize, ns: u64) {
        let thread = &mut self.threads[t];
        let Some(frame) = thread.stack.pop() else { return };
        let dur = ns.saturating_sub(frame.start);
        if frame.node < DEEP {
            let node = &mut self.nodes[frame.node as usize];
            node.calls += 1;
            node.incl += dur;
            node.child += frame.child;
        }
        let depth = thread.stack.len();
        let parent_func = thread.stack.last_mut().map(|p| {
            p.child += dur;
            p.func
        });
        let f = frame.func as usize;
        thread.active[f] -= 1;
        let stat = &mut self.stats[f];
        stat.calls += 1;
        stat.self_ns += dur.saturating_sub(frame.child);
        stat.max = stat.max.max(dur);
        if thread.active[f] == 0 {
            stat.incl += dur;
        }
        for (level, &min) in LOD_NS.iter().enumerate() {
            if dur < min {
                break;
            }
            let by_depth = &mut thread.lod[level];
            if by_depth.len() <= depth {
                by_depth.resize_with(depth + 1, Vec::new);
            }
            by_depth[depth].push(Span { start: frame.start, end: ns, func: frame.func });
        }
        match parent_func {
            Some(parent) => {
                // the time of a call inside another call of the same edge (recursion) is
                // already in that one's
                let mut outermost = true;
                if !thread.nested.is_empty()
                    && let Some(open) = thread.nested.get_mut(&(parent, frame.func))
                {
                    *open -= 1;
                    outermost = *open == 0;
                    if outermost {
                        thread.nested.remove(&(parent, frame.func));
                    }
                }
                let edge = self.edges.entry((parent, frame.func)).or_insert((0, 0));
                edge.0 += 1;
                if outermost {
                    edge.1 += dur;
                }
                if self.fns[parent as usize].package != self.fns[f].package {
                    self.candidate(frame.start, parent, frame.func, dur);
                }
            }
            None => self.candidate(frame.start, NO_NODE, frame.func, dur),
        }
    }

    fn candidate(&mut self, start: u64, from: u32, to: u32, dur: u64) {
        if self.candidates.len() < SEQUENCE_CANDIDATES {
            self.candidates.push((start, from, to, dur));
        } else {
            self.omitted += 1;
        }
    }

    /// End the calls of thread `t` that are still open at `ns`.
    fn close_all(&mut self, t: usize, ns: u64) {
        while !self.threads[t].stack.is_empty() {
            self.closed_open += 1;
            self.exit(t, ns);
        }
    }
}

/// A small cache from function ID to index, mirroring the slots of an events block.
struct SlotCache {
    ids: [u64; format::SLOTS],
    index: [u32; format::SLOTS],
}

impl SlotCache {
    fn new() -> Self {
        Self { ids: [0; format::SLOTS], index: [0; format::SLOTS] }
    }

    fn get(&mut self, loader: &mut Loader, id: u64) -> u32 {
        let slot = (id % format::SLOTS as u64) as usize;
        if self.ids[slot] != id {
            self.ids[slot] = id;
            self.index[slot] = loader.intern(id);
        }
        self.index[slot]
    }
}

impl Trace {
    /// Read the recording at `trace_path` with its map (see [find_map]). `progress` is told the
    /// bytes read and the size of the file as it goes.
    pub fn open(
        trace_path: &Path,
        map_path: Option<&Path>,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<Trace, String> {
        let map = read_map(trace_path, map_path)?;
        let file = std::fs::File::open(trace_path)
            .map_err(|e| format!("cannot read trace `{}`: {e}", trace_path.display()))?;
        let bytes = file.metadata().map(|m| m.len()).unwrap_or(0);
        let mut reader = Reader::new(BufReader::with_capacity(1 << 20, file));
        let mut loader = Loader {
            fns: Vec::new(),
            fn_index: IdMap::default(),
            map: map.functions.into_iter().map(|f| (f.id, f)).collect(),
            segments: Vec::new(),
            threads: Vec::new(),
            thread_index: IdMap::default(),
            nodes: Vec::new(),
            tree: IdMap::default(),
            stats: Vec::new(),
            edges: IdMap::default(),
            candidates: Vec::new(),
            omitted: 0,
            events: 0,
            unknown: 0,
            closed_open: 0,
            gaps: 0,
        };
        let mut recording = RecordingInfo { bytes, ..RecordingInfo::default() };
        let mut ended = 0usize;
        let mut structure = structure::Structure::default();
        let mut structure_lost = false;
        let mut cache = SlotCache::new();
        let mut last_report = 0u64;
        while let Some(item) = reader.next_item()? {
            match item {
                Item::Segment(header) => {
                    structure.segment(header);
                    loader.segments.push(header);
                }
                Item::Thread { tid, name } => {
                    let segment = loader.segments.len() - 1;
                    let t = loader.thread(segment, tid);
                    loader.threads[t].name = String::from_utf8_lossy(name).into_owned();
                }
                Item::Gap { tid, dropped } => {
                    let segment = loader.segments.len() - 1;
                    let t = loader.thread(segment, tid);
                    let at = loader.threads[t].end_ns;
                    loader.close_all(t, at);
                    loader.gaps += 1;
                    recording.dropped += dropped;
                }
                Item::End(end) => {
                    ended += 1;
                    recording.capped |= end.capped;
                    recording.unmatched += end.unmatched;
                    // gaps already counted what was dropped
                    recording.dropped = recording.dropped.max(end.dropped);
                    structure.through(end.end_tick);
                    structure_lost |= end.structure_lost;
                }
                Item::Marker(marker) => structure.marker(marker),
                Item::Events { tid, first_tick, count, payload, offset } => {
                    let segment = loader.segments.len() - 1;
                    let header = loader.segments[segment];
                    let t = loader.thread(segment, tid);
                    let first_ns = header.ticks_to_ns(first_tick);
                    let stack: Box<[(u32, u64)]> =
                        loader.threads[t].stack.iter().map(|f| (f.func, f.start)).collect();
                    let len = payload.len() as u32;
                    let mut events = Events::new(payload, first_tick);
                    let mut last_ns = first_ns;
                    let mut last_tick = first_tick;
                    while let Some((tick, event)) = events.next_event()? {
                        let ns = header.ticks_to_ns(tick);
                        last_ns = ns;
                        last_tick = tick;
                        match event {
                            Event::Enter(id) => {
                                let func = cache.get(&mut loader, id);
                                loader.enter(t, func, ns);
                            }
                            Event::Exit => loader.exit(t, ns),
                        }
                    }
                    structure.through(last_tick);
                    loader.events += count as u64;
                    let thread = &mut loader.threads[t];
                    thread.events += count as u64;
                    thread.start_ns = thread.start_ns.min(first_ns);
                    thread.end_ns = thread.end_ns.max(last_ns);
                    thread.blocks.push(BlockRef {
                        offset,
                        len,
                        first_tick,
                        count,
                        first_ns,
                        last_ns,
                        stack,
                    });
                }
            }
            let at = reader.offset();
            if at - last_report >= 16 << 20 {
                last_report = at;
                progress(at, bytes);
            }
        }
        progress(bytes, bytes);
        structure.finish();
        let structure_bounds = structure.bounds();
        recording.unfinished = reader.truncated() || ended < loader.segments.len();
        for t in 0..loader.threads.len() {
            let at = loader.threads[t].end_ns;
            loader.close_all(t, at);
        }

        let mut warnings = Vec::new();
        if loader.segments.is_empty() {
            warnings.push("The trace is empty".to_string());
        }
        if recording.unfinished {
            warnings.push("The recording did not finish: the program was stopped or crashed before it wrote the end of the trace. Everything before that point is shown".into());
        }
        if recording.capped {
            warnings.push("The recording stopped at its size limit (`--trace-limit`); later calls are not in the trace".into());
        }
        if recording.dropped > 0 {
            warnings.push(format!("{} events were dropped because the program recorded faster than the trace could be written", recording.dropped));
        }
        if recording.unmatched > 0 {
            warnings.push(format!(
                "{} returns had no matching call and were left out",
                recording.unmatched
            ));
        }
        if structure_lost {
            warnings.push("Some frame or region markers could not be recorded".into());
        }
        if structure.heap_missing() {
            warnings.push("Heap measurements are unavailable for some completed frames".into());
        }
        if loader.unknown > 0 {
            warnings.push(format!(
                "{} functions in the trace lack metadata. Supply the map from the recorded build",
                loader.unknown
            ));
        }
        if loader.closed_open > 0 {
            warnings.push(format!(
                "{} calls had not returned when the recording ended; they are shown ending with it",
                loader.closed_open
            ));
        }
        if loader.events == 0 && !loader.segments.is_empty() && structure_bounds.is_none() {
            warnings.push("No complete calls were captured".into());
        }

        // package sequence: in the order the calls started
        loader.candidates.sort_by_key(|c| c.0);
        let mut sequence: Vec<SequenceStep> = Vec::new();
        let mut omitted = loader.omitted;
        let pkg = |fns: &[FnInfo], f: u32| {
            if f == NO_NODE { "<entry>".to_string() } else { fns[f as usize].package.clone() }
        };
        for &(_, from, to, dur) in &loader.candidates {
            let from_package = pkg(&loader.fns, from);
            let to_package = pkg(&loader.fns, to);
            let callee = &loader.fns[to as usize];
            if let Some(last) = sequence.last_mut()
                && last.from_package == from_package
                && last.to_package == to_package
                && last.symbol_id == callee.symbol
            {
                last.count += 1;
                last.total_ns += dur;
            } else if sequence.len() < SEQUENCE_STEPS {
                sequence.push(SequenceStep {
                    from_package,
                    to_package,
                    symbol_id: callee.symbol.clone(),
                    name: callee.name.clone(),
                    count: 1,
                    total_ns: dur,
                });
            } else {
                omitted += 1;
            }
        }
        if omitted > 0 {
            warnings.push(format!("Package call sequence is limited to {SEQUENCE_STEPS} steps ({omitted} later calls omitted)"));
        }

        let mut children = vec![Vec::new(); loader.nodes.len()];
        let mut roots = Vec::new();
        for (i, node) in loader.nodes.iter().enumerate() {
            if node.parent == NO_NODE {
                roots.push(i as u32);
            } else {
                children[node.parent as usize].push(i as u32);
            }
        }
        let nodes = loader.nodes;
        let by_incl = |list: &mut Vec<u32>| {
            list.sort_by(|&a, &b| nodes[b as usize].incl.cmp(&nodes[a as usize].incl))
        };
        by_incl(&mut roots);
        for list in &mut children {
            by_incl(list);
        }
        let mut threads = loader.threads;
        for thread in &mut threads {
            thread.stack = Vec::new();
            thread.active = Vec::new();
            if thread.start_ns == u64::MAX {
                thread.start_ns = thread.end_ns;
            }
        }
        let base_ns = threads
            .iter()
            .filter(|t| t.events > 0)
            .map(|t| t.start_ns)
            .chain(structure_bounds.map(|b| b.0))
            .min()
            .unwrap_or(0);
        let end_ns = threads
            .iter()
            .map(|t| t.end_ns)
            .chain(structure_bounds.map(|b| b.1))
            .max()
            .unwrap_or(base_ns)
            .max(base_ns);
        structure.normalize(base_ns);
        Ok(Trace {
            path: trace_path.to_path_buf(),
            fns: loader.fns,
            fn_index: loader.fn_index,
            segments: loader.segments,
            threads,
            nodes,
            children,
            roots,
            stats: loader.stats,
            edges: loader.edges,
            sequence,
            base_ns,
            end_ns,
            events: loader.events,
            warnings,
            recording,
            structure,
        })
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    pub fn total_events(&self) -> u64 {
        self.events
    }

    pub fn frames(&self) -> impl Iterator<Item = &TraceFrame> {
        self.structure.frames()
    }

    pub fn regions(&self) -> impl Iterator<Item = &TraceRegion> {
        self.structure.regions()
    }

    pub fn frame_page(
        &self,
        segment: u32,
        stream: u64,
        region: Option<u64>,
        query: TracePageQuery,
    ) -> Result<TracePage<&TraceFrame>, String> {
        self.structure.frame_page(segment, stream, region, query)
    }

    pub fn region_page(
        &self,
        segment: u32,
        query: TracePageQuery,
    ) -> Result<TracePage<&TraceRegion>, String> {
        self.structure.region_page(segment, query)
    }

    /// The flame graph below `node` (all roots for `None`), with at most `budget` nodes:
    /// the biggest calls first, and calls under `min_fraction` of the total merged into one
    /// node per parent.
    pub fn flame(&self, node: Option<u32>, budget: usize, min_fraction: f64) -> Vec<FlameNode> {
        let top: Vec<u32> = match node {
            Some(n) if (n as usize) < self.nodes.len() => vec![n],
            Some(_) => return Vec::new(),
            None => self.roots.clone(),
        };
        let total: u64 = top.iter().map(|&n| self.nodes[n as usize].incl).sum();
        let min = ((total as f64) * min_fraction) as u64;
        // which nodes to show: the biggest first, until the budget is spent
        let mut included: IdMap<u32, ()> = IdMap::default();
        let mut heap: BinaryHeap<(u64, u32)> =
            top.iter().map(|&n| (self.nodes[n as usize].incl, n)).collect();
        while let Some((incl, n)) = heap.pop() {
            if included.len() >= budget.max(1) {
                break;
            }
            if incl < min && !top.contains(&n) {
                continue;
            }
            included.insert(n, ());
            for &c in &self.children[n as usize] {
                heap.push((self.nodes[c as usize].incl, c));
            }
        }
        top.iter().map(|&n| self.flame_node(n, &included)).collect()
    }

    fn flame_node(&self, n: u32, included: &IdMap<u32, ()>) -> FlameNode {
        let node = &self.nodes[n as usize];
        let info = &self.fns[node.func as usize];
        let mut children = Vec::new();
        let (mut rest_calls, mut rest_incl, mut rest_excl, mut rest_count) =
            (0u64, 0u64, 0u64, 0usize);
        for &c in &self.children[n as usize] {
            if included.contains_key(&c) {
                children.push(self.flame_node(c, included));
            } else {
                let child = &self.nodes[c as usize];
                rest_calls += child.calls;
                rest_incl += child.incl;
                rest_excl += child.incl - child.child.min(child.incl);
                rest_count += 1;
            }
        }
        if rest_count > 0 && rest_incl > 0 {
            children.push(FlameNode {
                symbol_id: String::new(),
                name: format!("({rest_count} smaller)"),
                package: String::new(),
                file: String::new(),
                line: 0,
                calls: rest_calls,
                inclusive_ns: rest_incl,
                exclusive_ns: rest_excl,
                children: Vec::new(),
                node: NO_NODE,
            });
        }
        FlameNode {
            symbol_id: info.symbol.clone(),
            name: info.name.clone(),
            package: info.package.clone(),
            file: info.file.clone(),
            line: info.line,
            calls: node.calls,
            inclusive_ns: node.incl,
            exclusive_ns: node.incl.saturating_sub(node.child),
            children,
            node: n,
        }
    }

    /// Every traced function that ran, by self time.
    pub fn functions(&self) -> Vec<FunctionStat> {
        let mut out: Vec<FunctionStat> = self
            .fns
            .iter()
            .zip(&self.stats)
            .enumerate()
            .filter(|(_, (_, s))| s.calls > 0)
            .map(|(i, (f, s))| FunctionStat {
                index: i as u32,
                symbol_id: f.symbol.clone(),
                name: f.name.clone(),
                package: f.package.clone(),
                file: f.file.clone(),
                line: f.line,
                calls: s.calls,
                inclusive_ns: s.incl,
                self_ns: s.self_ns,
                max_ns: s.max,
            })
            .collect();
        out.sort_by(|a, b| b.self_ns.cmp(&a.self_ns).then_with(|| a.name.cmp(&b.name)));
        out
    }

    pub fn thread_info(&self) -> Vec<TraceThreadInfo> {
        let mut unnamed = 0;
        self.threads
            .iter()
            .enumerate()
            .map(|(i, t)| TraceThreadInfo {
                index: i as u32,
                process_id: t.pid,
                thread_id: t.tid,
                name: if t.name.is_empty() {
                    unnamed += 1;
                    format!("thread {unnamed}")
                } else {
                    t.name.clone()
                },
                events: t.events,
                start_ns: t.start_ns.saturating_sub(self.base_ns),
                end_ns: t.end_ns.saturating_sub(self.base_ns),
            })
            .collect()
    }

    /// The report `ebe inspect` shows: a flame graph of at most `flame_budget` nodes.
    pub fn report(&self, flame_budget: usize) -> TraceReport {
        let mut processes: Vec<u64> = self.segments.iter().map(|s| s.pid).collect();
        processes.sort_unstable();
        processes.dedup();
        let mut threads: Vec<u64> = self.threads.iter().map(|t| t.tid).collect();
        threads.sort_unstable();
        threads.dedup();
        let mut edges: Vec<DynamicCallEdge> = self
            .edges
            .iter()
            .map(|(&(from, to), &(calls, total_ns))| DynamicCallEdge {
                from: self.fns[from as usize].symbol.clone(),
                to: self.fns[to as usize].symbol.clone(),
                calls,
                total_ns,
            })
            .collect();
        edges.sort_by(|a, b| {
            b.calls.cmp(&a.calls).then_with(|| a.from.cmp(&b.from)).then_with(|| a.to.cmp(&b.to))
        });
        edges.truncate(1000);
        TraceReport {
            total_ns: self.end_ns - self.base_ns,
            total_events: self.events,
            warnings: self.warnings.clone(),
            processes,
            threads,
            flame: self.flame(None, flame_budget, 0.0005),
            sequence: self.sequence.clone(),
            dynamic_edges: edges,
            functions: self.functions(),
            thread_info: self.thread_info(),
            recording: self.recording.clone(),
            frame_segments: self.structure.summaries(),
        }
    }

    /// The calls of thread `thread` between `start_ns` and `end_ns` (from the start of the
    /// trace) that are at least one of `pixels` wide.
    pub fn timeline(
        &self,
        thread: u32,
        start_ns: u64,
        end_ns: u64,
        pixels: u32,
    ) -> Result<TraceTimeline, String> {
        let t = self.threads.get(thread as usize).ok_or_else(|| format!("no thread {thread}"))?;
        let end_ns = end_ns.max(start_ns + 1);
        let (from, to) = (self.base_ns + start_ns, self.base_ns + end_ns);
        let per_px = ((end_ns - start_ns) / pixels.max(1) as u64).max(1);
        let first = t.blocks.partition_point(|b| b.last_ns < from);
        let last = t.blocks.partition_point(|b| b.first_ns <= to);
        let blocks = if first < last { &t.blocks[first..last] } else { &[][..] };
        let in_window: u64 = blocks.iter().map(|b| b.count as u64).sum();
        let mut out = TraceTimeline {
            thread,
            start_ns,
            end_ns,
            calls: Vec::new(),
            min_ns: per_px,
            truncated: false,
        };
        let push =
            |out: &mut TraceTimeline, start: u64, end: u64, depth: usize, func: u32, open: bool| {
                if end < from || start > to || end - start < per_px {
                    return;
                }
                out.calls.push(TimelineCall {
                    start_ns: start.saturating_sub(self.base_ns),
                    dur_ns: end - start,
                    depth: depth.min(u16::MAX as usize) as u16,
                    func,
                    open,
                });
            };
        if in_window <= WINDOW_EVENTS {
            let header = self.segments[t.segment];
            let mut file = std::fs::File::open(&self.path)
                .map_err(|e| format!("cannot read trace `{}`: {e}", self.path.display()))?;
            let mut stack: Vec<(u32, u64)> = Vec::new();
            let mut payload = Vec::new();
            for (i, block) in blocks.iter().enumerate() {
                // a gap, or the first block: start from the calls open at the block
                let continues = i > 0
                    && stack.len() == block.stack.len()
                    && stack.last().map(|s| s.1) == block.stack.last().map(|s| s.1);
                if !continues {
                    let at = blocks.get(i.wrapping_sub(1)).map_or(block.first_ns, |b| b.last_ns);
                    while let Some((func, start)) = stack.pop() {
                        push(&mut out, start, at, stack.len(), func, true);
                    }
                    stack.extend_from_slice(&block.stack);
                }
                payload.resize(block.len as usize, 0);
                file.seek(SeekFrom::Start(block.offset))
                    .and_then(|_| file.read_exact(&mut payload))
                    .map_err(|e| format!("cannot read the trace: {e}"))?;
                let mut events = Events::new(&payload, block.first_tick);
                while let Some((tick, event)) = events.next_event()? {
                    let ns = header.ticks_to_ns(tick);
                    match event {
                        Event::Enter(id) => {
                            stack.push((self.fn_index.get(&id).copied().unwrap_or(0), ns));
                        }
                        Event::Exit => {
                            if let Some((func, start)) = stack.pop() {
                                push(&mut out, start, ns, stack.len(), func, false);
                            }
                        }
                    }
                }
            }
            let at = blocks.last().map_or(to, |b| b.last_ns);
            while let Some((func, start)) = stack.pop() {
                push(&mut out, start, at.min(to.max(start)), stack.len(), func, true);
            }
        } else {
            // zoomed out: the calls kept at the coarsest threshold that still shows a pixel
            let level = LOD_NS.iter().position(|&min| min <= per_px).unwrap_or(LOD_NS.len() - 1);
            out.min_ns = per_px.max(LOD_NS[level]);
            for (depth, spans) in t.lod[level].iter().enumerate() {
                let begin = spans.partition_point(|s| s.end < from);
                for s in &spans[begin..] {
                    if s.start > to {
                        break;
                    }
                    push(&mut out, s.start, s.end, depth, s.func, false);
                }
            }
        }
        if out.calls.len() > WINDOW_CALLS {
            out.calls.sort_by_key(|c| std::cmp::Reverse(c.dur_ns));
            out.calls.truncate(WINDOW_CALLS);
            out.truncated = true;
        }
        out.calls.sort_by(|a, b| a.depth.cmp(&b.depth).then(a.start_ns.cmp(&b.start_ns)));
        Ok(out)
    }

    /// Function names by index, for whoever reads [TimelineCall::func].
    pub fn function_name(&self, index: u32) -> Option<&str> {
        self.fns.get(index as usize).map(|f| f.name.as_str())
    }
}

/// Load coverage counts from a directory containing `coverage-map.json` + `.cov` files (or an
/// LCOV `lcov.info` file) and project them onto `WorkspaceGraph` symbols & lines. `root` is
/// the project's directory, where the files the map names are read to tell the lines with
/// code from those without, as the LCOV file was written.
pub fn load_coverage_overlay(
    path: &Path,
    graph: &WorkspaceGraph,
    root: &Path,
) -> Result<CoverageOverlay, String> {
    let mut file_lines: BTreeMap<String, BTreeMap<u32, u64>> = BTreeMap::new();

    if path.is_file() {
        // Parse LCOV (`SF:`, `DA:line,hits`)
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read coverage `{}`: {e}", path.display()))?;
        let mut cur_file: Option<String> = None;
        for line in text.lines() {
            if let Some(sf) = line.strip_prefix("SF:") {
                // Match against logical file suffixes in `graph.files`.
                let normalized = sf.replace('\\', "/");
                cur_file = graph
                    .files
                    .iter()
                    .filter(|f| {
                        normalized == f.path
                            || normalized
                                .strip_suffix(&f.path)
                                .is_some_and(|prefix| prefix.ends_with('/'))
                    })
                    .max_by_key(|file| file.path.len())
                    .map(|file| file.path.clone());
            } else if let Some(da) = line.strip_prefix("DA:")
                && let Some(file) = &cur_file
                && let Some((l_s, h_s)) = da.split_once(',')
                && let (Ok(l), Some(Ok(h))) =
                    (l_s.parse::<u32>(), h_s.split(',').next().map(str::parse::<u64>))
            {
                *file_lines.entry(file.clone()).or_default().entry(l).or_default() += h;
            } else if line == "end_of_record" {
                cur_file = None;
            }
        }
    } else if path.is_dir() {
        let map_file = path.join(crate::coverage::MAP_FILE);
        let map_bytes = std::fs::read(&map_file)
            .map_err(|e| format!("cannot read `{}`: {e}", map_file.display()))?;
        let map: crate::coverage::CoverageMap = serde_json::from_slice(&map_bytes)
            .map_err(|e| format!("invalid coverage map `{}`: {e}", map_file.display()))?;
        let mut counted = Vec::new();
        for entry in std::fs::read_dir(path).map_err(|e| e.to_string())? {
            let p = entry.map_err(|e| e.to_string())?.path();
            if p.extension().is_some_and(|e| e == "cov") {
                counted.push(
                    std::fs::read_to_string(&p)
                        .map_err(|error| format!("cannot read {}: {error}", p.display()))?,
                );
            }
        }
        let mut collected = crate::coverage::collect(&map, &counted);
        crate::coverage::keep_code_lines(&map, &mut collected, |file| {
            std::fs::read_to_string(
                file.split('/').fold(root.to_path_buf(), |path, part| path.join(part)),
            )
            .ok()
        });
        for fc in collected {
            if graph.files.iter().any(|file| file.path == fc.file) {
                file_lines.insert(fc.file, fc.lines);
            }
        }
    } else {
        return Err(format!("coverage path `{}` not found", path.display()));
    }

    let mut symbol_hits = BTreeMap::new();
    for sym in &graph.symbols {
        if let Some(lines) = file_lines.get(&sym.file)
            && let Some(hits) =
                lines.range(sym.start_line..=sym.end_line).map(|(_, &hits)| hits).max()
        {
            symbol_hits.insert(sym.id.clone(), hits);
        }
    }
    let total_lines: usize = file_lines.values().map(BTreeMap::len).sum();
    let covered_lines: usize =
        file_lines.values().flat_map(|m| m.values()).filter(|&&h| h > 0).count();

    Ok(CoverageOverlay { symbol_hits, file_lines, covered_lines, total_lines })
}

#[cfg(test)]
mod tests {
    use super::format::{EndInfo, Writer};
    use super::*;

    fn write(dir: &Path, name: &str, build: impl FnOnce(&mut Writer<Vec<u8>>)) -> PathBuf {
        let path = dir.join(name);
        let mut w = Writer::new(Vec::new());
        build(&mut w);
        std::fs::write(&path, w.into_inner()).unwrap();
        path
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ebe-trace-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn map() -> TraceMap {
        TraceMap {
            functions: vec![
                TracedFn {
                    id: 1,
                    symbol: "root::main".into(),
                    name: "main".into(),
                    package: "".into(),
                    file: "src/main.ebe".into(),
                    line: 1,
                },
                TracedFn {
                    id: 2,
                    symbol: "store::add".into(),
                    name: "add".into(),
                    package: "store".into(),
                    file: "src/store/store.ebe".into(),
                    line: 10,
                },
                TracedFn {
                    id: 3,
                    symbol: "store::leaf".into(),
                    name: "leaf".into(),
                    package: "store".into(),
                    file: "src/store/store.ebe".into(),
                    line: 20,
                },
            ],
            excluded: Vec::new(),
        }
    }

    fn header() -> SegmentHeader {
        SegmentHeader { pid: 1, tick_num: 1, tick_den: 1, start_tick: 0 }
    }

    #[test]
    fn exclude_patterns() {
        let p = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(excluded(&p(&["maps::*"]), "maps", "hash64"));
        assert!(excluded(&p(&["hash*"]), "maps", "hash64"));
        assert!(excluded(&p(&["*::noise_*"]), "maps::noise", "noise_2d"));
        assert!(excluded(&p(&["main"]), "", "main"));
        assert!(!excluded(&p(&["maps::*"]), "fx", "hash64"));
        assert!(!excluded(&p(&["hash"]), "maps", "hash64"));
    }

    #[test]
    fn builds_flame_functions_sequence_and_edges() {
        let dir = temp("report");
        std::fs::write(dir.join("t.map.json"), serde_json::to_vec(&map()).unwrap()).unwrap();
        let path = write(&dir, "t.ebetrace", |w| {
            w.segment(&header()).unwrap();
            w.thread(100, "").unwrap();
            w.events(100, &[(1000, Event::Enter(1)), (1100, Event::Enter(2)), (1600, Event::Exit)])
                .unwrap();
            w.events(
                100,
                &[
                    (1700, Event::Enter(2)),
                    (1800, Event::Enter(2)),
                    (1850, Event::Exit),
                    (1900, Event::Exit),
                    (2000, Event::Exit),
                ],
            )
            .unwrap();
            w.end(&EndInfo::default()).unwrap();
        });
        let trace = Trace::open(&path, None, |_, _| {}).unwrap();
        let report = trace.report(100);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(report.total_ns, 1000);
        assert_eq!(report.total_events, 8);
        assert_eq!(report.flame.len(), 1);
        let main = &report.flame[0];
        assert_eq!((main.name.as_str(), main.inclusive_ns, main.exclusive_ns), ("main", 1000, 300));
        assert_eq!(main.children.len(), 1);
        let add = &main.children[0];
        assert_eq!((add.calls, add.inclusive_ns), (2, 700));
        assert_eq!(add.children[0].inclusive_ns, 50);
        let add_stat = report.functions.iter().find(|f| f.name == "add").unwrap();
        // the recursive call is counted once in the inclusive time
        assert_eq!(
            (add_stat.calls, add_stat.inclusive_ns, add_stat.self_ns, add_stat.max_ns),
            (3, 700, 700, 500)
        );
        assert_eq!(report.thread_info[0].name, "thread 1");
        // both calls of `add` from `main` are one step
        assert_eq!(report.sequence.len(), 2);
        assert_eq!(report.sequence[0].from_package, "<entry>");
        assert_eq!(
            (report.sequence[1].to_package.as_str(), report.sequence[1].count),
            ("store", 2)
        );
        let edge = report
            .dynamic_edges
            .iter()
            .find(|e| e.from == "root::main" && e.to == "store::add")
            .unwrap();
        assert_eq!(edge.calls, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_time_of_a_recursive_edge_counts_nested_calls_once() {
        let dir = temp("recursive-edge");
        std::fs::write(dir.join("t.map.json"), serde_json::to_vec(&map()).unwrap()).unwrap();
        let path = write(&dir, "t.ebetrace", |w| {
            w.segment(&header()).unwrap();
            w.thread(100, "").unwrap();
            // main > add > add > add, then main > add > leaf > add > leaf, then add > add again
            w.events(
                100,
                &[
                    (0, Event::Enter(1)),
                    (100, Event::Enter(2)),
                    (200, Event::Enter(2)),
                    (300, Event::Enter(2)),
                    (400, Event::Exit),
                    (500, Event::Exit),
                    (600, Event::Exit),
                    (1000, Event::Enter(2)),
                    (1100, Event::Enter(3)),
                    (1200, Event::Enter(2)),
                    (1300, Event::Enter(3)),
                    (1400, Event::Exit),
                    (1500, Event::Exit),
                    (1600, Event::Exit),
                    (1700, Event::Enter(2)),
                    (1750, Event::Exit),
                    (1800, Event::Exit),
                    (2000, Event::Exit),
                ],
            )
            .unwrap();
            w.end(&EndInfo::default()).unwrap();
        });
        let report = Trace::open(&path, None, |_, _| {}).unwrap().report(100);
        let edge = |from: &str, to: &str| {
            let e = report.dynamic_edges.iter().find(|e| e.from == from && e.to == to).unwrap();
            (e.calls, e.total_ns)
        };
        // add > add: 200..500 holds 300..400; 1700..1750 is a call of its own
        assert_eq!(edge("store::add", "store::add"), (3, 350));
        // add > leaf: 1100..1600 holds 1300..1400
        assert_eq!(edge("store::add", "store::leaf"), (2, 500));
        assert_eq!(edge("store::leaf", "store::add"), (1, 300));
        assert_eq!(edge("root::main", "store::add"), (2, 1300));
        assert!(report.dynamic_edges.iter().all(|e| e.total_ns <= report.total_ns));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unfinished_recordings_and_gaps_still_load() {
        let dir = temp("unfinished");
        let path = write(&dir, "t.ebetrace", |w| {
            w.segment(&header()).unwrap();
            w.events(7, &[(0, Event::Enter(1)), (10, Event::Enter(2))]).unwrap();
            w.gap(7, 4096).unwrap();
            w.events(7, &[(500, Event::Enter(3)), (600, Event::Exit)]).unwrap();
        });
        let mut bytes = std::fs::read(&path).unwrap();
        // the start of a block that was never finished
        bytes.extend_from_slice(&[2, 200, 0]);
        std::fs::write(&path, &bytes).unwrap();
        let trace = Trace::open(&path, None, |_, _| {}).unwrap();
        let report = trace.report(100);
        assert!(report.recording.unfinished);
        assert_eq!(report.recording.dropped, 4096);
        assert!(
            report.warnings.iter().any(|w| w.contains("did not finish")),
            "{:?}",
            report.warnings
        );
        // the calls open at the gap end there; the call after it is a root
        assert_eq!(report.flame.len(), 2);
        let first = report.flame.iter().find(|n| n.symbol_id == "fn#1").unwrap();
        assert_eq!(first.inclusive_ns, 10);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn flame_budget_merges_small_calls() {
        let dir = temp("budget");
        let path = write(&dir, "t.ebetrace", |w| {
            w.segment(&header()).unwrap();
            let mut events = vec![(0, Event::Enter(1))];
            for i in 0..50u64 {
                events.push((10 + i * 10, Event::Enter(100 + i)));
                events.push((10 + i * 10 + 1 + i, Event::Exit));
            }
            events.push((10_000, Event::Exit));
            w.events(1, &events).unwrap();
        });
        let trace = Trace::open(&path, None, |_, _| {}).unwrap();
        let flame = trace.flame(None, 11, 0.0);
        assert_eq!(flame[0].children.len(), 11);
        let rest = flame[0].children.last().unwrap();
        assert_eq!((rest.node, rest.name.as_str()), (NO_NODE, "(40 smaller)"));
        assert_eq!(flame[0].children[0].inclusive_ns, 50);
        let sub = trace.flame(Some(flame[0].children[0].node), 10, 0.0);
        assert_eq!(sub[0].inclusive_ns, 50);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn timeline_reads_windows_and_zoomed_out_levels() {
        let dir = temp("timeline");
        let path = write(&dir, "t.ebetrace", |w| {
            w.segment(&header()).unwrap();
            // a 10 ms call holding 1000 calls of 2 µs, in blocks of 100
            let mut events = vec![(0u64, Event::Enter(1))];
            for i in 0..1000u64 {
                events.push((1000 + i * 9000, Event::Enter(2)));
                events.push((1000 + i * 9000 + 2000, Event::Exit));
            }
            events.push((10_000_000, Event::Exit));
            for chunk in events.chunks(100) {
                w.events(1, chunk).unwrap();
            }
        });
        let trace = Trace::open(&path, None, |_, _| {}).unwrap();
        // a narrow window inside the outer call: read from the file
        let window = trace.timeline(0, 1_000_000, 1_100_000, 1000).unwrap();
        // the outer call returns after the blocks read: it is drawn to the end of the window
        let outer = window.calls.iter().find(|c| c.depth == 0).unwrap();
        assert_eq!((outer.start_ns, outer.dur_ns, outer.open), (0, 1_100_000, true));
        let inner: Vec<_> = window.calls.iter().filter(|c| c.depth == 1).collect();
        assert_eq!(inner.len(), 12, "{inner:?}");
        assert!(inner.iter().all(|c| c.dur_ns == 2000 && !c.open));
        // the whole trace at 100 pixels: one pixel is 100 µs, so only the outer call shows
        let all = trace.timeline(0, 0, 10_000_000, 100).unwrap();
        assert_eq!(all.calls.len(), 1);
        assert_eq!(all.calls[0].dur_ns, 10_000_000);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
