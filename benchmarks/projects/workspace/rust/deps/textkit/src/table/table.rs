use crate::{pad_left, pad_right};

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Right,
}

struct Column {
    title: &'static str,
    align: Align,
}

/// Rows of text under titled columns, each as wide as its widest cell.
pub struct Table {
    columns: Vec<Column>,
    rows: Vec<Vec<String>>,
}

impl Table {
    pub fn new() -> Table {
        Table { columns: Vec::new(), rows: Vec::new() }
    }

    pub fn column(&mut self, title: &'static str, align: Align) {
        self.columns.push(Column { title: title, align: align });
    }

    /// Add a row. Cells beyond the last column are ignored and missing ones stay empty.
    pub fn row(&mut self, cells: Vec<String>) {
        self.rows.push(cells);
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    fn cell(&self, row: usize, column: usize) -> &str {
        if column < self.rows[row].len() { self.rows[row][column].as_str() } else { "" }
    }

    fn width(&self, column: usize) -> usize {
        let mut width = self.columns[column].title.len();
        for row in 0..self.rows.len() {
            let cell = self.cell(row, column).len();
            if cell > width {
                width = cell;
            }
        }
        width
    }

    fn line(&self, widths: &Vec<usize>, row: Option<usize>) -> String {
        let mut out = String::new();
        for column in 0..self.columns.len() {
            if column > 0 {
                out.push_str("  ");
            }
            let text = match row {
                Some(row) => self.cell(row, column),
                None => self.columns[column].title,
            };
            let padded = match self.columns[column].align {
                Align::Left => pad_right(text, widths[column]),
                Align::Right => pad_left(text, widths[column]),
            };
            out.push_str(padded.as_str());
        }
        out.trim_end().to_string()
    }

    /// The table as lines: the titles, a rule, then the rows.
    pub fn render(&self) -> Vec<String> {
        let mut widths: Vec<usize> = Vec::new();
        let mut total = 0;
        for column in 0..self.columns.len() {
            let width = self.width(column);
            total += width;
            widths.push(width);
        }
        if self.columns.len() > 1 {
            total += 2 * (self.columns.len() - 1);
        }
        let mut lines: Vec<String> = Vec::new();
        lines.push(self.line(&widths, None));
        lines.push("-".repeat(total));
        for row in 0..self.rows.len() {
            lines.push(self.line(&widths, Some(row)));
        }
        lines
    }
}
