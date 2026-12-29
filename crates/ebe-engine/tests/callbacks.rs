//! C calling Ebe: function pointers handed to C, closures behind a `void *data`, tables of
//! function pointers, and the pointer-shaped results C hands back.

mod common;

use common::{Workspace, run_workspace};

const MANIFEST: &str = "[package]\nname = \"app\"\n\n[native]\nsources = [\"native/cb.c\"]\n";

const C_WIDE: &str = r#"
#include <stdlib.h>
#include <string.h>

/* a callback kept with its user data and called later */
static void (*event_fn)(void *sender, void *data);
static void *event_data;
void cb_on_event(void (*f)(void *sender, void *data), void *data) { event_fn = f; event_data = data; }
void cb_fire(void *sender) { event_fn(sender, event_data); }

/* a callback whose result C uses */
int cb_ask(int (*f)(void *data), void *data) { return f(data) * 10 + 1; }

/* a table of functions without user data; C keeps the table's address */
typedef struct Handler Handler;
struct Handler {
    void (*draw)(Handler *, int, double);
    int (*key)(Handler *, int);
};
static Handler *handler;
void cb_set_handler(Handler *h) { handler = h; }
int cb_run_handler(int code) {
    handler->draw(handler, code, code * 0.5);
    return handler->key(handler, code);
}

/* results written through pointers */
void cb_size(int *w, int *h, double *scale) { *w = 640; *h = 480; *scale = 1.5; }
typedef struct { double x; int count; unsigned char flag; double y; } Params;
void cb_fill(Params *p) { p->x = 2.5; p->count += 7; p->flag = 9; p->y = -1.0; }

/* text C allocates and the caller gives back */
static int freed;
char *cb_text(void) { char *s = malloc(16); strcpy(s, "from C"); return s; }
void cb_free_text(char *s) { free(s); freed++; }
int cb_freed(void) { return freed; }
"#;

const EBE_WIDE: &str = r#"
use core::{alloc, dealloc};

struct Handler {
    draw: fn(*Handler, i32, f64),
    key: fn(*Handler, i32) -> i32,
}

struct Params {
    x: f64,
    count: i32,
    flag: u8,
    y: f64,
}

extern "C" {
    fn cb_on_event(f: fn(*u8, *u8), data: *u8);
    fn cb_fire(sender: *u8);
    fn cb_ask(f: fn(*u8) -> i32, data: *u8) -> i32;
    fn cb_set_handler(h: *Handler);
    fn cb_run_handler(code: i32) -> i32;
    fn cb_size(w: *i32, h: *i32, scale: *f64);
    fn cb_fill(p: *Params);
    fn cb_text() -> *u8;
    fn cb_free_text(s: *u8);
    fn cb_freed() -> i32;
    fn strlen(s: *u8) -> usize;
}

/// Move a closure to the heap, where C can keep a pointer to it.
fn box_closure<F>(f: F) -> *u8 {
    unchecked {
        let p = alloc::<F>(1);
        p.write(f);
        p as *u8
    }
}

fn on_event(_sender: *u8, data: *u8) {
    unchecked {
        (*(data as *||))();
    }
}

fn on_ask(data: *u8) -> i32 {
    let yes = unchecked { (*(data as *|| -> bool))() };
    if yes { 1 } else { 0 }
}

/// The table C calls through, followed by what its functions need.
struct Ctx {
    handler: Handler,
    on_key: |i32| -> i32,
    drawn: i32,
    half: f64,
}

fn handler_draw(h: *Handler, code: i32, half: f64) {
    unchecked {
        let ctx = h as *Ctx;
        (*ctx).drawn += code;
        (*ctx).half = half;
    }
}

fn handler_key(h: *Handler, code: i32) -> i32 {
    unchecked { ((*(h as *Ctx)).on_key)(code) }
}

