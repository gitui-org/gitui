use std::{
	cell::RefCell,
	path::{Path, PathBuf},
};

use git2::{Repository, RepositoryOpenFlags};

use crate::error::{GixError, Result};

///
pub type RepoPathRef = RefCell<RepoPath>;

///
#[derive(Clone, Debug)]
pub enum RepoPath {
	///
	Path(PathBuf),
	///
	Workdir {
		///
		gitdir: PathBuf,
		///
		workdir: PathBuf,
	},
}

impl RepoPath {
	///
	pub fn gitpath(&self) -> &Path {
		match self {
			Self::Path(p) => p.as_path(),
			Self::Workdir { gitdir, .. } => gitdir.as_path(),
		}
	}

	///
	pub fn workdir(&self) -> Option<&Path> {
		match self {
			Self::Path(_) => None,
			Self::Workdir { workdir, .. } => Some(workdir.as_path()),
		}
	}
}

impl From<PathBuf> for RepoPath {
	fn from(value: PathBuf) -> Self {
		Self::Path(value)
	}
}

impl From<&str> for RepoPath {
	fn from(p: &str) -> Self {
		Self::Path(PathBuf::from(p))
	}
}

pub fn repo(repo_path: &RepoPath) -> Result<Repository> {
	let repo = Repository::open_ext(
		repo_path.gitpath(),
		RepositoryOpenFlags::FROM_ENV,
		Vec::<&Path>::new(),
	)?;

	if let Some(workdir) = repo_path.workdir() {
		repo.set_workdir(workdir, false)?;
	}

	Ok(repo)
}

/// Options for opening a repository with `gix`, per trust level.
///
/// For a repository it only partially trusts (for example one owned by
/// another user), `gix` limits the object store to 32 index slots by
/// default. Every pack takes a slot, so object lookups fail with
/// `InsufficientSlots` once such a repository has more than 32 packs.
/// Size the slots from the repository on disk for both trust levels.
pub fn gix_open_options(
) -> gix::sec::trust::Mapping<gix::open::Options> {
	let mut options =
		gix::sec::trust::Mapping::<gix::open::Options>::default();
	options.reduced = options
		.reduced
		.object_store_slots(gix::odb::store::init::Slots::default());
	options
}

///
pub fn gix_discover(
	path: &Path,
) -> std::result::Result<
	gix::ThreadSafeRepository,
	Box<gix::discover::Error>,
> {
	gix::ThreadSafeRepository::discover_with_environment_overrides_opts(
		path,
		gix::discover::upwards::Options::default(),
		gix_open_options(),
	)
	.map_err(Box::new)
}

pub fn gix_repo(repo_path: &RepoPath) -> Result<gix::Repository> {
	let mut repo: gix::Repository = gix_discover(repo_path.gitpath())
		.map(Into::into)
		.map_err(GixError::from)?;

	if let Some(workdir) = repo_path.workdir() {
		repo.set_workdir(Some(workdir.into()))?;
	}

	Ok(repo)
}

#[cfg(test)]
mod tests {
	use super::gix_open_options;
	use crate::sync::{
		tests::{debug_cmd_print, repo_init, write_commit_file},
		RepoPath,
	};

	#[test]
	fn test_reduced_trust_opens_repo_with_many_packs() {
		let (_td, repo) = repo_init().unwrap();
		let root = repo.workdir().unwrap();
		let repo_path: &RepoPath =
			&root.as_os_str().to_str().unwrap().into();

		// one pack per commit, more than the 32 slots `gix` would
		// otherwise reserve for a repository with reduced trust
		for i in 0..40 {
			write_commit_file(
				&repo,
				"f",
				&i.to_string(),
				&format!("c{i}"),
			);
			debug_cmd_print(repo_path, "git repack -qd");
		}
		let packs = std::fs::read_dir(root.join(".git/objects/pack"))
			.unwrap()
			.filter(|entry| {
				entry.as_ref().unwrap().path().extension()
					== Some("idx".as_ref())
			})
			.count();
		assert!(
			packs > 32,
			"expected more than 32 packs, got {packs}"
		);

		// trust is decided by file ownership, which a test cannot change
		// without root, so open with the reduced-trust options directly
		let gix_repo =
			gix::open_opts(root, gix_open_options().reduced).unwrap();
		let head = gix_repo.head_commit().unwrap();

		assert_eq!(head.message_raw_sloppy(), "c39");
	}
}
