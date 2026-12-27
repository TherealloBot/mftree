//! The scanned drive as flat arrays. Nodes are indexes; the root is node 0.
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
};

pub type Node = u32;
pub const ROOT: Node = 0;
const NONE: u32 = u32::MAX;

/// Bits of `Raw::flags`.
pub(crate) const EXISTS: u32 = 1;
pub(crate) const FOLDER: u32 = 2;

/// One name of a file or folder. Hard links give a file several.
pub(crate) struct Link {
    pub id: u32,
    pub parent: u32,
    /// Where the name starts, and its length in bytes.
    pub name: u32,
    pub len: u16,
}

/// Scanner output: links per thread, plus facts indexed by file id.
pub(crate) struct Raw {
    pub parts: Vec<(Vec<Link>, String)>,
    pub size: Vec<u64>,
    pub alloc: Vec<u64>,
    /// Windows FILETIME
    pub mtime: Vec<u64>,
    pub flags: Vec<u32>,
    pub root_id: u32,
    pub root_name: String,
}

pub struct ExtStat {
    /// Lower case, empty for none.
    pub name: String,
    pub alloc: u64,
    pub files: u32,
}

#[derive(Default)]
pub struct Tree {
    parent: Vec<Node>,
    name: Vec<(u32, u16)>,
    size: Vec<u64>,
    alloc: Vec<u64>,
    mtime: Vec<u64>,
    dir: Vec<bool>,
    files: Vec<u32>,
    folders: Vec<u32>,
    ext: Vec<u32>,
    first_child: Vec<u32>,
    child: Vec<Node>,
    names: String,
    exts: Vec<ExtStat>,
}

impl Tree {
    pub(crate) fn build(raw: Raw) -> Self {
        let n = 1 + raw.parts.iter().map(|p| p.0.len()).sum::<usize>();
        let mut names = String::with_capacity(raw.root_name.len() + raw.parts.iter().map(|p| p.1.len()).sum::<usize>());
        names.push_str(&raw.root_name);
        let mut t = Tree {
            names,
            name: Vec::with_capacity(n),
            size: Vec::with_capacity(n),
            alloc: Vec::with_capacity(n),
            mtime: Vec::with_capacity(n),
            dir: Vec::with_capacity(n),
            ..Default::default()
        };
        t.name.push((0, raw.root_name.len() as u16));
        t.size.push(0);
        t.alloc.push(0);
        t.mtime.push(raw.mtime[raw.root_id as usize]);
        t.dir.push(true);

        let mut node_of = vec![NONE; raw.flags.len()];
        node_of[raw.root_id as usize] = ROOT;
        let mut parent_id = Vec::with_capacity(n);
        parent_id.push(raw.root_id);
        for (links, names) in &raw.parts {
            let base = t.names.len() as u32;
            t.names.push_str(names);
            for l in links {
                let id = l.id as usize;
                let flags = raw.flags[id];
                if flags & EXISTS == 0 || l.id == raw.root_id {
                    continue;
                }
                let dir = flags & FOLDER != 0;
                let seen = node_of[id] != NONE;
                if dir && seen {
                    continue;
                }
                if !seen {
                    node_of[id] = t.name.len() as u32
                }
                t.name.push((base + l.name, l.len));
                t.size.push(if dir { 0 } else { raw.size[id] });
                t.alloc.push(if seen { 0 } else { raw.alloc[id] });
                t.mtime.push(raw.mtime[id]);
                t.dir.push(dir);
                parent_id.push(l.parent);
            }
        }
        // Orphans, whose parent is gone or is not a folder, go under the root.
        t.parent = parent_id
            .iter()
            .map(|p| node_of.get(*p as usize).copied().filter(|p| *p != NONE && t.dir[*p as usize]).unwrap_or(0))
            .collect();
        t.finish()
    }

