//! The Fleet screen: a table of projects on top, and below it the backlog
//! grouped into what waits on the captain, what is queued, and what was
//! recently done. Selecting a project filters the backlog; Enter on a
//! backlog row opens its detail under it.

use super::{Content, View, draw_main, fit, lpad, rpad, span, trunc, width_of};
use crate::app::{FleetFocus, FleetRow, Group, ProjectCounts, fleet_groups, project_counts};
use crate::model::{BacklogItem, BacklogState, Fleet};
use crate::ui::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

/// The project column, in the table and the backlog.
const PROJECT: usize = 16;
/// Each count column of the table.
const COUNT: usize = 8;
/// The narrowest and widest id column of the backlog.
const ID_MIN: usize = 16;
const ID_MAX: usize = 30;

pub(super) fn panel(view: &View, buf: &mut Buffer, area: Rect, host: &str) {
    let t = &view.theme;
    let w = area.width.saturating_sub(4) as usize;
    let inner_h = area.height.saturating_sub(2) as usize;
    let mut content: Vec<Content> = Vec::new();
    if let Some(err) = view.snap.fresh.get("fleet").and_then(|f| f.error.clone()) {
        let shown = if view.snap.fleet.is_some() {
            format!("! fleet: {err} (showing the last good snapshot)")
        } else {
            format!("! fleet: {err}")
        };
        content.push(Content::Line(fit(vec![span(shown, t.warn())], w)));
    }
    let Some(fleet) = &view.snap.fleet else {
        content.push(Content::Line(Line::from(span(
            "  reading the fleet (fm-fleet-snapshot.sh --json)...",
            t.dim(),
        ))));
        draw_main(view, buf, area, host, content);
        return;
    };
    let table = projects(view, fleet, w);
    // The table gets up to a third of the box, the backlog the rest.
    let room = inner_h.saturating_sub(content.len() + 1);
    let table_h = table.lines.len().min((room / 3).max(4));
    content.extend(window(table, table_h).into_iter().map(Content::Line));
    content.push(Content::Sep);
    let avail = inner_h.saturating_sub(content.len());
    content.extend(
        window(backlog(view, fleet, w), avail)
            .into_iter()
            .map(Content::Line),
    );
    draw_main(view, buf, area, host, content);
}

/// The lines that fit in `h` rows, scrolled so the selected one (a list
/// of lines and the index of the selected range) shows whole.
fn window(list: Listing, h: usize) -> Vec<Line<'static>> {
    let Listing { lines, sel, head } = list;
    let n = lines.len();
    if n <= h {
        return lines;
    }
    let head = head.min(h);
    let body = h - head;
    let (from, to) = sel.unwrap_or((head, head));
    let from = from.max(head);
    // Say what scrolled away on a line of its own at that edge, when
    // there is room for both and a line between.
    let marks = body >= 3;
    let end_of = |start: usize| {
        let room = body - usize::from(marks && start > head);
        if start + room >= n {
            n
        } else {
            start + room - usize::from(marks)
        }
    };
    // The first start that shows the selection whole, or its top.
    let start = (head..from).find(|&s| end_of(s) >= to).unwrap_or(from);
    let end = end_of(start);
    let more = |text: &str| {
        Line::from(span(
            format!("  {text}"),
            Style::new().add_modifier(Modifier::DIM),
        ))
    };
    let mut out: Vec<Line<'static>> = lines[..head].to_vec();
    if marks && start > head {
        out.push(more("more above"));
    }
    out.extend_from_slice(&lines[start..end]);
    if marks && end < n {
        out.push(more("more below"));
    }
    out
}

/// Lines with the range of the selected row, and how many header lines
/// stay put when it scrolls.
struct Listing {
    lines: Vec<Line<'static>>,
    sel: Option<(usize, usize)>,
    head: usize,
}

