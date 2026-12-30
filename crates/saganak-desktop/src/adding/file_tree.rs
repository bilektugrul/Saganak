//! A torrent's files as a folder tree for the add form: tick states, priorities, search and renaming.
//!
//! Nodes are stored in depth-first order, so a node's whole subtree is the range `i..end`.

use std::cell::RefCell;
use std::ops::Range;

use saganak_domain::torrent::filter::Query;
use saganak_domain::torrent::names::{NameProblemKind, NameRules, check_component};
use saganak_domain::torrent::{FilePriority, RelPath, TorrentFile};

use super::file_rows::PRIORITIES;
use crate::order::{Order, compare};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    Off,
    On,
    Mixed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub node: u32,
    pub depth: u16,
    pub name: String,
    pub size: u64,
    pub folder: bool,
    pub expanded: bool,
    pub check: Check,
    /// The file's priority, or the folder's when all its ticked files share one.
    pub priority: Option<FilePriority>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub files: usize,
    pub selected_files: usize,
    pub bytes: u64,
    pub selected_bytes: u64,
}

struct Node {
    name: Box<str>,
    parent: Option<u32>,
    end: u32,
    depth: u16,
    file: Option<u32>,
    size: u64,
    expanded: bool,
}

#[derive(Default)]
struct Counts {
    /// Per node: ticked files and all files under it.
    on: Vec<u32>,
    all: Vec<u32>,
}

pub struct Tree {
    nodes: Vec<Node>,
    /// Each file's path, by its index in the torrent; padding files have none.
    paths: Vec<Option<RelPath>>,
    /// Each file's size, likewise.
    sizes: Vec<u64>,
    counts: RefCell<Counts>,
    shown: RefCell<Option<(Query, Vec<u32>)>>,
    /// Each node's place in the picked order; empty while that is by name.
    places: RefCell<Vec<u32>>,
    /// The shown nodes in that order.
    arranged: RefCell<Option<Vec<u32>>>,
}

/// What a node adds up to, for sorting.
#[derive(Clone, Copy, Default)]
struct Sum {
    size: u64,
    have: u64,
    left: u64,
    ticked: bool,
    priority: Option<FilePriority>,
    mixed: bool,
}

struct Building {
    name: Box<str>,
    children: Vec<usize>,
    file: Option<u32>,
    size: u64,
}

impl Tree {
    pub fn build(files: &[TorrentFile]) -> Self {
        let mut tmp: Vec<Building> = Vec::new();
        let mut roots: Vec<usize> = Vec::new();
        let mut index: std::collections::HashMap<(usize, &str), usize> = std::collections::HashMap::new();
        for (fi, f) in files.iter().enumerate() {
            if f.padding {
                continue;
            }
            let parts: Vec<&str> = f.path.parts().collect();
            let mut parent = usize::MAX;
            for (pi, part) in parts.iter().enumerate() {
                let last = pi + 1 == parts.len();
                let key = (parent, *part);
                let at = match index.get(&key) {
                    Some(&at) if !last => at,
                    _ => {
                        tmp.push(Building {
                            name: (*part).into(),
                            children: Vec::new(),
                            file: last.then(|| u32::try_from(fi).unwrap_or(u32::MAX)),
                            size: if last { f.size } else { 0 },
                        });
                        let at = tmp.len() - 1;
                        if !last {
                            index.insert(key, at);
                        }
                        if parent == usize::MAX {
                            roots.push(at);
                        } else {
                            tmp[parent].children.push(at);
                        }
                        at
                    }
                };
                parent = at;
            }
        }
        let order = |tmp: &[Building], list: &mut Vec<usize>| {
            list.sort_by_cached_key(|&i| (tmp[i].file.is_some(), tmp[i].name.to_lowercase()));
        };
        order(&tmp, &mut roots);
        let mut nodes: Vec<Node> = Vec::with_capacity(tmp.len());
        let mut stack: Vec<(usize, Option<u32>, u16, bool)> =
            roots.iter().rev().map(|&r| (r, None, 0, false)).collect();
        let mut open: Vec<u32> = Vec::new();
        while let Some((i, parent, depth, _)) = stack.pop() {
            while let Some(&top) = open.last() {
                if Some(top) == parent || nodes[top as usize].depth < depth {
                    break;
                }
                nodes[top as usize].end = u32::try_from(nodes.len()).unwrap_or(u32::MAX);
                open.pop();
            }
            let at = u32::try_from(nodes.len()).unwrap_or(u32::MAX);
            let b = &mut tmp[i];
            nodes.push(Node {
                name: std::mem::take(&mut b.name),
                parent,
                end: at + 1,
                depth,
                file: b.file,
                size: b.size,
                expanded: true,
            });
            let mut children = std::mem::take(&mut b.children);
            if !children.is_empty() {
                order(&tmp, &mut children);
                open.push(at);
                stack.extend(children.iter().rev().map(|&c| (c, Some(at), depth + 1, false)));
            }
        }
        let total = u32::try_from(nodes.len()).unwrap_or(u32::MAX);
        for top in open {
            nodes[top as usize].end = total;
        }
        for i in (0..nodes.len()).rev() {
            if nodes[i].file.is_none() {
                let (start, end) = (i + 1, nodes[i].end as usize);
                nodes[i].size = Self::child_sizes(&nodes, start, end);
            }
        }
        let paths = files.iter().map(|f| (!f.padding).then(|| f.path.clone())).collect();
        Self {
            nodes,
            paths,
            sizes: files.iter().map(|f| f.size).collect(),
            counts: RefCell::default(),
            shown: RefCell::new(None),
            places: RefCell::default(),
            arranged: RefCell::default(),
        }
    }

