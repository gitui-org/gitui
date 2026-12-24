mod discard_tracked;
mod stage_tracked;

pub use discard_tracked::discard_lines;
pub use stage_tracked::stage_lines;

use super::{
	diff::DiffLinePosition, patches::HunkLines, utils::work_dir,
};
use crate::error::Result;
use git2::{DiffLine, DiffLineType, Repository};
use std::{collections::HashSet, fs::File, io::Read};

const NEWLINE: char = '\n';

/// Rebuilds a file from diff lines and old lines.
///
/// Every line keeps its own terminator, so a missing newline at the end
/// of the file survives the rebuild.
#[derive(Default)]
struct NewFromOldContent {
	lines: Vec<String>,
	old_index: usize,
	hunk_lines_need_cr: bool,
}

impl NewFromOldContent {
	fn add_from_hunk(&mut self, line: &DiffLine) -> Result<()> {
		let mut line = String::from_utf8(line.content().into())?;

		if self.hunk_lines_need_cr && ends_with_bare_lf(&line) {
			line.insert(line.len() - 1, '\r');
		}

		self.lines.push(line);

		Ok(())
	}

	const fn skip_old_line(&mut self) {
		self.old_index += 1;
	}

	fn add_old_line(&mut self, old_lines: &[&str]) {
		if let Some(line) = old_lines.get(self.old_index) {
			self.lines.push((*line).to_string());
			self.old_index += 1;
		}
	}

	fn catchup_to_hunkstart(
		&mut self,
		hunk_start: usize,
		old_lines: &[&str],
	) {
		while hunk_start > self.old_index + 1
			&& self.old_index < old_lines.len()
		{
			self.add_old_line(old_lines);
		}
	}

	fn finish(mut self, old_lines: &[&str]) -> String {
		for line in old_lines.iter().skip(self.old_index) {
			self.lines.push((*line).to_string());
		}

		// A line without a terminator was the last one on its side of
		// the diff. Picking single lines can put more content after it,
		// so it has to be terminated then.
		let eol = if old_lines.iter().any(|l| l.ends_with("\r\n")) {
			"\r\n"
		} else {
			"\n"
		};

		let mut content = String::new();
		for line in self.lines {
			if !content.is_empty() && !content.ends_with(NEWLINE) {
				content.push_str(eol);
			}
			content.push_str(&line);
		}
		content
	}
}

fn ends_with_bare_lf(line: &str) -> bool {
	line.ends_with(NEWLINE) && !line.ends_with("\r\n")
}

/// With `core.autocrlf` the diff has `\n` where the file in the working
/// dir has `\r\n`. `new_lines` has to be that file.
fn diff_dropped_cr(hunks: &[HunkLines], new_lines: &[&str]) -> bool {
	hunks.iter().flat_map(|hunk| &hunk.lines).any(|line| {
		let in_file = line
			.new_lineno()
			.and_then(|n| usize::try_from(n).ok())
			.and_then(|n| new_lines.get(n.checked_sub(1)?));

		in_file.is_some_and(|in_file| {
			in_file.ends_with("\r\n")
				&& line.content().ends_with(b"\n")
				&& !line.content().ends_with(b"\r\n")
		})
	})
}

