//! Group membership is independent of visibility. In particular a linked checkout
//! may precede its first regular parent in the authoritative workspace array.
use crate::client::shell::{workspace_colors::WorkspaceColorTag as Tag, *};

#[derive(Clone, Copy)]
pub(in crate::client::shell) struct Colors<'a> {
    pub order: &'a [Tag],
    pub tags: &'a HashMap<String, Tag>,
    pub collapsed: &'a HashSet<Tag>,
}

pub(super) struct Block {
    pub root: usize,
    pub first: usize,
    pub members: Vec<usize>,
    pub tag: Option<Tag>,
}

impl Block {
    pub(super) fn entries<'a>(
        &'a self,
        s: &'a ClientShellSnapshot,
        trees: &HashSet<String>,
    ) -> impl Iterator<Item = WorkspaceEntry> + 'a {
        let is_child = move |i: usize| {
            self.members.len() > 1
                && s.workspaces[i]
                    .worktree
                    .as_ref()
                    .is_some_and(|t| t.is_linked_worktree)
        };
        let folded = s.workspaces[self.root]
            .worktree
            .as_ref()
            .is_some_and(|w| trees.contains(&w.key));
        let parents = self
            .members
            .iter()
            .copied()
            .filter(move |&i| !is_child(i))
            .map(|index| WorkspaceEntry {
                index,
                indented: false,
                last_child: false,
            });
        let mut children = self
            .members
            .iter()
            .copied()
            .filter(move |&i| is_child(i) && (!folded || s.workspaces[i].focused))
            .peekable();
        parents.chain(std::iter::from_fn(move || {
            let index = children.next()?;
            Some(WorkspaceEntry {
                index,
                indented: true,
                last_child: children.peek().is_none(),
            })
        }))
    }
}

pub(super) fn blocks(s: &ClientShellSnapshot, tags: Option<&HashMap<String, Tag>>) -> Vec<Block> {
    let mut families = HashMap::<&str, (Option<usize>, bool)>::new();
    for (i, w) in s.workspaces.iter().enumerate() {
        if let Some(tree) = &w.worktree {
            let (parent, linked) = families.entry(&tree.key).or_default();
            if tree.is_linked_worktree {
                *linked = true;
            } else {
                parent.get_or_insert(i);
            }
        }
    }
    let mut positions = HashMap::new();
    let mut result = Vec::<Block>::new();
    for (i, w) in s.workspaces.iter().enumerate() {
        let root = w
            .worktree
            .as_ref()
            .and_then(|t| families.get(t.key.as_str()))
            .and_then(|&(parent, linked)| linked.then_some(parent).flatten())
            .unwrap_or(i);
        let slot = *positions.entry(root).or_insert_with(|| {
            result.push(Block {
                root,
                first: i,
                members: Vec::new(),
                tag: tags
                    .and_then(|t| t.get(&s.workspaces[root].workspace_id))
                    .copied(),
            });
            result.len() - 1
        });
        result[slot].members.push(i);
    }
    result
}

#[derive(Clone, Copy)]
pub(in crate::client::shell) struct Header {
    pub tag: Tag,
    pub count: usize,
    pub focused: bool,
    pub collapsed: bool,
}
#[derive(Clone, Copy)]
pub(in crate::client::shell) enum Item {
    Header(Header),
    Card {
        entry: WorkspaceEntry,
        /// Tag of the group this card is listed under.
        tag: Option<Tag>,
        hidden: bool,
    },
}
impl Item {
    pub(in crate::client::shell) fn card(self) -> Option<(WorkspaceEntry, bool)> {
        match self {
            Self::Header(_) => None,
            Self::Card { entry, hidden, .. } => Some((entry, hidden)),
        }
    }
}

pub(in crate::client::shell) fn items(
    s: &ClientShellSnapshot,
    trees: &HashSet<String>,
    colors: Option<Colors<'_>>,
) -> Vec<Item> {
    let colors = colors.filter(|c| !c.tags.is_empty() || !c.order.is_empty());
    // The common untagged, non-worktree case needs neither buckets nor a member map.
    if colors.is_none() && s.workspaces.iter().all(|w| w.worktree.is_none()) {
        return (0..s.workspaces.len())
            .map(|index| Item::Card {
                entry: WorkspaceEntry {
                    index,
                    indented: false,
                    last_child: false,
                },
                tag: None,
                hidden: false,
            })
            .collect();
    }
    let mut buckets: [Vec<Block>; Tag::ALL.len() + 1] = std::array::from_fn(|_| Vec::new());
    for block in blocks(s, colors.map(|c| c.tags)) {
        buckets[block.tag.map_or(Tag::ALL.len(), |t| t as usize)].push(block);
    }
    let mut result = Vec::new();
    let order = colors.map_or(&[][..], |c| c.order);
    let ordered = order.iter().copied().chain(
        Tag::ALL
            .into_iter()
            .filter(|tag| !order.contains(tag) && !buckets[*tag as usize].is_empty()),
    );
    for group in ordered.map(Some).chain([None]) {
        let bucket = &buckets[group.map_or(Tag::ALL.len(), |tag| tag as usize)];
        let hidden = group.is_some_and(|t| colors.is_some_and(|c| c.collapsed.contains(&t)));
        if let Some(tag) = group {
            result.push(Item::Header(Header {
                tag,
                count: bucket.iter().map(|b| b.members.len()).sum(),
                focused: bucket
                    .iter()
                    .any(|b| b.members.iter().any(|&i| s.workspaces[i].focused)),
                collapsed: hidden,
            }));
        }
        for block in bucket {
            result.extend(block.entries(s, trees).map(|entry| Item::Card {
                entry,
                tag: block.tag,
                hidden,
            }));
        }
    }
    result
}

/// Visible row anchoring this workspace (its header if hidden by a color).
pub(in crate::client::shell) fn locate(
    s: &ClientShellSnapshot,
    trees: &HashSet<String>,
    colors: Colors<'_>,
    workspace_id: &str,
) -> Option<(usize, bool)> {
    let mut visible = 0;
    let mut header = 0;
    for item in items(s, trees, Some(colors)) {
        match item {
            Item::Header(_) => {
                header = visible;
                visible += 1;
            }
            Item::Card { entry, hidden, .. } => {
                if s.workspaces[entry.index].workspace_id == workspace_id {
                    return Some((if hidden { header } else { visible }, hidden));
                }
                visible += usize::from(!hidden);
            }
        }
    }
    None
}

/// Select a card, skipping a collapsed bucket even when the current focus is inside it.
pub(in crate::client::shell) fn next_visible(
    len: usize,
    current: Option<usize>,
    delta: isize,
    visible: impl Fn(usize) -> bool,
) -> Option<usize> {
    let start = current
        .map(|i| i as isize)
        .unwrap_or(if delta < 0 { 0 } else { -1 });
    (1..=len)
        .map(|step| (start + delta * step as isize).rem_euclid(len as isize) as usize)
        .find(|&i| visible(i))
}
