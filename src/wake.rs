use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

type WakeFn = Box<dyn Fn() + Send + Sync>;

static GLOBAL_WAKE: OnceLock<WakeFn> = OnceLock::new();
static WAKE_PENDING: AtomicBool = AtomicBool::new(false);

pub fn install_global_wake(f: impl Fn() + Send + Sync + 'static) {
    let _ = GLOBAL_WAKE.set(Box::new(f));
}

pub fn clear_pending() {
    WAKE_PENDING.store(false, Ordering::Release);
}

#[derive(Clone, Copy)]
pub struct WakeHandle;

impl WakeHandle {
    pub fn new() -> Self {
        Self
    }

    pub fn wake(&self) {
        if !WAKE_PENDING.swap(true, Ordering::AcqRel) {
            if let Some(f) = GLOBAL_WAKE.get() {
                f();
            }
        }
    }
}
