//! The pages a sheet is printed on: as lines over the cells, as marked
//! areas, or as sheets of paper with the cells on them.

use gridcraft_core::RangeRef;
use gridcraft_engine::cmd::print::{self, HfContext, PrintOptions, layout_sheet, page_break_bands};
use gridcraft_engine::paper::PageGrid;
use gridcraft_model::SheetViewMode;

use super::{Area, Book, area};

/// How the pages of the sheet in view are shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Paging {
    /// Not at all.
    #[default]
    None,
    /// Lines where one page ends and the next starts.
    Lines,
    /// Each page marked with its number, the rest greyed.
    Marked,
    /// The cells on sheets of paper.
    Paper,
}

/// One printed page.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// Its cells.
    pub cells: Area,
    /// Its number, from 1.
    pub number: usize,
}

/// Words at a page's head or foot.
#[derive(Debug, Clone, PartialEq)]
pub struct Words {
    /// What is written, maybe on several lines.
    pub text: String,
    /// The box they are in, from the page's corner where the sheet starts.
    pub rect: [f32; 4],
    /// 0 at the box's left, 1 in its middle, 2 at its right.
    pub side: i32,
    /// They stand on the box's lower edge.
    pub foot: bool,
    /// Their size in pixels.
    pub size: f32,
    /// Thick letters.
    pub bold: bool,
}

/// The sheets of paper that cells lie on, sized so that the cells keep
/// their own size.
#[derive(Debug, Clone)]
pub struct Paper {
    /// A page's width and height.
    pub size: (f32, f32),
    /// Room at its left, right, top and foot.
    pub margins: [f32; 4],
    /// Room between pages, and round them all.
    pub gap: f32,
    /// The rows on each page down, first and last.
    pub rows: Vec<(u32, u32)>,
    /// The columns on each page across, first and last.
    pub cols: Vec<(u32, u32)>,
    pub(super) grid: PageGrid,
}

impl Paper {
    /// Whether a page, counted down and across, is printed; the others are
    /// there to write on.
    pub fn printed(&self, down: usize, across: usize) -> bool {
        self.grid.is_data_page(down, across)
    }
}

impl Book {
    /// How the pages of the sheet in view are shown.
    pub fn paging(&self) -> Paging {
        let s = self.sheet();
        match s.view {
            SheetViewMode::PageLayout => Paging::Paper,
            SheetViewMode::PageBreakPreview => Paging::Marked,
            SheetViewMode::Normal if s.show_page_breaks => Paging::Lines,
            SheetViewMode::Normal => Paging::None,
        }
    }

    /// The pages the sheet in view is printed on, in their order.
    pub fn pages(&self) -> Vec<Page> {
        let Some(lay) = layout_sheet(self.wb(), self.at(), &PrintOptions::default(), None) else {
            return Vec::new();
        };
        lay.pages
            .iter()
            .enumerate()
            .filter_map(|(i, (r, c))| {
                let (rows, cols) = (lay.row_bands.get(*r)?, lay.col_bands.get(*c)?);
                Some(Page {
                    cells: Area {
                        top: rows.0,
                        left: cols.0,
                        bottom: rows.1,
                        right: cols.1,
                    },
                    number: i + 1,
                })
            })
            .collect()
    }

    /// The rows and the columns that end a page, and the cells the lines
    /// after them run along.
    pub fn page_ends(&self) -> Option<(Vec<u32>, Vec<u32>, Area)> {
        let lay = layout_sheet(self.wb(), self.at(), &PrintOptions::default(), None)?;
        let (rows, cols) = page_break_bands(self.sheet(), &lay);
        let last = RangeRef::new(
            super::at(rows.first()?.0, cols.first()?.0),
            super::at(rows.last()?.1, cols.last()?.1),
        );
        let ends = |bands: &[(u32, u32)]| bands.iter().map(|b| b.1).collect();
        Some((ends(&rows), ends(&cols), area(last)))
    }

    /// The paper under the sheet in view, for at least so many rows and
    /// columns.
    pub fn paper(&self, rows: u32, cols: u32) -> Option<Paper> {
        let grid = PageGrid::build(self.wb(), self.at(), rows, cols)?;
        let [left, right, top, foot, ..] = grid.margins.map(|m| m as f32);
        Some(Paper {
            size: (grid.page_w as f32, grid.page_h as f32),
            margins: [left, right, top, foot],
            gap: grid.gap as f32,
            rows: grid.row_bands.clone(),
            cols: grid.col_bands.clone(),
            grid,
        })
    }