// this is the heart of the per line discard,stage,unstage. heavily inspired by the great work in
// nodegit: https://github.com/nodegit/nodegit
pub fn apply_selection(
	lines: &[DiffLinePosition],
	hunks: &[HunkLines],
	old_lines: &[&str],
	is_staged: bool,
	reverse: bool,
) -> Result<String> {
	let mut new_content = NewFromOldContent {
		// only when discarding are `old_lines` the working dir file,
		// which is the new side of the diff
		hunk_lines_need_cr: reverse
			&& diff_dropped_cr(hunks, old_lines),
		..NewFromOldContent::default()
	};
	let lines = lines.iter().collect::<HashSet<_>>();

	let added = if reverse {
		DiffLineType::Deletion
	} else {
		DiffLineType::Addition
	};
	let deleted = if reverse {
		DiffLineType::Addition
	} else {
		DiffLineType::Deletion
	};

	let mut first_hunk_encountered = false;
	for hunk in hunks {
		let hunk_start = if is_staged || reverse {
			usize::try_from(hunk.hunk.new_start)?
		} else {
			usize::try_from(hunk.hunk.old_start)?
		};

		if !first_hunk_encountered {
			let any_selection_in_hunk =
				hunk.lines.iter().any(|line| {
					let line: DiffLinePosition = line.into();
					lines.contains(&line)
				});

			first_hunk_encountered = any_selection_in_hunk;
		}

		if first_hunk_encountered {
			new_content.catchup_to_hunkstart(hunk_start, old_lines);

			for hunk_line in &hunk.lines {
				let hunk_line_pos: DiffLinePosition =
					hunk_line.into();
				let selected_line = lines.contains(&hunk_line_pos);

				log::debug!(
					// println!(
					"{} line: {} [{:?} old, {:?} new] -> {}",
					if selected_line { "*" } else { " " },
					hunk_line.origin(),
					hunk_line.old_lineno(),
					hunk_line.new_lineno(),
					String::from_utf8_lossy(hunk_line.content())
						.trim()
				);

				// "\ No newline at end of file" markers are not file
				// content, and more lines can follow them in a hunk.
				if matches!(
					hunk_line.origin_value(),
					DiffLineType::ContextEOFNL
						| DiffLineType::DeleteEOFNL
						| DiffLineType::AddEOFNL
				) {
					continue;
				}

				if (is_staged && !selected_line)
					|| (!is_staged && selected_line)
				{
					if hunk_line.origin_value() == added {
						new_content.add_from_hunk(hunk_line)?;
						if is_staged {
							new_content.skip_old_line();
						}
					} else if hunk_line.origin_value() == deleted {
						if !is_staged {
							new_content.skip_old_line();
						}
					} else {
						new_content.add_old_line(old_lines);
					}
				} else {
					if !is_staged {
						// a line that stays is taken from the file, as
						// the diff can have another line ending for it
						if hunk_line.origin_value() != added {
							new_content.add_old_line(old_lines);
						}
						continue;
					}

					if hunk_line.origin_value() != added {
						new_content.add_from_hunk(hunk_line)?;
					}

					if hunk_line.origin_value() != deleted {
						new_content.skip_old_line();
					}
				}
			}
		}
	}

	Ok(new_content.finish(old_lines))
}

pub fn load_file(
	repo: &Repository,
	file_path: &str,
) -> Result<String> {
	let repo_path = work_dir(repo)?;
	let mut file = File::open(repo_path.join(file_path).as_path())?;
	let mut res = String::new();
	file.read_to_string(&mut res)?;

	Ok(res)
}

#[cfg(test)]
mod tests {
	use super::NewFromOldContent;

	// Regression for #2953: indexing old_lines past its length used to panic
	// in add_old_line / catchup_to_hunkstart when a hunk_start pointed past
	// the end of the working copy. The bounds-checked helpers must stop
	// catching up at end-of-buffer instead of panicking.
	#[test]
	fn catchup_to_hunkstart_past_end_does_not_panic() {
		let old_lines = ["a", "b", "c"];
		let mut content = NewFromOldContent::default();

		content.catchup_to_hunkstart(99, &old_lines);

		assert_eq!(content.old_index, old_lines.len());
		assert_eq!(content.lines, vec!["a", "b", "c"]);
	}

	#[test]
	fn add_old_line_at_end_is_noop() {
		let old_lines = ["only-line"];
		let mut content = NewFromOldContent::default();
		content.add_old_line(&old_lines);
		assert_eq!(content.old_index, 1);

		content.add_old_line(&old_lines);
		assert_eq!(content.old_index, 1);
		assert_eq!(content.lines, vec!["only-line"]);
	}
}
