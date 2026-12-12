use std::fmt;
use std::ops::Range;
use std::sync::Arc;

const CHUNK: usize = 32;

pub(super) trait Entry: Clone {
    type Summary: Copy + Default;
    fn summary(&self) -> Self::Summary;
    fn combine(left: Self::Summary, right: Self::Summary) -> Self::Summary;
}

type Link<T> = Option<Arc<Node<T>>>;

#[derive(Clone)]
pub(in crate::list) struct Tree<T: Entry>(Link<T>);

#[derive(Clone)]
struct Node<T: Entry> {
    len: usize,
    height: u32,
    summary: T::Summary,
    kind: Kind<T>,
}

#[derive(Clone)]
enum Kind<T: Entry> {
    Leaf(Vec<T>),
    Branch(Arc<Node<T>>, Arc<Node<T>>),
}

impl<T: Entry> Default for Tree<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: Entry> fmt::Debug for Tree<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tree").field("len", &self.len()).finish()
    }
}

impl<T: Entry> Tree<T> {
    pub fn new(entries: &[T]) -> Self {
        Self(Node::build(entries))
    }

    // Equal subtrees share storage until a measurement changes one path.
    pub fn repeat(entry: T, len: usize) -> Self {
        if len == 0 {
            return Self(None);
        }
        let mut count = len / CHUNK;
        let mut result = Node::build(&vec![entry.clone(); len % CHUNK]);
        if count > 0 {
            let mut block = Node::leaf(vec![entry; CHUNK]);
            loop {
                if count & 1 != 0 {
                    result = join(Some(block.clone()), result);
                }
                count >>= 1;
                if count == 0 {
                    break;
                }
                block = Node::branch(block.clone(), block);
            }
        }
        Self(result)
    }

    pub fn len(&self) -> usize {
        self.0.as_ref().map_or(0, |node| node.len)
    }

    pub fn ptr_eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(left), Some(right)) => Arc::ptr_eq(left, right),
            (None, None) => true,
            _ => false,
        }
    }

    pub fn get(&self, index: usize) -> Option<&T> {
        let root = self.0.as_ref()?;
        (index < root.len).then(|| root.get(index))
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        Entries {
            pending: self.0.as_deref().into_iter().collect(),
            leaf: [].iter(),
        }
    }

    pub fn set(&mut self, index: usize, entry: T) {
        Node::set(
            self.0.as_mut().expect("set index is in range"),
            index,
            entry,
        );
    }

    pub fn splice(&mut self, range: Range<usize>, entries: &[T]) {
        let (left, tail) = split(self.0.take(), range.start);
        let (_, right) = split(tail, range.len());
        self.0 = join(join(left, Node::build(entries)), right);
    }

    pub fn summary(&self) -> T::Summary {
        self.0
            .as_ref()
            .map_or_else(T::Summary::default, |node| node.summary)
    }

    pub fn prefix(&self, end: usize) -> T::Summary {
        self.0
            .as_ref()
            .map_or_else(T::Summary::default, |node| node.prefix(end))
    }

    pub fn partition_point(&self, fits: impl Fn(usize, T::Summary) -> bool) -> usize {
        self.0.as_ref().map_or(0, |node| {
            node.partition_point(0, T::Summary::default(), &fits)
        })
    }
}

impl<T: Entry> Node<T> {
    fn leaf(entries: Vec<T>) -> Arc<Self> {
        let summary = entries.iter().fold(T::Summary::default(), |sum, entry| {
            T::combine(sum, entry.summary())
        });
        Arc::new(Self {
            len: entries.len(),
            height: 1,
            summary,
            kind: Kind::Leaf(entries),
        })
    }

    fn branch(left: Arc<Self>, right: Arc<Self>) -> Arc<Self> {
        Arc::new(Self {
            len: left.len + right.len,
            height: 1 + left.height.max(right.height),
            summary: T::combine(left.summary, right.summary),
            kind: Kind::Branch(left, right),
        })
    }

    fn build(entries: &[T]) -> Link<T> {
        match entries.len() {
            0 => None,
            len if len <= CHUNK => Some(Self::leaf(entries.to_vec())),
            len => {
                let (left, right) = entries.split_at(len / 2);
                Some(Self::branch(
                    Self::build(left).unwrap(),
                    Self::build(right).unwrap(),
                ))
            }
        }
    }

    fn get(&self, index: usize) -> &T {
        match &self.kind {
            Kind::Leaf(entries) => &entries[index],
            Kind::Branch(left, _) if index < left.len => left.get(index),
            Kind::Branch(left, right) => right.get(index - left.len),
        }
    }

