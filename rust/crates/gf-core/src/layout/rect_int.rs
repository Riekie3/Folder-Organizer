//! Port of `Layout/MonitorModels.cs`'s `RectInt`.

use std::fmt;

/// A rectangle in pixels: top-left corner plus size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct RectInt {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl RectInt {
    pub const fn new(left: i32, top: i32, width: i32, height: i32) -> Self {
        Self {
            left,
            top,
            width,
            height,
        }
    }

    pub const fn right(self) -> i32 {
        self.left + self.width
    }

    pub const fn bottom(self) -> i32 {
        self.top + self.height
    }

    pub const fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right() && y >= self.top && y < self.bottom()
    }

    pub const fn intersects(self, other: RectInt) -> bool {
        self.left < other.right()
            && self.right() > other.left
            && self.top < other.bottom()
            && self.bottom() > other.top
    }
}

impl fmt::Display for RectInt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "({},{})-({},{}) {}x{}",
            self.left,
            self.top,
            self.right(),
            self.bottom(),
            self.width,
            self.height
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_extend_from_the_top_left_corner() {
        let rect = RectInt::new(-1920, 40, 1920, 1000);
        assert_eq!((rect.right(), rect.bottom()), (0, 1040));
        assert_eq!(rect.to_string(), "(-1920,40)-(0,1040) 1920x1000");
    }

    #[test]
    fn contains_excludes_the_right_and_bottom_edges() {
        let rect = RectInt::new(10, 20, 100, 50);
        assert!(rect.contains(10, 20));
        assert!(rect.contains(109, 69));
        assert!(!rect.contains(110, 20));
        assert!(!rect.contains(10, 70));
        assert!(!rect.contains(9, 20));
        assert!(!rect.contains(10, 19));
    }

    #[test]
    fn intersects_requires_a_shared_area_not_just_touching_edges() {
        let a = RectInt::new(0, 0, 100, 100);
        assert!(a.intersects(RectInt::new(99, 99, 10, 10)));
        assert!(!a.intersects(RectInt::new(100, 0, 10, 10)));
        assert!(!a.intersects(RectInt::new(0, 100, 10, 10)));
        assert!(!a.intersects(RectInt::new(-10, 0, 10, 10)));
    }
}
