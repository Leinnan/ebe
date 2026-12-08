//! Frame and region spans are sparse compared with call events. Pair markers while reading,
//! index complete and incomplete spans for inspection, and share the pairing with exporters.

use std::collections::{BTreeMap, HashMap};

use ebe_inspect_model::{
    TraceFrame, TraceFrameMemory, TraceFrameSegment, TraceFrameStats, TraceFrameStream, TracePage,
    TraceRegion,
};

use super::format::{FrameEnd, Marker, SegmentHeader};

struct FrameStart {
    tick: u64,
    region: Option<u64>,
}

struct RegionStart {
    tick: u64,
    parent: Option<u64>,
    name: String,
    depth: usize,
}

pub(super) enum Span {
    Frame {
        stream: u64,
        number: u64,
        region: Option<u64>,
        start: u64,
        end: u64,
        complete: bool,
        memory: Option<TraceFrameMemory>,
    },
    Region {
        id: u64,
        parent: Option<u64>,
        name: String,
        depth: usize,
        start: u64,
        end: u64,
        complete: bool,
    },
}

#[derive(Default)]
pub(super) struct PendingSpans {
    frames: HashMap<(u64, u64), FrameStart>,
    regions: HashMap<u64, RegionStart>,
    latest: u64,
}

impl PendingSpans {
    pub fn through(&mut self, tick: u64) {
        self.latest = self.latest.max(tick);
    }

    pub fn marker(&mut self, marker: Marker<'_>) -> Option<Span> {
        if let Some(tick) = marker.tick() {
            self.through(tick);
        }
        match marker {
            Marker::Stream { .. } => {}
            Marker::FrameBegin {
                stream,
                number,
                tick,
                region,
            } => {
                self.frames.insert(
                    (stream, number),
                    FrameStart {
                        tick,
                        region: nonzero(region),
                    },
                );
            }
            Marker::FrameEnd {
                stream,
                number,
                tick,
                status,
            } => {
                let start = self.frames.remove(&(stream, number))?;
                let (complete, memory) = match status {
                    FrameEnd::Incomplete => (false, None),
                    FrameEnd::Complete(memory) => (true, memory),
                    FrameEnd::Discard => return None,
                };
                return Some(Span::Frame {
                    stream,
                    number,
                    region: start.region,
                    start: start.tick,
                    end: tick.max(start.tick),
                    complete,
                    memory,
                });
            }
            Marker::RegionBegin {
                id,
                parent,
                tick,
                name,
            } => {
                let depth = self.regions.get(&parent).map_or(0, |p| p.depth + 1);
                self.regions.insert(
                    id,
                    RegionStart {
                        tick,
                        parent: nonzero(parent),
                        name: String::from_utf8_lossy(name).into_owned(),
                        depth,
                    },
                );
            }
            Marker::RegionEnd { id, tick, complete } => {
                let start = self.regions.remove(&id)?;
                return Some(Span::Region {
                    id,
                    parent: start.parent,
                    name: start.name,
                    depth: start.depth,
                    start: start.tick,
                    end: tick.max(start.tick),
                    complete,
                });
            }
        }
        None
    }

    pub fn finish(&mut self) -> Vec<Span> {
        let end = std::mem::take(&mut self.latest);
        let mut spans: Vec<_> = self
            .frames
            .drain()
            .map(|((stream, number), start)| Span::Frame {
                stream,
                number,
                region: start.region,
                start: start.tick,
                end,
                complete: false,
                memory: None,
            })
            .collect();
        spans.extend(self.regions.drain().map(|(id, start)| Span::Region {
            id,
            parent: start.parent,
            name: start.name,
            depth: start.depth,
            start: start.tick,
            end,
            complete: false,
        }));
        spans
    }
}

fn nonzero(id: u64) -> Option<u64> {
    (id != 0).then_some(id)
}

#[derive(Default)]
pub(super) struct Structure {
    segments: Vec<Segment>,
    pending: PendingSpans,
    heap_missing: bool,
}

struct Segment {
    index: u32,
    header: SegmentHeader,
    streams: BTreeMap<u64, Stream>,
    regions: Vec<TraceRegion>,
    region_frames: HashMap<(u64, u64), Vec<usize>>,
}

#[derive(Default)]
struct Stream {
    name: String,
    stats: Option<TraceFrameStats>,
    frames: Vec<TraceFrame>,
}

impl Structure {
    pub fn segment(&mut self, header: SegmentHeader) {
        self.finish();
        self.segments.push(Segment {
            index: self.segments.len() as u32,
            header,
            streams: BTreeMap::new(),
            regions: Vec::new(),
            region_frames: HashMap::new(),
        });
    }

