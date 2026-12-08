// Lays out the cases in cases.json with taffy 0.14, inside a viewport node like Bevy's, and
// writes them back with the expected layouts.
use serde_json::{json, Value};
use taffy::prelude::*;
use taffy::{Overflow, Point};
use taffy::{GridTemplateComponent, MaxTrackSizingFunction, MinTrackSizingFunction, TrackSizingFunction};

struct Ctx { vw: f32, vh: f32 }

fn num(s: &str) -> f32 { s.trim().parse::<f32>().unwrap_or_else(|_| panic!("bad number {s}")) }

// px / % / vw / vh / vmin / vmax / bare number, as a length in px or a percent fraction
enum L { Px(f32), Pct(f32), Auto }
fn len(ctx: &Ctx, s: &str) -> L {
    let s = s.trim();
    if s == "auto" { return L::Auto; }
    if let Some(v) = s.strip_suffix("px") { return L::Px(num(v)); }
    if let Some(v) = s.strip_suffix('%') { return L::Pct(num(v) / 100.0); }
    if let Some(v) = s.strip_suffix("vmin") { return L::Px(num(v) * ctx.vw.min(ctx.vh) / 100.0); }
    if let Some(v) = s.strip_suffix("vmax") { return L::Px(num(v) * ctx.vw.max(ctx.vh) / 100.0); }
    if let Some(v) = s.strip_suffix("vw") { return L::Px(num(v) * ctx.vw / 100.0); }
    if let Some(v) = s.strip_suffix("vh") { return L::Px(num(v) * ctx.vh / 100.0); }
    L::Px(num(s))
}
fn dim(ctx: &Ctx, s: &str) -> Dimension { match len(ctx, s) { L::Px(v) => length(v), L::Pct(v) => percent(v), L::Auto => auto() } }
fn lpa(ctx: &Ctx, s: &str) -> LengthPercentageAuto { match len(ctx, s) { L::Px(v) => length(v), L::Pct(v) => percent(v), L::Auto => auto() } }
fn lp(ctx: &Ctx, s: &str) -> LengthPercentage { match len(ctx, s) { L::Px(v) => length(v), L::Pct(v) => percent(v), L::Auto => panic!("auto not allowed") } }
fn four<T: Copy>(parts: &[T]) -> taffy::Rect<T> {
    let (t, r, b, l) = match parts.len() { 1 => (parts[0], parts[0], parts[0], parts[0]), 2 => (parts[0], parts[1], parts[0], parts[1]), 3 => (parts[0], parts[1], parts[2], parts[1]), _ => (parts[0], parts[1], parts[2], parts[3]) };
    taffy::Rect { left: l, right: r, top: t, bottom: b }
}
fn align_items(s: &str) -> AlignItems { match s { "start" => AlignItems::START, "end" => AlignItems::END, "flex-start" => AlignItems::FLEX_START, "flex-end" => AlignItems::FLEX_END, "center" => AlignItems::CENTER, "stretch" => AlignItems::STRETCH, "baseline" => AlignItems::BASELINE, _ => panic!("align {s}") } }
fn align_content(s: &str) -> AlignContent { match s { "start" => AlignContent::START, "end" => AlignContent::END, "flex-start" => AlignContent::FLEX_START, "flex-end" => AlignContent::FLEX_END, "center" => AlignContent::CENTER, "stretch" => AlignContent::STRETCH, "space-between" => AlignContent::SPACE_BETWEEN, "space-around" => AlignContent::SPACE_AROUND, "space-evenly" => AlignContent::SPACE_EVENLY, _ => panic!("content {s}") } }
fn min_track(ctx: &Ctx, s: &str) -> MinTrackSizingFunction { match s.trim() { "auto" => auto(), "min-content" => min_content(), "max-content" => max_content(), t => match len(ctx, t) { L::Px(v) => length(v), L::Pct(v) => percent(v), L::Auto => auto() } } }
fn max_track(ctx: &Ctx, s: &str) -> MaxTrackSizingFunction { let t = s.trim(); if let Some(v) = t.strip_suffix("fr") { return fr(num(v)); } match t { "auto" => auto(), "min-content" => min_content(), "max-content" => max_content(), _ => match len(ctx, t) { L::Px(v) => length(v), L::Pct(v) => percent(v), L::Auto => auto() } } }
fn track(ctx: &Ctx, s: &str) -> TrackSizingFunction {
    let t = s.trim();
    if let Some(inner) = t.strip_prefix("minmax(").and_then(|r| r.strip_suffix(')')) { let (a, b) = inner.split_once(',').unwrap(); return minmax(min_track(ctx, a), max_track(ctx, b)); }
    if let Some(v) = t.strip_suffix("fr") { return fr(num(v)); }
    match t { "auto" => auto(), "min-content" => min_content(), "max-content" => max_content(), _ => match len(ctx, t) { L::Px(v) => length(v), L::Pct(v) => percent(v), L::Auto => auto() } }
}
// "repeat(3, 50px) 1fr minmax(0px, 1fr)" into single tracks
fn tracks(ctx: &Ctx, s: &str) -> Vec<TrackSizingFunction> {
    let mut out = vec![]; let mut tokens = vec![]; let mut depth = 0; let mut cur = String::new();
    for c in s.chars() { if c == '(' { depth += 1 } if c == ')' { depth -= 1 } if c == ' ' && depth == 0 { if !cur.is_empty() { tokens.push(cur.clone()); cur.clear(); } } else { cur.push(c) } }
    if !cur.is_empty() { tokens.push(cur) }
    for t in tokens { if let Some(inner) = t.strip_prefix("repeat(").and_then(|r| r.strip_suffix(')')) { let (n, rest) = inner.split_once(',').unwrap(); let inner_tracks = tracks(ctx, rest.trim()); for _ in 0..n.trim().parse::<usize>().unwrap() { out.extend(inner_tracks.iter().cloned()) } } else { out.push(track(ctx, &t)) } }
    out
}
fn placement(s: &str) -> Line<GridPlacement> {
    let s = s.trim();
    let one = |p: &str| -> GridPlacement { let p = p.trim(); if let Some(n) = p.strip_prefix("span ") { span(n.trim().parse().unwrap()) } else if p == "auto" { GridPlacement::Auto } else { line(p.parse().unwrap()) } };
    match s.split_once('/') { Some((a, b)) => Line { start: one(a), end: one(b) }, None => Line { start: one(s), end: GridPlacement::Auto } }
}
fn style(ctx: &Ctx, css: &str) -> Style {
    let mut st = Style::default();
    for decl in css.split(';') {
        let decl = decl.trim(); if decl.is_empty() { continue; }
        let (k, v) = decl.split_once(':').unwrap(); let (k, v) = (k.trim(), v.trim());
        let parts: Vec<&str> = v.split_whitespace().collect();
        match k {
            "display" => st.display = match v { "flex" => Display::Flex, "grid" => Display::Grid, "none" => Display::None, _ => panic!() },
            "position" => st.position = match v { "absolute" => Position::Absolute, _ => Position::Relative },
            "flex-direction" => st.flex_direction = match v { "row" => FlexDirection::Row, "column" => FlexDirection::Column, "row-reverse" => FlexDirection::RowReverse, "column-reverse" => FlexDirection::ColumnReverse, _ => panic!() },
            "flex-wrap" => st.flex_wrap = match v { "wrap" => FlexWrap::Wrap, "wrap-reverse" => FlexWrap::WrapReverse, _ => FlexWrap::NoWrap },
            "align-items" => st.align_items = Some(align_items(v)),
            "align-self" => st.align_self = Some(align_items(v)),
            "justify-items" => st.justify_items = Some(align_items(v)),
            "justify-self" => st.justify_self = Some(align_items(v)),
            "align-content" => st.align_content = Some(align_content(v)),
            "justify-content" => st.justify_content = Some(align_content(v)),
            "flex-grow" => st.flex_grow = num(v), "flex-shrink" => st.flex_shrink = num(v), "flex-basis" => st.flex_basis = dim(ctx, v),
            "width" => st.size.width = dim(ctx, v), "height" => st.size.height = dim(ctx, v),
            "min-width" => st.min_size.width = lpa(ctx, v), "min-height" => st.min_size.height = lpa(ctx, v),
            "max-width" => st.max_size.width = lpa(ctx, v), "max-height" => st.max_size.height = lpa(ctx, v),
            "aspect-ratio" => st.aspect_ratio = Some(num(v)),
            "margin" => st.margin = four(&parts.iter().map(|p| lpa(ctx, p)).collect::<Vec<_>>()),
            "margin-left" => st.margin.left = lpa(ctx, v), "margin-right" => st.margin.right = lpa(ctx, v), "margin-top" => st.margin.top = lpa(ctx, v), "margin-bottom" => st.margin.bottom = lpa(ctx, v),
            "padding" => st.padding = four(&parts.iter().map(|p| lp(ctx, p)).collect::<Vec<_>>()),
            "border" => st.border = four(&parts.iter().map(|p| lp(ctx, p)).collect::<Vec<_>>()),
            "left" => st.inset.left = lpa(ctx, v), "right" => st.inset.right = lpa(ctx, v), "top" => st.inset.top = lpa(ctx, v), "bottom" => st.inset.bottom = lpa(ctx, v),
            "gap" => { let g: Vec<_> = parts.iter().map(|p| lp(ctx, p)).collect(); st.gap = Size { width: if g.len() > 1 { g[1] } else { g[0] }, height: g[0] } }
            "row-gap" => st.gap.height = lp(ctx, v), "column-gap" => st.gap.width = lp(ctx, v),
            "overflow" => { let o = |s: &str| match s { "clip" => Overflow::Clip, "hidden" => Overflow::Hidden, "scroll" => Overflow::Scroll, _ => Overflow::Visible }; st.overflow = Point { x: o(parts[0]), y: o(if parts.len() > 1 { parts[1] } else { parts[0] }) } }
            "grid-template-columns" => st.grid_template_columns = tracks(ctx, v).into_iter().map(GridTemplateComponent::Single).collect(),
            "grid-template-rows" => st.grid_template_rows = tracks(ctx, v).into_iter().map(GridTemplateComponent::Single).collect(),
            "grid-auto-rows" => st.grid_auto_rows = tracks(ctx, v),
            "grid-auto-columns" => st.grid_auto_columns = tracks(ctx, v),
            "grid-auto-flow" => st.grid_auto_flow = match v { "column" => GridAutoFlow::Column, _ => GridAutoFlow::Row },
            "grid-column" => st.grid_column = placement(v),
            "grid-row" => st.grid_row = placement(v),
            _ => panic!("unknown property {k}"),
        }
    }
    st
}

