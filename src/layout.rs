//! The layout engine. Pure: a pane tree and a rectangle go in, rectangles
//! come out. No I/O, no global state.
//!
//! Every workspace keeps one binary split tree. The dwindle layout uses the
//! tree directly; master-stack, grid and monocle use its leaf order. Floating
//! panes live outside the tree (see `workspace.rs`).

use crate::frame::Rect;
use crate::notify::PaneId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    /// Children side by side: `a` left, `b` right.
    Horizontal,
    /// Children stacked: `a` top, `b` bottom.
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    pub fn parse(s: &str) -> Option<Direction> {
        match s {
            "left" | "l" | "h" | "west" => Some(Direction::Left),
            "right" | "r" | "east" => Some(Direction::Right),
            "up" | "u" | "k" | "north" => Some(Direction::Up),
            "down" | "d" | "j" | "south" => Some(Direction::Down),
            _ => None,
        }
    }
    pub fn axis(self) -> Dir {
        match self {
            Direction::Left | Direction::Right => Dir::Horizontal,
            Direction::Up | Direction::Down => Dir::Vertical,
        }
    }
    pub fn sign(self) -> i32 {
        match self {
            Direction::Left | Direction::Up => -1,
            Direction::Right | Direction::Down => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LayoutKind {
    Dwindle,
    MasterStack,
    Grid,
    Monocle,
    Floating,
}

impl LayoutKind {
    pub const ALL: [LayoutKind; 5] =
        [LayoutKind::Dwindle, LayoutKind::MasterStack, LayoutKind::Grid, LayoutKind::Monocle, LayoutKind::Floating];

    pub fn parse(s: &str) -> Option<LayoutKind> {
        match s.to_ascii_lowercase().replace('_', "-").as_str() {
            "dwindle" | "bsp" | "binary" => Some(LayoutKind::Dwindle),
            "master-stack" | "master" | "masterstack" | "tall" => Some(LayoutKind::MasterStack),
            "grid" => Some(LayoutKind::Grid),
            "monocle" | "max" | "full" => Some(LayoutKind::Monocle),
            "floating" | "float" | "free" => Some(LayoutKind::Floating),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            LayoutKind::Dwindle => "dwindle",
            LayoutKind::MasterStack => "master-stack",
            LayoutKind::Grid => "grid",
            LayoutKind::Monocle => "monocle",
            LayoutKind::Floating => "floating",
        }
    }
    /// Short symbol for the bar.
    pub fn symbol(self) -> &'static str {
        match self {
            LayoutKind::Dwindle => "[]=",
            LayoutKind::MasterStack => "[M]",
            LayoutKind::Grid => "[#]",
            LayoutKind::Monocle => "[1]",
            LayoutKind::Floating => "><>",
        }
    }
    pub fn cycle(self, step: i32, order: &[LayoutKind]) -> LayoutKind {
        let order = if order.is_empty() { &LayoutKind::ALL[..] } else { order };
        let i = order.iter().position(|k| *k == self).unwrap_or(0) as i32;
        let n = order.len() as i32;
        order[((i + step) % n + n) as usize % n as usize]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Leaf(PaneId),
    Split { dir: Dir, ratio: f32, a: Box<Node>, b: Box<Node> },
}

/// A path from the root: `false` = `a`, `true` = `b`.
pub type Path = Vec<bool>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    pub root: Option<Node>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitHint {
    /// Pick from the target's shape (wide → side by side).
    Auto,
    Horizontal,
    Vertical,
}

impl Tree {
    pub fn new() -> Tree {
        Tree { root: None }
    }

    pub fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    pub fn leaves(&self) -> Vec<PaneId> {
        fn walk(n: &Node, out: &mut Vec<PaneId>) {
            match n {
                Node::Leaf(id) => out.push(*id),
                Node::Split { a, b, .. } => {
                    walk(a, out);
                    walk(b, out);
                }
            }
        }
        let mut out = Vec::new();
        if let Some(r) = &self.root {
            walk(r, &mut out);
        }
        out
    }

    pub fn len(&self) -> usize {
        self.leaves().len()
    }

    pub fn contains(&self, id: PaneId) -> bool {
        self.path_to(id).is_some()
    }

    pub fn path_to(&self, id: PaneId) -> Option<Path> {
        fn find(n: &Node, id: PaneId, path: &mut Path) -> bool {
            match n {
                Node::Leaf(x) => *x == id,
                Node::Split { a, b, .. } => {
                    path.push(false);
                    if find(a, id, path) {
                        return true;
                    }
                    path.pop();
                    path.push(true);
                    if find(b, id, path) {
                        return true;
                    }
                    path.pop();
                    false
                }
            }
        }
        let mut path = Vec::new();
        let root = self.root.as_ref()?;
        find(root, id, &mut path).then_some(path)
    }

    pub fn node_mut(&mut self, path: &[bool]) -> Option<&mut Node> {
        let mut n = self.root.as_mut()?;
        for &side in path {
            n = match n {
                Node::Split { a, b, .. } => {
                    if side {
                        b
                    } else {
                        a
                    }
                }
                Node::Leaf(_) => return None,
            };
        }
        Some(n)
    }

    /// Insert `new` by splitting `target` (or the last leaf). `area` is the
    /// target's current rectangle, used by `SplitHint::Auto`.
    pub fn insert(&mut self, target: Option<PaneId>, new: PaneId, hint: SplitHint, target_area: Rect) {
        let Some(root) = self.root.as_mut() else {
            self.root = Some(Node::Leaf(new));
            return;
        };
        let target = target.filter(|t| leaf_mut(root, *t).is_some()).or_else(|| last_leaf(root));
        let Some(t) = target else { return };
        let dir = match hint {
            SplitHint::Horizontal => Dir::Horizontal,
            SplitHint::Vertical => Dir::Vertical,
            // Cells are about twice as tall as wide.
            SplitHint::Auto => {
                if target_area.w >= target_area.h.saturating_mul(2) {
                    Dir::Horizontal
                } else {
                    Dir::Vertical
                }
            }
        };
        if let Some(leaf) = leaf_mut(root, t) {
            let old = std::mem::replace(leaf, Node::Leaf(0));
            *leaf = Node::Split { dir, ratio: 0.5, a: Box::new(old), b: Box::new(Node::Leaf(new)) };
        }
    }

    /// Append `new` at the end of the leaf order without a geometric target
    /// (used when moving panes between workspaces).
    pub fn push(&mut self, new: PaneId, area: Rect) {
        let last = self.root.as_ref().and_then(last_leaf);
        self.insert(last, new, SplitHint::Auto, area);
    }

    /// Remove a pane; its sibling takes the parent's place.
    pub fn remove(&mut self, id: PaneId) -> bool {
        let Some(path) = self.path_to(id) else { return false };
        if path.is_empty() {
            self.root = None;
            return true;
        }
        let (parent_path, side) = path.split_at(path.len() - 1);
        let Some(parent) = self.node_mut(parent_path) else { return false };
        if let Node::Split { a, b, .. } = parent {
            let sibling = if side[0] { std::mem::replace(a.as_mut(), Node::Leaf(0)) } else { std::mem::replace(b.as_mut(), Node::Leaf(0)) };
            *parent = sibling;
        }
        true
    }

    pub fn swap(&mut self, x: PaneId, y: PaneId) {
        fn walk(n: &mut Node, x: PaneId, y: PaneId) {
            match n {
                Node::Leaf(id) => {
                    if *id == x {
                        *id = y;
                    } else if *id == y {
                        *id = x;
                    }
                }
                Node::Split { a, b, .. } => {
                    walk(a, x, y);
                    walk(b, x, y);
                }
            }
        }
        if x != y
            && let Some(r) = self.root.as_mut()
        {
            walk(r, x, y);
        }
    }

    /// Reset every split ratio to 0.5.
    pub fn balance(&mut self) {
        fn walk(n: &mut Node) {
            if let Node::Split { ratio, a, b, .. } = n {
                *ratio = 0.5;
                walk(a);
                walk(b);
            }
        }
        if let Some(r) = self.root.as_mut() {
            walk(r);
        }
    }

    /// Move the nearest border of `id` along `direction` by `cells`
    /// (dwindle). Returns false when there is no such border.
    pub fn resize(&mut self, id: PaneId, direction: Direction, cells: i32, area: Rect, gap: u16) -> bool {
        let Some(path) = self.path_to(id) else { return false };
        let axis = direction.axis();
        // Walk from the leaf up to find the nearest split on this axis.
        for depth in (0..path.len()).rev() {
            let split_path = &path[..depth];
            let split_area = area_of(self.root.as_ref(), split_path, area, gap);
            if let Some(Node::Split { dir, ratio, .. }) = self.node_mut(split_path)
                && *dir == axis
            {
                let extent = match axis {
                    Dir::Horizontal => split_area.w,
                    Dir::Vertical => split_area.h,
                }
                .saturating_sub(gap)
                .max(1) as f32;
                *ratio = (*ratio + direction.sign() as f32 * cells as f32 / extent).clamp(0.05, 0.95);
                return true;
            }
        }
        false
    }

    /// Set a split's ratio so its boundary lands on cell `pos` (mouse drag).
    pub fn set_split_at(&mut self, path: &[bool], pos: u16, split_area: Rect, gap: u16) {
        if let Some(Node::Split { dir, ratio, .. }) = self.node_mut(path) {
            let (start, extent) = match dir {
                Dir::Horizontal => (split_area.x, split_area.w),
                Dir::Vertical => (split_area.y, split_area.h),
            };
            let avail = extent.saturating_sub(gap).max(1) as f32;
            // `pos` becomes the last cell of the first side.
            let r = (pos.saturating_sub(start) as f32 + 1.0) / avail;
            *ratio = r.clamp(0.05, 0.95);
        }
    }
}

fn leaf_mut(n: &mut Node, id: PaneId) -> Option<&mut Node> {
    match n {
        Node::Leaf(x) if *x == id => Some(n),
        Node::Leaf(_) => None,
        Node::Split { a, b, .. } => {
            if let Some(found) = leaf_mut(a, id) {
                return Some(found);
            }
            leaf_mut(b, id)
        }
    }
}

fn last_leaf(n: &Node) -> Option<PaneId> {
    match n {
        Node::Leaf(id) => Some(*id),
        Node::Split { b, .. } => last_leaf(b),
    }
}

/// Split `r` along `dir` at `ratio`, leaving `gap` cells between the halves.
pub fn split_rect(r: Rect, dir: Dir, ratio: f32, gap: u16) -> (Rect, Rect) {
    match dir {
        Dir::Horizontal => {
            let avail = r.w.saturating_sub(gap);
            if avail < 2 {
                return (r, Rect::new(r.right(), r.y, 0, r.h));
            }
            let aw = ((avail as f32 * ratio).round() as u16).clamp(1, avail - 1);
            (Rect::new(r.x, r.y, aw, r.h), Rect::new(r.x + aw + gap, r.y, avail - aw, r.h))
        }
        Dir::Vertical => {
            let avail = r.h.saturating_sub(gap);
            if avail < 2 {
                return (r, Rect::new(r.x, r.bottom(), r.w, 0));
            }
            let ah = ((avail as f32 * ratio).round() as u16).clamp(1, avail - 1);
            (Rect::new(r.x, r.y, r.w, ah), Rect::new(r.x, r.y + ah + gap, r.w, avail - ah))
        }
    }
}

/// The rectangle a subtree occupies in dwindle layout.
fn area_of(root: Option<&Node>, path: &[bool], area: Rect, gap: u16) -> Rect {
    let mut n = match root {
        Some(n) => n,
        None => return area,
    };
    let mut r = area;
    for &side in path {
        match n {
            Node::Split { dir, ratio, a, b } => {
                let (ra, rb) = split_rect(r, *dir, *ratio, gap);
                if side {
                    r = rb;
                    n = b;
                } else {
                    r = ra;
                    n = a;
                }
            }
            Node::Leaf(_) => break,
        }
    }
    r
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// Cells between panes.
    pub gaps_in: u16,
    /// Cells between panes and the edge of the area.
    pub gaps_out: u16,
    /// Master-stack: fraction of width given to the master column.
    pub master_ratio: f32,
    /// Master-stack: number of panes in the master column.
    pub master_count: usize,
    /// Monocle: the pane to show.
    pub focused: Option<PaneId>,
}

impl Default for Params {
    fn default() -> Params {
        Params { gaps_in: 0, gaps_out: 0, master_ratio: 0.55, master_count: 1, focused: None }
    }
}

/// What a draggable divider controls.
#[derive(Clone, Debug, PartialEq)]
pub enum DividerKind {
    /// A dwindle split, by path.
    Split(Path),
    /// The master-stack master ratio.
    MasterRatio,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Divider {
    pub kind: DividerKind,
    /// Orientation of the split: Horizontal means a vertical line you drag sideways.
    pub dir: Dir,
    /// The area being split (to convert a mouse position into a ratio).
    pub area: Rect,
    /// Cells of the boundary: the last column/row of the first side through
    /// the first column/row of the second side.
    pub hit: Rect,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub tiles: Vec<(PaneId, Rect)>,
    pub dividers: Vec<Divider>,
}

impl Layout {
    pub fn rect_of(&self, id: PaneId) -> Option<Rect> {
        self.tiles.iter().find(|(p, _)| *p == id).map(|(_, r)| *r)
    }
}

/// Compute tiled rectangles. Floating panes are not part of this.
pub fn compute(kind: LayoutKind, tree: &Tree, area: Rect, p: &Params) -> Layout {
    let area = area.inset(p.gaps_out);
    let mut out = Layout::default();
    if area.is_empty() {
        return out;
    }
    match kind {
        LayoutKind::Dwindle => {
            if let Some(root) = &tree.root {
                dwindle(root, area, p.gaps_in, &mut Vec::new(), &mut out);
            }
        }
        LayoutKind::MasterStack => master_stack(&tree.leaves(), area, p, &mut out),
        LayoutKind::Grid => grid(&tree.leaves(), area, p.gaps_in, &mut out),
        LayoutKind::Monocle => {
            let leaves = tree.leaves();
            let shown = p.focused.filter(|f| leaves.contains(f)).or_else(|| leaves.first().copied());
            if let Some(id) = shown {
                out.tiles.push((id, area));
            }
        }
        // Everything floats; nothing is tiled.
        LayoutKind::Floating => {}
    }
    out
}

fn boundary_hit(a: Rect, b: Rect, dir: Dir) -> Rect {
    match dir {
        Dir::Horizontal => Rect::new(a.right().saturating_sub(1), a.y, b.x + 1 - (a.right().saturating_sub(1)), a.h),
        Dir::Vertical => Rect::new(a.x, a.bottom().saturating_sub(1), a.w, b.y + 1 - (a.bottom().saturating_sub(1))),
    }
}

fn dwindle(n: &Node, r: Rect, gap: u16, path: &mut Path, out: &mut Layout) {
    match n {
        Node::Leaf(id) => out.tiles.push((*id, r)),
        Node::Split { dir, ratio, a, b } => {
            let (ra, rb) = split_rect(r, *dir, *ratio, gap);
            if !rb.is_empty() {
                out.dividers.push(Divider { kind: DividerKind::Split(path.clone()), dir: *dir, area: r, hit: boundary_hit(ra, rb, *dir) });
            }
            path.push(false);
            dwindle(a, ra, gap, path, out);
            path.pop();
            path.push(true);
            dwindle(b, rb, gap, path, out);
            path.pop();
        }
    }
}

/// Split `r` into `n` equal parts along `dir`.
fn even_split(r: Rect, n: usize, dir: Dir, gap: u16) -> Vec<Rect> {
    let n16 = n as u16;
    let total = match dir {
        Dir::Horizontal => r.w,
        Dir::Vertical => r.h,
    };
    let avail = total.saturating_sub(gap * n16.saturating_sub(1));
    let base = avail / n16.max(1);
    let extra = avail % n16.max(1);
    let mut pos = match dir {
        Dir::Horizontal => r.x,
        Dir::Vertical => r.y,
    };
    (0..n16)
        .map(|i| {
            let size = base + u16::from(i < extra);
            let rect = match dir {
                Dir::Horizontal => Rect::new(pos, r.y, size, r.h),
                Dir::Vertical => Rect::new(r.x, pos, r.w, size),
            };
            pos += size + gap;
            rect
        })
        .collect()
}

fn master_stack(leaves: &[PaneId], area: Rect, p: &Params, out: &mut Layout) {
    if leaves.is_empty() {
        return;
    }
    let mc = p.master_count.max(1).min(leaves.len());
    let (masters, stack) = leaves.split_at(mc);
    if stack.is_empty() {
        for (id, r) in masters.iter().zip(even_split(area, masters.len(), Dir::Vertical, p.gaps_in)) {
            out.tiles.push((*id, r));
        }
        return;
    }
    let (ma, sa) = split_rect(area, Dir::Horizontal, p.master_ratio, p.gaps_in);
    out.dividers.push(Divider { kind: DividerKind::MasterRatio, dir: Dir::Horizontal, area, hit: boundary_hit(ma, sa, Dir::Horizontal) });
    for (id, r) in masters.iter().zip(even_split(ma, masters.len(), Dir::Vertical, p.gaps_in)) {
        out.tiles.push((*id, r));
    }
    for (id, r) in stack.iter().zip(even_split(sa, stack.len(), Dir::Vertical, p.gaps_in)) {
        out.tiles.push((*id, r));
    }
}

/// Choose a column count whose cells are closest to square (cells are ~1:2).
pub fn grid_columns(n: usize, area: Rect) -> usize {
    if n == 0 {
        return 0;
    }
    let mut best = (f32::MAX, 1);
    for cols in 1..=n {
        let rows = n.div_ceil(cols);
        let cw = area.w as f32 / cols as f32;
        let ch = area.h as f32 * 2.0 / rows as f32;
        let empty = (cols * rows - n) as f32;
        let score = (cw / ch).ln().abs() + empty * 0.15;
        if score < best.0 {
            best = (score, cols);
        }
    }
    best.1
}

fn grid(leaves: &[PaneId], area: Rect, gap: u16, out: &mut Layout) {
    let n = leaves.len();
    if n == 0 {
        return;
    }
    let cols = grid_columns(n, area);
    let rows = n.div_ceil(cols);
    let row_rects = even_split(area, rows, Dir::Vertical, gap);
    let mut it = leaves.iter();
    for (ri, rr) in row_rects.iter().enumerate() {
        let in_row = if ri + 1 == rows { n - cols * (rows - 1) } else { cols };
        for r in even_split(*rr, in_row, Dir::Horizontal, gap) {
            if let Some(id) = it.next() {
                out.tiles.push((*id, r));
            }
        }
    }
}

/// The pane whose rectangle is the best match in `dir` from `from`.
pub fn neighbor(tiles: &[(PaneId, Rect)], from: PaneId, dir: Direction) -> Option<PaneId> {
    let cur = tiles.iter().find(|(id, _)| *id == from)?.1;
    let (cx, cy) = (cur.x as i32 * 2 + cur.w as i32, cur.y as i32 * 2 + cur.h as i32); // doubled centers
    let mut best: Option<((i32, i32, i32), PaneId)> = None;
    for (id, r) in tiles {
        if *id == from {
            continue;
        }
        let (gap, overlap) = match dir {
            Direction::Right => (r.x as i32 - cur.right() as i32, overlap(cur.y, cur.h, r.y, r.h)),
            Direction::Left => (cur.x as i32 - r.right() as i32, overlap(cur.y, cur.h, r.y, r.h)),
            Direction::Down => (r.y as i32 - cur.bottom() as i32, overlap(cur.x, cur.w, r.x, r.w)),
            Direction::Up => (cur.y as i32 - r.bottom() as i32, overlap(cur.x, cur.w, r.x, r.w)),
        };
        if gap < 0 {
            continue; // not on that side
        }
        let (rx, ry) = (r.x as i32 * 2 + r.w as i32, r.y as i32 * 2 + r.h as i32);
        let dist = (rx - cx).abs() + (ry - cy).abs();
        // Prefer: overlapping on the cross axis, then closest edge, then closest center.
        let key = (i32::from(overlap <= 0), gap, dist);
        if best.as_ref().is_none_or(|(k, _)| key < *k) {
            best = Some((key, *id));
        }
    }
    best.map(|(_, id)| id)
}

fn overlap(a: u16, al: u16, b: u16, bl: u16) -> i32 {
    let start = a.max(b) as i32;
    let end = (a + al).min(b + bl) as i32;
    end - start
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0, 0, 100, 40);

    fn tree_of(ids: &[PaneId]) -> Tree {
        let mut t = Tree::new();
        let mut last = None;
        for &id in ids {
            let area = last.and_then(|l| compute(LayoutKind::Dwindle, &t, AREA, &Params::default()).rect_of(l)).unwrap_or(AREA);
            t.insert(last, id, SplitHint::Auto, area);
            last = Some(id);
        }
        t
    }

    fn total_area(l: &Layout) -> u32 {
        l.tiles.iter().map(|(_, r)| r.w as u32 * r.h as u32).sum()
    }

    fn assert_no_overlap(l: &Layout) {
        for (i, (_, a)) in l.tiles.iter().enumerate() {
            for (_, b) in &l.tiles[i + 1..] {
                assert!(a.intersect(b).is_empty(), "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn single_pane_fills_area() {
        let t = tree_of(&[1]);
        for kind in [LayoutKind::Dwindle, LayoutKind::MasterStack, LayoutKind::Grid, LayoutKind::Monocle] {
            assert_eq!(compute(kind, &t, AREA, &Params::default()).tiles, vec![(1, AREA)], "{kind:?}");
        }
    }

    #[test]
    fn dwindle_splits_wide_then_tall() {
        let t = tree_of(&[1, 2, 3]);
        let l = compute(LayoutKind::Dwindle, &t, AREA, &Params::default());
        assert_eq!(l.rect_of(1), Some(Rect::new(0, 0, 50, 40)));
        assert_eq!(l.rect_of(2), Some(Rect::new(50, 0, 50, 20)));
        assert_eq!(l.rect_of(3), Some(Rect::new(50, 20, 50, 20)));
        assert_eq!(l.dividers.len(), 2);
        assert_no_overlap(&l);
        assert_eq!(total_area(&l), 100 * 40);
    }

    #[test]
    fn layouts_tile_without_overlap_or_holes() {
        for n in 1..=9 {
            let ids: Vec<PaneId> = (1..=n).collect();
            let t = tree_of(&ids);
            for kind in [LayoutKind::Dwindle, LayoutKind::MasterStack, LayoutKind::Grid] {
                let l = compute(kind, &t, AREA, &Params::default());
                assert_eq!(l.tiles.len(), n as usize, "{kind:?} n={n}");
                assert_no_overlap(&l);
                assert_eq!(total_area(&l), 100 * 40, "{kind:?} n={n}");
            }
        }
    }

    #[test]
    fn gaps_are_respected() {
        let t = tree_of(&[1, 2]);
        let p = Params { gaps_in: 2, gaps_out: 1, ..Params::default() };
        let l = compute(LayoutKind::Dwindle, &t, AREA, &p);
        let (a, b) = (l.rect_of(1).unwrap(), l.rect_of(2).unwrap());
        assert_eq!(a.x, 1);
        assert_eq!(a.y, 1);
        assert_eq!(b.x - a.right(), 2);
        assert_eq!(b.right(), 99);
        assert_eq!(a.bottom(), 39);
    }

    #[test]
    fn removing_rebalances() {
        let mut t = tree_of(&[1, 2, 3]);
        assert!(t.remove(2));
        let l = compute(LayoutKind::Dwindle, &t, AREA, &Params::default());
        assert_eq!(l.rect_of(1), Some(Rect::new(0, 0, 50, 40)));
        assert_eq!(l.rect_of(3), Some(Rect::new(50, 0, 50, 40)));
        assert!(t.remove(1));
        assert!(t.remove(3));
        assert!(t.is_empty());
        assert!(!t.remove(3));
    }

    #[test]
    fn master_stack_shape() {
        let t = tree_of(&[1, 2, 3]);
        let l = compute(LayoutKind::MasterStack, &t, AREA, &Params { master_ratio: 0.6, ..Params::default() });
        assert_eq!(l.rect_of(1), Some(Rect::new(0, 0, 60, 40)));
        assert_eq!(l.rect_of(2), Some(Rect::new(60, 0, 40, 20)));
        assert_eq!(l.rect_of(3), Some(Rect::new(60, 20, 40, 20)));
        assert_eq!(l.dividers[0].kind, DividerKind::MasterRatio);
    }

    #[test]
    fn grid_shape() {
        let t = tree_of(&[1, 2, 3, 4]);
        let l = compute(LayoutKind::Grid, &t, AREA, &Params::default());
        assert_eq!(l.rect_of(1), Some(Rect::new(0, 0, 50, 20)));
        assert_eq!(l.rect_of(4), Some(Rect::new(50, 20, 50, 20)));
        // Three panes: two on top, one stretched below (or three columns).
        let t = tree_of(&[1, 2, 3]);
        let l = compute(LayoutKind::Grid, &t, AREA, &Params::default());
        assert_eq!(total_area(&l), 4000);
    }

    #[test]
    fn monocle_shows_focused_only() {
        let t = tree_of(&[1, 2, 3]);
        let l = compute(LayoutKind::Monocle, &t, AREA, &Params { focused: Some(2), ..Params::default() });
        assert_eq!(l.tiles, vec![(2, AREA)]);
        assert!(compute(LayoutKind::Floating, &t, AREA, &Params::default()).tiles.is_empty());
    }

    #[test]
    fn resize_moves_nearest_border() {
        let mut t = tree_of(&[1, 2]);
        assert!(t.resize(1, Direction::Right, 10, AREA, 0));
        let l = compute(LayoutKind::Dwindle, &t, AREA, &Params::default());
        assert_eq!(l.rect_of(1).unwrap().w, 60);
        // No vertical split exists yet.
        assert!(!t.resize(1, Direction::Down, 5, AREA, 0));
        // Ratios clamp.
        t.resize(1, Direction::Right, 500, AREA, 0);
        let l = compute(LayoutKind::Dwindle, &t, AREA, &Params::default());
        assert_eq!(l.rect_of(1).unwrap().w, 95);
    }

    #[test]
    fn drag_divider_sets_ratio() {
        let mut t = tree_of(&[1, 2]);
        let l = compute(LayoutKind::Dwindle, &t, AREA, &Params::default());
        let d = &l.dividers[0];
        assert!(d.hit.contains(49, 10) && d.hit.contains(50, 10));
        let DividerKind::Split(path) = &d.kind else { panic!() };
        t.set_split_at(path, 29, d.area, 0);
        let l = compute(LayoutKind::Dwindle, &t, AREA, &Params::default());
        assert_eq!(l.rect_of(1).unwrap().w, 30);
    }

    #[test]
    fn swap_and_neighbors() {
        let mut t = tree_of(&[1, 2, 3]);
        let l = compute(LayoutKind::Dwindle, &t, AREA, &Params::default());
        assert_eq!(neighbor(&l.tiles, 1, Direction::Right), Some(2));
        assert_eq!(neighbor(&l.tiles, 2, Direction::Down), Some(3));
        assert_eq!(neighbor(&l.tiles, 3, Direction::Left), Some(1));
        assert_eq!(neighbor(&l.tiles, 1, Direction::Left), None);
        t.swap(1, 3);
        assert_eq!(t.leaves(), vec![3, 2, 1]);
    }

    #[test]
    fn explicit_split_direction_and_balance() {
        let mut t = Tree::new();
        t.insert(None, 1, SplitHint::Auto, AREA);
        t.insert(Some(1), 2, SplitHint::Vertical, AREA);
        let l = compute(LayoutKind::Dwindle, &t, AREA, &Params::default());
        assert_eq!(l.rect_of(2), Some(Rect::new(0, 20, 100, 20)));
        t.resize(1, Direction::Down, 8, AREA, 0);
        t.balance();
        let l = compute(LayoutKind::Dwindle, &t, AREA, &Params::default());
        assert_eq!(l.rect_of(1).unwrap().h, 20);
    }

    #[test]
    fn layout_cycle_wraps() {
        assert_eq!(LayoutKind::Floating.cycle(1, &[]), LayoutKind::Dwindle);
        assert_eq!(LayoutKind::Dwindle.cycle(-1, &[]), LayoutKind::Floating);
        let order = [LayoutKind::Dwindle, LayoutKind::Monocle];
        assert_eq!(LayoutKind::Monocle.cycle(1, &order), LayoutKind::Dwindle);
    }

    #[test]
    fn tiny_areas_do_not_panic() {
        let t = tree_of(&[1, 2, 3, 4, 5]);
        for kind in LayoutKind::ALL {
            for (w, h) in [(0, 0), (1, 1), (2, 1), (3, 2)] {
                let _ = compute(kind, &t, Rect::new(0, 0, w, h), &Params { gaps_in: 2, gaps_out: 1, ..Params::default() });
            }
        }
    }
}
