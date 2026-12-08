//! Cacheable visual lines with usize indexing, independent of widget scroll limits.
use ratatui::{style::Style, text::Line};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub fn wrap_line(text: &str, width: u16, style: Style, output: &mut Vec<Line<'static>>) {
    if width == 0 {
        return;
    }
    let width = usize::from(width);
    let text = text.replace('\t', "    ");
    let mut line = String::new();
    let mut used = 0;
    for token in text.split_inclusive(char::is_whitespace) {
        let word_width = UnicodeWidthStr::width(token.trim_end_matches(char::is_whitespace));
        if used > 0 && word_width > 0 && used + word_width > width {
            output.push(Line::styled(std::mem::take(&mut line), style));
            used = 0;
        }
        for grapheme in token.graphemes(true) {
            let size = UnicodeWidthStr::width(grapheme);
            if used + size > width {
                if !line.is_empty() {
                    output.push(Line::styled(std::mem::take(&mut line), style));
                }
                used = 0;
                // Do not manufacture whitespace-only rows at a wrap boundary.
                if grapheme.chars().all(char::is_whitespace) {
                    continue;
                }
            }
            // A grapheme wider than the viewport cannot be drawn; avoid loops.
            if size > width {
                continue;
            }
            line.push_str(grapheme);
            used += size;
        }
    }
    if !line.is_empty() || text.is_empty() {
        output.push(Line::styled(line, style));
    }
}

pub fn plain(text: &str, width: u16, style: Style) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for line in text.lines() {
        wrap_line(line, width, style, &mut lines);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wraps_words_unicode_long_urls_and_indented_code() {
        for text in [
            "one two three four",
            "日本語 雨 café",
            "👨‍👩‍👧‍👦a e\u{301} abc",
            "x".repeat(100).as_str(),
            "    indented code",
        ] {
            let lines = plain(text, 10, Style::default());
            assert!(lines.iter().all(|line| line.width() <= 10));
            let joined = lines
                .iter()
                .flat_map(|line| line.spans.iter())
                .map(|span| span.content.as_ref())
                .collect::<String>();
            assert_eq!(
                joined.split_whitespace().collect::<String>(),
                text.split_whitespace().collect::<String>()
            );
        }
    }
}
