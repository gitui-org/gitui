use super::{utils::work_dir, RepoPath};
use crate::{
	error::{Error, Result},
	sync::repository::repo,
};
use scopetime::scope_time;
use std::{
	fs::{File, OpenOptions},
	io::{Read, Seek, SeekFrom, Write},
	path::Path,
};

static GITIGNORE: &str = ".gitignore";

/// add file or path to root ignore file
pub fn add_to_ignore(
	repo_path: &RepoPath,
	path_to_ignore: &str,
) -> Result<()> {
	scope_time!("add_to_ignore");

	let repo = repo(repo_path)?;

	if Path::new(path_to_ignore).file_name()
		== Path::new(GITIGNORE).file_name()
	{
		return Err(Error::Generic(String::from(
			"cannot ignore gitignore",
		)));
	}

	let ignore_file = work_dir(&repo)?.join(GITIGNORE);

	let optional_newline = ignore_file.exists()
		&& !file_ends_with_newline(&ignore_file)?;

	let mut file = OpenOptions::new()
		.append(true)
		.create(true)
		.open(ignore_file)?;

	writeln!(
		file,
		"{}{}",
		if optional_newline { "\n" } else { "" },
		escape_pattern(path_to_ignore)
	)?;

	Ok(())
}

/// escapes `path` so that git matches it literally when it is used as
/// a pattern in an ignore file
fn escape_pattern(path: &str) -> String {
	let mut pattern = String::with_capacity(path.len() + 1);

	for (i, c) in path.char_indices() {
		let needs_escape = match c {
			'\\' | '[' | '*' | '?' => true,
			// only special at the start of a pattern
			'!' | '#' => i == 0,
			// git strips trailing spaces unless the last is escaped
			' ' => i + 1 == path.len(),
			_ => false,
		};

		if needs_escape {
			pattern.push('\\');
		}
		pattern.push(c);
	}

	pattern
}

fn file_ends_with_newline(file: &Path) -> Result<bool> {
	let mut file = File::open(file)?;
	let size = file.metadata()?.len();

	file.seek(SeekFrom::Start(size.saturating_sub(1)))?;
	let mut last_char = String::with_capacity(1);
	file.read_to_string(&mut last_char)?;

	Ok(last_char == "\n")
}

#[cfg(test)]
mod tests {
	use super::*;
	#[cfg(unix)]
	use crate::sync::status::{get_status, StatusType};
	use crate::sync::{tests::repo_init, utils::repo_write_file};
	use io::BufRead;
	use pretty_assertions::assert_eq;
	use std::{fs::File, io, path::Path};

	#[test]
	fn test_empty() -> Result<()> {
		let ignore_file_path = Path::new(".gitignore");
		let file_path = Path::new("foo.txt");
		let (_td, repo) = repo_init()?;
		let root = repo.path().parent().unwrap();
		let repo_path: &RepoPath =
			&root.as_os_str().to_str().unwrap().into();

		File::create(root.join(file_path))?.write_all(b"test")?;

		assert_eq!(root.join(ignore_file_path).exists(), false);
		add_to_ignore(repo_path, file_path.to_str().unwrap())?;
		assert_eq!(root.join(ignore_file_path).exists(), true);

		Ok(())
	}

	fn read_lines<P>(
		filename: P,
	) -> io::Result<io::Lines<io::BufReader<File>>>
	where
		P: AsRef<Path>,
	{
		let file = File::open(filename)?;
		Ok(io::BufReader::new(file).lines())
	}

	#[test]
	fn test_append() -> Result<()> {
		let ignore_file_path = Path::new(".gitignore");
		let file_path = Path::new("foo.txt");
		let (_td, repo) = repo_init()?;
		let root = repo.path().parent().unwrap();
		let repo_path: &RepoPath =
			&root.as_os_str().to_str().unwrap().into();

		File::create(root.join(file_path))?.write_all(b"test")?;
		File::create(root.join(ignore_file_path))?
			.write_all(b"foo\n")?;

		add_to_ignore(repo_path, file_path.to_str().unwrap())?;

		let mut lines =
			read_lines(root.join(ignore_file_path)).unwrap();
		assert_eq!(&lines.nth(1).unwrap().unwrap(), "foo.txt");

		Ok(())
	}

