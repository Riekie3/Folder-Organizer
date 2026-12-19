//! Port of `Popup/PopupDragPaging.cs`.

/// Which page a drag should turn to while the pointer rests near an edge of the
/// item grid or over a page dot. Kept free of UI so the zone rules can be unit
/// tested.
pub struct PopupDragPaging;

/// A page the pointer asks for, and the zone it is asking from.
///
/// C#'s nested `PopupDragPaging.Turn`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Turn {
    pub page: i32,
    pub zone: i32,
}

impl PopupDragPaging {
    /// How wide the left and right edge zones are, in the grid's units.
    pub const EDGE_ZONE: f64 = 56.0;

    /// Identifies the left edge zone, so a flip does not repeat until the
    /// pointer leaves it.
    pub const LEFT_ZONE: i32 = -1;

    /// Identifies the right edge zone, so a flip does not repeat until the
    /// pointer leaves it.
    pub const RIGHT_ZONE: i32 = -2;

    /// The page a drag should turn to. A page dot wins and targets its page
    /// directly; otherwise the pointer must be inside the grid's height and
    /// near its left or right edge. The page is one step away, and `None` means
    /// there is no page that way or the pointer is outside every zone.
    ///
    /// C#'s `edgeZone` parameter has a default of `EDGE_ZONE`; callers pass it.
    #[allow(clippy::too_many_arguments)] // C# parity: eight parameters.
    pub fn target(
        x: f64,
        y: f64,
        grid_width: f64,
        grid_height: f64,
        current_page: i32,
        total_pages: i32,
        dot_page: Option<i32>,
        edge_zone: f64,
    ) -> Option<Turn> {
        if total_pages <= 1 {
            return None;
        }

        if let Some(dot) = dot_page.filter(|&dot| dot >= 0 && dot < total_pages) {
            return if dot == current_page {
                None
            } else {
                Some(Turn {
                    page: dot,
                    zone: dot,
                })
            };
        }

        if grid_width <= 0.0
            || grid_height <= 0.0
            || edge_zone <= 0.0
            || y < 0.0
            || y >= grid_height
        {
            return None;
        }

        if x >= 0.0 && x < edge_zone {
            return if current_page > 0 {
                Some(Turn {
                    page: current_page - 1,
                    zone: Self::LEFT_ZONE,
                })
            } else {
                None
            };
        }

        if x <= grid_width && x >= grid_width - edge_zone {
            return if current_page < total_pages - 1 {
                Some(Turn {
                    page: current_page + 1,
                    zone: Self::RIGHT_ZONE,
                })
            } else {
                None
            };
        }

        None
    }

