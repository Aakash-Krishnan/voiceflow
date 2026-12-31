//! Where the Flow Bar goes, as pure functions of screens and sizes. All in screen pixels.
use serde::{Deserialize, Serialize};

/// The side of the screen the bar is kept at.
#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    #[default]
    Bottom,
    Left,
    Right,
}

/// Where the user put the bar. Kept across restarts.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub edge: Edge,
    /// The monitor's name; none means the main one.
    pub monitor: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// The place nearest to where the bar was dropped: the middle of the bottom, left or right side.
pub fn nearest(area: Area, x: f64, y: f64) -> Edge {
    let (left, top) = (f64::from(area.x), f64::from(area.y));
    let (width, height) = (f64::from(area.width), f64::from(area.height));
    let to = |px: f64, py: f64| (x - px).hypot(y - py);
    let spots = [
        (Edge::Bottom, to(left + width / 2.0, top + height)),
        (Edge::Left, to(left, top + height / 2.0)),
        (Edge::Right, to(left + width, top + height / 2.0)),
    ];
    spots.into_iter().min_by(|a, b| a.1.total_cmp(&b.1)).map_or(Edge::Bottom, |s| s.0)
}

/// The top left corner of a window of this size kept at `edge`, `gap` pixels from it and centred along it. It never
/// starts outside the area.
pub fn at(area: Area, edge: Edge, width: i32, height: i32, gap: i32) -> (i32, i32) {
    let centred = (area.x + (area.width - width) / 2, area.y + (area.height - height) / 2);
    let (x, y) = match edge {
        Edge::Bottom => (centred.0, area.y + area.height - height - gap),
        Edge::Left => (area.x + gap, centred.1),
        Edge::Right => (area.x + area.width - width - gap, centred.1),
    };
    let inside = |v: i32, start: i32, room: i32| v.min(start + room).max(start);
    (inside(x, area.x, area.width - width), inside(y, area.y, area.height - height))
}

/// Which of the monitors is the saved one. None if it is gone or none was saved: the main one is used then.
pub fn saved_monitor<'a>(mut names: impl Iterator<Item = Option<&'a str>>, saved: Option<&str>) -> Option<usize> {
    let saved = saved?;
    names.position(|name| name == Some(saved))
}

/// Whether a window leaves nothing of the screen to be seen.
#[cfg(any(windows, test))]
pub fn covers(window: Area, screen: Area) -> bool {
    window.x <= screen.x
        && window.y <= screen.y
        && window.x + window.width >= screen.x + screen.width
        && window.y + window.height >= screen.y + screen.height
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second monitor to the left of the main one, with a taskbar at its bottom.
    const LEFT: Area = Area { x: -1920, y: 0, width: 1920, height: 1040 };

    #[test]
    fn a_dropped_bar_snaps_to_the_nearest_place() {
        for (x, y, edge) in [
            (-960.0, 1000.0, Edge::Bottom),
            (-960.0, 520.0, Edge::Bottom), // the middle of the screen is closest to the bottom
            (-960.0, 10.0, Edge::Bottom),
            (-1900.0, 500.0, Edge::Left),
            (-1900.0, 10.0, Edge::Left),
            (-20.0, 600.0, Edge::Right),
            (-1500.0, 1039.0, Edge::Bottom),
        ] {
            assert_eq!(nearest(LEFT, x, y), edge, "{x} {y}");
        }
    }

    #[test]
    fn each_place_keeps_its_edge_as_the_bar_grows() {
        assert_eq!(at(LEFT, Edge::Bottom, 100, 20, 12), (-1010, 1008));
        assert_eq!(at(LEFT, Edge::Bottom, 420, 180, 12), (-1170, 848));
        assert_eq!(at(LEFT, Edge::Left, 18, 56, 12), (-1908, 492));
        assert_eq!(at(LEFT, Edge::Left, 420, 180, 12), (-1908, 430));
        assert_eq!(at(LEFT, Edge::Right, 18, 56, 12), (-30, 492));
        assert_eq!(at(LEFT, Edge::Right, 420, 180, 12), (-432, 430));
    }

    #[test]
    fn the_bar_stays_inside_a_screen_it_hardly_fits() {
        let small = Area { x: 0, y: 30, width: 400, height: 100 };
        for edge in [Edge::Bottom, Edge::Left, Edge::Right] {
            let (x, y) = at(small, edge, 420, 180, 16);
            assert_eq!((x, y), (0, 30), "{edge:?}");
            let (x, y) = at(small, edge, 395, 95, 16);
            assert!((0..=5).contains(&x) && (30..=35).contains(&y), "{edge:?} {x} {y}");
        }
    }

    #[test]
    fn the_pill_with_its_list_of_languages_fits_a_small_screen_at_every_side() {
        // 1280 by 720 at 150 %, less the taskbar: the list above the pill, or beside it
        let small = Area { x: 0, y: 0, width: 1280, height: 672 };
        for (edge, width, height) in [(Edge::Bottom, 402, 543), (Edge::Left, 510, 492), (Edge::Right, 510, 492)] {
            let (x, y) = at(small, edge, width, height, 18);
            assert!(x >= 0 && y >= 0 && x + width <= small.width && y + height <= small.height, "{edge:?}");
            // it keeps its side, and the pill its place along it
            match edge {
                Edge::Bottom => assert_eq!((x, y + height), (439, 654)),
                Edge::Left => assert_eq!((x, y + height / 2), (18, 336)),
                Edge::Right => assert_eq!((x + width, y + height / 2), (1262, 336)),
            }
        }
    }

    #[test]
    fn a_monitor_that_is_gone_is_not_picked() {
        let names = [Some("one"), None, Some("two")];
        assert_eq!(saved_monitor(names.into_iter(), Some("two")), Some(2));
        assert_eq!(saved_monitor(names.into_iter(), Some("three")), None);
        assert_eq!(saved_monitor(names.into_iter(), None), None);
    }

    #[test]
    fn only_a_window_over_the_whole_screen_is_full_screen() {
        let screen = Area { x: 0, y: 0, width: 1920, height: 1080 };
        assert!(covers(screen, screen));
        // maximized, above the taskbar: its borders reach outside the screen but not under the taskbar
        assert!(!covers(Area { x: -8, y: -8, width: 1936, height: 1056 }, screen));
        assert!(!covers(Area { x: 1920, y: 0, width: 1920, height: 1080 }, screen));
    }
}
