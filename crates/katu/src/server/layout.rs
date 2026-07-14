//! Binary split-tree layout for panes within a window, tmux-style: each
//! split divides a leaf in two, and closing a pane collapses its parent.

use serde::{Deserialize, Serialize};

pub type PaneId = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitDir {
    /// A vertical divider: the panes end up side by side.
    Vertical,
    /// A horizontal divider: the panes end up stacked.
    Horizontal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Leaf(PaneId),
    Split {
        dir: SplitDir,
        /// Percentage of the available space given to `first` (15–85).
        ratio: u16,
        first: Box<Node>,
        second: Box<Node>,
    },
}

/// New splits share the space evenly.
pub const DEFAULT_RATIO: u16 = 50;
const MIN_RATIO: u16 = 15;
const MAX_RATIO: u16 = 85;
/// Ratio change per resize step.
pub const RESIZE_STEP: i16 = 5;

/// One border line drawn between sibling panes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Border {
    pub dir: SplitDir,
    pub x: u16,
    pub y: u16,
    pub len: u16,
}

#[derive(Debug, Default)]
pub struct Regions {
    pub panes: Vec<(PaneId, Rect)>,
    pub borders: Vec<Border>,
}

const MIN_PANE_COLS: u16 = 8;
const MIN_PANE_ROWS: u16 = 3;

/// Whether a pane of this size can be split without either half dropping
/// below a usable minimum (one row/column goes to the border).
pub fn can_split(rect: Rect, dir: SplitDir) -> bool {
    match dir {
        SplitDir::Vertical => rect.cols > MIN_PANE_COLS * 2,
        SplitDir::Horizontal => rect.rows > MIN_PANE_ROWS * 2,
    }
}

/// Computes every pane's rectangle and the borders between them.
pub fn regions(root: &Node, area: Rect) -> Regions {
    let mut out = Regions::default();
    walk(root, area, &mut out);
    out
}

fn walk(node: &Node, rect: Rect, out: &mut Regions) {
    match node {
        Node::Leaf(id) => out.panes.push((*id, rect)),
        Node::Split {
            dir: dir @ SplitDir::Vertical,
            ratio,
            first,
            second,
        } => {
            let avail = rect.cols.saturating_sub(1);
            let first_cols = share(avail, *ratio);
            let second_cols = avail - first_cols;
            out.borders.push(Border {
                dir: *dir,
                x: rect.x + first_cols,
                y: rect.y,
                len: rect.rows,
            });
            walk(
                first,
                Rect {
                    cols: first_cols,
                    ..rect
                },
                out,
            );
            walk(
                second,
                Rect {
                    x: rect.x + first_cols + 1,
                    cols: second_cols,
                    ..rect
                },
                out,
            );
        }
        Node::Split {
            dir: dir @ SplitDir::Horizontal,
            ratio,
            first,
            second,
        } => {
            let avail = rect.rows.saturating_sub(1);
            let first_rows = share(avail, *ratio);
            let second_rows = avail - first_rows;
            out.borders.push(Border {
                dir: *dir,
                x: rect.x,
                y: rect.y + first_rows,
                len: rect.cols,
            });
            walk(
                first,
                Rect {
                    rows: first_rows,
                    ..rect
                },
                out,
            );
            walk(
                second,
                Rect {
                    y: rect.y + first_rows + 1,
                    rows: second_rows,
                    ..rect
                },
                out,
            );
        }
    }
}

/// Splits the available size by ratio, keeping both halves non-empty.
fn share(avail: u16, ratio: u16) -> u16 {
    if avail < 2 {
        return avail;
    }
    (u32::from(avail) * u32::from(ratio) / 100).clamp(1, u32::from(avail) - 1) as u16
}

/// Adjusts the split directly containing the target leaf: positive `grow`
/// gives the target's side more space. Returns false when the pane has no
/// parent split.
pub fn resize_split(node: &mut Node, target: PaneId, grow: i16) -> bool {
    let Node::Split {
        ratio,
        first,
        second,
        ..
    } = node
    else {
        return false;
    };
    let first_is_target = matches!(&**first, Node::Leaf(id) if *id == target);
    let second_is_target = matches!(&**second, Node::Leaf(id) if *id == target);
    if first_is_target || second_is_target {
        let delta = if first_is_target { grow } else { -grow };
        *ratio = (*ratio as i16 + delta).clamp(MIN_RATIO as i16, MAX_RATIO as i16) as u16;
        return true;
    }
    resize_split(first, target, grow) || resize_split(second, target, grow)
}

