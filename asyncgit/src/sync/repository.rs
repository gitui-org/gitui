use std::{
	cell::RefCell,
	path::{Path, PathBuf},
};

use git2::{Repository, RepositoryOpenFlags};

use crate::error::Result;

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

pub(crate) fn ensure_valid_current_dir(repo_path: &RepoPath) {
	if std::env::current_dir().is_ok() {
		return;
	}

	let fallback = repo_path
		.workdir()
		.filter(|p| p.is_absolute())
		.map(Path::to_path_buf)
		.or_else(|| {
			let gitpath = repo_path.gitpath();
			gitpath.is_absolute().then(|| gitpath.to_path_buf())
		})
		.unwrap_or_else(|| PathBuf::from("/"));
	let _ = std::env::set_current_dir(fallback);
}

pub fn gix_repo(repo_path: &RepoPath) -> Result<gix::Repository> {
	ensure_valid_current_dir(repo_path);

	let mut repo: gix::Repository = gix::ThreadSafeRepository::discover_with_environment_overrides(
		repo_path.gitpath(),
	)
	.map(Into::into)?;

	if let Some(workdir) = repo_path.workdir() {
		repo.set_workdir(Some(workdir.into()))?;
	}

	Ok(repo)
}
