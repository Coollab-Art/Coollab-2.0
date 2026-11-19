/// A column of texts: every text's bytes one after the other, and where each
/// one ends - so a column of a million words is two allocations, and reading
/// one is a slice of it. Made through a [`TextColumnBuilder`] of `&str`s, so
/// its bytes are UTF-8 from the start and a text is read as a `&str` without
/// checking or allocating. CPU only: a shader has no text.
// TODO(Tables) a dictionary encoding (each distinct text once, the column
// its indices), when a profile asks for it.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct TextColumn {
    text: String,
    /// Where each text ends in `text`: the next one starts there.
    ends: Vec<usize>,
}

/// Leaves the texts out: a buffer reaches `{:?}` through pin-mismatch error
/// messages.
impl std::fmt::Debug for TextColumn {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "TextColumn({} texts)", self.len())
    }
}

impl TextColumn {
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// The text at `index`, `None` past the last.
    pub fn get(&self, index: usize) -> Option<&str> {
        let end = *self.ends.get(index)?;
        let start = match index.checked_sub(1) {
            Some(previous) => *self.ends.get(previous)?,
            None => 0,
        };
        self.text.get(start..end)
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        (0..self.len()).filter_map(|index| self.get(index))
    }

    /// Its first `count` texts, all of them when it has fewer.
    pub fn first(&self, count: usize) -> TextColumn {
        let ends: Vec<usize> = self.ends.iter().copied().take(count).collect();
        let end = ends.last().copied().unwrap_or(0);
        TextColumn {
            // Every end is a char boundary: the builder pushes whole `str`s.
            text: self.text.get(..end).unwrap_or_default().to_owned(),
            ends,
        }
    }

    /// What it takes in RAM.
    pub(crate) fn bytes_in_ram(&self) -> u64 {
        (self.text.len() + self.ends.len() * size_of::<usize>()) as u64
    }
}

/// Makes a [`TextColumn`] one text at a time.
#[derive(Debug, Default)]
pub struct TextColumnBuilder {
    column: TextColumn,
}

impl TextColumnBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, text: &str) {
        self.column.text.push_str(text);
        self.column.ends.push(self.column.text.len());
    }

    pub fn build(self) -> TextColumn {
        self.column
    }
}

impl<'a> FromIterator<&'a str> for TextColumn {
    fn from_iter<Texts: IntoIterator<Item = &'a str>>(texts: Texts) -> Self {
        let mut builder = TextColumnBuilder::new();
        for text in texts {
            builder.push(text);
        }
        builder.build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty text and a multi-byte character each end where they should.
    #[test]
    fn each_text_reads_back_as_it_was_pushed() {
        let column: TextColumn = ["star", "", "wärs"].into_iter().collect();
        assert_eq!(column.len(), 3);
        assert_eq!(column.iter().collect::<Vec<_>>(), ["star", "", "wärs"]);
        assert_eq!(column.get(3), None);
    }
}