    /// A copy of just the marked nodes. The parent of every marked node must be marked too.
    pub(crate) fn subset(&self, keep: &[bool]) -> Tree {
        let kept: Vec<usize> = (0..self.len()).filter(|i| *i == 0 || keep[*i]).collect();
        let mut new_id = vec![0; self.len()];
        for (new, old) in kept.iter().enumerate() {
            new_id[*old] = new as Node;
        }
        let own = |v: &[u64]| kept.iter().map(|i| if self.dir[*i] { 0 } else { v[*i] }).collect::<Vec<_>>();
        let mut t = Tree {
            parent: kept.iter().map(|i| new_id[self.parent[*i] as usize]).collect(),
            size: own(&self.size),
            alloc: own(&self.alloc),
            mtime: kept.iter().map(|i| self.mtime[*i]).collect(),
            dir: kept.iter().map(|i| self.dir[*i]).collect(),
            ..Default::default()
        };
        for i in kept {
            let name = self.name(i as Node);
            t.name.push((t.names.len() as u32, name.len() as u16));
            t.names.push_str(name);
        }
        t.finish()
    }

    /// Derives everything else from each node's parent, name and own size.
    fn finish(mut self) -> Self {
        self.sum_up();
        self.link_children();
        self.classify();
        self
    }

    /// Adds sizes and counts into parents, leaves first.
    fn sum_up(&mut self) {
        let n = self.parent.len();
        (self.files, self.folders) = (vec![0; n], vec![0; n]);
        let mut pending = vec![0u32; n];
        for i in 1..n {
            let p = self.parent[i] as usize;
            if self.dir[i] {
                pending[p] += 1;
                self.folders[p] += 1;
            } else {
                self.files[p] += 1;
                self.size[p] += self.size[i];
                self.alloc[p] += self.alloc[i];
            }
        }
        let mut ready: Vec<usize> = (1..n).filter(|i| self.dir[*i] && pending[*i] == 0).collect();
        loop {
            while let Some(i) = ready.pop() {
                let p = self.parent[i] as usize;
                self.size[p] += self.size[i];
                self.alloc[p] += self.alloc[i];
                self.files[p] += self.files[i];
                self.folders[p] += self.folders[i];
                pending[p] -= 1;
                if pending[p] == 0 && p != 0 {
                    ready.push(p)
                }
            }
            // Folders moved during a scan of a live drive can end up inside each other. Those never
            // become ready, so take one out of the loop and put it under the root.
            let Some(i) = (1..n).find(|i| self.dir[*i] && pending[*i] > 0) else { break };
            let p = std::mem::replace(&mut self.parent[i], ROOT) as usize;
            self.folders[p] -= 1;
            self.folders[0] += 1;
            pending[0] += 1;
            pending[p] -= 1;
            if pending[p] == 0 {
                ready.push(p)
            }
        }
    }

    /// Groups children by parent with a counting sort.
    fn link_children(&mut self) {
        let n = self.parent.len();
        let mut at = vec![0u32; n + 1];
        for p in &self.parent[1..] {
            at[*p as usize + 1] += 1
        }
        for i in 0..n {
            at[i + 1] += at[i]
        }
        self.first_child = at.clone();
        self.child = vec![0; n - 1];
        for i in 1..n {
            let slot = &mut at[self.parent[i] as usize];
            self.child[*slot as usize] = i as u32;
            *slot += 1;
        }
    }

