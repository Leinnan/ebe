//! The libui package and the example that uses it.
//!
//! The example is compiled from a copy in a temporary directory, so these tests never touch
//! `examples/ledger/.ebe` or compete with a daemon that is serving it.

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use common::{Workspace, render};
use ebe_engine::{Severity, View};

fn repo(path: &str) -> PathBuf {
    dunce::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)).unwrap()
}

fn manifest(name: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\n\n[dependencies]\nlibui = {{ path = '{}' }}\n",
        repo("vendor/libui").display()
    )
}

/// A copy of `examples/ledger` that points at the package in this repository.
fn example() -> Workspace {
    let main = include_str!("../../../examples/ledger/src/main.ebe");
    let ledger = include_str!("../../../examples/ledger/src/ledger.ebe");
    Workspace::with_manifest(&manifest("ledger"), &[("src/main.ebe", main), ("src/ledger.ebe", ledger)])
}

#[test]
fn the_example_declares_the_package_in_this_repository() {
    let ws = ebe_engine::Workspace::load(&repo("examples/ledger")).unwrap();
    assert!(ws.errors.is_empty(), "{:?}", ws.errors);
    assert_eq!(ws.deps["libui"].root, repo("vendor/libui"));
}

/// The bindings and the example type-check. This needs no C compiler and no display.
#[test]
fn the_package_and_the_example_check_cleanly() {
    let ws = example();
    let engine = ws.engine();
    let diagnostics = engine.diagnostics(View::Disk);
    assert!(diagnostics.keys().any(|p| p.starts_with(repo("vendor/libui/src"))));
    let problems: Vec<String> = diagnostics
        .iter()
        .flat_map(|(path, diags)| {
            diags.iter().map(move |d| format!("{}: {:?}: {}", path.display(), d.severity, d.message))
        })
        .collect();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The names after `fn ` or a C return type that start with `ui` and are followed by `(`.
fn ui_functions(text: &str, marker: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for line in text.lines().filter(|l| l.trim_start().starts_with(marker)) {
        let Some(open) = line.find('(') else { continue };
        let head = &line[..open];
        let start = head.rfind(|c: char| !c.is_ascii_alphanumeric() && c != '_').map_or(0, |i| i + 1);
        if head[start..].starts_with("ui") {
            names.insert(head[start..].to_string());
        }
    }
    names
}

/// A static library only has to provide the functions a program calls, so a misspelt
/// declaration would go unnoticed until someone used it. Compare the names with the header.
#[test]
fn the_bindings_declare_the_functions_of_the_header() {
    let header = std::fs::read_to_string(repo("vendor/libui/native/libui/ui.h")).unwrap();
    let ffi = std::fs::read_to_string(repo("vendor/libui/src/ffi.ebe")).unwrap();
    let declared = ui_functions(&header, "_UI_EXTERN");
    let bound = ui_functions(&ffi, "fn ");
    assert_eq!(declared.len(), 260, "ui.h changed");

    let unknown: Vec<&String> = bound.difference(&declared).collect();
    assert!(unknown.is_empty(), "not in ui.h: {unknown:?}");

    // everything is bound except what only an implementation of a new control needs
    let unbound: Vec<&str> = declared.difference(&bound).map(String::as_str).collect();
    assert_eq!(
        unbound,
        [
            "uiAllocControl",
            "uiControlEnabledToUser",
            "uiControlVerifySetParent",
            "uiFreeControl",
            "uiUserBugCannotSetParentOnToplevel",
        ]
    );
}

/// Every native source of the package exists, and nothing upstream builds is left out.
#[test]
fn the_manifest_lists_the_sources_upstream_builds() {
    let ws = ebe_engine::Workspace::load(&repo("examples/ledger")).unwrap();
    let native = ws.deps["libui"].manifest.native.as_ref().unwrap();
    let root = repo("vendor/libui");
    let mut listed = BTreeSet::new();
    for section in [Some(native), native.macos.as_deref(), native.linux.as_deref(), native.windows.as_deref()].into_iter().flatten() {
        for source in &section.sources {
            assert!(root.join(source).is_file(), "{source} does not exist");
            listed.insert(source.clone());
        }
    }
    for (dir, extension) in [("common", "c"), ("darwin", "m"), ("unix", "c"), ("windows", "cpp")] {
        for entry in std::fs::read_dir(root.join("native/libui").join(dir)).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().to_string();
            // upstream keeps old versions of its table code next to the sources it builds;
            // `undocumented.m` is compiled through `native/undocumented_macos.m`
            if !name.ends_with(&format!(".{extension}")) || name.starts_with("OLD_") || name == "undocumented.m" {
                continue;
            }
            let source = format!("native/libui/{dir}/{name}");
            assert!(listed.contains(&source), "{source} is not listed in ebe.toml");
        }
    }
}

