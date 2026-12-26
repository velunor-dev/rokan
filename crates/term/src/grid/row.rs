// Modified by the Rokan project; see UPSTREAM.md.
//! History rows keep one copy of a default suffix. Column reads use the last cell
//! directly; only contiguous slices need a full copy. Restore dense storage before
//! mutation. The saved clone operation keeps indexing available for non-Clone rows.

use std::cmp::{max, min};
use std::ops::{Index, IndexMut, Range, RangeFrom, RangeFull, RangeTo, RangeToInclusive};
use std::sync::OnceLock;
use std::{ptr, slice};

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::grid::GridCell;
use crate::index::Column;
use crate::term::cell::ResetDiscriminant;

#[derive(Clone, Debug)]
struct Tail<T> {
    columns: usize,
    expand: fn(&[T], usize) -> Vec<T>,
    full: OnceLock<Vec<T>>,
}

/// A row in the grid.
#[derive(Default, Clone, Debug)]
#[cfg_attr(feature = "serde", derive(Deserialize))]
pub struct Row<T> {
    inner: Vec<T>,
    #[cfg_attr(feature = "serde", serde(skip, default = "Option::default"))]
    tail: Option<Box<Tail<T>>>,

    /// Maximum number of occupied entries.
    ///
    /// This is the upper bound on the number of elements in the row, which have been modified
    /// since the last reset. All cells after this point are guaranteed to be equal.
    pub(crate) occ: usize,
}

#[cfg(feature = "serde")]
impl<T: Serialize> Serialize for Row<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut row = serializer.serialize_struct("Row", 2)?;
        row.serialize_field("inner", self.cells())?;
        row.serialize_field("occ", &self.occ)?;
        row.end()
    }
}

impl<T: PartialEq> PartialEq for Row<T> {
    fn eq(&self, other: &Self) -> bool {
        self.cells() == other.cells()
    }
}

impl<T: Default> Row<T> {
    /// Create a new terminal row.
    ///
    /// Ideally the `template` should be `Copy` in all performance sensitive scenarios.
    pub fn new(columns: usize) -> Row<T> {
        debug_assert!(columns >= 1);

        let mut inner: Vec<T> = Vec::with_capacity(columns);

        // This is a slightly optimized version of `std::vec::Vec::resize`.
        unsafe {
            let mut ptr = inner.as_mut_ptr();

            for _ in 1..columns {
                ptr::write(ptr, T::default());
                ptr = ptr.offset(1);
            }
            ptr::write(ptr, T::default());

            inner.set_len(columns);
        }

        Row { inner, occ: 0, tail: None }
    }

    /// Increase the number of columns in the row.
    #[inline]
    pub fn grow(&mut self, columns: usize) {
        if self.len() >= columns || self.resize_tail(columns) {
            return;
        }

        self.inner.resize_with(columns, T::default);
    }

    /// Reduce the number of columns in the row.
    ///
    /// This will return all non-empty cells that were removed.
    pub fn shrink(&mut self, columns: usize) -> Option<Vec<T>>
    where
        T: GridCell,
    {
        if self.len() <= columns || self.resize_tail(columns) {
            return None;
        }
        self.restore();

        // Split off cells for a new row.
        let mut new_row = self.inner.split_off(columns);
        let index = new_row.iter().rposition(|c| !c.is_empty()).map_or(0, |i| i + 1);
        new_row.truncate(index);

        self.occ = min(self.occ, columns);

        if new_row.is_empty() { None } else { Some(new_row) }
    }

    /// Reset all cells in the row to the `template` cell.
    #[inline]
    pub fn reset<D>(&mut self, template: &T)
    where
        T: ResetDiscriminant<D> + GridCell,
        D: PartialEq,
    {
        if let Some(tail) = self.tail.take() {
            self.inner.clear();
            self.inner.reserve_exact(tail.columns);
            self.inner.resize_with(tail.columns, T::default);
            self.occ = 0;
        }
        debug_assert!(!self.inner.is_empty());

        // Mark all cells as dirty if template cell changed.
        let len = self.inner.len();
        if self.inner[len - 1].discriminant() != template.discriminant() {
            self.occ = len;
        }

        // Reset every dirty cell in the row.
        for item in &mut self.inner[0..self.occ] {
            item.reset(template);
        }

        self.occ = 0;
    }
}