/// Moves the divider of the nearest enclosing split with the given
/// orientation: positive `delta` moves it right/down. Returns false when
/// no such split encloses the target.
pub fn resize_divider(node: &mut Node, target: PaneId, dir: SplitDir, delta: i16) -> bool {
    let Node::Split {
        dir: node_dir,
        ratio,
        first,
        second,
    } = node
    else {
        return false;
    };
    // Deepest matching split wins: it is the divider next to the pane.
    if resize_divider(first, target, dir, delta) || resize_divider(second, target, dir, delta) {
        return true;
    }
    if *node_dir == dir && (contains(first, target) || contains(second, target)) {
        *ratio = (*ratio as i16 + delta).clamp(MIN_RATIO as i16, MAX_RATIO as i16) as u16;
        return true;
    }
    false
}

/// Replaces the target leaf with a split holding the target and a new pane.
pub fn split_leaf(node: &mut Node, target: PaneId, dir: SplitDir, new_pane: PaneId) -> bool {
    match node {
        Node::Leaf(id) if *id == target => {
            *node = Node::Split {
                dir,
                ratio: DEFAULT_RATIO,
                first: Box::new(Node::Leaf(target)),
                second: Box::new(Node::Leaf(new_pane)),
            };
            true
        }
        Node::Leaf(_) => false,
        Node::Split { first, second, .. } => {
            split_leaf(first, target, dir, new_pane) || split_leaf(second, target, dir, new_pane)
        }
    }
}

/// Pane ids in layout order (left-to-right, top-to-bottom traversal).
pub fn leaves(node: &Node) -> Vec<PaneId> {
    match node {
        Node::Leaf(id) => vec![*id],
        Node::Split { first, second, .. } => {
            let mut ids = leaves(first);
            ids.extend(leaves(second));
            ids
        }
    }
}

