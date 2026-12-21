use std::io::{self, Write as _};
use std::path::PathBuf;

use crate::{FlushOutcome, InstallError, Level, Sink};

pub struct NativeSink {
    file: Option<crate::file::FileSink>,
}

impl NativeSink {
    pub fn new(path: Option<PathBuf>) -> Result<Self, InstallError> {
        let file = path.map(crate::file::FileSink::new).transpose()?;
        Ok(Self { file })
    }
}

impl Sink for NativeSink {
    fn emit(&self, _level: Level, line: String) {
        write_console(&line);
        if let Some(file) = &self.file {
            file.send(line);
        }
    }

    fn emit_crash(&self, _level: Level, line: &str) {
        write_console(line);
        if let Some(file) = &self.file {
            file.append_synchronously(line);
        }
    }

    fn flush(&self) -> FlushOutcome {
        self.file
            .as_ref()
            .map_or(FlushOutcome::NoSink, crate::file::FileSink::flush)
    }
}

fn write_console(line: &str) {
    let stderr = io::stderr();
    let mut out = stderr.lock();
    let _ = out.write_all(line.as_bytes());
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::NativeSink;
    use crate::{FlushOutcome, InstallError, Sink};

    #[test]
    fn unopenable_file_reports_its_path() {
        let path = PathBuf::from("/proc/tinybrowser-cannot-exist/log");
        let sink = NativeSink::new(Some(path.clone()));
        assert!(matches!(
            sink,
            Err(InstallError::Open { path: failed, .. }) if failed == path
        ));
    }

    #[test]
    fn a_fileless_logger_flushes_as_no_sink() {
        let sink = NativeSink::new(None).expect("sink");
        assert_eq!(sink.flush(), FlushOutcome::NoSink);
    }
}
