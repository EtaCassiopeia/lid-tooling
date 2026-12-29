//! The line ending of a file being edited, so an edit keeps it.

/// How a file ends its lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineEnding {
    Lf,
    CrLf,
}

impl LineEnding {
    /// The ending a line added to `text` gets: CRLF when `text` has any.
    pub(crate) fn of(text: &str) -> Self {
        if text.contains("\r\n") {
            Self::CrLf
        } else {
            Self::Lf
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
        }
    }

    /// `text` with every line ending in this one.
    pub(crate) fn convert(self, text: &str) -> String {
        let lf = text.replace("\r\n", "\n");
        match self {
            Self::Lf => lf,
            Self::CrLf => lf.replace('\n', "\r\n"),
        }
    }
}

/// `text` with the content of its 0-based line `idx` replaced by `new`, which
/// has no line ending. Every other byte stays, that line's ending included.
pub(crate) fn replace_line(text: &str, idx: usize, new: &str) -> String {
    let mut out = String::with_capacity(text.len() + new.len());
    for (i, line) in text.split_inclusive('\n').enumerate() {
        if i == idx {
            let content = line
                .strip_suffix('\n')
                .map_or(line, |l| l.strip_suffix('\r').unwrap_or(l));
            out.push_str(new);
            out.push_str(&line[content.len()..]);
        } else {
            out.push_str(line);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ending_is_crlf_when_the_text_has_any() {
        assert_eq!(LineEnding::of(""), LineEnding::Lf);
        assert_eq!(LineEnding::of("a\nb\n"), LineEnding::Lf);
        assert_eq!(LineEnding::of("a\rb"), LineEnding::Lf);
        assert_eq!(LineEnding::of("a\r\nb\r\n"), LineEnding::CrLf);
        assert_eq!(LineEnding::of("a\nb\r\nc\n"), LineEnding::CrLf);
    }

    #[test]
    fn convert_gives_every_line_the_ending() {
        assert_eq!(LineEnding::Lf.convert("a\r\nb\nc"), "a\nb\nc");
        assert_eq!(LineEnding::CrLf.convert("a\r\nb\nc"), "a\r\nb\r\nc");
    }

    #[test]
    fn replace_line_changes_only_the_content_of_that_line() {
        let text = "a\nb\r\nc";
        assert_eq!(replace_line(text, 0, "X"), "X\nb\r\nc");
        assert_eq!(replace_line(text, 1, "X"), "a\nX\r\nc");
        assert_eq!(replace_line(text, 2, "X"), "a\nb\r\nX");
    }
}