	#[test]
	fn test_append_no_newline_at_end() -> Result<()> {
		let ignore_file_path = Path::new(".gitignore");
		let file_path = Path::new("foo.txt");
		let (_td, repo) = repo_init()?;
		let root = repo.path().parent().unwrap();
		let repo_path: &RepoPath =
			&root.as_os_str().to_str().unwrap().into();

		File::create(root.join(file_path))?.write_all(b"test")?;
		File::create(root.join(ignore_file_path))?
			.write_all(b"foo")?;

		add_to_ignore(repo_path, file_path.to_str().unwrap())?;

		let mut lines =
			read_lines(root.join(ignore_file_path)).unwrap();
		assert_eq!(&lines.nth(1).unwrap().unwrap(), "foo.txt");

		Ok(())
	}

	#[test]
	fn test_ignore_exclamation_marks() -> Result<()> {
		let (_td, repo) = repo_init()?;
		let root = work_dir(&repo)?;
		let repo_path = root.to_path_buf().into();
		std::fs::create_dir(root.join("!dir"))?;
		repo_write_file(&repo, "!dir/item", "")?;
		repo_write_file(&repo, "!file", "")?;

		for path in ["!file", "!dir", "ordinary", "a!b"] {
			add_to_ignore(&repo_path, path)?;
		}

		assert!(repo.status_should_ignore(Path::new("!file"))?);
		assert!(repo.status_should_ignore(Path::new("!dir/item"))?);
		assert_eq!(
			std::fs::read_to_string(root.join(GITIGNORE))?,
			"\\!file\n\\!dir\nordinary\na!b\n"
		);
		Ok(())
	}

	#[test]
	fn test_escape_pattern() {
		for (path, pattern) in [
			("ordinary", "ordinary"),
			("dir/file.txt", "dir/file.txt"),
			("back\\slash", "back\\\\slash"),
			("#file", "\\#file"),
			("a#b", "a#b"),
			("dir/#file", "dir/#file"),
			("!file", "\\!file"),
			("a!b", "a!b"),
			("sp ", "sp\\ "),
			("sp  ", "sp \\ "),
			(" a b", " a b"),
			("back\\ ", "back\\\\\\ "),
			("[ab]c", "\\[ab]c"),
			("a*b", "a\\*b"),
			("a?b", "a\\?b"),
			("dir/[a]*?", "dir/\\[a]\\*\\?"),
		] {
			assert_eq!(escape_pattern(path), pattern);
		}
	}

	// Windows does not allow most of these file names
	#[cfg(unix)]
	#[test]
	fn test_ignore_special_characters() -> Result<()> {
		let (_td, repo) = repo_init()?;
		let root = work_dir(&repo)?;
		let repo_path = root.to_path_buf().into();

		// without escaping, the entry misses the first name or also
		// ignores the second one
		for (path, other) in [
			("back\\slash", "backslash"),
			("#file", "file"),
			("sp ", "sp"),
			("two  ", "two"),
			("[ab]c", "ac"),
			("a*b", "axxb"),
			("a?b", "axb"),
		] {
			repo_write_file(&repo, path, "")?;
			repo_write_file(&repo, other, "")?;

			add_to_ignore(&repo_path, path)?;

			let untracked: Vec<_> =
				get_status(&repo_path, StatusType::WorkingDir, None)?
					.into_iter()
					.map(|item| item.path)
					.collect();

			assert!(
				!untracked.contains(&path.to_string()),
				"{path:?}"
			);
			assert!(
				untracked.contains(&other.to_string()),
				"{other:?}"
			);
			assert!(repo.status_should_ignore(Path::new(path))?);
			assert!(!repo.status_should_ignore(Path::new(other))?);
		}

		Ok(())
	}

	#[test]
	fn test_ignore_ignore() {
		let ignore_file_path = Path::new(".gitignore");
		let (_td, repo) = repo_init().unwrap();
		let root = repo.path().parent().unwrap();
		let repo_path: &RepoPath =
			&root.as_os_str().to_str().unwrap().into();

		repo_write_file(&repo, ".gitignore", "#foo").unwrap();

		let res = add_to_ignore(repo_path, ".gitignore");
		assert!(res.is_err());

		let lines = read_lines(root.join(ignore_file_path)).unwrap();
		assert_eq!(lines.count(), 1);
	}
}
