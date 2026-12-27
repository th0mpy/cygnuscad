//! Lets a user interface follow a long computation and stop it.

use crate::diag::HardWarning;
use std::cell::RefCell;

/// Gets the finished and the total number of steps. Returns whether to go on.
pub type Hook = Box<dyn FnMut(usize, usize) -> bool>;

thread_local!(static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) });

pub fn set_hook(hook: Option<Hook>) {
    HOOK.with(|h| *h.borrow_mut() = hook);
}

/// Fails if the computation is to be stopped, which the hook knows about.
pub fn step(done: usize, total: usize) -> Result<(), HardWarning> {
    let go_on = HOOK.with(|h| h.borrow_mut().as_mut().is_none_or(|f| f(done, total)));
    if go_on { Ok(()) } else { Err(HardWarning) }
}
