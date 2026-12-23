//! Stored scroll position of the navigator list: the first visible row stays put until the selection
//! would leave the screen. The renderer and every hit-test resolve the same stored position.

use std::cell::{Cell, RefCell};

use super::{DrawerRow, DrawerRowKind};

/// What names a row across rebuilds of the row list: its kind and, as window ids repeat between
/// sessions, its session.
pub(crate) type RowKey = (DrawerRowKind, Option<String>);

pub(crate) fn row_key(row: &DrawerRow) -> RowKey {
    (row.kind.clone(), row.navigator.as_ref().and_then(|m| m.session_name.clone()))
}

/// First visible row, remembered as `(key, index)` so that rows added or removed above it do not move
/// the rows on screen.
#[derive(Clone, Debug, Default)]
pub(crate) struct ListViewport {
    /// Interior mutability: the position settles during layout, which only has `&WindowManager`.
    top: RefCell<Option<(RowKey, usize)>>,
    /// Row pressed with the pointer that is not yet the selection.
    pressed: RefCell<Option<RowKey>>,
    /// The selection was made with the pointer: showing part of its row is enough.
    held: Cell<bool>,
    /// Selected row at the previous layout; a change of selection ends the hold.
    last_selected: RefCell<Option<RowKey>>,
}

impl ListViewport {
    /// A pointer press on a visible row must not move it, even when the bottom edge clips it.
    pub(crate) fn press(&self, row: RowKey) {
        *self.pressed.borrow_mut() = Some(row);
    }

    /// First visible row for this frame, stored for the next one. `heights[i]` is the line count of
    /// row `i`, whose identity is `key(i)`; the list has `list_h` lines.
    pub(crate) fn resolve(&self, selected: usize, heights: &[u16], list_h: usize, key: impl Fn(usize) -> RowKey) -> usize {
        let mut top = self.top.borrow_mut();
        let stored = top.as_ref().map_or(0, |(k, index)| {
            (0..heights.len()).find(|&i| key(i) == *k).unwrap_or(*index)
        });
        let current = (selected < heights.len()).then(|| key(selected));
        let previous = self.last_selected.replace(current.clone());
        if previous != current {
            self.held.set(false);
        }
        // Layouts run between a press and the selection change, so the press waits for its row.
        let mut pressed = self.pressed.borrow_mut();
        if current.is_some() && current == *pressed {
            *pressed = None;
            self.held.set(true);
        }
        let first = first_visible(stored, selected, heights, list_h, self.held.get());
        *top = (first < heights.len()).then(|| (key(first), first));
        first
    }
}

/// `top` moved by the minimum that shows `selected` in full (only its first line when `clipped_ok`),
/// then limited so the list leaves no room at its end for another row.
fn first_visible(top: usize, selected: usize, heights: &[u16], list_h: usize, clipped_ok: bool) -> usize {
    let lines = |from: usize, to: usize| heights[from..=to].iter().map(|&h| usize::from(h)).sum::<usize>();
    let Some(last) = heights.len().checked_sub(1) else { return 0 };
    let selected = selected.min(last);
    let mut first = top.min(selected);
    let needed = |from: usize| if clipped_ok { lines(from, selected) - usize::from(heights[selected]) + 1 } else { lines(from, selected) };
    while first < selected && needed(first) > list_h {
        first += 1;
    }
    while first > 0 && lines(first - 1, last) <= list_h {
        first -= 1;
    }
    first
}

#[cfg(test)]
#[path = "viewport_tests.rs"]
mod tests;