fn cursor(t: &Theme, selected: bool, focused: bool) -> Span<'static> {
    match (selected, focused) {
        (true, true) => span(format!("{} ", t.cursor()), t.bold()),
        (true, false) => span(format!("{} ", t.cursor()), t.dim()),
        _ => span("  ", Style::new()),
    }
}

fn projects(view: &View, fleet: &Fleet, w: usize) -> Listing {
    let t = &view.theme;
    let focused = view.app.fleet_focus == FleetFocus::Projects;
    let name_w = w.saturating_sub(2 + 4 * COUNT).clamp(12, 40);
    let mut head = format!("  {}", rpad("PROJECT", name_w));
    for c in ["LIVE", "QUEUED", "HELD", "DONE"] {
        head.push_str(&lpad(c, COUNT));
    }
    let mut lines = vec![Line::from(span(head, t.dim().add_modifier(Modifier::BOLD)))];
    let (all, rows) = project_counts(fleet);
    let selected = view.app.fleet_project(fleet);
    let mut sel = None;
    for (name, c) in std::iter::once((None, &all)).chain(rows.iter().map(|r| (Some(&*r.name), r))) {
        let on = name == selected;
        if on {
            sel = Some((lines.len(), lines.len() + 1));
        }
        lines.push(project_line(t, c, on, focused, name_w, w));
    }
    Listing {
        lines,
        sel,
        head: 1,
    }
}

fn project_line(
    t: &Theme,
    c: &ProjectCounts,
    on: bool,
    focused: bool,
    name_w: usize,
    w: usize,
) -> Line<'static> {
    let count = |n: usize, style: Style| {
        if n == 0 {
            span(lpad("-", COUNT), t.dim())
        } else {
            span(lpad(&n.to_string(), COUNT), style)
        }
    };
    let name_style = if on { t.bold() } else { t.plain() };
    fit(
        vec![
            cursor(t, on, focused),
            span(rpad(&c.name, name_w), name_style),
            count(c.live, t.state(crate::model::WorkerState::Working)),
            count(c.queued, t.plain()),
            count(c.held, t.captain()),
            count(c.done, t.good()),
        ],
        w,
    )
}

fn backlog(view: &View, fleet: &Fleet, w: usize) -> Listing {
    let t = &view.theme;
    let focused = view.app.fleet_focus == FleetFocus::Backlog;
    let project = view.app.fleet_project(fleet);
    let groups = fleet_groups(fleet, project);
    let keys: Vec<String> = groups
        .iter()
        .flat_map(|(_, rows)| rows.iter().map(FleetRow::key))
        .collect();
    let selected = view.app.backlog_index(&keys).map(|i| keys[i].clone());
    let id_w = groups
        .iter()
        .flat_map(|(_, rows)| rows.iter().map(|r| id(r).width()))
        .max()
        .unwrap_or(0)
        .clamp(ID_MIN, ID_MAX);
    let mut lines = Vec::new();
    let mut sel = None;
    for (g, rows) in &groups {
        if rows.is_empty() {
            continue;
        }
        let style = match g {
            Group::WaitingOnYou => t.captain(),
            _ => t.dim(),
        }
        .add_modifier(Modifier::BOLD);
        lines.push(Line::from(span(
            format!(" {} {}", g.title(), rows.len()),
            style,
        )));
        for r in rows {
            let key = r.key();
            let on = selected.as_deref() == Some(key.as_str());
            let from = lines.len();
            lines.push(row_line(t, r, on && focused, id_w, w));
            if view.app.backlog_open.as_deref() == Some(key.as_str()) {
                lines.extend(detail(t, r, w));
            }
            if on {
                // The group's heading too, when it is the first row.
                let from = if from > 0 && rows.first().map(FleetRow::key) == Some(key) {
                    from - 1
                } else {
                    from
                };
                sel = Some((from, lines.len()));
            }
        }
    }
    if lines.is_empty() {
        let msg = match project {
            Some(p) => format!("  nothing waiting, queued or recently done for {p}"),
            None => "  nothing waiting, queued or recently done".into(),
        };
        lines.push(Line::from(span(msg, t.dim())));
    }
    Listing {
        lines,
        sel,
        head: 0,
    }
}

