//! Baked serif lettering with pixel-accurate, half-cell shadow compositing.
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

// Rasterized from Noto Serif Bold; two vertical pixels per terminal cell.
// Keep all rows the same width so the letterforms share a single baseline.
pub(super) const WORDMARK: [&str; 4] = [
    "▀██▀█▄ ▀██▀█▄    ██▄   ▀█▀▀▀   ▄▀▀█▄  ▄█▀▀█▄",
    " ██ ██  ██ ██   ▄▀██    █▄▄▄  ██     ██   ██",
    " ██▀▀   ██▀█    █▄▄██   █     ██     ██   ██",
    "▄██▄   ▄██ ▀█▄ ██  ██▄ ▄█▄▄▄█  ▀█▄▄▀  ▀█▄▄█▀",
];
pub const WIDTH: u16 = 45;
pub const HEIGHT: u16 = 6;
// Reference-inspired brick red and aged copper, with restrained warm highlights.
// Lower green shifts orange toward red; low blue avoids a pink cast.
pub const FACE_COLORS: [Color; 8] = [
    Color::Rgb(145, 54, 22),
    Color::Rgb(160, 65, 25),
    Color::Rgb(173, 72, 29),
    Color::Rgb(181, 84, 37),
    Color::Rgb(189, 98, 53),
    Color::Rgb(192, 113, 64),
    Color::Rgb(194, 135, 76),
    Color::Rgb(198, 154, 99),
];
pub const SHADOW: Color = Color::Rgb(87, 34, 16);

fn shade_index(row: usize, column: usize) -> usize {
    const LETTER_STARTS: [usize; 6] = [0, 7, 14, 22, 29, 37];
    const FACETS: [[usize; 7]; 4] = [
        [2, 3, 4, 5, 6, 7, 7],
        [1, 2, 3, 4, 5, 6, 7],
        [0, 1, 2, 3, 4, 5, 6],
        [2, 3, 4, 5, 6, 7, 7],
    ];
    let start = LETTER_STARTS
        .iter()
        .rev()
        .find(|&&start| start <= column)
        .unwrap();
    // Subtle light on the right edges and serifs, without bright color bands.
    FACETS[row][(column - start).min(6)]
}

fn pixel_mask(glyph: char) -> u8 {
    match glyph {
        '▀' => 1,
        '▄' => 2,
        '█' => 3,
        _ => 0,
    }
}

fn mask_at(face: &[Vec<char>], row: usize, column: usize) -> u8 {
    face.get(row)
        .and_then(|line| line.get(column))
        .map_or(0, |&glyph| pixel_mask(glyph))
}

fn shadow_mask(face: &[Vec<char>], row: usize, column: usize) -> u8 {
    let Some(source_column) = column.checked_sub(1) else {
        return 0;
    };
    // One column right, one pixel (half a text row) down.
    let lower = (mask_at(face, row, source_column) & 1) << 1;
    let upper = row
        .checked_sub(1)
        .map_or(0, |y| (mask_at(face, y, source_column) & 2) >> 1);
    upper | lower
}

fn compose_halves(upper: Option<Color>, lower: Option<Color>) -> (char, Style) {
    match (upper, lower) {
        (Some(top), Some(bottom)) if top == bottom => ('█', Style::default().fg(top)),
        // Both halves are occupied: use the two terminal colors to encode them.
        // Never set a background color when either half should be transparent.
        (Some(top), Some(bottom)) => ('▀', Style::default().fg(top).bg(bottom)),
        (Some(top), None) => ('▀', Style::default().fg(top)),
        (None, Some(bottom)) => ('▄', Style::default().fg(bottom)),
        (None, None) => (' ', Style::default()),
    }
}

pub fn draw(frame: &mut Frame, area: Rect, title_style: Style) {
    frame.render_widget(Paragraph::new(lines(area, title_style)), area);
}