#[allow(clippy::len_without_is_empty)]
impl<T> Row<T> {
    #[inline]
    pub(super) fn compact(&mut self)
    where
        T: Clone + PartialEq + Default,
    {
        let columns = self.inner.len();
        if self.tail.is_some() || self.occ >= columns / 2 {
            return;
        }
        let blank = T::default();
        if !self.inner[self.occ..].iter().all(|cell| cell == &blank) {
            return;
        }
        self.inner.truncate(self.occ + 1);
        self.inner.shrink_to_fit();
        self.tail = Some(Box::new(Tail {
            columns,
            expand: |prefix, width| {
                let mut cells = Vec::with_capacity(width);
                cells.extend_from_slice(prefix);
                cells.resize(width, prefix.last().unwrap().clone());
                cells
            },
            full: OnceLock::new(),
        }));
    }

    fn resize_tail(&mut self, columns: usize) -> bool {
        if let Some(tail) = &mut self.tail
            && columns >= self.inner.len()
        {
            tail.columns = columns;
            tail.full.take();
            return true;
        }
        false
    }

    pub(crate) fn stored(&self) -> &[T] {
        &self.inner
    }

    fn cells(&self) -> &[T] {
        match &self.tail {
            None => &self.inner,
            Some(tail) => tail.full.get_or_init(|| (tail.expand)(&self.inner, tail.columns)),
        }
    }

    #[inline]
    fn restore(&mut self) {
        if let Some(tail) = self.tail.take() {
            self.inner = tail.full.into_inner().unwrap_or_else(|| (tail.expand)(&self.inner, tail.columns));
        }
    }

    #[inline]
    pub fn from_vec(vec: Vec<T>, occ: usize) -> Row<T> {
        Row { inner: vec, occ, tail: None }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.tail.as_ref().map_or(self.inner.len(), |tail| tail.columns)
    }

    #[inline]
    pub fn last(&self) -> Option<&T> {
        self.inner.last()
    }

    #[inline]
    pub fn last_mut(&mut self) -> Option<&mut T> {
        self.restore();
        self.occ = self.inner.len();
        self.inner.last_mut()
    }

    #[inline]
    pub fn append(&mut self, vec: &mut Vec<T>)
    where
        T: GridCell,
    {
        self.restore();
        self.occ += vec.len();
        self.inner.append(vec);
    }

    #[inline]
    pub fn append_front(&mut self, mut vec: Vec<T>) {
        self.restore();
        self.occ += vec.len();

        vec.append(&mut self.inner);
        self.inner = vec;
    }

    /// Check if all cells in the row are empty.
    #[inline]
    pub fn is_clear(&self) -> bool
    where
        T: GridCell,
    {
        self.inner.iter().all(GridCell::is_empty)
    }

    #[inline]
    pub fn front_split_off(&mut self, at: usize) -> Vec<T> {
        self.restore();
        self.occ = self.occ.saturating_sub(at);

        let mut split = self.inner.split_off(at);
        std::mem::swap(&mut split, &mut self.inner);
        split
    }
}

impl<'a, T> IntoIterator for &'a Row<T> {
    type IntoIter = slice::Iter<'a, T>;
    type Item = &'a T;

    #[inline]
    fn into_iter(self) -> slice::Iter<'a, T> {
        self.cells().iter()
    }
}

impl<'a, T> IntoIterator for &'a mut Row<T> {
    type IntoIter = slice::IterMut<'a, T>;
    type Item = &'a mut T;

    #[inline]
    fn into_iter(self) -> slice::IterMut<'a, T> {
        self.restore();
        self.occ = self.len();
        self.inner.iter_mut()
    }
}

impl<T> Index<Column> for Row<T> {
    type Output = T;

    #[inline]
    fn index(&self, index: Column) -> &T {
        if index.0 >= self.inner.len() && index.0 < self.len() {
            return self.inner.last().unwrap();
        }
        &self.inner[index.0]
    }
}

impl<T> IndexMut<Column> for Row<T> {
    #[inline]
    fn index_mut(&mut self, index: Column) -> &mut T {
        self.restore();
        self.occ = max(self.occ, *index + 1);
        &mut self.inner[index.0]
    }
}

impl<T> Index<Range<Column>> for Row<T> {
    type Output = [T];

    #[inline]
    fn index(&self, index: Range<Column>) -> &[T] {
        &self.cells()[(index.start.0)..(index.end.0)]
    }
}