fn id<'a>(r: &FleetRow<'a>) -> &'a str {
    match r {
        FleetRow::Report(rep) => &rep.id,
        FleetRow::Item(i) => &i.id,
    }
}

/// Why a queued item is held: `held: <reason>`, or its kind of hold.
fn hold(i: &BacklogItem) -> Option<String> {
    let kind = i.hold_kind.as_deref()?;
    let why = i.hold_reason.as_deref().unwrap_or(kind);
    let until = i
        .hold_until
        .as_deref()
        .map(|u| format!(" until {u}"))
        .unwrap_or_default();
    Some(format!("held: {why}{until}"))
}

fn row_line(t: &Theme, r: &FleetRow, on: bool, id_w: usize, w: usize) -> Line<'static> {
    let (glyph, glyph_style, text, tag, tag_style) = match r {
        FleetRow::Report(_) => (
            t.g("\u{2709}", "@"),
            t.captain(),
            "scout report waiting to be read".to_string(),
            String::new(),
            t.dim(),
        ),
        FleetRow::Item(i) => {
            let (glyph, style) = if i.captain_actionable {
                (t.flag(), t.captain())
            } else {
                match i.state {
                    BacklogState::Done => (t.ok_glyph(), t.good()),
                    _ if i.hold_kind.is_some() => (t.g("\u{2016}", "="), t.warn()),
                    _ => (t.g("\u{25cb}", "o"), t.dim()),
                }
            };
            let blocked = !i.blockers.is_empty() || i.blocked_reason.is_some();
            let (tag, tag_style) = if i.captain_actionable {
                (
                    i.hold_age_days
                        .map(|d| format!("held {d}d"))
                        .unwrap_or_default(),
                    t.captain(),
                )
            } else if let Some(h) = hold(i) {
                (h, t.warn())
            } else if blocked {
                ("blocked".to_string(), t.bad())
            } else if let Some(c) = &i.completed {
                (c.clone(), t.dim())
            } else {
                (String::new(), t.dim())
            };
            (glyph, style, i.title.clone(), tag, tag_style)
        }
    };
    let mut l = vec![
        cursor(t, on, true),
        span(format!("{glyph} "), glyph_style),
        span(rpad(id(r), id_w), if on { t.bold() } else { t.plain() }),
        span(" ", Style::new()),
        span(
            rpad(r.project().unwrap_or("-"), PROJECT),
            if r.project().is_some() {
                t.plain()
            } else {
                t.dim()
            },
        ),
        span(" ", Style::new()),
    ];
    // The tag gives way to the text, down to a few cells of it.
    let room = w.saturating_sub(width_of(&l));
    let tag_w = match tag.width() {
        0 => 0,
        n => (n + 2).min(room.saturating_sub(16)),
    };
    let tag_w = if tag_w >= 8 { tag_w } else { 0 };
    let text_w = room.saturating_sub(tag_w);
    let text_style = if matches!(r, FleetRow::Item(i) if i.state == BacklogState::Done) {
        t.dim()
    } else {
        t.plain()
    };
    l.push(span(rpad(&text, text_w), text_style));
    if tag_w > 0 {
        l.push(span(format!("  {}", trunc(&tag, tag_w - 2)), tag_style));
    }
    fit(l, w)
}

