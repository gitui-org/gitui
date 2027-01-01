//! Selects the terminal output stream for the TUI.
//!
//! When stdout is captured (e.g. Helix `:insert-output`), `/dev/tty` is used
//! instead so gitui can still render and read keys.

use crossterm::{Command, ExecutableCommand};
#[cfg(unix)]
use std::{
	fs::{File, OpenOptions},
	path::Path,
	process::Stdio,
};
use std::{
	io::{self, IsTerminal, Stdout, Write},
	sync::{Arc, Mutex, MutexGuard, OnceLock},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TerminalTarget {
	Stdout,
	#[cfg(unix)]
	Tty,
}

#[cfg(unix)]
const fn select_target(
	force_tty: bool,
	stdout_is_tty: bool,
) -> TerminalTarget {
	if force_tty || !stdout_is_tty {
		TerminalTarget::Tty
	} else {
		TerminalTarget::Stdout
	}
}

#[cfg(not(unix))]
const fn select_target(
	_force_tty: bool,
	_stdout_is_tty: bool,
) -> TerminalTarget {
	TerminalTarget::Stdout
}

/// The output stream used for the TUI.
pub enum TerminalWriter {
	Stdout(Stdout),
	#[cfg(unix)]
	Tty(File),
}

impl TerminalWriter {
	/// Opens the terminal output stream.
	///
	/// On Unix, uses `/dev/tty` when `force_tty` is set or stdout is not a
	/// terminal, allowing interactive use when stdout is captured.
	pub fn open(force_tty: bool) -> io::Result<Self> {
		#[cfg(not(unix))]
		if force_tty {
			return Err(io::Error::new(
				io::ErrorKind::Unsupported,
				"--tty is only supported on Unix",
			));
		}

		match select_target(force_tty, io::stdout().is_terminal()) {
			TerminalTarget::Stdout => Ok(Self::Stdout(io::stdout())),
			#[cfg(unix)]
			TerminalTarget::Tty => open_tty().map(Self::Tty),
		}
	}
}

impl Write for TerminalWriter {
	fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
		match self {
			Self::Stdout(writer) => writer.write(buf),
			#[cfg(unix)]
			Self::Tty(writer) => writer.write(buf),
		}
	}

	fn flush(&mut self) -> io::Result<()> {
		match self {
			Self::Stdout(writer) => writer.flush(),
			#[cfg(unix)]
			Self::Tty(writer) => writer.flush(),
		}
	}
}

#[cfg(unix)]
fn open_tty() -> io::Result<File> {
	open_tty_at(Path::new("/dev/tty"))
}

#[cfg(unix)]
fn open_tty_at(path: &Path) -> io::Result<File> {
	OpenOptions::new()
		.read(true)
		.write(true)
		.open(path)
		.map_err(|err| {
			io::Error::new(
				err.kind(),
				format!("failed to open {}: {err}", path.display()),
			)
		})
}

/// Shared handle to the active terminal writer for ratatui and crossterm.
#[derive(Clone)]
pub struct SharedTerminalWriter(Arc<Mutex<TerminalWriter>>);

impl Write for SharedTerminalWriter {
	fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
		lock(&self.0).write(buf)
	}

	fn flush(&mut self) -> io::Result<()> {
		lock(&self.0).flush()
	}
}

fn lock(
	writer: &Mutex<TerminalWriter>,
) -> MutexGuard<'_, TerminalWriter> {
	writer
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner)
}

static WRITER: OnceLock<SharedTerminalWriter> = OnceLock::new();

/// Opens and registers the process-wide terminal writer.
pub fn init(force_tty: bool) -> io::Result<SharedTerminalWriter> {
	let writer = SharedTerminalWriter(Arc::new(Mutex::new(
		TerminalWriter::open(force_tty)?,
	)));
	WRITER.set(writer.clone()).map_err(|_| {
		io::Error::other("terminal writer already initialized")
	})?;
	Ok(writer)
}

/// Executes a crossterm command on the active terminal writer.
pub fn execute(command: impl Command) -> io::Result<()> {
	let writer = WRITER.get().ok_or_else(|| {
		io::Error::other("terminal writer not initialized")
	})?;
	lock(&writer.0).execute(command)?;
	Ok(())
}

/// Returns stdio handles attached to `/dev/tty` when the TUI uses it.
#[cfg(unix)]
pub fn tty_stdio() -> io::Result<Option<(Stdio, Stdio, Stdio)>> {
	let Some(writer) = WRITER.get() else {
		return Ok(None);
	};
	let writer = lock(&writer.0);
	match &*writer {
		TerminalWriter::Stdout(_) => Ok(None),
		TerminalWriter::Tty(file) => Ok(Some((
			Stdio::from(file.try_clone()?),
			Stdio::from(file.try_clone()?),
			Stdio::from(file.try_clone()?),
		))),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[cfg(unix)]
	#[test]
	fn select_target_uses_tty_when_forced_or_stdout_captured() {
		assert_eq!(
			select_target(false, true),
			TerminalTarget::Stdout
		);
		assert_eq!(select_target(false, false), TerminalTarget::Tty);
		assert_eq!(select_target(true, true), TerminalTarget::Tty);
		assert_eq!(select_target(true, false), TerminalTarget::Tty);
	}

	#[cfg(not(unix))]
	#[test]
	fn forced_tty_is_unsupported_on_non_unix() {
		assert_eq!(select_target(true, true), TerminalTarget::Stdout);

		let err = match TerminalWriter::open(true) {
			Ok(_) => panic!("expected --tty to fail on non-Unix"),
			Err(err) => err,
		};
		assert_eq!(err.kind(), io::ErrorKind::Unsupported);

		let writer = TerminalWriter::open(false).unwrap();
		assert!(matches!(writer, TerminalWriter::Stdout(_)));
	}

	#[cfg(unix)]
	#[test]
	fn tty_open_error_includes_path() {
		let path = Path::new("/nonexistent/gitui-test-tty");
		let err = open_tty_at(path).unwrap_err();
		let msg = err.to_string();
		assert!(msg.contains("failed to open"));
		assert!(msg.contains(path.to_str().unwrap()));
	}

	#[cfg(unix)]
	#[test]
	fn tty_is_opened_for_writing() {
		let file = tempfile::NamedTempFile::new().unwrap();
		let mut tty = open_tty_at(file.path()).unwrap();
		tty.write_all(b"ok").unwrap();
		assert_eq!(std::fs::read(file.path()).unwrap(), b"ok");
	}
}