fn main() {
    let mut count = 0;
    let slot = &mut count;
    let data = box_closure(|| { *slot += 1; });
    unchecked {
        cb_on_event(on_event, data);
        cb_fire(null::<u8>());
        cb_fire(null::<u8>());
        let boxed = data as *||;
        boxed.read();
        dealloc(boxed);
    }
    println("fired {}", count);

    let limit = 3;
    let yes = box_closure(|| -> bool { limit > 2 });
    let no = box_closure(|| -> bool { limit > 5 });
    println("ask {} {}", unchecked { cb_ask(on_ask, yes) }, unchecked { cb_ask(on_ask, no) });
    unchecked {
        let yes = yes as *|| -> bool;
        yes.read();
        dealloc(yes);
        let no = no as *|| -> bool;
        no.read();
        dealloc(no);
    }

    let bonus = 1;
    unchecked {
        let ctx = alloc::<Ctx>(1);
        ctx.write(Ctx {
            handler: Handler { draw: handler_draw, key: handler_key },
            on_key: |code| code * 2 + bonus,
            drawn: 0,
            half: 0.0,
        });
        cb_set_handler(ctx as *Handler);
        let key = cb_run_handler(20);
        println("handler {} {} {:.1}", key, (*ctx).drawn, (*ctx).half);
        ctx.read();
        dealloc(ctx);
    }

    let mut w: i32 = 0;
    let mut h: i32 = 0;
    let mut scale: f64 = 0.0;
    unchecked {
        cb_size(&mut w as *i32, &mut h as *i32, &mut scale as *f64);
    }
    println("size {} {} {:.1}", w, h, scale);

    let mut params = Params { x: 0.0, count: 1, flag: 0, y: 0.0 };
    unchecked {
        cb_fill(&mut params as *Params);
    }
    println("params {:.1} {} {} {:.1}", params.x, params.count, params.flag, params.y);

    let text = unchecked {
        let p = cb_text();
        let copy = String::from(str_from_raw(p, strlen(p)));
        cb_free_text(p);
        copy
    };
    println("text {} freed {}", text, unchecked { cb_freed() });
}
"#;

#[test]
fn c_calls_ebe_functions_and_closures() {
    let ws =
        Workspace::with_manifest(MANIFEST, &[("src/main.ebe", EBE_WIDE), ("native/cb.c", C_WIDE)]);
    let out = run_workspace(&ws);
    assert_eq!(
        out.stdout,
        "fired 2\nask 11 1\nhandler 41 20 10.0\nsize 640 480 1.5\nparams 2.5 8 9 -1.0\n\
         text from C freed 1\n",
        "stderr: {}",
        out.stderr
    );
    assert_eq!(out.code, 0);
}

const C_NARROW: &str = r#"
int cb_narrow(signed char (*f)(unsigned char), unsigned char v) { return f(v); }
int cb_short(short (*f)(unsigned short), unsigned short v) { return f(v); }
int cb_flag(_Bool (*f)(int), int v) { return f(v) + 40; }
int cb_widen(signed char v) { return v; }
int cb_two_hundred(void) { return 200; }
"#;

const EBE_NARROW: &str = r#"
extern "C" {
    fn cb_narrow(f: fn(u8) -> i8, v: u8) -> i32;
    fn cb_short(f: fn(u16) -> i16, v: u16) -> i32;
    fn cb_flag(f: fn(i32) -> bool, v: i32) -> i32;
    fn cb_widen(v: i8) -> i32;
    fn cb_two_hundred() -> i32;
}

fn narrow(v: u8) -> i8 {
    v as i8
}

fn short(v: u16) -> i16 {
    v as i16
}

fn is_big(v: i32) -> bool {
    v > 10
}

fn main() {
    unchecked {
        // C reads a narrow result as a whole register: the Ebe function has to widen it
        println("narrow {}", cb_narrow(narrow, 200));
        println("short {}", cb_short(short, 65535));
        println("flag {} {}", cb_flag(is_big, 20), cb_flag(is_big, 5));

        // and a C function reached through an Ebe function pointer expects its narrow
        // arguments widened
        let widen: fn(i8) -> i32 = cb_widen;
        let big = cb_two_hundred();
        println("widen {}", widen(big as i8));
    }
}
"#;

#[test]
fn narrow_integers_are_widened_at_the_c_boundary() {
    let ws = Workspace::with_manifest(
        MANIFEST,
        &[("src/main.ebe", EBE_NARROW), ("native/cb.c", C_NARROW)],
    );
    let out = run_workspace(&ws);
    assert_eq!(
        out.stdout, "narrow -56\nshort -1\nflag 41 40\nwiden -56\n",
        "stderr: {}",
        out.stderr
    );
    assert_eq!(out.code, 0);
}