/// A backlog row's detail, under it: what the captain needs to act on it.
fn detail(t: &Theme, r: &FleetRow, w: usize) -> Vec<Line<'static>> {
    let prefix = [
        span(" ".repeat(4), Style::new()),
        span(format!("{} ", t.rail()), t.dim()),
    ];
    let pw = width_of(&prefix);
    let mut out = Vec::new();
    let mut add = |label: &str, text: &str, style: Style| {
        let lab = if label.is_empty() {
            String::new()
        } else {
            format!("{label} ")
        };
        let room = w.saturating_sub(pw + lab.width()).max(10);
        for (n, part) in wrap(text, room).into_iter().enumerate() {
            let mut l = prefix.to_vec();
            l.push(span(
                if n == 0 {
                    lab.clone()
                } else {
                    " ".repeat(lab.width())
                },
                t.dim(),
            ));
            l.push(span(part, style));
            out.push(fit(l, w));
        }
    };
    match r {
        FleetRow::Report(rep) => {
            add("report", &rep.path.display().to_string(), t.plain());
            add("", "read it, then tell firstmate what to do", t.dim());
        }
        FleetRow::Item(i) => {
            if !i.title.is_empty() {
                add("", &i.title, t.bold());
            }
            for n in &i.notes {
                add("", n, t.plain());
            }
            if let Some(pr) = &i.pr_url {
                add("PR", pr, t.plain());
            }
            if let Some(rp) = &i.report_path {
                add("report", rp, t.plain());
            }
            for l in &i.links {
                add("link", l, t.plain());
            }
            if !i.blockers.is_empty() {
                add("blocked by", &i.blockers.join(", "), t.bad());
            }
            if let Some(b) = &i.blocked_reason {
                add("blocked", b, t.bad());
            }
            if let Some(kind) = &i.hold_kind {
                let mut h = kind.clone();
                if let Some(why) = &i.hold_reason {
                    h.push_str(&format!(": {why}"));
                }
                if let Some(u) = &i.hold_until {
                    h.push_str(&format!(" (until {u})"));
                }
                if let Some(d) = i.hold_age_days {
                    h.push_str(&format!(", {d}d"));
                }
                add("hold", &h, t.warn());
            }
            let facts: Vec<String> = [
                i.kind.clone(),
                i.since.as_ref().map(|s| format!("since {s}")),
                i.completed.clone(),
            ]
            .into_iter()
            .flatten()
            .collect();
            if !facts.is_empty() {
                add("", &facts.join(" \u{b7} "), t.dim());
            }
        }
    }
    out
}

/// `text` in lines of at most `w` cells, broken between words; a word
/// longer than a line is cut.
fn wrap(text: &str, w: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(l) if l.width() + 1 + word.width() <= w => {
                l.push(' ');
                l.push_str(word);
            }
            _ => lines.push(trunc(word, w)),
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect()
    }

    fn listing(n: usize, head: usize, sel: Option<(usize, usize)>) -> Listing {
        Listing {
            lines: (0..n).map(|i| Line::from(format!("l{i}"))).collect(),
            sel,
            head,
        }
    }

    #[test]
    fn the_window_keeps_the_selection_off_its_more_lines() {
        // 20 lines in 10 rows, line 12 selected: it shows, between the
        // two marks, and the window is no taller than its rows.
        let out = texts(&window(listing(20, 0, Some((12, 13))), 10));
        assert_eq!(out.len(), 10);
        assert_eq!(out[0], "  more above");
        assert_eq!(out[9], "  more below");
        assert!(out[1..9].contains(&"l12".to_string()));
        // Every selection of a table with a header shows, below it.
        for i in 1..20 {
            let out = texts(&window(listing(20, 1, Some((i, i + 1))), 6));
            assert_eq!(out.len(), 6);
            assert_eq!(out[0], "l0");
            assert!(out.contains(&format!("l{i}")), "row {i}: {out:?}");
        }
        // A selection taller than the window shows its top line.
        let out = texts(&window(listing(20, 0, Some((5, 15))), 6));
        assert_eq!(out[0], "  more above");
        assert_eq!(out[1], "l5");
        assert_eq!(out[5], "  more below");
        // The last line, with nothing below, ends the window.
        let out = texts(&window(listing(20, 0, Some((19, 20))), 6));
        assert_eq!(out.last().map(String::as_str), Some("l19"));
    }
}
