//! Internal compiler errors: a panic in the compiler becomes an error that says where it
//! happened and what the compiler was doing, instead of taking the daemon or the editor's
//! language server with it.
//!
//! A panic hook records the message, the place in the compiler and the context set by
//! [`enter`] on the panicking thread; [`catch`] turns the unwinding into an [`Ice`]. A result
//! computed while a panic was caught is *tainted* ([`tainted`]): it is kept in memory but
//! never written to the persistent cache, so a compiler with the bug fixed does not read it
//! back.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Once;

/// A panic in the compiler, caught.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ice {
    /// What the panic said.
    pub message: String,
    /// Where in the compiler it happened: `crates/ebe-sema/src/check.rs:120:9`.
    pub location: Option<String>,
    /// What the compiler was doing: `checking src/main.ebe`.
    pub context: Option<String>,
}

impl fmt::Display for Ice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("internal compiler error")?;
        if let Some(context) = &self.context {
            write!(f, " while {context}")?;
        }
        write!(f, ": {}", self.message)?;
        if let Some(location) = &self.location {
            write!(f, " (at {location})")?;
        }
        Ok(())
    }
}

thread_local! {
    /// What this thread is doing, innermost last.
    static CONTEXT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The last panic on this thread, as the hook saw it.
    static LAST: RefCell<Option<Ice>> = const { RefCell::new(None) };
    /// A panic was caught since the innermost `tainted` began.
    static CAUGHT: Cell<bool> = const { Cell::new(false) };
}

/// Install the hook that records panics, once per process. The hook that was there before
/// still runs, so the panic is printed as usual (into the daemon's log, for a daemon).
pub fn install_hook() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            let ice = Ice {
                message: payload_text(info.payload()),
                location: info
                    .location()
                    .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())),
                context: CONTEXT.try_with(|c| c.borrow().last().cloned()).ok().flatten(),
            };
            let _ = LAST.try_with(|last| *last.borrow_mut() = Some(ice));
            previous(info);
        }));
    });
}

fn payload_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .or_else(|| payload.downcast_ref::<Ice>().map(|ice| ice.message.clone()))
        .unwrap_or_else(|| "the compiler panicked".to_string())
}

/// Says what the compiler is doing on this thread until it is dropped.
pub struct Context {
    _not_send: std::marker::PhantomData<*const ()>,
}

/// Say what the compiler is doing on this thread, for an internal error that happens before
/// the returned guard is dropped.
pub fn enter(context: impl Into<String>) -> Context {
    CONTEXT.with(|c| c.borrow_mut().push(context.into()));
    Context { _not_send: std::marker::PhantomData }
}

impl Drop for Context {
    fn drop(&mut self) {
        let _ = CONTEXT.try_with(|c| c.borrow_mut().pop());
    }
}

/// Run `f`, turning a panic in it into an [`Ice`].
pub fn catch<T>(f: impl FnOnce() -> T) -> Result<T, Ice> {
    let depth = CONTEXT.with(|c| c.borrow().len());
    LAST.with(|last| last.borrow_mut().take());
    match panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(value) => Ok(value),
        Err(payload) => {
            // the guards inside `f` were dropped while unwinding; this keeps the stack right
            // even for a guard that was leaked
            CONTEXT.with(|c| c.borrow_mut().truncate(depth));
            CAUGHT.with(|caught| caught.set(true));
            let recorded = LAST.with(|last| last.borrow_mut().take());
            Err(match payload.downcast::<Ice>() {
                // re-raised by `rethrow` from another thread, already complete
                Ok(ice) => *ice,
                Err(payload) => recorded.unwrap_or_else(|| Ice {
                    message: payload_text(payload.as_ref()),
                    location: None,
                    context: CONTEXT.with(|c| c.borrow().last().cloned()),
                }),
            })
        }
    }
}

/// Continue unwinding with an [`Ice`] caught on another thread, keeping what it says.
pub fn rethrow(ice: Ice) -> ! {
    panic::resume_unwind(Box::new(ice))
}

/// Run `f` and say whether an internal error was caught while it ran. What a tainted
/// computation made must not be stored in the persistent cache.
pub fn tainted<T>(f: impl FnOnce() -> T) -> (T, bool) {
    let outer = CAUGHT.with(|caught| caught.replace(false));
    let value = f();
    let inner = CAUGHT.with(|caught| caught.replace(outer));
    if inner {
        CAUGHT.with(|caught| caught.set(true));
    }
    (value, inner)
}

/// Mark what is being computed as made from the result of an internal error, so that it is
/// not stored either.
pub fn taint() {
    CAUGHT.with(|caught| caught.set(true));
}

/// An internal error made to order, for the tests of what happens after one. `EBE_TEST_PANIC`
/// names a stage and a file, `check:src/main.ebe`, and that stage panics on that file. Only
/// in builds with debug assertions.
pub fn inject(stage: &str, key: &str) {
    if cfg!(debug_assertions)
        && let Ok(wanted) = std::env::var("EBE_TEST_PANIC")
        && wanted.split_once(':').is_some_and(|(s, k)| s == stage && key.ends_with(k))
    {
        panic!("injected by EBE_TEST_PANIC={wanted}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_becomes_an_error_with_its_context() {
        install_hook();
        let ice = catch(|| {
            let _doing = enter("checking src/main.ebe");
            panic!("no type for {}", 7);
        })
        .unwrap_err();
        assert_eq!(ice.message, "no type for 7");
        assert_eq!(ice.context.as_deref(), Some("checking src/main.ebe"));
        assert!(ice.location.as_deref().is_some_and(|l| l.contains("ice.rs")), "{ice:?}");
        assert!(ice.to_string().starts_with(
            "internal compiler error while checking src/main.ebe: no type for 7 (at "
        ));
        // the context is gone with the guard
        assert_eq!(CONTEXT.with(|c| c.borrow().len()), 0);
        assert_eq!(catch(|| 3), Ok(3));
    }

    #[test]
    fn a_caught_panic_taints_what_contains_it() {
        install_hook();
        let ((), clean) = tainted(|| ());
        assert!(!clean);
        let (inner, outer) = tainted(|| {
            let (_, inner) = tainted(|| catch(|| panic!("x")).is_err());
            inner
        });
        assert!(inner && outer);
        let ((), after) = tainted(|| ());
        assert!(!after);
    }

    #[test]
    fn an_error_from_another_thread_keeps_what_it_says() {
        install_hook();
        let ice =
            Ice { message: "m".into(), location: Some("l".into()), context: Some("c".into()) };
        let again = catch(|| rethrow(ice.clone())).unwrap_err();
        assert_eq!(again, ice);
    }
}