    fn set(node: &mut Arc<Self>, index: usize, entry: T) {
        let node = Arc::make_mut(node);
        node.summary = match &mut node.kind {
            Kind::Leaf(entries) => {
                entries[index] = entry;
                entries.iter().fold(T::Summary::default(), |sum, entry| {
                    T::combine(sum, entry.summary())
                })
            }
            Kind::Branch(left, right) => {
                if index < left.len {
                    Self::set(left, index, entry);
                } else {
                    Self::set(right, index - left.len, entry);
                }
                T::combine(left.summary, right.summary)
            }
        };
    }

    fn prefix(&self, end: usize) -> T::Summary {
        if end == self.len {
            return self.summary;
        }
        match &self.kind {
            Kind::Leaf(entries) => entries[..end]
                .iter()
                .fold(T::Summary::default(), |sum, entry| {
                    T::combine(sum, entry.summary())
                }),
            Kind::Branch(left, _) if end <= left.len => left.prefix(end),
            Kind::Branch(left, right) => T::combine(left.summary, right.prefix(end - left.len)),
        }
    }

    fn partition_point(
        &self,
        mut index: usize,
        mut sum: T::Summary,
        fits: &impl Fn(usize, T::Summary) -> bool,
    ) -> usize {
        match &self.kind {
            Kind::Leaf(entries) => {
                for entry in entries {
                    sum = T::combine(sum, entry.summary());
                    if !fits(index + 1, sum) {
                        break;
                    }
                    index += 1;
                }
                index
            }
            Kind::Branch(left, right) => {
                let next = T::combine(sum, left.summary);
                if fits(index + left.len, next) {
                    right.partition_point(index + left.len, next, fits)
                } else {
                    left.partition_point(index, sum, fits)
                }
            }
        }
    }
}

fn balance<T: Entry>(left: Arc<Node<T>>, right: Arc<Node<T>>) -> Arc<Node<T>> {
    if left.height > right.height + 1
        && let Kind::Branch(outer, middle) = &left.kind
    {
        if middle.height > outer.height
            && let Kind::Branch(a, b) = &middle.kind
        {
            return Node::branch(
                Node::branch(outer.clone(), a.clone()),
                Node::branch(b.clone(), right),
            );
        }
        return Node::branch(outer.clone(), Node::branch(middle.clone(), right));
    }
    if right.height > left.height + 1
        && let Kind::Branch(middle, outer) = &right.kind
    {
        if middle.height > outer.height
            && let Kind::Branch(a, b) = &middle.kind
        {
            return Node::branch(
                Node::branch(left, a.clone()),
                Node::branch(b.clone(), outer.clone()),
            );
        }
        return Node::branch(Node::branch(left, middle.clone()), outer.clone());
    }
    Node::branch(left, right)
}

fn join<T: Entry>(left: Link<T>, right: Link<T>) -> Link<T> {
    let (left, right) = match (left, right) {
        (None, other) | (other, None) => return other,
        (Some(left), Some(right)) => (left, right),
    };
    if left.len + right.len <= CHUNK
        && let (Kind::Leaf(a), Kind::Leaf(b)) = (&left.kind, &right.kind)
    {
        return Some(Node::leaf(a.iter().chain(b).cloned().collect()));
    }
    if left.height > right.height + 1
        && let Kind::Branch(a, b) = &left.kind
    {
        return Some(balance(
            a.clone(),
            join(Some(b.clone()), Some(right)).unwrap(),
        ));
    }
    if right.height > left.height + 1
        && let Kind::Branch(a, b) = &right.kind
    {
        return Some(balance(
            join(Some(left), Some(a.clone())).unwrap(),
            b.clone(),
        ));
    }
    Some(Node::branch(left, right))
}

fn split<T: Entry>(root: Link<T>, index: usize) -> (Link<T>, Link<T>) {
    if index == 0 {
        return (None, root);
    }
    let root = root.expect("split index is in range");
    if index == root.len {
        return (Some(root), None);
    }
    match &root.kind {
        Kind::Leaf(entries) => (
            Node::build(&entries[..index]),
            Node::build(&entries[index..]),
        ),
        Kind::Branch(left, right) if index < left.len => {
            let (a, b) = split(Some(left.clone()), index);
            (a, join(b, Some(right.clone())))
        }
        Kind::Branch(left, right) => {
            let (a, b) = split(Some(right.clone()), index - left.len);
            (join(Some(left.clone()), a), b)
        }
    }
}

struct Entries<'a, T: Entry> {
    pending: Vec<&'a Node<T>>,
    leaf: std::slice::Iter<'a, T>,
}

impl<'a, T: Entry> Iterator for Entries<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(entry) = self.leaf.next() {
                return Some(entry);
            }
            match &self.pending.pop()?.kind {
                Kind::Leaf(entries) => self.leaf = entries.iter(),
                Kind::Branch(left, right) => {
                    self.pending.push(right);
                    self.pending.push(left);
                }
            }
        }
    }
}
