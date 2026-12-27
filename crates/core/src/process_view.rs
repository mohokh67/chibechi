//! The three views of the Process table: by App, as a parent/child tree, and
//! as a flat list.

use std::collections::HashMap;

use crate::app::app_bundles;
use crate::process::{Search, rows_with_apps};
use crate::{App, Process, ProcessSort, Subject, apps};

/// How the Process table arranges its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ProcessView {
    /// One row for each App, which expands into its Processes. A Process of
    /// no App has a row of its own.
    #[default]
    ByApp,
    /// Each Process under the Process that started it.
    Tree,
    /// Every Process in one list.
    Flat,
}

impl ProcessView {
    /// Every view, in the order the page offers them.
    pub const ALL: [ProcessView; 3] = [ProcessView::ByApp, ProcessView::Tree, ProcessView::Flat];

    /// The view's name, as the page shows it.
    pub fn name(self) -> &'static str {
        match self {
            ProcessView::ByApp => "By App",
            ProcessView::Tree => "Tree",
            ProcessView::Flat => "Flat",
        }
    }

    /// One plain-words sentence about the view, shown when the user hovers
    /// it.
    pub fn summary(self) -> &'static str {
        match self {
            ProcessView::ByApp => {
                "One row for each App, such as Safari, which opens to show its helpers and \
                 other Processes."
            }
            ProcessView::Tree => "Each Process under the Process that started it.",
            ProcessView::Flat => "Every Process in one list, to sort them all together.",
        }
    }
}

/// One row of the Process table, with the rows it opens to show.
#[derive(Debug, Clone, PartialEq)]
pub struct TableRow {
    pub subject: Subject,
    /// The bundle path of the App the row is for or its Process belongs to,
    /// or `None` when it belongs to no App.
    pub app_bundle: Option<String>,
    /// The rows under this one, in order. An App row has its Processes; in
    /// the tree, a Process has the Processes it started.
    pub children: Vec<TableRow>,
}

impl TableRow {
    fn leaf(process: &Process, app_bundle: Option<&str>) -> Self {
        Self {
            subject: Subject::Process(process.clone()),
            app_bundle: app_bundle.map(str::to_owned),
            children: Vec::new(),
        }
    }
}

/// The rows of the Process table in `view`: the `processes` that match
/// `search`, sorted by `sort` at every level.
///
/// A Process matches when its name or its App's name contains `search`
/// (ignoring case), or when `search` is its PID. An App row shows when any
/// of its Processes matches, with its matching Processes under it; its
/// totals still count every Process of the App. In the tree, a matching
/// Process shows under the Processes that lead to it.
pub fn process_table(
    processes: &[Process],
    view: ProcessView,
    search: &str,
    sort: ProcessSort,
) -> Vec<TableRow> {
    match view {
        ProcessView::ByApp => by_app(processes, search, sort),
        ProcessView::Tree => tree(processes, search, sort),
        ProcessView::Flat => rows_with_apps(processes, search, sort)
            .into_iter()
            .map(|(process, app_bundle)| TableRow::leaf(process, app_bundle))
            .collect(),
    }
}

fn by_app(processes: &[Process], search: &str, sort: ProcessSort) -> Vec<TableRow> {
    let search = Search::new(search);
    let app_rows = apps(processes).into_iter().filter_map(|app: App| {
        let mut children: Vec<&Process> = app
            .processes
            .iter()
            .filter(|process| search.matches(process, Some(&app.bundle_path)))
            .collect();
        if children.is_empty() {
            return None;
        }
        children.sort_by(|a, b| sort.cmp(a, b));
        let children = children
            .into_iter()
            .map(|process| TableRow::leaf(process, Some(&app.bundle_path)))
            .collect();
        Some(TableRow {
            app_bundle: Some(app.bundle_path.clone()),
            subject: Subject::App(app),
            children,
        })
    });
    let alone = processes
        .iter()
        .zip(app_bundles(processes))
        .filter(|(process, bundle_path)| bundle_path.is_none() && search.matches(process, None))
        .map(|(process, _)| TableRow::leaf(process, None));
    let mut rows: Vec<TableRow> = app_rows.chain(alone).collect();
    rows.sort_by(|a, b| sort.cmp_subjects(&a.subject, &b.subject));
    rows
}

fn tree(processes: &[Process], search: &str, sort: ProcessSort) -> Vec<TableRow> {
    let search = Search::new(search);
    let app_bundles = app_bundles(processes);
    let matches: Vec<bool> = processes
        .iter()
        .zip(&app_bundles)
        .map(|(process, bundle_path)| search.matches(process, *bundle_path))
        .collect();

    // macOS names a parent by PID, and PIDs are unique within one Sample.
    let index_by_pid: HashMap<u32, usize> = processes
        .iter()
        .enumerate()
        .map(|(index, process)| (process.pid, index))
        .collect();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); processes.len()];
    let mut roots = Vec::new();
    for (index, process) in processes.iter().enumerate() {
        let parent = process
            .parent_pid
            .available()
            .filter(|&&parent_pid| parent_pid != process.pid)
            .and_then(|parent_pid| index_by_pid.get(parent_pid));
        match parent {
            Some(&parent) => children[parent].push(index),
            None => roots.push(index),
        }
    }

    let mut tree = Tree {
        processes,
        app_bundles,
        children,
        matches,
        sort,
        placed: vec![false; processes.len()],
    };
    let mut rows: Vec<TableRow> = roots
        .into_iter()
        .filter_map(|root| tree.row(root))
        .collect();
    // Each Process is read at a slightly different moment, so parents
    // could form a loop that leads back to no root. Every Process of such a
    // loop still gets a row.
    for index in 0..processes.len() {
        if !tree.placed[index] {
            rows.extend(tree.row(index));
        }
    }
    rows.sort_by(|a, b| sort.cmp_subjects(&a.subject, &b.subject));
    rows
}

/// The parent/child links of one Sample, for building the tree rows.
struct Tree<'a> {
    processes: &'a [Process],
    /// The bundle path of the App of each Process.
    app_bundles: Vec<Option<&'a str>>,
    /// The children of each Process, by index into `processes`.
    children: Vec<Vec<usize>>,
    /// Whether each Process matches the search.
    matches: Vec<bool>,
    sort: ProcessSort,
    /// Whether each Process already has a row, so none gets two.
    placed: Vec<bool>,
}

impl Tree<'_> {
    /// The row of the Process at `index`, with the rows of its children, or
    /// `None` when neither it nor any Process under it matches the search.
    fn row(&mut self, index: usize) -> Option<TableRow> {
        if self.placed[index] {
            return None;
        }
        self.placed[index] = true;
        let mut children: Vec<TableRow> = std::mem::take(&mut self.children[index])
            .into_iter()
            .filter_map(|child| self.row(child))
            .collect();
        if children.is_empty() && !self.matches[index] {
            return None;
        }
        children.sort_by(|a, b| self.sort.cmp_subjects(&a.subject, &b.subject));
        Some(TableRow {
            children,
            ..TableRow::leaf(&self.processes[index], self.app_bundles[index])
        })
    }
}