pub fn lines(area: Rect, title_style: Style) -> Vec<Line<'static>> {
    if area.height < HEIGHT || area.width < WIDTH {
        return vec![Line::styled("Praeco", title_style).centered()];
    }
    let face = WORDMARK.map(|row| row.chars().collect::<Vec<_>>());
    let mut lines = (0..=face.len())
        .map(|row| {
            let spans = (0..WIDTH as usize)
                .map(|column| {
                    let front = mask_at(&face, row, column);
                    let shadow = shadow_mask(&face, row, column);
                    let half_color = |bit| {
                        if front & bit != 0 {
                            Some(FACE_COLORS[shade_index(row, column)])
                        } else if shadow & bit != 0 {
                            Some(SHADOW)
                        } else {
                            None
                        }
                    };
                    let (glyph, style) = compose_halves(half_color(1), half_color(2));
                    Span::styled(glyph.to_string(), style)
                })
                .collect::<Vec<_>>();
            Line::from(spans).centered()
        })
        .collect::<Vec<_>>();
    lines.push(Line::default());
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend, buffer::Cell, style::Modifier};

    fn observed_halves(cell: &Cell) -> [Option<Color>; 2] {
        let color = |value| (value != Color::Reset).then_some(value);
        let fg = color(cell.fg);
        let bg = color(cell.bg);
        match cell.symbol() {
            "▀" => [fg, bg],
            "▄" => [bg, fg],
            "█" => [fg, fg],
            " " => [bg, bg],
            unexpected => panic!("unexpected logo glyph: {unexpected}"),
        }
    }

    #[test]
    fn every_rendered_pixel_matches_the_face_or_its_translated_shadow() {
        assert!(
            WORDMARK
                .iter()
                .all(|row| row.chars().count() == (WIDTH - 1) as usize)
        );
        let face = WORDMARK.map(|line| line.chars().collect::<Vec<_>>());
        // Independent pixel-space oracle, rather than reusing the compositor's masks.
        let occupied = |x: usize, y: usize| match face.get(y / 2).and_then(|line| line.get(x)) {
            Some('█') => true,
            Some('▀') => y.is_multiple_of(2),
            Some('▄') => y % 2 == 1,
            _ => false,
        };
        for width in [45, 50, 80, 101] {
            let mut terminal = Terminal::new(TestBackend::new(width, HEIGHT)).unwrap();
            terminal
                .draw(|frame| draw(frame, frame.area(), Style::default().bold()))
                .unwrap();
            let buffer = terminal.backend().buffer();
            let start = (width - WIDTH).div_ceil(2);
            for row in 0..HEIGHT as usize {
                for column in 0..WIDTH as usize {
                    let cell = &buffer[(start + column as u16, row as u16)];
                    let actual = observed_halves(cell);
                    for (half, observed) in actual.iter().enumerate() {
                        let y = row * 2 + half;
                        let expected = if occupied(column, y) {
                            Some(FACE_COLORS[shade_index(row, column)])
                        } else if column > 0 && y > 0 && occupied(column - 1, y - 1) {
                            Some(SHADOW)
                        } else {
                            None
                        };
                        assert_eq!(
                            *observed, expected,
                            "pixel ({column}, {y}) at width {width}"
                        );
                    }
                    if cell.bg != Color::Reset {
                        assert!(
                            actual.iter().all(Option::is_some),
                            "background color must never cover a transparent half"
                        );
                    }
                    assert!(!cell.modifier.intersects(Modifier::BOLD | Modifier::DIM));
                }
            }
            for column in 0..width {
                if column < start || column >= start + WIDTH {
                    for row in 0..HEIGHT {
                        assert_eq!(observed_halves(&buffer[(column, row)]), [None, None]);
                    }
                }
                assert_eq!(observed_halves(&buffer[(column, HEIGHT - 1)]), [None, None]);
            }
        }
    }

    #[test]
    fn e_crossbars_keep_the_shadow_in_the_other_half_of_the_cell() {
        let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
        terminal
            .draw(|frame| draw(frame, frame.area(), Style::default()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(
            observed_halves(&buffer[(25, 0)]),
            [Some(FACE_COLORS[shade_index(0, 25)]), Some(SHADOW)]
        );
        assert_eq!(
            observed_halves(&buffer[(25, 1)]),
            [Some(SHADOW), Some(FACE_COLORS[shade_index(1, 25)])]
        );
        // The baseline shadow is only a half-row tall, never a full band.
        for column in 0..WIDTH {
            assert_eq!(observed_halves(&buffer[(column, 4)])[1], None);
        }
    }

    #[test]
    fn shadow_moves_half_blocks_by_exactly_one_vertical_pixel() {
        let face = vec![vec!['▀'], vec!['▄'], vec!['█']];
        assert_eq!(shadow_mask(&face, 0, 1), 2);
        assert_eq!(shadow_mask(&face, 1, 1), 0);
        assert_eq!(shadow_mask(&face, 2, 1), 3);
        assert_eq!(shadow_mask(&face, 3, 1), 1);
        assert_eq!(shadow_mask(&face, 0, 0), 0);
    }

    #[test]
    fn shading_follows_letter_facets_not_terminal_position() {
        assert_eq!(shade_index(1, 1), shade_index(1, 8));
        assert!(shade_index(1, 1) < shade_index(1, 4));
        assert!(shade_index(2, 1) < shade_index(0, 1));
        assert!(shade_index(2, 1) < shade_index(3, 1));
    }

    #[test]
    fn small_header_falls_back_to_centered_title() {
        for (width, height) in [(60, 1), (20, HEIGHT), (WIDTH - 1, HEIGHT)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| draw(frame, frame.area(), Style::default()))
                .unwrap();
            let buffer = terminal.backend().buffer();
            assert_eq!(buffer[((width - 6) / 2, 0)].symbol(), "P");
            assert!(
                !buffer
                    .content
                    .iter()
                    .any(|cell| cell.fg == SHADOW || cell.bg == SHADOW)
            );
            assert!(buffer.content.iter().all(|cell| cell.bg == Color::Reset));
        }
    }
}
