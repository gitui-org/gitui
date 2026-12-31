use anyhow::Result;
use crossbeam_channel::{unbounded, Sender};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use notify_debouncer_mini::{new_debouncer, DebounceEventResult};
use scopetime::scope_time;
use std::{path::Path, thread, time::Duration};

pub struct RepoWatcher {
	receiver: crossbeam_channel::Receiver<()>,
}

impl RepoWatcher {
	pub fn new(workdir: &str) -> Self {
		log::trace!(
			"recommended watcher: {:?}",
			RecommendedWatcher::kind()
		);

		let (tx, rx) = std::sync::mpsc::channel();

		let workdir = workdir.to_string();

		thread::spawn(move || {
			let timeout = Duration::from_secs(2);
			create_watcher(timeout, tx, &workdir);
		});

		let (out_tx, out_rx) = unbounded();

		thread::spawn(move || {
			if let Err(e) = Self::forwarder(&rx, &out_tx) {
				//maybe we need to restart the forwarder now?
				log::error!("notify receive error: {e}");
			}
		});

		Self { receiver: out_rx }
	}

	///
	pub fn receiver(&self) -> crossbeam_channel::Receiver<()> {
		self.receiver.clone()
	}

	fn forwarder(
		receiver: &std::sync::mpsc::Receiver<DebounceEventResult>,
		sender: &Sender<()>,
	) -> Result<()> {
		loop {
			let ev = receiver.recv()?;

			if let Ok(ev) = ev {
				log::debug!("notify events: {}", ev.len());

				for (idx, ev) in ev.iter().enumerate() {
					log::debug!("notify [{idx}]: {ev:?}");
				}

				if !ev.is_empty() {
					sender.send(())?;
				}
			}
		}
	}
}

fn create_watcher(
	timeout: Duration,
	tx: std::sync::mpsc::Sender<DebounceEventResult>,
	workdir: &str,
) {
	scope_time!("create_watcher");

	let mut bouncer = match new_debouncer(timeout, tx) {
		Ok(bouncer) => bouncer,
		Err(e) => {
			log::error!("watch create error: {e}");
			return;
		}
	};

	let path = Path::new(workdir);
	if let Err(e) =
		bouncer.watcher().watch(path, RecursiveMode::Recursive)
	{
		if is_permission_denied(&e) {
			log::warn!(
				"watch permission denied in '{}': {e}; watching accessible directories individually",
				path.display()
			);
			watch_dirs_best_effort(bouncer.watcher(), path);
		} else {
			log::error!("watch error for '{}': {e}", path.display());
		}
	}

	std::mem::forget(bouncer);
}

fn is_permission_denied(err: &notify::Error) -> bool {
	matches!(
		&err.kind,
		notify::ErrorKind::Io(io_err)
			if io_err.kind() == std::io::ErrorKind::PermissionDenied
	)
}

fn watch_dirs_best_effort(watcher: &mut dyn Watcher, dir: &Path) {
	if let Err(e) = watcher.watch(dir, RecursiveMode::NonRecursive) {
		log::warn!(
			"failed to watch directory '{}': {e}",
			dir.display()
		);
		return;
	}

	let entries = match std::fs::read_dir(dir) {
		Ok(entries) => entries,
		Err(e) => {
			log::warn!(
				"failed to read directory '{}': {e}",
				dir.display()
			);
			return;
		}
	};

	for entry in entries {
		let entry = match entry {
			Ok(entry) => entry,
			Err(e) => {
				log::warn!(
					"failed to read directory entry in '{}': {e}",
					dir.display()
				);
				continue;
			}
		};

		let file_type = match entry.file_type() {
			Ok(file_type) => file_type,
			Err(e) => {
				log::warn!(
					"failed to inspect '{}': {e}",
					entry.path().display()
				);
				continue;
			}
		};

		if file_type.is_dir() {
			watch_dirs_best_effort(watcher, &entry.path());
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[cfg(unix)]
	#[test]
	fn create_watcher_ignores_unreadable_dir() {
		use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

		struct RestorePerms(PathBuf);

		impl Drop for RestorePerms {
			fn drop(&mut self) {
				let _ = fs::set_permissions(
					&self.0,
					fs::Permissions::from_mode(0o755),
				);
			}
		}

		let tmp = tempfile::tempdir().expect("create temp directory");
		let unreadable = tmp.path().join("unreadable");
		let readable_a = tmp.path().join("a_readable");
		let readable_z = tmp.path().join("z_readable");

		fs::create_dir(&unreadable)
			.expect("create unreadable directory");
		fs::create_dir(&readable_a)
			.expect("create first readable directory");
		fs::create_dir(&readable_z)
			.expect("create second readable directory");
		fs::set_permissions(
			&unreadable,
			fs::Permissions::from_mode(0o000),
		)
		.expect("remove permissions from unreadable directory");
		let _guard = RestorePerms(unreadable);

		let (tx, rx) = std::sync::mpsc::channel();
		create_watcher(
			Duration::from_millis(100),
			tx,
			tmp.path().to_str().expect("temp path is valid utf-8"),
		);

		for (dir, name) in
			[(&readable_a, "a.txt"), (&readable_z, "z.txt")]
		{
			let target = dir.join(name);
			fs::write(&target, "hello").expect("write test file");

			let mut saw_target = false;
			let deadline =
				std::time::Instant::now() + Duration::from_secs(5);
			while std::time::Instant::now() < deadline {
				let remaining = deadline.saturating_duration_since(
					std::time::Instant::now(),
				);
				match rx.recv_timeout(remaining) {
					Ok(Ok(events))
						if events
							.iter()
							.any(|ev| ev.path == target) =>
					{
						saw_target = true;
						break;
					}
					Ok(_) => {}
					Err(_) => break,
				}
			}

			assert!(
				saw_target,
				"expected watcher event for {}",
				target.display()
			);
		}
	}
}