    fn child_sizes(nodes: &[Node], start: usize, end: usize) -> u64 {
        let mut sum = 0;
        let mut i = start;
        while i < end {
            sum += nodes[i].size;
            i = nodes[i].end as usize;
        }
        sum
    }

    fn subtree(&self, node: u32) -> Range<usize> {
        node as usize..self.nodes.get(node as usize).map_or(node as usize, |n| n.end as usize)
    }

    pub fn files_under(&self, node: u32) -> impl Iterator<Item = usize> + '_ {
        self.nodes[self.subtree(node)]
            .iter()
            .filter_map(|n| n.file.map(|f| f as usize))
    }

    /// The files under a node that the search shows.
    fn files_shown(&self, node: u32, filter: &Query) -> Vec<usize> {
        if filter.is_empty() {
            return self.files_under(node).collect();
        }
        let shown = self.shown_nodes(filter);
        let range = self.subtree(node);
        let from = shown.partition_point(|n| (*n as usize) < range.start);
        shown[from..]
            .iter()
            .take_while(|n| (**n as usize) < range.end)
            .filter_map(|n| self.nodes[*n as usize].file.map(|f| f as usize))
            .collect()
    }

    fn recount(&self, prio: &[FilePriority]) {
        let mut c = self.counts.borrow_mut();
        c.on.clear();
        c.on.resize(self.nodes.len(), 0);
        c.all.clear();
        c.all.resize(self.nodes.len(), 0);
        for i in (0..self.nodes.len()).rev() {
            let n = &self.nodes[i];
            if let Some(f) = n.file {
                c.all[i] = 1;
                c.on[i] = u32::from(prio.get(f as usize).is_some_and(|p| *p != FilePriority::Skip));
            }
            if let Some(p) = n.parent {
                let (on, all) = (c.on[i], c.all[i]);
                c.on[p as usize] += on;
                c.all[p as usize] += all;
            }
        }
    }

    fn ensure_counts(&self, prio: &[FilePriority]) {
        if self.counts.borrow().all.len() != self.nodes.len() {
            self.recount(prio);
        }
    }

    pub fn check_of(&self, node: u32, filter: &Query, prio: &[FilePriority]) -> Check {
        let (on, all) = if filter.is_empty() {
            self.ensure_counts(prio);
            let c = self.counts.borrow();
            let count = |list: &[u32]| list.get(node as usize).map_or(0, |n| *n as usize);
            (count(&c.on), count(&c.all))
        } else {
            let files = self.files_shown(node, filter);
            let on = files
                .iter()
                .filter(|f| prio.get(**f).is_some_and(|p| *p != FilePriority::Skip));
            (on.count(), files.len())
        };
        match (on, all) {
            (0, _) => Check::Off,
            (on, all) if on == all => Check::On,
            _ => Check::Mixed,
        }
    }

    pub fn toggle(&self, node: u32, on: bool, filter: &Query, prio: &mut [FilePriority]) {
        for f in self.files_shown(node, filter) {
            if let Some(p) = prio.get_mut(f) {
                if !on {
                    *p = FilePriority::Skip;
                } else if *p == FilePriority::Skip {
                    *p = FilePriority::Normal;
                }
            }
        }
        self.recount(prio);
    }

    pub fn set_priority(&self, node: u32, priority: FilePriority, filter: &Query, prio: &mut [FilePriority]) {
        for f in self.files_shown(node, filter) {
            if let Some(p) = prio.get_mut(f) {
                *p = priority;
            }
        }
        self.recount(prio);
    }

    pub fn expand(&mut self, node: u32, open: bool) {
        if let Some(n) = self.nodes.get_mut(node as usize)
            && n.file.is_none()
            && n.expanded != open
        {
            n.expanded = open;
            self.shown.replace(None);
        }
    }

    pub fn select_shown(&self, filter: &Query, on: bool, prio: &mut [FilePriority]) {
        for (f, path) in self.paths.iter().enumerate() {
            let Some(path) = path else { continue };
            if filter.matches(path, self.sizes[f])
                && let Some(p) = prio.get_mut(f)
            {
                if !on {
                    *p = FilePriority::Skip;
                } else if *p == FilePriority::Skip {
                    *p = FilePriority::Normal;
                }
            }
        }
        self.recount(prio);
    }

    pub fn invert(&self, prio: &mut [FilePriority]) {
        for (f, path) in self.paths.iter().enumerate() {
            if path.is_none() {
                continue;
            }
            if let Some(p) = prio.get_mut(f) {
                *p = if *p == FilePriority::Skip {
                    FilePriority::Normal
                } else {
                    FilePriority::Skip
                };
            }
        }
        self.recount(prio);
    }

    pub fn summary(&self, prio: &[FilePriority]) -> Summary {
        let mut s = Summary::default();
        for n in &self.nodes {
            let Some(f) = n.file else { continue };
            s.files += 1;
            s.bytes += n.size;
            if prio.get(f as usize).is_some_and(|p| *p != FilePriority::Skip) {
                s.selected_files += 1;
                s.selected_bytes += n.size;
            }
        }
        s
    }

    /// The nodes shown in order: inside open folders, or every match with its folders while searching.
    fn shown_nodes(&self, filter: &Query) -> std::cell::Ref<'_, [u32]> {
        let fresh = self.shown.borrow().as_ref().is_some_and(|(q, _)| q == filter);
        if !fresh {
            let list = if filter.is_empty() {
                self.open_nodes()
            } else {
                self.matching_nodes(filter)
            };
            self.shown.replace(Some((filter.clone(), list)));
            self.arranged.replace(None);
        }
        std::cell::Ref::map(self.shown.borrow(), |s| s.as_ref().map_or(&[][..], |(_, l)| &l[..]))
    }

    fn open_nodes(&self) -> Vec<u32> {
        let mut list = Vec::new();
        let mut i = 0;
        while i < self.nodes.len() {
            list.push(u32::try_from(i).unwrap_or(u32::MAX));
            let n = &self.nodes[i];
            i = if n.file.is_none() && !n.expanded {
                n.end as usize
            } else {
                i + 1
            };
        }
        list
    }

    fn matching_nodes(&self, filter: &Query) -> Vec<u32> {
        let mut keep = vec![false; self.nodes.len()];
        for i in (0..self.nodes.len()).rev() {
            let n = &self.nodes[i];
            if let Some(f) = n.file {
                keep[i] = self.paths[f as usize]
                    .as_ref()
                    .is_some_and(|p| filter.matches(p, n.size));
            }
            if keep[i]
                && let Some(p) = n.parent
            {
                keep[p as usize] = true;
            }
        }
        (0..self.nodes.len())
            .filter(|&i| keep[i])
            .map(|i| u32::try_from(i).unwrap_or(u32::MAX))
            .collect()
    }

    pub fn shown(&self, filter: &Query) -> Vec<u32> {
        self.arranged_nodes(filter).to_vec()
    }

    /// The shown nodes in the picked order.
    fn arranged_nodes(&self, filter: &Query) -> std::cell::Ref<'_, [u32]> {
        let shown = self.shown_nodes(filter);
        let places = self.places.borrow();
        if places.is_empty() {
            return shown;
        }
        if self.arranged.borrow().is_none() {
            let mut list = shown.to_vec();
            list.sort_unstable_by_key(|n| places[*n as usize]);
            self.arranged.replace(Some(list));
        }
        std::cell::Ref::map(self.arranged.borrow(), |l| l.as_deref().unwrap_or_default())
    }

    /// Sorts the files inside their folders, and folders among themselves before them, by a column:
    /// 0 name, 1 size, 2 progress, 3 priority, 4 downloaded, 5 remaining.
    pub fn arrange(&self, order: Order, filter: &Query, prio: &[FilePriority], have: &[u64]) {
        self.arranged.replace(None);
        let mut places = Vec::new();
        if order.column > 0 || order.descending {
            places.resize(self.nodes.len(), 0);
            let keys = self.sort_keys(order.column, filter, prio, have);
            let mut stack = self.sorted_children(None, &keys, order.descending);
            let mut next = 0;
            while let Some(node) = stack.pop() {
                places[node as usize] = next;
                next += 1;
                stack.extend(self.sorted_children(Some(node), &keys, order.descending));
            }
        }
        self.places.replace(places);
    }

    /// The nodes right under a folder, the last one first.
    fn sorted_children(&self, parent: Option<u32>, keys: &[Option<u64>], descending: bool) -> Vec<u32> {
        let range = parent.map_or(0..self.nodes.len(), |p| {
            let all = self.subtree(p);
            all.start + 1..all.end
        });
        let mut list = Vec::new();
        let mut i = range.start;
        while i < range.end {
            list.push(u32::try_from(i).unwrap_or(u32::MAX));
            i = self.nodes[i].end as usize;
        }
        let is_file = |n: u32| self.nodes[n as usize].file.is_some();
        list.sort_by(|&a, &b| {
            let figures = compare(keys[a as usize], keys[b as usize], descending);
            is_file(a).cmp(&is_file(b)).then(figures).then(a.cmp(&b)).reverse()
        });
        list
    }

    /// Each node's figure in a column, as its row shows it.
    fn sort_keys(&self, column: i32, filter: &Query, prio: &[FilePriority], have: &[u64]) -> Vec<Option<u64>> {
        if column == 0 {
            return (0u64..).take(self.nodes.len()).map(Some).collect();
        }
        let counted: Vec<usize> = if filter.is_empty() {
            (0..self.nodes.len()).collect()
        } else {
            self.shown_nodes(filter).iter().map(|n| *n as usize).collect()
        };
        let mut sums = vec![Sum::default(); self.nodes.len()];
        for i in counted.into_iter().rev() {
            let n = &self.nodes[i];
            if let Some(f) = n.file {
                let priority = prio.get(f as usize).copied();
                let have = have.get(f as usize).copied().unwrap_or(0);
                let ticked = priority.is_some_and(|p| p != FilePriority::Skip);
                sums[i] = Sum {
                    size: n.size,
                    have,
                    left: if ticked { n.size.saturating_sub(have) } else { 0 },
                    ticked,
                    priority,
                    mixed: false,
                };
            }
            if let Some(p) = n.parent {
                let child = sums[i];
                let folder = &mut sums[p as usize];
                folder.size += child.size;
                folder.have += child.have;
                folder.left += child.left;
                if child.ticked {
                    folder.mixed |= child.mixed || (folder.ticked && folder.priority != child.priority);
                    folder.priority = child.priority;
                    folder.ticked = true;
                }
            }
        }
        sums.iter()
            .map(|s| match column {
                1 => Some(s.size),
                2 => s.ticked.then(|| millionths(s.have, s.size)),
                4 => s.ticked.then_some(s.have),
                5 => s.ticked.then_some(s.left),
                _ => s
                    .priority
                    .filter(|_| !s.mixed)
                    .and_then(|p| PRIORITIES.iter().position(|x| *x == p))
                    .and_then(|p| u64::try_from(p).ok()),
            })
            .collect()
    }

    /// The file a node stands for; a folder has none.
    pub fn file_of(&self, node: u32) -> Option<u32> {
        self.nodes.get(node as usize)?.file
    }

    /// The node's name with its folders before it.
    pub fn path_of(&self, node: u32) -> Option<String> {
        let mut names = Vec::new();
        let mut at = Some(node);
        while let Some(i) = at {
            let n = self.nodes.get(i as usize)?;
            names.push(&*n.name);
            at = n.parent;
        }
        names.reverse();
        Some(names.join("/"))
    }

    pub fn sum_under(&self, node: u32, filter: &Query, per_file: &[u64]) -> u64 {
        let files = self.files_shown(node, filter);
        files.into_iter().filter_map(|f| per_file.get(f)).sum()
    }

    /// What the chosen files under a node still lack.
    pub fn left_under(&self, node: u32, filter: &Query, prio: &[FilePriority], have: &[u64]) -> u64 {
        let files = self.files_shown(node, filter).into_iter();
        files
            .filter(|f| prio.get(*f).is_some_and(|p| *p != FilePriority::Skip))
            .filter_map(|f| Some(self.sizes.get(f)?.saturating_sub(*have.get(f)?)))
            .sum()
    }

    pub fn size_of_file(&self, file: usize) -> Option<u64> {
        self.sizes.get(file).copied()
    }

    /// The priorities were changed from outside.
    pub fn priorities_changed(&self, prio: &[FilePriority]) {
        self.recount(prio);
    }

    pub fn is_open(&self, node: u32) -> bool {
        self.nodes
            .get(node as usize)
            .is_some_and(|n| n.file.is_none() && n.expanded)
    }

    pub fn parent_of(&self, node: u32) -> Option<u32> {
        self.nodes.get(node as usize)?.parent
    }

    /// The rows in `range` of the shown list, and how many rows there are in all.
    pub fn visible(&self, filter: &Query, prio: &[FilePriority], range: Range<usize>) -> (usize, Vec<Row>) {
        self.ensure_counts(prio);
        let shown = self.arranged_nodes(filter);
        let total = shown.len();
        let rows = shown[range.start.min(total)..range.end.min(total)]
            .iter()
            .map(|&i| self.row(i, filter, prio))
            .collect();
        (total, rows)
    }

    fn row(&self, i: u32, filter: &Query, prio: &[FilePriority]) -> Row {
        let n = &self.nodes[i as usize];
        let priority = if let Some(f) = n.file {
            prio.get(f as usize).copied()
        } else {
            let mut ticked = self
                .files_shown(i, filter)
                .into_iter()
                .filter_map(|f| prio.get(f))
                .filter(|p| **p != FilePriority::Skip);
            let first = ticked.next().copied();
            first.filter(|p| ticked.all(|q| q == p))
        };
        Row {
            node: i,
            depth: n.depth,
            name: n.name.to_string(),
            size: if filter.is_empty() {
                n.size
            } else {
                self.sum_under(i, filter, &self.sizes)
            },
            folder: n.file.is_none(),
            expanded: n.expanded,
            check: self.check_of(i, filter, prio),
            priority,
        }
    }

    /// Renames a file or folder; returns the new path of every file under it.
    pub fn rename(&mut self, node: u32, name: &str, rules: &NameRules) -> Result<Vec<(u32, String)>, NameProblemKind> {
        let i = node as usize;
        let Some(n) = self.nodes.get(i) else {
            return Err(NameProblemKind::Empty);
        };
        check_component(name, rules)?;
        let same = |a: &str, b: &str| {
            if rules.case_insensitive {
                a.to_lowercase() == b.to_lowercase()
            } else {
                a == b
            }
        };
        let parent = n.parent;
        let siblings: Range<usize> = match parent {
            Some(p) => p as usize + 1..self.nodes[p as usize].end as usize,
            None => 0..self.nodes.len(),
        };
        let mut j = siblings.start;
        while j < siblings.end {
            if j != i && same(&self.nodes[j].name, name) {
                return Err(NameProblemKind::CaseClash {
                    other: self.nodes[j].name.to_string(),
                });
            }
            j = self.nodes[j].end as usize;
        }
        self.nodes[i].name = name.into();
        let depth = usize::from(self.nodes[i].depth);
        let mut changed = Vec::new();
        for k in self.subtree(node) {
            let Some(f) = self.nodes[k].file else { continue };
            let Some(path) = self.paths[f as usize].as_ref() else {
                continue;
            };
            let mut parts: Vec<String> = path.parts().map(str::to_owned).collect();
            if let Some(part) = parts.get_mut(depth) {
                name.clone_into(part);
            }
            let new = RelPath::from_parts(&parts);
            changed.push((f, new.as_str().to_owned()));
            self.paths[f as usize] = Some(new);
        }
        self.shown.replace(None);
        Ok(changed)
    }
}

