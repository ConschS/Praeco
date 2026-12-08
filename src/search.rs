//! Literal, case-insensitive search with byte ranges in the original UTF-8 text.
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub row: usize,
    pub range: Range<usize>,
}

pub fn ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    // Lowercasing can expand a character (İ -> i + combining dot). Map every
    // folded byte back to a whole original character so highlights remain valid.
    let mut folded = String::new();
    let mut original = Vec::new();
    for (start, ch) in text.char_indices() {
        let lower = ch.to_lowercase().collect::<String>();
        original.extend(std::iter::repeat_n(
            start..start + ch.len_utf8(),
            lower.len(),
        ));
        folded.push_str(&lower);
    }
    let query = query.to_lowercase();
    let mut found: Vec<Range<usize>> = Vec::new();
    for (start, matched) in folded.match_indices(&query) {
        let range = original[start].start..original[start + matched.len() - 1].end;
        if let Some(last) = found.last_mut()
            && range.start < last.end
        {
            last.end = last.end.max(range.end);
        } else {
            found.push(range);
        }
    }
    found
}

pub fn matches<'a>(lines: impl IntoIterator<Item = &'a str>, query: &str) -> Vec<Match> {
    lines
        .into_iter()
        .enumerate()
        .flat_map(|(row, text)| {
            ranges(text, query)
                .into_iter()
                .map(move |range| Match { row, range })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_unicode_matches_keep_original_byte_offsets() {
        assert_eq!(ranges("Cat cat CAT", "cat"), vec![0..3, 4..7, 8..11]);
        assert_eq!(ranges("日本 Café CAFÉ", "café"), vec![7..12, 13..18]);
        assert_eq!(ranges("İ i", "i"), vec![0..2, 3..4]);
        assert_eq!(ranges("a.b axb", "."), vec![1..2]);
        assert!(ranges("abc", "").is_empty());
        assert!(ranges("", "x").is_empty());
    }
}