    /// The words at the head and the foot of a page, counted down and
    /// across.
    pub fn page_words(&self, paper: &Paper, down: usize, across: usize) -> Vec<Words> {
        let g = &paper.grid;
        let setup = &self.sheet().print;
        let Some((page, pages)) = g.page_number(down, across) else {
            return Vec::new();
        };
        if !setup.has_header_footer() {
            return Vec::new();
        }
        let (date, time) = print::hf_date_time(self.wb());
        let told = HfContext {
            page,
            pages,
            sheet: self.sheet().name.clone(),
            file: self
                .s
                .active()
                .map(gridcraft_engine::DocState::display_title)
                .unwrap_or_default(),
            path: String::new(),
            date,
            time,
        };
        let kind = setup.hf_page(page == 1, page);
        let [.., head, foot] = g.margins.map(|m| m as f32);
        let [before, after] = g.hf_sides.map(|m| m as f32);
        let mut out = Vec::new();
        for low in [false, true] {
            let all = print::expand_header_footer(setup.hf(kind, low), &told);
            for (side, one) in all.into_iter().enumerate() {
                if one.text.trim().is_empty() {
                    continue;
                }
                let size = one.size.unwrap_or(10.0).clamp(1.0, 72.0) * 4.0 / 3.0 * g.hf_text_k;
                let tall = size * 1.4 * one.text.lines().count().clamp(1, 20) as f32;
                let y = if low {
                    paper.size.1 - foot - tall
                } else {
                    head
                };
                let wide = (paper.size.0 - before - after).max(1.0);
                out.push(Words {
                    text: one.text,
                    rect: [before, y, wide, tall],
                    side: side as i32,
                    foot: low,
                    size,
                    bold: one.bold,
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn long() -> Book {
        let mut b = Book::blank(false);
        b.pick(119, 11);
        b.enter("last").unwrap();
        b.pick(0, 0);
        b.enter("first").unwrap();
        b
    }

    #[test]
    fn pages_cover_what_is_used() {
        let mut b = long();
        assert_eq!(b.paging(), Paging::None);
        b.use_tool("view.showPageBreaks", &[]).unwrap();
        assert_eq!(b.paging(), Paging::Lines);
        let pages = b.pages();
        assert!(pages.len() >= 4, "{}", pages.len());
        assert_eq!(pages[0].number, 1);
        assert_eq!((pages[0].cells.top, pages[0].cells.left), (0, 0));
        let last = pages.last().unwrap().cells;
        assert_eq!((last.bottom, last.right), (119, 11));
        let (rows, cols, _) = b.page_ends().unwrap();
        assert_eq!(rows[0], pages[0].cells.bottom);
        assert_eq!(cols[0], pages[0].cells.right);
        b.use_tool("view.pageBreakPreview", &[]).unwrap();
        assert_eq!(b.paging(), Paging::Marked);
        // It is a way of looking, kept with the file.
        assert!(b.changed());
        let again = Book::open("a.xlsx", &b.to_bytes("a.xlsx").unwrap(), None).unwrap();
        assert_eq!(again.paging(), Paging::Marked);
        b.use_tool("view.normal", &[]).unwrap();
        assert_eq!(b.paging(), Paging::Lines);
    }

    #[test]
    fn paper_has_its_words() {
        let mut b = long();
        b.use_tool("view.pageLayout", &[]).unwrap();
        assert_eq!(b.paging(), Paging::Paper);
        b.use_tool(
            "pageLayout.headerFooter",
            &[("header".to_string(), "&LWard 5&RPage &P of &N".to_string())],
        )
        .unwrap();
        let paper = b.paper(200, 30).unwrap();
        assert!(paper.rows.last().unwrap().1 >= 200);
        assert!(paper.cols.last().unwrap().1 >= 30);
        assert!(paper.printed(0, 0) && !paper.printed(paper.rows.len() - 1, 0));
        let words = b.page_words(&paper, 0, 0);
        let said: Vec<(&str, i32)> = words.iter().map(|w| (w.text.as_str(), w.side)).collect();
        let of = format!("Page 1 of {}", b.pages().len());
        assert_eq!(said, [("Ward 5", 0), (of.as_str(), 2)]);
        assert!(b.page_words(&paper, paper.rows.len() - 1, 0).is_empty());
    }
}