    pub fn through(&mut self, tick: u64) {
        self.pending.through(tick);
    }

    pub fn marker(&mut self, marker: Marker<'_>) {
        if let Marker::Stream { id, name } = marker {
            if let Some(segment) = self.segments.last_mut() {
                segment.streams.entry(id).or_default().name =
                    String::from_utf8_lossy(name).into_owned();
            }
        } else if let Some(span) = self.pending.marker(marker) {
            self.span(span);
        }
    }

    fn span(&mut self, span: Span) {
        let Some(segment) = self.segments.last_mut() else {
            return;
        };
        let ns = |tick| segment.header.ticks_to_ns(tick);
        match span {
            Span::Frame {
                stream,
                number,
                region,
                start,
                end,
                complete,
                memory,
            } => {
                self.heap_missing |= complete && memory.is_none();
                segment
                    .streams
                    .entry(stream)
                    .or_default()
                    .frames
                    .push(TraceFrame {
                        segment: segment.index,
                        stream_id: stream,
                        number,
                        region_id: region,
                        start_ns: ns(start),
                        end_ns: ns(end).max(ns(start)),
                        complete,
                        memory,
                    });
            }
            Span::Region {
                id,
                parent,
                name,
                depth,
                start,
                end,
                complete,
            } => {
                segment.regions.push(TraceRegion {
                    segment: segment.index,
                    id,
                    parent_id: parent,
                    name,
                    depth,
                    start_ns: ns(start),
                    end_ns: ns(end).max(ns(start)),
                    complete,
                    streams: Vec::new(),
                });
            }
        }
    }

    pub fn finish(&mut self) {
        for span in self.pending.finish() {
            self.span(span);
        }
        if let Some(segment) = self.segments.last_mut() {
            segment.index();
        }
    }

    pub fn heap_missing(&self) -> bool {
        self.heap_missing
    }

    pub fn bounds(&self) -> Option<(u64, u64)> {
        self.frames()
            .map(|f| (f.start_ns, f.end_ns))
            .chain(self.regions().map(|r| (r.start_ns, r.end_ns)))
            .reduce(|(lo, hi), (start, end)| (lo.min(start), hi.max(end)))
    }

    pub fn normalize(&mut self, base: u64) {
        for segment in &mut self.segments {
            for frame in segment.streams.values_mut().flat_map(|s| &mut s.frames) {
                frame.start_ns -= base;
                frame.end_ns -= base;
            }
            for region in &mut segment.regions {
                region.start_ns -= base;
                region.end_ns -= base;
            }
        }
    }

    pub fn summaries(&self) -> Vec<TraceFrameSegment> {
        self.segments
            .iter()
            .filter(|s| !s.streams.is_empty() || !s.regions.is_empty())
            .map(|s| TraceFrameSegment {
                segment: s.index,
                process_id: s.header.pid,
                region_count: s.regions.len(),
                streams: s
                    .streams
                    .iter()
                    .map(|(&id, stream)| TraceFrameStream {
                        id,
                        name: stream.name.clone(),
                        stats: stream.stats.clone().expect("indexed stream"),
                    })
                    .collect(),
            })
            .collect()
    }

    pub fn frames(&self) -> impl Iterator<Item = &TraceFrame> {
        self.segments
            .iter()
            .flat_map(|s| s.streams.values().flat_map(|stream| &stream.frames))
    }

    pub fn regions(&self) -> impl Iterator<Item = &TraceRegion> {
        self.segments.iter().flat_map(|s| &s.regions)
    }

    pub fn frame_page(
        &self,
        segment: u32,
        stream: u64,
        region: Option<u64>,
        query: PageQuery,
    ) -> Result<TracePage<&TraceFrame>, String> {
        let segment = self.get(segment)?;
        let frames = &segment
            .streams
            .get(&stream)
            .ok_or_else(|| format!("no frame stream {stream}"))?
            .frames;
        let page = if let Some(region) = region {
            let hits = segment
                .region_frames
                .get(&(region, stream))
                .map_or(&[][..], Vec::as_slice);
            let first = hits.partition_point(|&i| frames[i].end_ns < query.from);
            let last = hits.partition_point(|&i| frames[i].start_ns <= query.to);
            query.page(
                hits[first..last.max(first)].iter().map(|&i| &frames[i]),
                |f| f.end_ns - f.start_ns,
            )
        } else {
            let first = frames.partition_point(|f| f.end_ns < query.from);
            let last = frames.partition_point(|f| f.start_ns <= query.to);
            query.page(frames[first..last.max(first)].iter(), |f| {
                f.end_ns - f.start_ns
            })
        };
        Ok(page)
    }