enum Measure { None, Size(f32, f32), Text(Vec<f32>) }

fn text_size(words: &[f32], known: Size<Option<f32>>, avail: Size<AvailableSpace>) -> Size<f32> {
    let wrap = match known.width { Some(w) => w, None => match avail.width { AvailableSpace::Definite(w) => w, AvailableSpace::MinContent => 0.0, AvailableSpace::MaxContent => f32::INFINITY } };
    let mut lines = 0; let mut line_w = 0.0f32; let mut widest = 0.0f32;
    for &w in words { if lines == 0 { lines = 1; line_w = w } else if line_w + w > wrap { lines += 1; line_w = w } else { line_w += w } widest = widest.max(line_w) }
    Size { width: known.width.unwrap_or(widest), height: known.height.unwrap_or(lines as f32 * 20.0) }
}

fn build(ctx: &Ctx, t: &mut TaffyTree<Measure>, node: &Value, order: &mut Vec<NodeId>) -> NodeId {
    let st = style(ctx, node["style"].as_str().unwrap());
    let m = if let Some(s) = node.get("size") { Measure::Size(s[0].as_f64().unwrap() as f32, s[1].as_f64().unwrap() as f32) } else if let Some(w) = node.get("text") { Measure::Text(w.as_array().unwrap().iter().map(|x| x.as_f64().unwrap() as f32).collect()) } else { Measure::None };
    let id = t.new_leaf_with_context(st, m).unwrap();
    order.push(id);
    for c in node["children"].as_array().unwrap() { let cid = build(ctx, t, c, order); t.add_child(id, cid).unwrap(); }
    id
}

