//! Forwards the stash crates' `log` records to the app's log, since nothing
//! reads stderr on a phone.

use std::sync::Mutex;

use log::{Level, LevelFilter, Log, Metadata, Record};

use crate::frb_generated::StreamSink;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RustLogLevel {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct RustLogLine {
    pub level: RustLogLevel,
    /// Prefixed with the crate, like `stash_session: failed to ...`.
    pub message: String,
}

static SINK: Mutex<Option<StreamSink<RustLogLine>>> = Mutex::new(None);

struct Forward {}

impl Log for Forward {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= Level::Info && metadata.target().starts_with("stash")
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let level = match record.level() {
            Level::Error => RustLogLevel::Error,
            Level::Warn => RustLogLevel::Warning,
            _ => RustLogLevel::Info,
        };
        let krate = record.target().split("::").next().unwrap_or_default();
        let line = RustLogLine {
            level,
            message: format!("{krate}: {}", record.args()),
        };
        if let Some(sink) = SINK.lock().unwrap().as_ref() {
            let _ = sink.add(line);
        }
    }

    fn flush(&self) {}
}

static FORWARD: Forward = Forward {};

/// Sends the stash crates' info, warnings and errors to `sink`, replacing any
/// earlier one. Lines logged before the first call are dropped.
pub fn rust_log_stream(sink: StreamSink<RustLogLine>) {
    *SINK.lock().unwrap() = Some(sink);
    if log::set_logger(&FORWARD).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
}
