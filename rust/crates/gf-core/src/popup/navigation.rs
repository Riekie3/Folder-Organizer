//! Port of `Popup/PopupNavigation.cs`.

/// A move the user can make with the arrow or Home/End keys in the item grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PopupMove {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

/// Keyboard movement inside one page of the folder popup. Kept free of UI so
/// the edge cases (empty cells, a partly filled last row, page boundaries) can
/// be unit tested.
pub struct PopupNavigation;

impl PopupNavigation {
    /// The item index to focus after a move. The result is always on the same
    /// page and is clamped to the items that exist there. When no move is
    /// possible the current index is returned.
    ///
    /// * `current_index`: the focused item's index in the whole folder.
    /// * `page_start`: index of the first item on the visible page.
    /// * `page_size`: cells on the visible page, including empty ones.
    ///
    /// (C# names this method `Move`, which is a Rust keyword.)
    pub fn move_focus(
        current_index: i32,
        movement: PopupMove,
        columns: i32,
        page_size: i32,
        item_count: i32,
        page_start: i32,
    ) -> i32 {
        if item_count <= 0 || columns <= 0 || page_size <= 0 {
            return 0;
        }

        let page_start = page_start.clamp(0, item_count - 1);
        let page_count = page_size.min(item_count - page_start);
        let local = (current_index - page_start).clamp(0, page_count - 1);

        let next = match movement {
            PopupMove::Left => {
                if local % columns == 0 {
                    local
                } else {
                    local - 1
                }
            }
            PopupMove::Right => {
                if local % columns == columns - 1 || local == page_count - 1 {
                    local
                } else {
                    local + 1
                }
            }
            PopupMove::Up => {
                if local - columns >= 0 {
                    local - columns
                } else {
                    local
                }
            }
            PopupMove::Down => down(local, columns, page_size, page_count),
            PopupMove::Home => 0,
            PopupMove::End => page_count - 1,
        };

        page_start + next
    }
}

// Down only moves when there is another row on this page. On a partly filled
// last row it stops on the last item instead of disappearing into empty cells.
fn down(local: i32, columns: i32, page_size: i32, page_count: i32) -> i32 {
    let candidate = local + columns;
    if candidate >= page_size {
        return local;
    }
    if candidate < page_count {
        candidate
    } else {
        page_count - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A 4 x 2 page: indexes 0-3 on the top row, 4-7 on the bottom row.
    fn move_(index: i32, movement: PopupMove, items: i32, page_start: i32) -> i32 {
        PopupNavigation::move_focus(index, movement, 4, 8, items, page_start)
    }

    #[test]
    fn arrow_keys_move_within_the_visible_page() {
        for (index, movement, expected) in [
            (0, PopupMove::Left, 0),
            (1, PopupMove::Left, 0),
            (3, PopupMove::Right, 3),
            (7, PopupMove::Right, 7),
            (1, PopupMove::Right, 2),
            (1, PopupMove::Up, 1),
            (5, PopupMove::Up, 1),
            (1, PopupMove::Down, 5),
            (5, PopupMove::Down, 5),
            (5, PopupMove::Home, 0),
            (5, PopupMove::End, 7),
        ] {
            assert_eq!(
                move_(index, movement, 20, 0),
                expected,
                "{index} {movement:?}"
            );
        }
    }

    #[test]
    fn down_on_a_partly_filled_last_row_stops_on_the_last_item() {
        // 5 items on a 4 x 2 page: cell 4 is the only one on the second row.
        for (index, expected) in [(0, 4), (1, 4), (3, 4), (4, 4)] {
            assert_eq!(move_(index, PopupMove::Down, 5, 0), expected, "{index}");
        }
    }

    #[test]
    fn navigation_stays_on_the_second_page() {
        assert_eq!(move_(8, PopupMove::Left, 20, 8), 8);
        assert_eq!(move_(15, PopupMove::Right, 20, 8), 15);
        assert_eq!(move_(12, PopupMove::Home, 20, 8), 8);
        assert_eq!(move_(12, PopupMove::End, 20, 8), 15);
    }

    #[test]
    fn last_page_clamps_to_the_items_it_has() {
        // Items 16-19 are on the last page (page start 16), and only the first row is used.
        assert_eq!(move_(18, PopupMove::End, 20, 16), 19);
        assert_eq!(move_(19, PopupMove::Down, 20, 16), 19);
        assert_eq!(move_(17, PopupMove::Right, 20, 16), 18);
        assert_eq!(move_(18, PopupMove::Right, 20, 16), 19);
    }

    #[test]
    fn empty_folder_and_invalid_grid_do_nothing() {
        assert_eq!(
            PopupNavigation::move_focus(3, PopupMove::Right, 4, 8, 0, 0),
            0
        );
        assert_eq!(
            PopupNavigation::move_focus(3, PopupMove::Right, 0, 8, 20, 0),
            0
        );
        assert_eq!(
            PopupNavigation::move_focus(3, PopupMove::Right, 4, 0, 20, 0),
            0
        );
    }

    #[test]
    fn current_index_and_page_start_are_clamped_into_the_page() {
        // Page start past the last item clamps to the last item, which is then the page.
        assert_eq!(move_(0, PopupMove::Right, 20, 99), 19);
        assert_eq!(move_(99, PopupMove::Left, 20, 0), 6);
        assert_eq!(move_(-5, PopupMove::End, 20, 0), 7);
        assert_eq!(move_(12, PopupMove::Down, 6, 4), 5);
    }
}