/// Compiles libui from source and links the example. It needs the platform's toolkit (Cocoa,
/// the GTK 3 development files on Linux, the Windows SDK), so it only runs on request:
/// `cargo test -p ebe-engine --test libui -- --ignored`.
#[test]
#[ignore = "builds libui from source; needs Cocoa or the GTK 3 development files"]
fn the_example_builds_and_links() {
    let ws = example();
    let engine = ws.engine();
    let result = engine.build();
    assert!(
        !result.diagnostics.values().flatten().any(|d| d.severity == Severity::Error),
        "{}",
        render(&ws.root, &result)
    );
    let Some(exe) = &result.output else {
        panic!("build failed:\n{}", render(&ws.root, &result));
    };
    assert!(exe.is_file());
    assert!(result.notes.iter().any(|n| n.contains("compiled native library `libui`")), "{:?}", result.notes);
}

/// A program that opens a window, uses most of the package, presses its own button through
/// the toolkit underneath, and quits by itself.
const SMOKE: &str = r#"
use libui;
use libui::{Area, AreaHandler, Attribute, AttributedString, Brush, Button, Checkbox, ColorButton};
use libui::{Combobox, DateTime, DateTimePicker, Entry, FontDescriptor, Image, Label, Matrix};
use libui::{OpenTypeFeatures, Path, ProgressBar, Slider, Spinbox, StrokeParams, Table, TableModel};
use libui::{TableModelHandler, TableValue, TextLayout, Window};

#[cfg(os = "macos")]
extern "C" {
    fn sel_registerName(name: *u8) -> *u8;
    fn objc_msgSend(object: *u8, selector: *u8, sender: *u8);
}

/// What a click does, sent to the button of the system.
#[cfg(os = "macos")]
fn press(button: Button) {
    unchecked {
        objc_msgSend(button.control().handle() as *u8, sel_registerName(c"performClick:"), null::<u8>());
    }
}

#[cfg(os = "linux")]
extern "C" {
    fn gtk_button_clicked(button: *u8);
}

#[cfg(os = "linux")]
fn press(button: Button) {
    unchecked {
        gtk_button_clicked(button.control().handle() as *u8);
    }
}

#[cfg(os = "windows")]
extern "C" {
    fn SendMessageW(window: *u8, message: u32, wparam: usize, lparam: isize) -> isize;
}

/// What a click does: `BM_CLICK`, sent to the button's window.
#[cfg(os = "windows")]
fn press(button: Button) {
    unchecked {
        SendMessageW(button.control().handle() as *u8, 245, 0, 0);
    }
}

struct Counts {
    clicks: i32,
    draws: i32,
    cells: i32,
    ticks: i32,
}

