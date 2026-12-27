//! Guards against running out of stack in deeply recursive programs.

use std::cell::Cell;

/// How much stack the evaluator may use before it reports a recursion error.
const LIMIT: usize = 192 << 20;
/// Stack to give the thread that runs the evaluator. The rest is headroom for
/// work that is not checked, such as printing and freeing syntax trees.
pub const THREAD_BYTES: usize = 512 << 20;

thread_local! {
    static BASE: Cell<Option<usize>> = const { Cell::new(None) };
    static MAX: Cell<usize> = const { Cell::new(1 << 20) };
}

fn position() -> usize {
    let marker = 0u8;
    std::hint::black_box(&marker) as *const u8 as usize
}

/// Runs `f` on a thread with a stack large enough for the full limit.
pub fn with_large_stack<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> std::thread::Result<R> {
    std::thread::Builder::new()
        .stack_size(THREAD_BYTES)
        .spawn(|| {
            BASE.with(|b| b.set(Some(position())));
            MAX.with(|m| m.set(LIMIT));
            f()
        })
        .expect("a thread can be started")
        .join()
}

/// Elsewhere only a small limit is safe, counted from the first check.
pub fn exhausted() -> bool {
    let here = position();
    let base = BASE.with(|b| {
        let v = b.get().unwrap_or(here);
        b.set(Some(v));
        v
    });
    base.abs_diff(here) >= MAX.with(Cell::get)
}