    fn classify(&mut self) {
        let mut ids: HashMap<Box<str>, u32> = HashMap::new();
        self.ext = vec![NONE; self.parent.len()];
        for i in 0..self.parent.len() {
            if self.dir[i] {
                continue;
            }
            let (o, l) = self.name[i];
            let name = &self.names[o as usize..o as usize + l as usize];
            let raw = name.rsplit_once('.').map_or("", |e| e.1);
            let raw = if raw.len() > 24 { "" } else { raw };
            let lower;
            let key = if raw.bytes().any(|b| b.is_ascii_uppercase()) {
                lower = raw.to_ascii_lowercase();
                &lower
            } else {
                raw
            };
            let id = match ids.get(key) {
                Some(id) => *id,
                None => {
                    ids.insert(key.into(), self.exts.len() as u32);
                    self.exts.push(ExtStat { name: key.into(), alloc: 0, files: 0 });
                    self.exts.len() as u32 - 1
                }
            };
            self.ext[i] = id;
            let e = &mut self.exts[id as usize];
            e.alloc += self.alloc[i];
            e.files += 1;
        }
        // Largest first, so an extension's id is also its rank.
        let mut order: Vec<u32> = (0..self.exts.len() as u32).collect();
        order.sort_by_key(|i| Reverse(self.exts[*i as usize].alloc));
        let mut rank = vec![0; order.len()];
        for (r, i) in order.iter().enumerate() {
            rank[*i as usize] = r as u32
        }
        for e in self.ext.iter_mut().filter(|e| **e != NONE) {
            *e = rank[*e as usize]
        }
        let mut old: Vec<_> = std::mem::take(&mut self.exts).into_iter().map(Some).collect();
        self.exts = order.iter().map(|i| old[*i as usize].take().unwrap()).collect();
    }

    pub(crate) fn len(&self) -> usize {
        self.parent.len()
    }
    pub fn parent(&self, n: Node) -> Option<Node> {
        (n != ROOT).then(|| self.parent[n as usize])
    }
    pub fn size(&self, n: Node) -> u64 {
        self.size[n as usize]
    }
    pub fn alloc(&self, n: Node) -> u64 {
        self.alloc[n as usize]
    }
    pub fn mtime(&self, n: Node) -> u64 {
        self.mtime[n as usize]
    }
    pub fn is_dir(&self, n: Node) -> bool {
        self.dir[n as usize]
    }
    pub fn files(&self, n: Node) -> u32 {
        self.files[n as usize]
    }
    pub fn folders(&self, n: Node) -> u32 {
        self.folders[n as usize]
    }
    pub fn ext_stats(&self) -> &[ExtStat] {
        &self.exts
    }
    /// Rank of a file's extension by space used.
    pub fn ext(&self, n: Node) -> Option<u32> {
        Some(self.ext[n as usize]).filter(|e| *e != NONE)
    }

    pub fn name(&self, n: Node) -> &str {
        let (o, l) = self.name[n as usize];
        &self.names[o as usize..o as usize + l as usize]
    }

    pub fn children(&self, n: Node) -> &[Node] {
        let n = n as usize;
        &self.child[self.first_child[n] as usize..self.first_child[n + 1] as usize]
    }

    /// Largest first.
    pub fn children_by_space(&self, n: Node) -> Vec<Node> {
        let mut kids = self.children(n).to_vec();
        kids.sort_unstable_by_key(|c| Reverse(self.alloc(*c)));
        kids
    }

    /// Root first, `n` last.
    pub fn ancestry(&self, n: Node) -> Vec<Node> {
        let mut v = vec![n];
        while let Some(p) = self.parent(v[v.len() - 1]) {
            v.push(p)
        }
        v.reverse();
        v
    }

    pub fn path(&self, n: Node) -> String {
        let above = self.ancestry(n);
        let mut s = String::with_capacity(above.iter().map(|n| self.name[*n as usize].1 as usize + 1).sum());
        for (i, n) in above.into_iter().enumerate() {
            if i > 0 {
                s.push('\\');
            }
            s.push_str(self.name(n));
        }
        if s.ends_with(':') {
            s.push('\\')
        }
        s
    }

    /// The `max` nodes accepted by `keep` with the largest `key`, in order.
    pub fn largest(&self, max: usize, key: impl Fn(Node) -> u64, keep: impl Fn(Node) -> bool) -> Vec<Node> {
        let mut best = BinaryHeap::with_capacity(max + 1);
        for n in 0..self.len() as Node {
            let k = key(n);
            let too_small = best.len() == max && best.peek().is_none_or(|Reverse((least, _))| k <= *least);
            if !too_small && keep(n) {
                best.push(Reverse((k, n)));
                if best.len() > max {
                    best.pop();
                }
            }
        }
        best.into_sorted_vec().into_iter().map(|Reverse((_, n))| n).collect()
    }
}