fn main() {
    let path = std::env::args().nth(1).unwrap();
    let out_path = std::env::args().nth(2).unwrap();
    let mut cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    for case in cases.iter_mut() {
        let vw = case["viewport"][0].as_f64().unwrap() as f32; let vh = case["viewport"][1].as_f64().unwrap() as f32;
        let ctx = Ctx { vw, vh };
        let mut t: TaffyTree<Measure> = TaffyTree::new();
        if !case["round"].as_bool().unwrap() { t.disable_rounding(); }
        let mut order = vec![];
        let root = build(&ctx, &mut t, &case["root"], &mut order);
        let viewport = t.new_leaf(Style { display: Display::Grid, size: Size { width: percent(1.0), height: percent(1.0) }, align_items: Some(AlignItems::START), justify_items: Some(AlignItems::START), ..Default::default() }).unwrap();
        t.add_child(viewport, root).unwrap();
        t.compute_layout_with_measure(viewport, Size { width: AvailableSpace::Definite(vw), height: AvailableSpace::Definite(vh) }, |inputs, _id, ctx, style| {
            taffy::compute_leaf_layout(inputs, style, |_, _| 0.0, |known, avail| match ctx { Some(Measure::Size(w, h)) => Size { width: known.width.unwrap_or(*w), height: known.height.unwrap_or(*h) }, Some(Measure::Text(words)) => text_size(words, known, avail), _ => Size::ZERO })
        }).unwrap();
        let expect: Vec<Value> = order.iter().map(|id| { let l = t.layout(*id).unwrap(); json!([l.location.x, l.location.y, l.size.width, l.size.height]) }).collect();
        case["expect"] = Value::Array(expect);
    }
    std::fs::write(out_path, serde_json::to_string_pretty(&cases).unwrap()).unwrap();
}
