// Partly ported from Zed's gpui_windows dispatcher (Apache-2.0).
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Arc;
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use gpui::{PlatformDispatcher, Priority, PriorityQueueReceiver, PriorityQueueSender, RunnableVariant};
use parking_lot::Mutex;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::{
    CloseThreadpoolTimer, CreateThreadpoolTimer, PTP_CALLBACK_INSTANCE, PTP_TIMER, SetThreadpoolTimer,
    TP_CALLBACK_ENVIRON_V3, TP_CALLBACK_PRIORITY_HIGH, TP_CALLBACK_PRIORITY_LOW, TP_CALLBACK_PRIORITY_NORMAL,
    TrySubmitThreadpoolCallback,
};

use crate::shared::Shared;

/// Foreground work runs on the overlay's thread, everything else on the Windows thread pool.
pub(crate) struct HookDispatcher {
    main_thread: ThreadId,
    main_sender: PriorityQueueSender<RunnableVariant>,
    main_receiver: Mutex<PriorityQueueReceiver<RunnableVariant>>,
    shared: Arc<Shared>,
}

impl HookDispatcher {
    /// Creates the dispatcher with the calling thread as GPUI's main thread.
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        let (main_sender, main_receiver) = PriorityQueueReceiver::new();
        Self {
            main_thread: thread::current().id(),
            main_sender,
            main_receiver: Mutex::new(main_receiver),
            shared,
        }
    }

    /// Runs queued foreground tasks until the queue drains or `budget` runs out.
    pub(crate) fn run_foreground(&self, budget: Duration) {
        let started = Instant::now();
        while started.elapsed() < budget {
            // The lock is dropped before running, a task may queue another.
            let next = self.main_receiver.lock().try_pop();
            match next {
                Ok(Some(runnable)) => run(runnable),
                _ => break,
            }
        }
    }
}

impl PlatformDispatcher for HookDispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.main_thread
    }

    fn dispatch(&self, runnable: RunnableVariant, priority: Priority) {
        let priority = match priority {
            Priority::High | Priority::RealtimeAudio => TP_CALLBACK_PRIORITY_HIGH,
            Priority::Medium => TP_CALLBACK_PRIORITY_NORMAL,
            Priority::Low => TP_CALLBACK_PRIORITY_LOW,
        };
        let environ = TP_CALLBACK_ENVIRON_V3 {
            Version: 3,
            CallbackPriority: priority,
            Size: size_of::<TP_CALLBACK_ENVIRON_V3>() as u32,
            ..Default::default()
        };
        let context = runnable.into_raw().as_ptr().cast::<c_void>();
        // A callback the pool never runs leaks its runnable, which beats dropping it off-thread.
        if let Err(error) = unsafe { TrySubmitThreadpoolCallback(Some(work_callback), Some(context), Some(&environ)) } {
            log::error!("thread pool refused a task: {error}");
        }
    }

    fn dispatch_on_main_thread(&self, runnable: RunnableVariant, priority: Priority) {
        match self.main_sender.send(priority, runnable) {
            Ok(()) => self.shared.waker.wake(),
            // The receiver is gone and the runnable may be !Send, so it can't be dropped here.
            Err(runnable) => std::mem::forget(runnable),
        }
    }

    fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
        let context = runnable.into_raw().as_ptr().cast::<c_void>();
        let ticks = (duration.as_nanos() / 100).min(i64::MAX as u128) as i64;
        // A negative FILETIME is a relative delay in 100ns ticks.
        let due = (-ticks) as u64;
        let due = FILETIME {
            dwLowDateTime: due as u32,
            dwHighDateTime: (due >> 32) as u32,
        };
        unsafe {
            match CreateThreadpoolTimer(Some(timer_callback), Some(context), None) {
                Ok(timer) => SetThreadpoolTimer(timer, Some(&due), 0, None),
                Err(error) => log::error!("couldn't create a thread pool timer: {error}"),
            }
        }
    }

    fn spawn_realtime(&self, f: Box<dyn FnOnce() + Send>) {
        thread::spawn(f);
    }
}

fn run(runnable: RunnableVariant) {
    let metadata = runnable.metadata();
    gpui::profiler::update_running_task(metadata.spawned, metadata.location);
    runnable.run();
    gpui::profiler::save_task_timing();
}

unsafe extern "system" fn work_callback(_instance: PTP_CALLBACK_INSTANCE, context: *mut c_void) {
    // SAFETY: context came from `into_raw` in `dispatch` and is consumed exactly once.
    let runnable = unsafe { RunnableVariant::from_raw(NonNull::new_unchecked(context.cast())) };
    run(runnable);
}

unsafe extern "system" fn timer_callback(_instance: PTP_CALLBACK_INSTANCE, context: *mut c_void, timer: PTP_TIMER) {
    // SAFETY: context came from `into_raw` in `dispatch_after`, a one-shot timer fires once.
    let runnable = unsafe { RunnableVariant::from_raw(NonNull::new_unchecked(context.cast())) };
    run(runnable);
    unsafe { CloseThreadpoolTimer(timer) };
}
