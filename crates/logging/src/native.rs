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
