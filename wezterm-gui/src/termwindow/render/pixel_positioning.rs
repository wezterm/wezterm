pub(crate) struct PixelPositions {
    edges: Vec<f32>,
    cell_width: f32,
    fit: f32,
}

impl PixelPositions {
    pub fn from_advances(
        glyphs: impl Iterator<Item = (u8, f32)>,
        cell_width: f32,
        pixel_width: f32,
        content_end: usize,
    ) -> Self {
        let mut edges = vec![0.];
        let mut x = 0.;
        for (count, advance) in glyphs {
            // A ligature still has a caret stop for each of its terminal cells.
            for i in 1..=count {
                edges.push(x + advance * f32::from(i) / f32::from(count));
            }
            x += advance;
            if count == 0 {
                *edges.last_mut().unwrap() = x;
            }
        }
        let mut result = Self {
            edges,
            cell_width,
            fit: 1.,
        };
        let content_width = result.x(content_end);
        if content_width > pixel_width && pixel_width > 0. {
            result.fit = pixel_width / content_width;
        }
        result
    }

    pub fn fit(&self) -> f32 {
        self.fit
    }

    pub fn x(&self, column: usize) -> f32 {
        let end = column.min(self.edges.len() - 1);
        (self.edges[end] + (column - end) as f32 * self.cell_width) * self.fit
    }

    pub fn hit_test(&self, x: f32, round: bool) -> (usize, isize) {
        let raw = x.max(0.) / self.fit;
        let index = self
            .edges
            .partition_point(|&edge| edge <= raw)
            .saturating_sub(1);
        let left = self.edges[index];
        let width = self
            .edges
            .get(index + 1)
            .map_or(self.cell_width, |right| right - left);
        let offset = (raw - left) / width;
        let col = if round {
            offset.round()
        } else {
            offset.floor()
        };
        (
            index + col as usize,
            (offset.fract() * self.cell_width) as isize,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_quotes_after_a_wide_ellipsis() {
        // A…B“”C occupies six logical columns and nine visual columns.
        let glyphs = [8., 16., 8., 16., 16., 8.].iter().map(|&px| (1, px));
        let row = PixelPositions::from_advances(glyphs, 8., 120., 6);
        assert_eq!(row.x(6), 72.);
        assert_eq!(row.hit_test(32., true).0..row.hit_test(64., true).0, 3..5);
        assert_eq!(row.hit_test(44., false), (3, 6));
    }

    #[test]
    fn wide_character_at_the_right_margin() {
        // In a four-column pane, A…字 fits the grid but needs five visual columns.
        let glyphs = [(1, 10.), (1, 20.), (2, 20.)];
        let row = PixelPositions::from_advances(glyphs.iter().copied(), 10., 40., 4);
        assert_eq!(row.x(4), 40.);
        assert_eq!(row.x(2), 24.);
        assert_eq!(row.hit_test(24., false).0, 2);
    }
}
