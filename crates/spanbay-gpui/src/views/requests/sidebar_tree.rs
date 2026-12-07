//! Cached visible rows for the Requests sidebar.

use std::collections::HashSet;
use std::rc::Rc;

use spanbay_desktop::core::app::CollectionDto;
use spanbay_desktop::core::model::{Folder, SidebarRequest};

use super::model::{SidebarTreeIndex, matches_sidebar_request};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SidebarRow {
    Undo,
    Collection(usize),
    Folder(usize, usize),
    Request(usize, usize),
    Section(bool),
    Empty,
    NoMatches,
}

pub(super) struct SidebarCache {
    pub(super) query: Option<String>,
    pub(super) touched_only: bool,
    pub(super) undo_label: Option<String>,
    pub(super) metrics: Option<(spanbay_desktop::core::model::settings::Language, bool)>,
    pub(super) rows: Rc<[SidebarRow]>,
}

impl Default for SidebarCache {
    fn default() -> Self {
        Self {
            query: None,
            touched_only: false,
            undo_label: None,
            metrics: None,
            rows: Rc::from([]),
        }
    }
}

impl SidebarCache {
    pub(super) fn invalidate(&mut self) {
        self.query = None;
    }
}

pub(super) struct VisibleTree<'a> {
    pub(super) folders: &'a [Folder],
    pub(super) requests: &'a [SidebarRequest],
    pub(super) index: &'a SidebarTreeIndex,
    pub(super) collapsed: &'a HashSet<String>,
    pub(super) query: &'a str,
    pub(super) touched_only: bool,
}

impl VisibleTree<'_> {
    fn matches(&self, index: usize) -> bool {
        matches_sidebar_request(&self.requests[index], self.query, self.touched_only)
    }

    fn append_folder(&self, index: usize, depth: usize, rows: &mut Vec<SidebarRow>) {
        let folder = &self.folders[index];
        rows.push(SidebarRow::Folder(index, depth));
        if depth >= 6
            || (self.query.is_empty()
                && self
                    .collapsed
                    .contains(&format!("fld:{}", folder.id.as_str())))
        {
            return;
        }
        if let Some(children) = self.index.child_folders_by_parent.get(folder.id.as_str()) {
            for &child in children {
                self.append_folder(child, depth + 1, rows);
            }
        }
        if let Some(requests) = self.index.requests_by_folder.get(folder.id.as_str()) {
            for &request in requests {
                if self.matches(request) {
                    rows.push(SidebarRow::Request(request, depth + 1));
                }
            }
        }
    }

    pub(super) fn build(&self, collections: &[CollectionDto]) -> (Vec<SidebarRow>, usize) {
        let mut rows = Vec::new();
        let mut visible_total = 0;
        let unfiltered = self.query.is_empty() && !self.touched_only;
        for (index, collection) in collections.iter().enumerate() {
            let count = self
                .index
                .requests_by_collection
                .get(&collection.id)
                .map_or(0, |requests| {
                    if unfiltered {
                        requests.len()
                    } else {
                        requests
                            .iter()
                            .filter(|&&request| self.matches(request))
                            .count()
                    }
                });
            if count == 0 && !unfiltered {
                continue;
            }
            visible_total += count;
            rows.push(SidebarRow::Collection(index));
            if self.query.is_empty() && self.collapsed.contains(&format!("col:{}", collection.id)) {
                continue;
            }
            if let Some(folders) = self.index.root_folders_by_collection.get(&collection.id) {
                for &folder in folders {
                    self.append_folder(folder, 1, &mut rows);
                }
            }
            if let Some(requests) = self.index.root_requests_by_collection.get(&collection.id) {
                for &request in requests {
                    if self.matches(request) {
                        rows.push(SidebarRow::Request(request, 1));
                    }
                }
            }
        }
        for (ai, requests) in [
            (false, &self.index.unfiled_http),
            (true, &self.index.unfiled_ai),
        ] {
            let mut heading = false;
            for &request in requests {
                if self.matches(request) {
                    if !heading {
                        rows.push(SidebarRow::Section(ai));
                        heading = true;
                    }
                    rows.push(SidebarRow::Request(request, 0));
                    visible_total += 1;
                }
            }
        }
        (rows, visible_total)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use spanbay_desktop::core::model::Collection;

    #[test]
    fn visible_tree_preserves_order_collapse_and_filtering() {
        let collection = Collection::new("c", "ws", "Collection").unwrap();
        let collections = vec![CollectionDto::from(&collection)];
        let folders = vec![
            Folder::new("outer", "c", "Outer").unwrap(),
            Folder::new("inner", "c", "Inner")
                .unwrap()
                .with_parent("outer")
                .unwrap(),
        ];
        let requests: Vec<SidebarRequest> = [
            spanbay_desktop::core::model::Request::new(
                "root",
                "ws",
                "Root",
                "https://example.test",
            )
            .unwrap()
            .with_collection("c")
            .unwrap(),
            spanbay_desktop::core::model::Request::new(
                "nested",
                "ws",
                "Nested",
                "https://example.test",
            )
            .unwrap()
            .with_collection("c")
            .unwrap()
            .with_folder("inner")
            .unwrap(),
            spanbay_desktop::core::model::Request::new(
                "loose",
                "ws",
                "Loose",
                "https://example.test",
            )
            .unwrap(),
        ]
        .iter()
        .map(SidebarRequest::from)
        .collect();
        let index = SidebarTreeIndex::rebuild(&folders, &requests);
        let mut collapsed = HashSet::new();
        let build = |collapsed: &HashSet<String>, query| {
            VisibleTree {
                folders: &folders,
                requests: &requests,
                index: &index,
                collapsed,
                query,
                touched_only: false,
            }
            .build(&collections)
        };
        assert_eq!(
            build(&collapsed, ""),
            (
                vec![
                    SidebarRow::Collection(0),
                    SidebarRow::Folder(0, 1),
                    SidebarRow::Folder(1, 2),
                    SidebarRow::Request(1, 3),
                    SidebarRow::Request(0, 1),
                    SidebarRow::Section(false),
                    SidebarRow::Request(2, 0),
                ],
                3
            )
        );
        collapsed.insert("fld:outer".to_owned());
        assert_eq!(
            build(&collapsed, ""),
            (
                vec![
                    SidebarRow::Collection(0),
                    SidebarRow::Folder(0, 1),
                    SidebarRow::Request(0, 1),
                    SidebarRow::Section(false),
                    SidebarRow::Request(2, 0),
                ],
                3
            )
        );
        assert_eq!(
            build(&collapsed, "nested"),
            (
                vec![
                    SidebarRow::Collection(0),
                    SidebarRow::Folder(0, 1),
                    SidebarRow::Folder(1, 2),
                    SidebarRow::Request(1, 3),
                ],
                1
            )
        );
    }
}