    /// Where each tile on a page should sit while an item is dragged over it.
    /// The dragged item's own cell is `-1`; the other tiles keep their place
    /// before the gap and move one slot along after it, so the drop target opens
    /// up like a missing tile. `source` is the dragged tile's index on this
    /// page, or `-1` when it comes from another page.
    pub fn reflow_slots(tiles: i32, source: i32, gap: i32) -> Vec<i32> {
        if tiles <= 0 {
            return Vec::new();
        }

        let mut slots = vec![0; tiles as usize];
        let source_on_page = source >= 0 && source < tiles;
        let remaining = tiles - if source_on_page { 1 } else { 0 };
        let gap = gap.clamp(0, remaining);

        let mut ordinal = 0;
        for i in 0..tiles {
            if i == source {
                slots[i as usize] = -1;
                continue;
            }

            slots[i as usize] = if ordinal < gap { ordinal } else { ordinal + 1 };
            ordinal += 1;
        }
        slots
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A 4 x 2 grid, 400 x 200 units, with a 56-unit turning zone at each side.
    const W: f64 = 400.0;
    const H: f64 = 200.0;

    fn at(x: f64, y: f64, page: i32, pages: i32, dot: Option<i32>) -> Option<Turn> {
        PopupDragPaging::target(x, y, W, H, page, pages, dot, PopupDragPaging::EDGE_ZONE)
    }

    #[test]
    fn left_edge_turns_one_page_back() {
        assert_eq!(
            at(10.0, 100.0, 1, 3, None),
            Some(Turn {
                page: 0,
                zone: PopupDragPaging::LEFT_ZONE
            })
        );
    }

    #[test]
    fn right_edge_turns_one_page_forward() {
        assert_eq!(
            at(390.0, 100.0, 0, 2, None),
            Some(Turn {
                page: 1,
                zone: PopupDragPaging::RIGHT_ZONE
            })
        );
    }

    #[test]
    fn left_edge_on_the_first_page_has_nowhere_to_go() {
        for page in [0, -10] {
            assert_eq!(at(10.0, 100.0, page, 3, None), None, "page {page}");
        }
    }

    #[test]
    fn right_edge_on_the_last_page_has_nowhere_to_go() {
        assert_eq!(at(390.0, 100.0, 2, 3, None), None);
    }

    #[test]
    fn the_middle_of_the_grid_does_not_turn_the_page() {
        for x in [56.0, 200.0, 343.0] {
            assert_eq!(at(x, 100.0, 1, 3, None), None, "x {x}");
        }
    }

    #[test]
    fn edge_zones_apply_only_inside_the_grids_height() {
        for y in [-1.0, 200.0] {
            assert_eq!(at(10.0, y, 1, 3, None), None, "left at y {y}");
            assert_eq!(at(390.0, y, 1, 3, None), None, "right at y {y}");
        }
    }

    #[test]
    fn a_page_dot_targets_its_page_directly() {
        // From page 0, dot 3 jumps straight to page 3 even though it is outside the grid.
        assert_eq!(
            at(200.0, 500.0, 0, 4, Some(3)),
            Some(Turn { page: 3, zone: 3 })
        );
    }

    #[test]
    fn a_dot_for_the_current_page_does_not_turn_it() {
        assert_eq!(at(200.0, 500.0, 2, 4, Some(2)), None);
    }

    #[test]
    fn a_dot_outside_the_page_range_is_ignored() {
        assert_eq!(at(200.0, 500.0, 0, 4, Some(4)), None);
        // An out-of-range dot falls through to the edge zones.
        assert_eq!(
            at(10.0, 100.0, 1, 4, Some(4)),
            Some(Turn {
                page: 0,
                zone: PopupDragPaging::LEFT_ZONE
            })
        );
        assert_eq!(
            at(10.0, 100.0, 1, 4, Some(-1)),
            Some(Turn {
                page: 0,
                zone: PopupDragPaging::LEFT_ZONE
            })
        );
    }

    #[test]
    fn a_single_page_never_turns() {
        assert_eq!(at(10.0, 100.0, 0, 1, None), None);
        assert_eq!(at(390.0, 100.0, 0, 1, None), None);
        assert_eq!(at(200.0, 500.0, 0, 1, Some(0)), None);
    }

    #[test]
    fn dragging_forward_closes_the_sources_cell_and_opens_the_gap() {
        // Five tiles, the second one dragged to the fourth cell: tiles 3-5 move back one.
        assert_eq!(PopupDragPaging::reflow_slots(5, 1, 3), [0, -1, 1, 2, 4]);
    }

    #[test]
    fn dragging_backward_pushes_the_tiles_between_the_gap_and_the_source() {
        // Five tiles, the fourth one dragged to the second cell: tiles 2-4 move on one.
        assert_eq!(PopupDragPaging::reflow_slots(5, 3, 1), [0, 2, 3, -1, 4]);
    }

    #[test]
    fn dropping_back_on_its_own_cell_moves_nothing() {
        assert_eq!(PopupDragPaging::reflow_slots(5, 2, 2), [0, 1, -1, 3, 4]);
    }

    #[test]
    fn an_item_from_another_page_opens_a_gap_without_hiding_a_tile() {
        assert_eq!(PopupDragPaging::reflow_slots(5, -1, 2), [0, 1, 3, 4, 5]);
    }

    #[test]
    fn a_drop_past_the_last_tile_leaves_the_page_alone() {
        assert_eq!(PopupDragPaging::reflow_slots(3, -1, 3), [0, 1, 2]);
        assert_eq!(PopupDragPaging::reflow_slots(3, -1, 99), [0, 1, 2]);
    }

    #[test]
    fn a_gap_before_the_first_tile_pushes_every_tile_on() {
        assert_eq!(PopupDragPaging::reflow_slots(4, -1, -5), [1, 2, 3, 4]);
    }

    #[test]
    fn the_only_tile_on_a_page_is_just_hidden() {
        assert_eq!(PopupDragPaging::reflow_slots(1, 0, 0), [-1]);
    }

    #[test]
    fn an_empty_page_has_nothing_to_reflow() {
        assert!(PopupDragPaging::reflow_slots(0, -1, 0).is_empty());
    }

    #[test]
    fn a_custom_edge_zone_width_is_respected() {
        // With a 20-unit zone, x = 30 is outside it, x = 10 is inside.
        let narrow = |x: f64| PopupDragPaging::target(x, 100.0, W, H, 1, 3, None, 20.0);
        assert_eq!(narrow(30.0), None);
        assert_eq!(
            narrow(10.0),
            Some(Turn {
                page: 0,
                zone: PopupDragPaging::LEFT_ZONE
            })
        );
        // Zero or negative zone widths are ignored entirely.
        assert_eq!(
            PopupDragPaging::target(0.0, 100.0, W, H, 1, 3, None, 0.0),
            None
        );
        assert!(at(10.0, 100.0, 1, 3, None).is_some());
        assert_eq!(
            PopupDragPaging::target(10.0, 100.0, 0.0, H, 1, 3, None, 56.0),
            None
        );
    }
}
