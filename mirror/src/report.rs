//! Renders the result of `--check` as a table: sources in rows, targets in columns.

use chrono::DateTime;
use chrono::Local;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;

const BRIGHT_GREEN: &str = "\x1b[92m";
const RED: &str = "\x1b[31m";
const GREEN: &str = "\x1b[32m";
const BRIGHT_RED: &str = "\x1b[91m";
const DIM_WHITE: &str = "\x1b[2;37m";
const RESET: &str = "\x1b[0m";

/// State of a single target. The order of variants matters: the lesser value
/// is the worse one and wins when two targets share a table cell.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    NotSynced,
    Outdated(DateTime<Local>),
    Synced,
}

impl State {
    fn text(&self) -> String {
        match self {
            State::NotSynced => "not synced".to_string(),
            State::Outdated(date) => date.format("%Y-%m-%d").to_string(),
            State::Synced => "synced".to_string(),
        }
    }

    fn color(&self) -> &'static str {
        match self {
            State::NotSynced => RED,
            State::Outdated(_) => BRIGHT_RED,
            State::Synced => GREEN,
        }
    }
}

#[derive(Default)]
pub struct Table {
    columns: BTreeSet<String>,
    rows: Vec<(String, BTreeMap<String, State>)>,
}

impl Table {
    pub fn add_row(&mut self, name: &str) {
        self.rows.push((name.to_string(), BTreeMap::new()));
    }

    /// Sets the state of a target in the most recently added row.
    pub fn add_target(&mut self, target: &Path, state: State) {
        let Some((_, cells)) = self.rows.last_mut() else {
            return;
        };

        let alias = alias(target);
        self.columns.insert(alias.clone());
        cells
            .entry(alias)
            .and_modify(|old| *old = state.min(*old))
            .or_insert(state);
    }

    pub fn render(&self) -> String {
        // rows with nothing to do are not shown
        let pending: Vec<_> = self
            .rows
            .iter()
            .filter(|(_, cells)| cells.values().any(|state| *state != State::Synced))
            .collect();

        if pending.is_empty() {
            return format!("{BRIGHT_GREEN}Everything up to date{RESET}\n");
        }

        let header = "source";
        let name_width = pending
            .iter()
            .map(|(name, _)| width(name))
            .fold(width(header), usize::max);

        // likewise for columns
        let columns: Vec<&String> = self
            .columns
            .iter()
            .filter(|column| {
                pending.iter().any(|(_, cells)| {
                    cells
                        .get(*column)
                        .is_some_and(|state| *state != State::Synced)
                })
            })
            .collect();

        let widths: Vec<usize> = columns
            .iter()
            .map(|&column| {
                pending
                    .iter()
                    .filter_map(|(_, cells)| cells.get(column))
                    .map(|state| width(&state.text()))
                    .fold(width(column), usize::max)
            })
            .collect();

        let line = |left: &str, middle: &str, right: &str| {
            let segments: Vec<String> = std::iter::once(&name_width)
                .chain(widths.iter())
                .map(|w| "─".repeat(w + 2))
                .collect();

            format!("{left}{}{right}\n", segments.join(middle))
        };

        let mut out = line("┌", "┬", "┐");

        out += &format!("│ {header:<name_width$} │");
        for (column, w) in columns.iter().zip(&widths) {
            out += &format!(" {column:^w$} │");
        }
        out += "\n";
        out += &line("├", "┼", "┤");

        for (name, cells) in pending {
            out += &format!("│ {name:<name_width$} │");
            for (column, w) in columns.iter().zip(&widths) {
                let (text, color) = match cells.get(*column) {
                    Some(state) => (state.text(), state.color()),
                    None => ("—".to_string(), DIM_WHITE),
                };
                // pad the plain text, so that escape codes don't count
                out += &format!(" {color}{text:^w$}{RESET} │");
            }
            out += "\n";
        }

        out += &line("└", "┴", "┘");

        out
    }
}

/// For `/mnt/<disc>/some/path` returns `<disc>`, otherwise the whole path.
fn alias(target: &Path) -> String {
    target
        .strip_prefix("/mnt")
        .ok()
        .and_then(|rest| rest.iter().next())
        .map(|disc| disc.to_string_lossy().into_owned())
        .unwrap_or_else(|| target.display().to_string())
}

fn width(s: &str) -> usize {
    s.chars().count()
}