    pub fn region_page(
        &self,
        segment: u32,
        query: PageQuery,
    ) -> Result<TracePage<&TraceRegion>, String> {
        let segment = self.get(segment)?;
        let regions = segment
            .regions
            .iter()
            .take_while(|r| r.start_ns <= query.to)
            .filter(|r| r.end_ns >= query.from);
        Ok(query.page(regions, |r| r.end_ns - r.start_ns))
    }

    fn get(&self, segment: u32) -> Result<&Segment, String> {
        self.segments
            .get(segment as usize)
            .ok_or_else(|| format!("no trace segment {segment}"))
    }
}

impl Segment {
    fn index(&mut self) {
        let mut regions = HashMap::new();
        self.regions.sort_unstable_by_key(|r| (r.start_ns, r.id));
        for (i, region) in self.regions.iter().enumerate() {
            regions.insert(region.id, i);
        }
        // Every parent precedes its child. Resolve ancestry once for each sample so a
        // region filter can jump straight to its frames even in a long recording.
        for (&id, stream) in &mut self.streams {
            stream
                .frames
                .sort_unstable_by_key(|f| (f.start_ns, f.number));
            stream.stats = Some(stats(id, stream.frames.iter()));
            for (i, frame) in stream.frames.iter().enumerate() {
                let mut region = frame.region_id;
                while let Some(index) = region.and_then(|id| regions.get(&id).copied()) {
                    let r = &self.regions[index];
                    self.region_frames.entry((r.id, id)).or_default().push(i);
                    region = r.parent_id.filter(|p| *p < r.id);
                }
            }
        }
        for (&(region, stream), frames) in &self.region_frames {
            let samples = &self.streams[&stream].frames;
            self.regions[regions[&region]]
                .streams
                .push(stats(stream, frames.iter().map(|&i| &samples[i])));
        }
        for region in &mut self.regions {
            region.streams.sort_unstable_by_key(|s| s.stream_id);
        }
    }
}

fn stats<'a>(stream: u64, frames: impl Iterator<Item = &'a TraceFrame> + Clone) -> TraceFrameStats {
    let complete = frames.clone().filter(|f| f.complete);
    let memory = complete.clone().filter_map(|f| f.memory);
    let median_duration_ns = median(complete.clone().map(|f| f.end_ns - f.start_ns));
    let median_memory =
        median(memory.clone().map(|m| m.live_bytes)).map(|live_bytes| TraceFrameMemory {
            live_bytes,
            peak_bytes: median(memory.clone().map(|m| m.peak_bytes)).unwrap_or_default(),
            allocated_bytes: median(memory.clone().map(|m| m.allocated_bytes)).unwrap_or_default(),
            allocations: median(memory.clone().map(|m| m.allocations)).unwrap_or_default(),
        });
    TraceFrameStats {
        stream_id: stream,
        frames: frames.count(),
        complete_frames: complete.count(),
        measured_frames: memory.count(),
        median_duration_ns,
        median_memory,
    }
}

fn median(values: impl Iterator<Item = u64>) -> Option<u64> {
    let mut values: Vec<_> = values.collect();
    let mid = values.len() / 2;
    if values.is_empty() {
        return None;
    }
    let even = values.len() % 2 == 0;
    let (lower, hi, _) = values.select_nth_unstable(mid);
    let lo = if even {
        lower.iter().copied().max().unwrap_or(*hi)
    } else {
        *hi
    };
    Some(lo + (*hi - lo) / 2)
}

#[derive(Clone, Copy)]
pub struct PageQuery {
    pub from: u64,
    pub to: u64,
    pub minimum_ns: u64,
    pub offset: usize,
    pub limit: usize,
}

impl PageQuery {
    fn page<T>(
        self,
        candidates: impl Iterator<Item = T>,
        duration: impl Fn(&T) -> u64,
    ) -> TracePage<T> {
        let (lo, hi) = candidates.size_hint();
        if self.minimum_ns == 0 && hi == Some(lo) {
            return TracePage {
                total: lo,
                items: candidates.skip(self.offset).take(self.limit).collect(),
            };
        }
        let mut total = 0;
        let mut items = Vec::new();
        for row in candidates.filter(|row| duration(row) >= self.minimum_ns) {
            if total >= self.offset && items.len() < self.limit {
                items.push(row);
            }
            total += 1;
        }
        TracePage { total, items }
    }
}
