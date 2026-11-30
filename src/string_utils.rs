use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

///
pub fn trim_length_left(s: &str, width: usize) -> &str {
	let len = s.len();
	if len > width {
		for i in len - width..len {
			if s.is_char_boundary(i) {
				return &s[i..];
			}
		}
	}

	s
}

pub fn tabs_to_spaces(input: String) -> String {
	const TAB_WIDTH: usize = 8;

	if !input.contains('\t') {
		return input;
	}

	let mut output = String::with_capacity(input.len());
	let mut column = 0;

	for grapheme in input.graphemes(true) {
		match grapheme {
			"\t" => {
				let spaces = TAB_WIDTH - column % TAB_WIDTH;
				output.extend(std::iter::repeat_n(' ', spaces));
				column += spaces;
			}
			"\n" => {
				output.push('\n');
				column = 0;
			}
			_ => {
				output.push_str(grapheme);
				column += grapheme.width();
			}
		}
	}

	output
}

/// This function will return a str slice which start at specified offset.
/// As src is a unicode str, start offset has to be calculated with each character.
pub fn trim_offset(src: &str, mut offset: usize) -> &str {
	let mut start = 0;
	for c in UnicodeSegmentation::graphemes(src, true) {
		let w = c.width();
		if w <= offset {
			offset -= w;
			start += c.len();
		} else {
			break;
		}
	}
	&src[start..]
}

#[cfg(test)]
mod test {
	use pretty_assertions::assert_eq;

	use crate::string_utils::{tabs_to_spaces, trim_length_left};

	#[test]
	fn test_trim() {
		assert_eq!(trim_length_left("👍foo", 3), "foo");
		assert_eq!(trim_length_left("👍foo", 4), "foo");
	}

	#[test]
	fn test_tabs_to_spaces_uses_tab_stops() {
		assert_eq!(tabs_to_spaces("\tfoo".to_owned()), "        foo");
		assert_eq!(
			tabs_to_spaces("1234\tfoo".to_owned()),
			"1234    foo"
		);
		assert_eq!(
			tabs_to_spaces("12345678\tfoo".to_owned()),
			"12345678        foo"
		);
		assert_eq!(
			tabs_to_spaces("界\tfoo".to_owned()),
			"界      foo"
		);
		assert_eq!(
			tabs_to_spaces("\t\n\tfoo".to_owned()),
			"        \n        foo"
		);
		assert_eq!(tabs_to_spaces("no tabs".to_owned()), "no tabs");
	}
}
