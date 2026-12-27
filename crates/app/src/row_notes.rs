//! The notes of the selected row of a table: what its cells say only on
//! hover, such as why a value is unavailable, as text next to the table. So
//! the keyboard reaches it too: gpui-component shows a tooltip only for the
//! mouse.

use gpui::{App, Div, IntoElement, ParentElement, Styled, div, px};
use gpui_component::{ActiveTheme, Sizable, h_flex, v_flex};

use crate::limited_mode;

/// Each note once, with the columns it is about, in column order.
#[derive(Debug, Default, PartialEq)]
pub struct RowNotes(Vec<(String, Vec<&'static str>)>);

/// Collects the name and the note of each column that has one.
impl FromIterator<(&'static str, String)> for RowNotes {
    fn from_iter<I: IntoIterator<Item = (&'static str, String)>>(columns: I) -> Self {
        let mut notes = Self::default();
        for (column, note) in columns {
            match notes.0.iter_mut().find(|(known, _)| *known == note) {
                Some((_, columns)) => columns.push(column),
                None => notes.0.push((note, vec![column])),
            }
        }
        notes
    }
}

impl RowNotes {
    /// One line per note: "CPU, Memory, Threads: needs the Helper".
    fn lines(&self) -> impl Iterator<Item = String> {
        self.0
            .iter()
            .map(|(note, columns)| format!("{}: {note}", columns.join(", ")))
    }

    /// The notes as muted text, or `None` when there are none.
    pub fn render(&self, cx: &App) -> Option<Div> {
        (!self.0.is_empty()).then(|| {
            v_flex()
                .flex_1()
                .min_w_0()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .children(self.lines().map(|line| div().child(line)))
        })
    }
}

/// The `table` of a page with the `notes` of its selected row below, and with
/// `install_link` a link to the Helper install step, which Tab reaches. The
/// notes keep room for two lines, so the table does not jump as the selection
/// moves.
pub fn below(
    table: impl IntoElement,
    notes: Option<RowNotes>,
    install_link: bool,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .size_full()
        .gap_2()
        .child(div().flex_1().min_h_0().child(table))
        .child(
            h_flex()
                .items_start()
                .justify_between()
                .gap_4()
                .min_h(px(40.))
                .children(notes.and_then(|notes| notes.render(cx)))
                .children(install_link.then(|| {
                    limited_mode::install_link("row-install-helper", "Install Helper").small()
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_shows_once_with_every_column_it_is_about() {
        let notes: RowNotes = [
            ("CPU", String::from("needs the Helper")),
            ("Memory", String::from("needs the Helper")),
            ("GPU", String::from("this Mac does not report it")),
            ("Threads", String::from("needs the Helper")),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            notes.lines().collect::<Vec<_>>(),
            [
                "CPU, Memory, Threads: needs the Helper",
                "GPU: this Mac does not report it",
            ]
        );
    }

    #[test]
    fn a_row_with_nothing_to_say_has_no_lines() {
        assert_eq!(RowNotes::from_iter([]).lines().count(), 0);
    }
}