fn main() {
    libui::init().unwrap();
    let mut totals = Counts { clicks: 0, draws: 0, cells: 0, ticks: 0 };
    let counts = &mut totals;

    let window = Window::new("Smoke", 420, 360, false);
    let column = libui::Box::vertical();
    let label = Label::new("start");
    let button = Button::new("Press");
    button.on_clicked(|| {
        counts.clicks += 1;
        label.set_text(format("clicked {}", counts.clicks).as_str());
    });
    let entry = Entry::new();
    entry.set_text("zażółć gęślą jaźń");
    let spinbox = Spinbox::new(0, 10);
    spinbox.set_value(7);
    let slider = Slider::new(0, 10);
    slider.set_value(3);
    let checkbox = Checkbox::new("Tick");
    checkbox.set_checked(true);
    let combobox = Combobox::new();
    combobox.append("one");
    combobox.append("two");
    combobox.set_selected(1);
    let progress = ProgressBar::new();
    progress.set_value(40);
    let picker = DateTimePicker::date_time();
    picker.set_value(DateTime { year: 2024, month: 2, day: 29, hour: 12, minute: 30, second: 15 });
    let color = ColorButton::new();
    color.set_color(0.25, 0.5, 0.75, 1.0);

    let font = FontDescriptor::new("Helvetica", 12.0);
    let area = Area::new(AreaHandler::new(|_area, params| {
        counts.draws += 1;
        let ink = Brush::solid(0.1, 0.3, 0.6, 1.0);
        let line = StrokeParams::new(2.0);
        let shape = Path::new(libui::FILL_WINDING);
        shape.add_rectangle(4.0, 4.0, 60.0, 20.0);
        shape.end();
        params.context.fill(shape, &ink);
        params.context.stroke(shape, &ink, &line);
        shape.free();
        let text = AttributedString::new("drawn");
        let layout = TextLayout::new(text, &font, 200.0, libui::TEXT_ALIGN_LEFT);
        params.context.text(layout, 70.0, 4.0);
        layout.free();
        text.free();
    }));

    let mut columns: Vec<u32> = Vec::new();
    columns.push(libui::TABLE_VALUE_STRING);
    columns.push(libui::TABLE_VALUE_INT);
    let model = TableModel::new(TableModelHandler::new(
        columns,
        || -> i32 { 2 },
        |row, column| -> TableValue {
            counts.cells += 1;
            if column == 0 {
                return TableValue::new_string(format("row {}", row).as_str());
            }
            TableValue::new_int(row * 50)
        },
    ));
    let table = Table::new(model, -1);
    table.append_text_column("Name", 0, libui::TABLE_COLUMN_NEVER_EDITABLE, -1);
    table.append_progress_bar_column("Done", 1);

    column.append(label.control(), false);
    column.append(button.control(), false);
    column.append(entry.control(), false);
    column.append(spinbox.control(), false);
    column.append(slider.control(), false);
    column.append(checkbox.control(), false);
    column.append(combobox.control(), false);
    column.append(progress.control(), false);
    column.append(picker.control(), false);
    column.append(color.control(), false);
    column.append(area.control(), true);
    column.append(table.control(), true);
    window.set_child(column.control());
    window.on_closing(|| -> bool {
        libui::quit();
        true
    });
    window.show();

    // text and numbers come back as they went in
    println("title {}", window.title());
    println("entry {}", entry.text());
    println(
        "spin {} slider {} checked {} selected {} progress {}",
        spinbox.value(),
        slider.value(),
        checkbox.checked(),
        combobox.selected(),
        progress.value(),
    );
    let date = picker.value();
    println("date {}-{:02}-{:02} {:02}:{:02}:{:02}", date.year, date.month, date.day, date.hour, date.minute, date.second);
    let (r, g, b, a) = color.color();
    println("color {:.2} {:.2} {:.2} {:.2}", r, g, b, a);
    println("parent {} toplevel {}", label.control().parent().is_some(), window.control().toplevel());

    // the parts that need no window
    let mut matrix = Matrix::identity();
    matrix.translate(10.0, 20.0);
    let (x, y) = matrix.transform_point(1.0, 2.0);
    println("matrix {:.1} {:.1} invertible {}", x, y, matrix.invertible());

    let text = AttributedString::new("hello");
    text.append(" world");
    text.set_attribute(Attribute::new_weight(libui::TEXT_WEIGHT_BOLD), 0, 5);
    let mut attributes = 0;
    let seen = &mut attributes;
    let mut weight: u32 = 0;
    let found = &mut weight;
    text.for_each_attribute(|attribute, _start, end| -> bool {
        *seen += end as i32;
        *found = attribute.weight();
        true
    });
    println("text {} {} graphemes {} bold to {} weight {}", text.text(), text.len(), text.num_graphemes(), attributes, weight);
    text.free();

    let features = OpenTypeFeatures::new();
    features.add("liga", 1);
    features.add("zero", 0);
    let mut listed = String::new();
    let list = &mut listed;
    features.for_each(|tag, value| -> bool {
        format_into(list, "{}={} ", tag, value);
        true
    });
    println("features {} {} {}", features.get("liga"), features.get("smcp"), listed.as_str().trim());
    features.free();

    let number = TableValue::new_int(5);
    let name = TableValue::new_string("x");
    let shade = TableValue::new_color(0.25, 0.5, 0.75, 1.0);
    let (_, _, blue, _) = shade.color();
    println("values {} {} {} {:.2}", number.int(), number.kind(), name.string(), blue);
    number.free();
    name.free();
    shade.free();

    let pixels = [255u8; 64];
    let image = Image::new(4.0, 4.0);
    image.append(pixels.as_slice(), 4, 4, 16);
    image.free();

    // callbacks: one queued, two clicks, a timer
    let pressed = libui::MainThread::new(button);
    libui::queue_main(|| {
        println("queued");
        press(*pressed.get());
        press(*pressed.get());
    });
    // a thread in the background shows what it worked out
    let status = libui::MainThread::new(label);
    let worker = core::thread::spawn(|| {
        let answer = 6 * 7;
        let here = libui::on_ui_thread();
        libui::queue_main(|| {
            println("from a thread: {} worked out off the event loop: {}", answer, !here);
            println("shown on it: {} label {}", libui::on_ui_thread(), status.get().text());
        });
    });
    libui::timer(150, || -> bool {
        counts.ticks += 1;
        if counts.ticks < 3 {
            return true;
        }
        println("clicks {} label {}", counts.clicks, label.text());
        println("drawn {} cells {} ticks {}", counts.draws > 0, counts.cells > 0, counts.ticks);
        window.destroy();
        model.free();
        libui::quit();
        false
    });
    libui::run();
    worker.join();
    libui::uninit();
    println("done");
}
"#;

const SMOKE_OUTPUT: &str = "title Smoke
entry zażółć gęślą jaźń
spin 7 slider 3 checked true selected 1 progress 40
date 2024-02-29 12:30:15
color 0.25 0.50 0.75 1.00
parent true toplevel true
matrix 11.0 22.0 invertible true
text hello world 11 graphemes 11 bold to 5 weight 700
features Some(1) None liga=1 zero=0
values 5 2 x 0.75
queued
from a thread: 42 worked out off the event loop: true
shown on it: true label clicked 2
clicks 2 label clicked 2
drawn true cells true ticks 3
done
";

/// Runs a program that opens a real window, so it needs a display as well as the toolkit:
/// `cargo test -p ebe-engine --test libui -- --ignored` (under `xvfb-run` where there is no
/// screen).
#[test]
#[ignore = "opens a window; needs a display and Cocoa or the GTK 3 development files"]
fn a_program_drives_its_own_window() {
    let ws = Workspace::with_manifest(&manifest("smoke"), &[("src/main.ebe", SMOKE)]);
    let out = common::run_workspace(&ws);
    assert_eq!(out.stdout, SMOKE_OUTPUT, "stderr: {}", out.stderr);
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
}
