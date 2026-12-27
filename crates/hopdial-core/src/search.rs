//! Search while typing, in a list of a hundred thousand names.

use memchr::memmem;

use crate::text;

/// Every name of a list in one text, which is faster to look through than any index is to build.
#[derive(Debug, Default)]
pub struct Index {
    names: String,
    starts: Vec<u32>,
}

impl Index {
    /// Takes the names in the order of the list.
    pub fn new<'name>(names: impl Iterator<Item = &'name str>) -> Self {
        let mut index = Self::default();
        for name in names {
            index
                .starts
                .push(u32::try_from(index.names.len()).unwrap_or(u32::MAX));
            index.names.push_str(&text::fold(name));
            index.names.push('\n');
        }
        index
    }

    fn name(&self, place: usize) -> &str {
        let start = self.starts[place] as usize;
        let end = self
            .starts
            .get(place + 1)
            .map_or(self.names.len(), |next| *next as usize);
        &self.names[start..end - 1]
    }

    /// The places of the names that hold every word, best first: names that begin with what was typed, then names in
    /// which every word begins a word, then the rest. Equal ones keep the order of the list.
    pub fn find(&self, typed: &str) -> Vec<u32> {
        let typed = text::fold(&text::name(typed));
        let words: Vec<&str> = typed.split_whitespace().collect();
        let Some(longest) = words.iter().max_by_key(|word| word.len()) else {
            return Vec::new();
        };
        let mut found: Vec<(u8, u32)> = Vec::new();
        let mut last = usize::MAX;
        for hit in memmem::find_iter(self.names.as_bytes(), longest.as_bytes()) {
            let place = self.starts.partition_point(|start| *start as usize <= hit) - 1;
            if place == last {
                continue;
            }
            last = place;
            let name = self.name(place);
            if !words.iter().all(|word| name.contains(word)) {
                continue;
            }
            let rank = if name == typed {
                0
            } else if name.starts_with(&typed) {
                1
            } else if words.iter().all(|word| begins_a_word(name, word)) {
                2
            } else {
                3
            };
            found.push((rank, u32::try_from(place).unwrap_or(u32::MAX)));
        }
        found.sort_unstable();
        found.into_iter().map(|(_, place)| place).collect()
    }
}

fn begins_a_word(name: &str, word: &str) -> bool {
    name.match_indices(word).any(|(place, _)| {
        name[..place]
            .chars()
            .next_back()
            .is_none_or(|before| !before.is_alphanumeric())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_the_best_first() {
        let index = Index::new(
            [
                "Sport One",
                "One",
                "Everyone",
                "One Sport HD",
                "Télé One",
                "",
            ]
            .into_iter(),
        );
        assert_eq!(index.find("one"), [1, 3, 0, 4, 2]);
        assert_eq!(index.find("sport one"), [0, 3]);
        assert_eq!(index.find("TELE"), [4]);
        assert_eq!(index.find("  "), [0; 0]);
        assert_eq!(index.find("one\n"), [1, 3, 0, 4, 2]);
        assert_eq!(index.find("nothing").len(), 0);
        assert_eq!(Index::default().find("one").len(), 0);
    }
}