pub fn contains(node: &Node, id: PaneId) -> bool {
    match node {
        Node::Leaf(leaf) => *leaf == id,
        Node::Split { first, second, .. } => contains(first, id) || contains(second, id),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Removed {
    NotFound,
    /// The pane's sibling took over the parent's space.
    Collapsed,
    /// The pane was the window's only one; the window itself should close.
    WholeWindow,
}

/// Removes a leaf, collapsing its parent split.
pub fn remove_leaf(node: &mut Node, target: PaneId) -> Removed {
    if matches!(node, Node::Leaf(id) if *id == target) {
        return Removed::WholeWindow;
    }
    remove_inner(node, target)
}

fn remove_inner(node: &mut Node, target: PaneId) -> Removed {
    let Node::Split { first, second, .. } = node else {
        return Removed::NotFound;
    };
    let first_is_target = matches!(&**first, Node::Leaf(id) if *id == target);
    let second_is_target = matches!(&**second, Node::Leaf(id) if *id == target);
    if first_is_target || second_is_target {
        let survivor = if first_is_target { second } else { first };
        let survivor = std::mem::replace(&mut **survivor, Node::Leaf(PaneId::MAX));
        *node = survivor;
        return Removed::Collapsed;
    }
    match remove_inner(first, target) {
        Removed::NotFound => remove_inner(second, target),
        outcome => outcome,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect {
        x: 0,
        y: 0,
        cols: 81,
        rows: 24,
    };

    #[test]
    fn single_pane_fills_area() {
        let root = Node::Leaf(1);
        let regions = regions(&root, AREA);
        assert_eq!(regions.panes, vec![(1, AREA)]);
        assert!(regions.borders.is_empty());
    }

    #[test]
    fn vertical_split_divides_columns() {
        let mut root = Node::Leaf(1);
        assert!(split_leaf(&mut root, 1, SplitDir::Vertical, 2));
        let regions = regions(&root, AREA);
        let (_, left) = regions.panes[0];
        let (_, right) = regions.panes[1];
        assert_eq!(left.cols + right.cols + 1, AREA.cols); // one border column
        assert_eq!(left.rows, AREA.rows);
        assert_eq!(right.x, left.cols + 1);
        assert_eq!(regions.borders.len(), 1);
    }

    #[test]
    fn horizontal_split_divides_rows() {
        let mut root = Node::Leaf(1);
        assert!(split_leaf(&mut root, 1, SplitDir::Horizontal, 2));
        let regions = regions(&root, AREA);
        let (_, top) = regions.panes[0];
        let (_, bottom) = regions.panes[1];
        assert_eq!(top.rows + bottom.rows + 1, AREA.rows);
        assert_eq!(bottom.y, top.rows + 1);
    }

    #[test]
    fn remove_collapses_sibling() {
        let mut root = Node::Leaf(1);
        split_leaf(&mut root, 1, SplitDir::Vertical, 2);
        split_leaf(&mut root, 2, SplitDir::Horizontal, 3);
        assert_eq!(remove_leaf(&mut root, 2), Removed::Collapsed);
        assert_eq!(leaves(&root), vec![1, 3]);
        assert_eq!(remove_leaf(&mut root, 3), Removed::Collapsed);
        assert_eq!(root, Node::Leaf(1));
        assert_eq!(remove_leaf(&mut root, 1), Removed::WholeWindow);
    }

    #[test]
    fn remove_missing_pane_reports_not_found() {
        let mut root = Node::Leaf(1);
        split_leaf(&mut root, 1, SplitDir::Vertical, 2);
        assert_eq!(remove_leaf(&mut root, 9), Removed::NotFound);
    }

    #[test]
    fn resize_moves_the_shared_border() {
        let mut root = Node::Leaf(1);
        split_leaf(&mut root, 1, SplitDir::Vertical, 2);
        let before = regions(&root, AREA).panes[0].1.cols;
        assert!(resize_split(&mut root, 1, RESIZE_STEP));
        let grown = regions(&root, AREA).panes[0].1.cols;
        assert!(grown > before, "{grown} > {before}");
        // Growing pane 2 shrinks pane 1 again.
        assert!(resize_split(&mut root, 2, RESIZE_STEP));
        assert_eq!(regions(&root, AREA).panes[0].1.cols, before);
    }

    #[test]
    fn resize_divider_targets_the_matching_axis() {
        // Vertical split of (1 | 2), then 2 splits horizontally into 2/3.
        let mut root = Node::Leaf(1);
        split_leaf(&mut root, 1, SplitDir::Vertical, 2);
        split_leaf(&mut root, 2, SplitDir::Horizontal, 3);
        // Moving a vertical divider from pane 3 adjusts the outer split.
        let before = regions(&root, AREA).panes[0].1.cols;
        assert!(resize_divider(
            &mut root,
            3,
            SplitDir::Vertical,
            RESIZE_STEP
        ));
        assert!(regions(&root, AREA).panes[0].1.cols > before);
        // Moving a horizontal divider from pane 3 adjusts the inner split.
        let top_before = regions(&root, AREA).panes[1].1.rows;
        assert!(resize_divider(
            &mut root,
            3,
            SplitDir::Horizontal,
            RESIZE_STEP
        ));
        assert!(regions(&root, AREA).panes[1].1.rows > top_before);
        // Pane 1 has no horizontal ancestor split.
        assert!(!resize_divider(
            &mut root,
            1,
            SplitDir::Horizontal,
            RESIZE_STEP
        ));
    }

    #[test]
    fn resize_ratio_is_clamped() {
        let mut root = Node::Leaf(1);
        split_leaf(&mut root, 1, SplitDir::Vertical, 2);
        for _ in 0..50 {
            resize_split(&mut root, 1, RESIZE_STEP);
        }
        let Node::Split { ratio, .. } = &root else {
            panic!("expected split");
        };
        assert_eq!(*ratio, 85);
        assert!(!resize_split(&mut root, 9, RESIZE_STEP), "unknown pane");
    }

    #[test]
    fn split_respects_minimum_sizes() {
        let tiny = Rect {
            x: 0,
            y: 0,
            cols: 10,
            rows: 5,
        };
        assert!(!can_split(tiny, SplitDir::Vertical));
        assert!(!can_split(tiny, SplitDir::Horizontal));
        assert!(can_split(AREA, SplitDir::Vertical));
        assert!(can_split(AREA, SplitDir::Horizontal));
    }
}
