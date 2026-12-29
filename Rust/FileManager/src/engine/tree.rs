// engine/tree.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Shows the flat list of an archive as folders.

use std::collections::HashMap;

use super::Archive;

/// The position of a node in a [`Tree`].
pub type NodeId = u32;

pub const ROOT: NodeId = 0;

pub struct Node {
    /// The start and end of the name inside `path`.
    name: (usize, usize),
    /// The path as the archive has it, without a separator at the end.
    pub path: String,
    pub parent: NodeId,
    pub children: Vec<NodeId>,
    /// The index in [`Archive::entries`]; a folder can exist only as part of other paths.
    pub entry: Option<usize>,
    pub is_dir: bool,
    /// For a folder, the total of everything in it.
    pub size: u64,
    pub packed: u64,
}

impl Node {
    pub fn name(&self) -> &str {
        &self.path[self.name.0..self.name.1]
    }
}

pub struct Tree {
    nodes: Vec<Node>,
}

impl Tree {
    pub fn new(archive: &Archive) -> Self {
        let root = Node {
            name: (0, 0),
            path: String::new(),
            parent: ROOT,
            children: Vec::new(),
            entry: None,
            is_dir: true,
            size: 0,
            packed: 0,
        };
        let mut tree = Self { nodes: vec![root] };
        // Only folders are looked up again. Two files with the same path stay two rows.
        let mut folders: HashMap<String, NodeId> = HashMap::new();
        for (index, entry) in archive.entries.iter().enumerate() {
            tree.insert(&mut folders, index, &entry.path, entry.is_dir);
        }
        for id in (1..tree.nodes.len()).rev() {
            let node = &tree.nodes[id];
            let (mut size, mut packed) = (node.size, node.packed);
            if let Some(entry) = node.entry.map(|index| &archive.entries[index])
                && !node.is_dir
            {
                size = entry.size.unwrap_or(0);
                packed = entry.packed.unwrap_or(0);
            }
            let parent = node.parent as usize;
            tree.nodes[id].size = size;
            tree.nodes[id].packed = packed;
            // A parent is always created before its children, so its total is still open.
            tree.nodes[parent].size = tree.nodes[parent].size.saturating_add(size);
            tree.nodes[parent].packed = tree.nodes[parent].packed.saturating_add(packed);
        }
        tree
    }

    fn insert(
        &mut self,
        folders: &mut HashMap<String, NodeId>,
        index: usize,
        path: &str,
        is_dir: bool,
    ) {
        let path_end = path.trim_end_matches('/').len();
        let mut parent = ROOT;
        let mut start = 0;
        while start < path_end {
            let end = path[start..path_end].find('/').map_or(path_end, |offset| start + offset);
            if end == start {
                start += 1; // An empty part, as in "/a" or "a//b".
                continue;
            }
            let last = end == path_end;
            let folder = !last || is_dir;
            let known = if folder { folders.get(&path[..end]).copied() } else { None };
            let id = known.unwrap_or_else(|| {
                let id = self.nodes.len() as NodeId;
                self.nodes.push(Node {
                    name: (start, end),
                    path: path[..end].to_owned(),
                    parent,
                    children: Vec::new(),
                    entry: None,
                    is_dir: folder,
                    size: 0,
                    packed: 0,
                });
                self.nodes[parent as usize].children.push(id);
                if folder {
                    folders.insert(path[..end].to_owned(), id);
                }
                id
            });
            if last {
                self.nodes[id as usize].entry.get_or_insert(index);
            }
            parent = id;
            start = end + 1;
        }
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    /// Finds a folder again after the archive was read a second time.
    pub fn find_folder(&self, path: &str) -> Option<NodeId> {
        self.nodes.iter().position(|node| node.is_dir && node.path == path).map(|id| id as NodeId)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Entry;

    fn tree(items: &[(&str, bool, u64)]) -> Tree {
        let entries = items.iter().map(|(path, is_dir, size)| Entry {
            path: (*path).to_owned(),
            is_dir: *is_dir,
            size: Some(*size),
            ..Entry::default()
        });
        Tree::new(&Archive { entries: entries.collect(), ..Archive::default() })
    }

    fn names(tree: &Tree, id: NodeId) -> Vec<&str> {
        tree.node(id).children.iter().map(|id| tree.node(*id).name()).collect()
    }

    #[test]
    fn folders_without_their_own_entry() {
        let tree = tree(&[("a/b/c.txt", false, 5), ("a/d.txt", false, 7), ("e", false, 1)]);
        assert_eq!(names(&tree, ROOT), ["a", "e"]);
        let a = tree.find_folder("a").unwrap();
        assert_eq!(names(&tree, a), ["b", "d.txt"]);
        assert_eq!((tree.node(a).size, tree.node(ROOT).size), (12, 13));
        assert_eq!(tree.node(a).entry, None);
    }

    #[test]
    fn a_folder_listed_after_its_contents() {
        let tree = tree(&[("a/b", false, 5), ("a", true, 0), ("a/", true, 0)]);
        assert_eq!(names(&tree, ROOT), ["a"]);
        assert_eq!(tree.node(tree.find_folder("a").unwrap()).entry, Some(1));
    }

    #[test]
    fn unusual_paths_keep_their_original_text() {
        let tree = tree(&[
            ("/abs//x", false, 1),
            ("../up", false, 1),
            ("dup", false, 1),
            ("dup", false, 2),
        ]);
        assert_eq!(names(&tree, ROOT), ["abs", "..", "dup", "dup"]);
        let abs = tree.find_folder("/abs").unwrap();
        assert_eq!(tree.node(tree.node(abs).children[0]).path, "/abs//x");
    }
}