impl<T> IndexMut<Range<Column>> for Row<T> {
    #[inline]
    fn index_mut(&mut self, index: Range<Column>) -> &mut [T] {
        self.restore();
        self.occ = max(self.occ, *index.end);
        &mut self.inner[(index.start.0)..(index.end.0)]
    }
}

impl<T> Index<RangeTo<Column>> for Row<T> {
    type Output = [T];

    #[inline]
    fn index(&self, index: RangeTo<Column>) -> &[T] {
        &self.cells()[..(index.end.0)]
    }
}

impl<T> IndexMut<RangeTo<Column>> for Row<T> {
    #[inline]
    fn index_mut(&mut self, index: RangeTo<Column>) -> &mut [T] {
        self.restore();
        self.occ = max(self.occ, *index.end);
        &mut self.inner[..(index.end.0)]
    }
}

impl<T> Index<RangeFrom<Column>> for Row<T> {
    type Output = [T];

    #[inline]
    fn index(&self, index: RangeFrom<Column>) -> &[T] {
        &self.cells()[(index.start.0)..]
    }
}

impl<T> IndexMut<RangeFrom<Column>> for Row<T> {
    #[inline]
    fn index_mut(&mut self, index: RangeFrom<Column>) -> &mut [T] {
        self.restore();
        self.occ = self.len();
        &mut self.inner[(index.start.0)..]
    }
}

impl<T> Index<RangeFull> for Row<T> {
    type Output = [T];

    #[inline]
    fn index(&self, _: RangeFull) -> &[T] {
        self.cells()
    }
}

impl<T> IndexMut<RangeFull> for Row<T> {
    #[inline]
    fn index_mut(&mut self, _: RangeFull) -> &mut [T] {
        self.restore();
        self.occ = self.len();
        &mut self.inner[..]
    }
}

impl<T> Index<RangeToInclusive<Column>> for Row<T> {
    type Output = [T];

    #[inline]
    fn index(&self, index: RangeToInclusive<Column>) -> &[T] {
        &self.cells()[..=(index.end.0)]
    }
}

impl<T> IndexMut<RangeToInclusive<Column>> for Row<T> {
    #[inline]
    fn index_mut(&mut self, index: RangeToInclusive<Column>) -> &mut [T] {
        self.restore();
        self.occ = max(self.occ, *index.end + 1);
        &mut self.inner[..=(index.end.0)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Grid;
    use crate::index::Line;
    use crate::term::cell::Cell;

    #[test]
    fn history_recompacts_after_widening() {
        let mut grid = Grid::<Cell>::new(2, 120, 1000);
        for _ in 0..1000 {
            for cell in &mut grid[Line(0)][..Column(30)] {
                cell.c = 'X';
            }
            grid.scroll_up(&(Line(0)..Line(2)), 1);
        }

        let capacity = |grid: &Grid<Cell>| (1..=1000).map(|i| grid[Line(-i)].inner.capacity()).sum::<usize>();
        let compressed = capacity(&grid);
        assert_eq!(compressed, 31_000);
        grid.resize(true, 2, 30);
        grid.resize(true, 2, 120);
        assert_eq!(capacity(&grid), compressed);
    }

    #[test]
    fn history_tail_survives_reads_reflow_and_reuse() {
        for width in [8, 16, 24] {
            let mut grid = Grid::<Cell>::new(2, 16, 2);
            grid[Line(0)][Column(0)].c = 'X';
            grid.scroll_up(&(Line(0)..Line(2)), 1);
            let row = &grid[Line(-1)];
            assert_eq!(row.inner.len(), 2);
            assert_eq!(row.len(), 16);
            assert_eq!(row[Column(15)], Cell::default());
            assert!(row.tail.as_ref().unwrap().full.get().is_none());
            assert_eq!(row[..Column(3)].len(), 3);
            #[cfg(feature = "serde")]
            {
                let json = serde_json::to_string(row).unwrap();
                assert_eq!(serde_json::from_str::<Row<Cell>>(&json).unwrap(), *row);
            }
            grid.resize(true, 2, width);
            assert_eq!(grid[Line(-1)][Column(0)].c, 'X');
            grid[Line(-1)][Column(width - 1)].c = 'Y';
            assert_eq!(grid[Line(-1)][Column(1)], Cell::default());
            assert_eq!(grid[Line(-1)][Column(width - 1)].c, 'Y');
            grid.scroll_up(&(Line(0)..Line(2)), 2);
            assert!(grid[Line(1)].is_clear());
            assert_eq!(grid[Line(1)].len(), width);
        }
    }
}
