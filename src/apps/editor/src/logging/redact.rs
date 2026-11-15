//! Keeps the user's name out of the log: their home folder reads `~`.

use std::io::Write;
use std::path::PathBuf;

/// A writer whose lines read `~` for the home folder.
pub struct Redacting<W> {
    inner: W,
    redactor: HomeRedactor,
}

impl<W: Write> Redacting<W> {
    pub fn new(inner: W, home: Option<PathBuf>) -> Self {
        Self {
            inner,
            redactor: HomeRedactor::new(home),
        }
    }
}

/// Writes the home folder `~` in a text.
pub struct HomeRedactor {
    /// Every spelling of the home folder a line may hold, longest first.
    homes: Vec<String>,
}

impl HomeRedactor {
    pub fn new(home: Option<PathBuf>) -> Self {
        let mut homes = Vec::new();
        if let Some(home) = home.as_deref().and_then(|home| home.to_str()) {
            let home = home.trim_end_matches(['/', '\\']);
            if !home.is_empty() {
                let backslashed = home.replace('/', "\\");
                homes.push(home.to_owned());
                homes.push(home.replace('\\', "/"));
                // As JSON and `{:?}` write it: a command's arguments, a
                // `PathBuf` debug-printed.
                homes.push(backslashed.replace('\\', "\\\\"));
                homes.push(backslashed);
                homes.sort_by_key(|home| std::cmp::Reverse(home.len()));
                homes.dedup();
            }
        }
        Self { homes }
    }

    /// Ignoring ASCII case, since Windows does (`c:\users\bob` is the same
    /// folder), and only where the name ends: `C:\Users\bobby` is not Bob's.
    pub fn redact(&self, text: &str) -> String {
        let bytes = text.as_bytes();
        let mut out = String::with_capacity(text.len());
        let mut index = 0;
        'scan: while index < bytes.len() {
            for home in &self.homes {
                let end = index + home.len();
                if bytes
                    .get(index..end)
                    .is_some_and(|candidate| candidate.eq_ignore_ascii_case(home.as_bytes()))
                    && ends_a_name(bytes.get(end))
                {
                    out.push('~');
                    index = end;
                    continue 'scan;
                }
            }
            // A match starts and ends on a character boundary, so `index`
            // is always on one.
            let Some(character) = text[index..].chars().next() else {
                break;
            };
            out.push(character);
            index += character.len_utf8();
        }
        out
    }
}

/// Whether a folder's name can end before this byte. A dot does end it, so
/// a home path at the end of a sentence is still redacted - and a `bob.old`
/// folder beside it is too, which leaks nothing.
fn ends_a_name(next: Option<&u8>) -> bool {
    next.is_none_or(|next| !(next.is_ascii_alphanumeric() || b"_-".contains(next) || *next >= 0x80))
}

impl<W: Write> Write for Redacting<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.redactor.homes.is_empty() {
            return self.inner.write(buf);
        }
        // A line is written whole, so a home folder never straddles two
        // writes; a non-UTF-8 line is left as it is.
        match std::str::from_utf8(buf) {
            Ok(text) => {
                let redacted = self.redactor.redact(text);
                self.inner.write_all(redacted.as_bytes())?;
                Ok(buf.len())
            }
            Err(_) => self.inner.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn redact(home: &str, text: &str) -> String {
        HomeRedactor::new(Some(PathBuf::from(home))).redact(text)
    }

    #[test]
    fn the_home_folder_reads_as_a_tilde_whichever_way_it_is_spelled() {
        let home = r"C:\Users\bob";
        assert_eq!(
            redact(home, r"saved C:\Users\bob\a.png and C:/Users/bob/b.png"),
            r"saved ~\a.png and ~/b.png"
        );
        // A command's arguments, as JSON, and a path as `{:?}` prints it.
        assert_eq!(
            redact(home, r#"{"path":"C:\\Users\\bob\\a.png"}"#),
            r#"{"path":"~\\a.png"}"#
        );
        assert_eq!(redact(home, r"c:\users\BOB\a.png"), r"~\a.png");
        assert_eq!(redact(home, r#"at "C:\Users\bob""#), r#"at "~""#);
    }

    #[test]
    fn another_user_whose_name_starts_the_same_is_left_alone() {
        let home = r"C:\Users\bob";
        assert_eq!(
            redact(home, r"C:\Users\bobby\a.png"),
            r"C:\Users\bobby\a.png"
        );
        assert_eq!(redact(home, r"saved in C:\Users\bob."), r"saved in ~.");
        assert_eq!(redact("/home/bob", "/home/bobé/a"), "/home/bobé/a");
    }

    #[test]
    fn text_around_is_untouched() {
        assert_eq!(redact("/home/bob", "é /home/bob/ü"), "é ~/ü");
    }

    #[test]
    fn no_home_means_no_change() {
        let mut out = Vec::new();
        Redacting::new(&mut out, None).write_all(b"x").unwrap();
        assert_eq!(out, b"x");
    }
}
