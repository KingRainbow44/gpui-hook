use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::SystemTime;

use parking_lot::Mutex;
use windows::Win32::System::Diagnostics::Debug::OutputDebugStringW;
use windows::core::HSTRING;

/// Logs to a file beside the DLL and to the debugger, unless the host set its own logger.
struct HookLogger {
    file: Option<Mutex<File>>,
}

static LOGGER: OnceLock<HookLogger> = OnceLock::new();

pub(crate) fn init(path: Option<PathBuf>, append: bool, level: log::LevelFilter) {
    let open = |path: PathBuf| {
        if append { OpenOptions::new().append(true).create(true).open(path) } else { File::create(path) }
    };
    let file = path.and_then(|path| open(path).ok()).map(Mutex::new);
    let logger = LOGGER.get_or_init(|| HookLogger { file });
    if log::set_logger(logger).is_ok() {
        let level = std::env::var("GPUI_HOOK_LOG")
            .ok()
            .and_then(|level| level.parse().ok())
            .unwrap_or(level);
        log::set_max_level(level);
    }
    std::panic::set_hook(Box::new(|info| log::error!("panic: {info}")));
}

impl log::Log for HookLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Info || !is_dependency_noise(metadata.target())
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let elapsed = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|time| time.as_secs_f64() % 86_400.0)
            .unwrap_or_default();
        let line = format!("[{elapsed:>12.3} {:<5} {}] {}\n", record.level(), record.target(), record.args());
        unsafe { OutputDebugStringW(&HSTRING::from(line.as_str())) };
        if let Some(file) = &self.file {
            let _ = file.lock().write_all(line.as_bytes());
        }
    }

    fn flush(&self) {
        if let Some(file) = &self.file {
            let _ = file.lock().flush();
        }
    }
}

/// Is this target one of the rendering crates whose debug logs flood the file?
fn is_dependency_noise(target: &str) -> bool {
    let krate = target.split("::").next().unwrap_or(target);
    krate != "gpui_hook"
        && (krate == "gpui"
            || krate.starts_with("gpui_")
            || krate.starts_with("wgpu")
            || matches!(krate, "naga" | "cosmic_text" | "fontdb"))
}