fn millionths(have: u64, size: u64) -> u64 {
    if size == 0 {
        return 1_000_000;
    }
    u64::try_from(u128::from(have) * 1_000_000 / u128::from(size)).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, size: u64) -> TorrentFile {
        TorrentFile {
            path: RelPath::from_parts(&path.split('/').collect::<Vec<_>>()),
            size,
            offset: 0,
            padding: false,
            attr: None,
        }
    }

    fn sample() -> (Tree, Vec<FilePriority>) {
        let mut pad = file("album/.pad/0", 7);
        pad.padding = true;
        let files = vec![
            file("album/cd2/b.flac", 20),
            file("album/cd1/a.flac", 10),
            pad,
            file("album/cover.jpg", 1),
            file("album/cd1/c.flac", 30),
        ];
        let prio = vec![FilePriority::Normal; files.len()];
        (Tree::build(&files), prio)
    }

    fn names(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| format!("{}{}", " ".repeat(usize::from(r.depth)), r.name))
            .collect()
    }

    #[test]
    fn folders_come_first_sorted_and_padding_is_left_out() {
        let (tree, prio) = sample();
        let (total, rows) = tree.visible(&Query::default(), &prio, 0..100);
        assert_eq!(total, 7);
        assert_eq!(
            names(&rows),
            [
                "album",
                " cd1",
                "  a.flac",
                "  c.flac",
                " cd2",
                "  b.flac",
                " cover.jpg"
            ]
        );
        assert_eq!(rows[0].size, 61);
        assert_eq!(rows[1].size, 40);
    }

    #[test]
    fn closing_a_folder_hides_its_rows_and_ranges_page_through() {
        let (mut tree, prio) = sample();
        tree.expand(1, false);
        let (total, rows) = tree.visible(&Query::default(), &prio, 1..3);
        assert_eq!(total, 5);
        assert_eq!(names(&rows), [" cd1", " cd2"]);
    }

    #[test]
    fn ticks_spread_down_and_add_up() {
        let (tree, mut prio) = sample();
        tree.toggle(1, false, &Query::default(), &mut prio);
        assert_eq!(tree.check_of(1, &Query::default(), &prio), Check::Off);
        assert_eq!(tree.check_of(0, &Query::default(), &prio), Check::Mixed);
        tree.set_priority(4, FilePriority::High, &Query::default(), &mut prio);
        tree.toggle(0, true, &Query::default(), &mut prio);
        assert_eq!(tree.check_of(0, &Query::default(), &prio), Check::On);
        assert_eq!(prio[0], FilePriority::High);
        let s = tree.summary(&prio);
        assert_eq!((s.files, s.selected_files, s.bytes, s.selected_bytes), (4, 4, 61, 61));
        tree.invert(&mut prio);
        assert_eq!(tree.check_of(0, &Query::default(), &prio), Check::Off);
        assert_eq!(prio[2], FilePriority::Normal);
    }

    #[test]
    fn a_search_shows_matches_with_their_folders_and_ticks_only_them() {
        let (tree, mut prio) = sample();
        let q = Query::parse("flac cd1");
        let (_, rows) = tree.visible(&q, &prio, 0..10);
        assert_eq!(names(&rows), ["album", " cd1", "  a.flac", "  c.flac"]);
        tree.select_shown(&Query::default(), false, &mut prio);
        tree.select_shown(&q, true, &mut prio);
        assert_eq!(tree.summary(&prio).selected_files, 2);
        assert_eq!(tree.check_of(0, &q, &prio), Check::On, "only what is shown counts");
        assert_eq!(rows[0].size, rows[2].size + rows[3].size);
        tree.set_priority(0, FilePriority::High, &q, &mut prio);
        assert_eq!(prio.iter().filter(|p| **p == FilePriority::High).count(), 2);
        tree.toggle(0, false, &q, &mut prio);
        assert_eq!(tree.summary(&prio).selected_files, 0);
    }

    #[test]
    fn a_click_on_a_title_sorts_inside_the_folders() {
        let (mut tree, mut prio) = sample();
        let all = Query::default();
        let have = [20, 1, 0, 0, 30];
        let by = |column, descending| Order { column, descending };
        let order = |tree: &Tree, prio: &[FilePriority], order, filter: &Query| {
            tree.arrange(order, filter, prio, &have);
            names(&tree.visible(filter, prio, 0..100).1).join("|").replace(' ', "")
        };
        let own = "album|cd1|a.flac|c.flac|cd2|b.flac|cover.jpg";
        assert_eq!(order(&tree, &prio, by(0, false), &all), own);
        assert_eq!(
            order(&tree, &prio, by(0, true), &all),
            "album|cd2|b.flac|cd1|c.flac|a.flac|cover.jpg"
        );
        assert_eq!(
            order(&tree, &prio, by(1, true), &all),
            "album|cd1|c.flac|a.flac|cd2|b.flac|cover.jpg"
        );
        assert_eq!(
            order(&tree, &prio, by(1, false), &all),
            "album|cd2|b.flac|cd1|a.flac|c.flac|cover.jpg"
        );
        assert_eq!(
            order(&tree, &prio, by(2, true), &all),
            "album|cd2|b.flac|cd1|c.flac|a.flac|cover.jpg"
        );

        tree.toggle(3, false, &all, &mut prio);
        assert_eq!(
            order(&tree, &prio, by(2, false), &all),
            "album|cd1|a.flac|c.flac|cd2|b.flac|cover.jpg",
            "a file left out has no progress and comes last"
        );
        assert_eq!(
            order(&tree, &prio, by(4, true), &all),
            "album|cd1|a.flac|c.flac|cd2|b.flac|cover.jpg"
        );
        assert_eq!(
            order(&tree, &prio, by(5, false), &all),
            "album|cd2|b.flac|cd1|a.flac|c.flac|cover.jpg"
        );
        assert_eq!(
            tree.left_under(0, &all, &prio, &have),
            10,
            "9 of a.flac and the cover, nothing of the file left out"
        );
        prio[0] = FilePriority::High;
        prio[1] = FilePriority::Maximum;
        prio[4] = FilePriority::Normal;
        tree.priorities_changed(&prio);
        assert_eq!(
            order(&tree, &prio, by(3, true), &all),
            "album|cd2|b.flac|cd1|a.flac|c.flac|cover.jpg",
            "a folder of mixed priorities comes last"
        );

        let flac = Query::parse("flac");
        assert_eq!(
            order(&tree, &prio, by(1, false), &flac),
            "album|cd2|b.flac|cd1|a.flac|c.flac"
        );
        tree.arrange(by(1, false), &all, &prio, &have);
        tree.expand(4, false);
        assert_eq!(tree.shown(&all), [0, 4, 1, 2, 3, 6], "a closed folder keeps its place");
        assert_eq!(tree.check_of(1, &flac, &prio), Check::On);
        assert_eq!(
            tree.shown(&flac),
            [0, 4, 5, 1, 2, 3],
            "a search shows what a closed folder holds"
        );
        assert_eq!(
            order(&tree, &prio, by(0, false), &flac),
            "album|cd1|a.flac|c.flac|cd2|b.flac"
        );
    }

    #[test]
    fn renaming_a_folder_changes_the_paths_under_it_and_refuses_clashes() {
        let (mut tree, _) = sample();
        let rules = NameRules {
            windows: true,
            case_insensitive: true,
            max_component: 255,
        };
        let mut changed = tree.rename(1, "Disc 1", &rules).unwrap();
        changed.sort();
        assert_eq!(
            changed,
            [
                (1, "album/Disc 1/a.flac".to_owned()),
                (4, "album/Disc 1/c.flac".to_owned())
            ]
        );
        assert!(matches!(
            tree.rename(4, "disc 1", &rules),
            Err(NameProblemKind::CaseClash { .. })
        ));
        assert!(tree.rename(2, "a:b", &rules).is_err());
    }

    #[test]
    #[ignore = "timing; run with --ignored in release"]
    fn large_torrents_stay_quick() {
        let files: Vec<TorrentFile> = (0..100_000)
            .map(|i| file(&format!("root/d{}/e{}/f{i}.bin", i % 100, i % 7), 1))
            .collect();
        let prio_len = files.len();
        let t = std::time::Instant::now();
        let tree = Tree::build(&files);
        let build = t.elapsed();
        let mut prio = vec![FilePriority::Normal; prio_len];
        let t = std::time::Instant::now();
        let _ = tree.visible(&Query::default(), &prio, 5000..5050);
        let first = t.elapsed();
        let t = std::time::Instant::now();
        let _ = tree.visible(&Query::default(), &prio, 6000..6050);
        let page = t.elapsed();
        let t = std::time::Instant::now();
        tree.toggle(0, false, &Query::default(), &mut prio);
        let toggle = t.elapsed();
        eprintln!("build {build:?} first {first:?} page {page:?} toggle {toggle:?}");
        assert!(build.as_millis() < 50, "build {build:?}");
        assert!(page.as_millis() < 2, "page {page:?}");
        assert!(toggle.as_millis() < 10, "toggle {toggle:?}");
    }
}
