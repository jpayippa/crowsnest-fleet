//! Rendering. The Roster layout: one two-line row per worker, most urgent
//! first, in one section per machine when remote second mates run on others,
//! with an inline drawer on Enter; one host box per machine, tiled so they
//! wrap onto more rows as machines are added; and a usage panel. Below 140
//! columns the host boxes (and the runner panel, which is hidden by default)
//! sit under the roster with the usage panel beside them; from 140 columns
//! they move to a right-hand column and the held captain calls get their own
//! panel. Each panel can be hidden, and the rest take its room; the options
//! menu is drawn over the middle of the screen.

mod fleet;
mod menu;
pub mod runners;
pub mod theme;

use crate::app::{
    App, Row, Stand, Trend, is_second_mate, machine_of, remote_machines, visible_rows,
};
use crate::config::Panel;
use crate::model::{
    BacklogItem, CheckState, Host, PrChecks, Snapshot, StaleKind, StepStatus, Subagent,
    SubagentState, Subagents, Thresholds, WorkerState,
};
use crate::timefmt;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Widget};
use std::collections::VecDeque;
use theme::Theme;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Width from which the wide layout is used.
pub const WIDE: u16 = 140;
const RIGHT_COL: u16 = 50;
/// The right-hand column once it holds more than one host box: two to a row,
/// each wide enough for `HOST` and a machine's name beside its age.
const RIGHT_COL_MACHINES: u16 = 58;

fn right_col(view: &View) -> u16 {
    if host_boxes(view) > 1 && view.app.settings.shown(Panel::Host) {
        RIGHT_COL_MACHINES
    } else {
        RIGHT_COL
    }
}

pub struct View<'a> {
    pub snap: &'a Snapshot,
    pub app: &'a App,
    pub theme: Theme,
}

/// A line of content, or a separator drawn across the box borders, bare or
/// with a label set into it.
#[derive(Clone)]
enum Content<'a> {
    Line(Line<'a>),
    Sep,
    Rule(Line<'a>),
}

fn span<'a>(text: impl Into<String>, style: Style) -> Span<'a> {
    Span::styled(text.into(), style)
}

fn width_of(spans: &[Span]) -> usize {
    spans.iter().map(|s| s.content.width()).sum()
}

/// Truncate `text` to `w` cells, ending in an ellipsis when cut.
pub fn trunc(text: &str, w: usize) -> String {
    if text.width() <= w {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let cw = ch.width().unwrap_or(0);
        if used + cw + 1 > w {
            break;
        }
        out.push(ch);
        used += cw;
    }
    if w > 0 {
        out.push('\u{2026}');
    }
    out
}

/// Pad or truncate to exactly `w` cells.
pub fn rpad(text: &str, w: usize) -> String {
    let t = trunc(text, w);
    let pad = w.saturating_sub(t.width());
    format!("{t}{}", " ".repeat(pad))
}

pub fn lpad(text: &str, w: usize) -> String {
    let t = trunc(text, w);
    let pad = w.saturating_sub(t.width());
    format!("{}{t}", " ".repeat(pad))
}

/// Cut a line of spans to `w` cells.
fn fit(spans: Vec<Span<'static>>, w: usize) -> Line<'static> {
    let mut out = Vec::new();
    let mut used = 0;
    for s in spans {
        let sw = s.content.width();
        if used + sw <= w {
            used += sw;
            out.push(s);
        } else {
            let room = w.saturating_sub(used);
            if room > 0 {
                out.push(Span::styled(trunc(&s.content, room), s.style));
            }
            break;
        }
    }
    Line::from(out)
}

/// Join items with two spaces, wrapping onto new lines that start with `prefix`.
fn wrap_items(
    prefix: &[Span<'static>],
    cont: &[Span<'static>],
    items: Vec<Vec<Span<'static>>>,
    w: usize,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut cur: Vec<Span<'static>> = prefix.to_vec();
    let mut base = width_of(prefix);
    let mut used = base;
    for item in items {
        let iw = width_of(&item);
        if used > base && used + 2 + iw > w {
            lines.push(Line::from(std::mem::replace(&mut cur, cont.to_vec())));
            base = width_of(cont);
            used = base;
        }
        if used > base {
            cur.push(Span::raw("  "));
            used += 2;
        }
        used += iw;
        cur.extend(item);
    }
    if used > base {
        lines.push(fit(cur, w));
    }
    lines
}

/// A gauge `n` cells wide, filled to the half cell.
fn bar(theme: &Theme, pct: f64, n: usize, style: Style) -> Vec<Span<'static>> {
    target_bar(theme, pct, n, style, None)
}

/// The cell of an `n`-cell bar that `pct` falls in: cell `i` holds
/// `i/n` up to `(i+1)/n`, and 100% is the last cell.
fn bar_cell(pct: f64, n: usize) -> usize {
    let at = (pct.clamp(0.0, 100.0) / 100.0 * n as f64).floor() as usize;
    at.min(n.saturating_sub(1))
}

/// A bar `pct` full to the half cell, with a tick in the cell where
/// `target` falls, drawn over the cell whether it is filled or not.
fn target_bar(
    theme: &Theme,
    pct: f64,
    n: usize,
    style: Style,
    target: Option<f64>,
) -> Vec<Span<'static>> {
    let halves = ((pct.clamp(0.0, 100.0) / 100.0) * n as f64 * 2.0).round() as usize;
    let (full, half) = (halves / 2, halves % 2 == 1);
    let tick = target.filter(|_| n > 0).map(|t| bar_cell(t, n));
    let mut out: Vec<Span<'static>> = Vec::new();
    for i in 0..n {
        let (glyph, st) = if Some(i) == tick {
            (theme.target_glyph(), theme.target())
        } else if i < full {
            (theme.bar_full(), style)
        } else if i == full && half {
            (theme.bar_half(), style)
        } else {
            (theme.bar_empty(), theme.dim())
        };
        // Runs of one glyph are one span.
        match out.last_mut() {
            Some(last)
                if last.style == st
                    && last.content.starts_with(glyph)
                    && glyph != theme.target_glyph() =>
            {
                last.content.to_mut().push_str(glyph);
            }
            _ => out.push(span(glyph, st)),
        }
    }
    out
}

fn gib(bytes: u64) -> String {
    format!("{:.1}G", bytes as f64 / (1u64 << 30) as f64)
}

/// Draw a box and its content; separators cross the side borders.
fn draw_box(
    buf: &mut Buffer,
    area: Rect,
    theme: &Theme,
    title: Vec<Span<'static>>,
    right: Vec<Span<'static>>,
    border: Style,
    content: Vec<Content>,
) {
    if area.width < 4 || area.height < 2 {
        return;
    }
    let mut title_spans = vec![span(" ", border)];
    title_spans.extend(title);
    title_spans.push(span(" ", border));
    let mut block = Block::new()
        .borders(Borders::ALL)
        .border_set(theme.border_set())
        .border_style(border)
        .title_top(Line::from(title_spans));
    if !right.is_empty() {
        let mut r = vec![span(" ", border)];
        r.extend(right);
        r.push(span(" ", border));
        block = block.title_top(Line::from(r).right_aligned());
    }
    let inner = block.inner(area);
    block.render(area, buf);
    let (tee_l, horiz, tee_r) = theme.sep_set();
    let x = inner.x + 1;
    let w = inner.width.saturating_sub(2) as usize;
    for (i, c) in content.into_iter().enumerate() {
        let y = inner.y + i as u16;
        if y >= inner.bottom() {
            break;
        }
        match c {
            Content::Sep => {
                buf.set_string(area.x, y, tee_l, border);
                buf.set_string(area.x + 1, y, horiz.repeat(area.width as usize - 2), border);
                buf.set_string(area.right() - 1, y, tee_r, border);
            }
            Content::Rule(label) => {
                buf.set_string(area.x, y, tee_l, border);
                buf.set_string(area.x + 1, y, horiz.repeat(area.width as usize - 2), border);
                buf.set_string(area.right() - 1, y, tee_r, border);
                let mut spans = vec![span(" ", border)];
                spans.extend(label.spans);
                spans.push(span(" ", border));
                buf.set_line(
                    area.x + 2,
                    y,
                    &Line::from(spans),
                    area.width.saturating_sub(4),
                );
            }
            Content::Line(line) => {
                buf.set_line(x, y, &line, w as u16);
            }
        }
    }
}

struct Cols {
    task: usize,
    project: Option<usize>,
    /// The pipeline strip, when a row on screen has a run.
    pipe: bool,
    /// The step beside the strip, where there is room for it.
    step: Option<usize>,
}

/// Column widths. Columns that hold a value (a duration, a PR and its checks,
/// a step with its time) are sized for the longest value they can show, so
/// they never truncate; only free text (task, project) gives way when the
/// screen is narrow, and the task takes every column left over.
const PREFIX: usize = 13;
const PIPE: usize = 9;
/// `#1234 ✓ 12/12`, then a space before AGE.
const PRCOL: usize = 14;
/// The longest age, `23h59m`.
const AGE: usize = 6;
/// The longest step with its time, `document 23h59m`; also `parked 23h59m`.
const STEP: usize = 15;
/// The most the project column takes.
const PROJECT_MAX: usize = 16;
const TASK_MIN: usize = 14;
/// The task width below which the pipeline column gives up its strip of
/// steps, then the project its column, then the pipeline its step where a
/// strip can take its place.
const TASK_WANT: usize = 28;

/// Whether a row has a no-mistakes run to show: its pipeline read here, or
/// for a remote worker, its own home's reading of its run.
fn has_run(row: &Row) -> bool {
    row.pipeline.is_some() || (row.worker.is_remote_child() && row.worker.source == "run-step")
}

impl Cols {
    /// Value columns first, then the project and the pipeline while the
    /// task keeps [`TASK_WANT`], and the task name takes what is left. The
    /// pipeline column (its strip of steps and the step it is on) is only
    /// there while a row has a run, and the project column is only as wide
    /// as the longest project.
    fn for_width(w: usize, rows: &[Row]) -> Cols {
        let runs = rows.iter().any(has_run);
        // Only a run read here has steps to draw; a remote one has its step.
        let strips = rows
            .iter()
            .any(|r| r.pipeline.is_some_and(|p| !p.steps.is_empty()));
        let project_w = rows
            .iter()
            .map(|r| r.worker.project.width())
            .max()
            .unwrap_or(0)
            .clamp("PROJECT".len(), PROJECT_MAX);
        let mut c = Cols {
            task: TASK_MIN,
            project: Some(project_w),
            pipe: strips,
            step: runs.then_some(STEP),
        };
        let used = |c: &Cols| {
            PREFIX
                + c.task
                + 1
                + c.project.map_or(0, |p| p + 1)
                + if c.pipe { PIPE + 1 } else { 0 }
                + c.step.map_or(0, |s| s + 1)
                + PRCOL
                + AGE
        };
        let short = |c: &Cols| used(&c.with_task(TASK_WANT)) > w;
        if short(&c) && c.pipe && c.step.is_some() {
            c.pipe = false;
        }
        if short(&c) {
            c.project = None;
        }
        if short(&c) && c.step.is_some() && strips {
            // The strip is narrower than the step: keep it.
            c.step = None;
            c.pipe = true;
        }
        c.task = (w + c.task).saturating_sub(used(&c)).max(10);
        c
    }

    fn with_task(&self, task: usize) -> Cols {
        Cols {
            task,
            project: self.project,
            pipe: self.pipe,
            step: self.step,
        }
    }

    fn header(&self, theme: &Theme) -> Line<'static> {
        let mut s = format!("  {}{}", rpad("STATE", 11), rpad("TASK", self.task + 1));
        if let Some(p) = self.project {
            s.push_str(&rpad("PROJECT", p + 1));
        }
        // One column: the strip of steps and the step it is on.
        let run_w = if self.pipe { PIPE + 1 } else { 0 } + self.step.map_or(0, |st| st + 1);
        if run_w > 0 {
            s.push_str(&rpad("PIPELINE", run_w));
        }
        s.push_str(&rpad("PR \u{00b7} CI", PRCOL));
        s.push_str(&lpad("AGE", AGE));
        Line::from(span(
            s,
            theme.dim().add_modifier(ratatui::style::Modifier::BOLD),
        ))
    }
}

fn pr_number(url: &str) -> Option<String> {
    crate::sources::gh::parse_pr_url(url).map(|(_, _, n)| format!("#{n}"))
}

fn pr_cell(theme: &Theme, row: &Row, w: usize) -> Vec<Span<'static>> {
    // A second mate's PR is one of its workers': they show it.
    let Some(url) = row
        .pr_url()
        .filter(|_| row.state != WorkerState::Idle && !is_second_mate(row.worker))
    else {
        return vec![span(rpad("-", w), theme.dim())];
    };
    let num = pr_number(url).unwrap_or_else(|| "PR".into());
    let Some(pr) = row.pr else {
        return vec![span(rpad(&num, w), theme.bold())];
    };
    let (glyph, style, text) = pr_summary(theme, pr);
    let tail = format!(" {glyph} {text}");
    vec![
        span(num.clone(), theme.bold()),
        span(rpad(&tail, w.saturating_sub(num.width())), style),
    ]
}

fn pr_summary(theme: &Theme, pr: &PrChecks) -> (&'static str, Style, String) {
    let total = pr.checks.len();
    let pass = pr.count(CheckState::Pass) + pr.count(CheckState::Skipped);
    let state = if pr.state == "MERGED" {
        return (
            theme.check(CheckState::Pass).0,
            theme.good(),
            "merged".into(),
        );
    } else if pr.draft {
        return ("-", theme.dim(), "draft".into());
    } else if total == 0 {
        return ("-", theme.dim(), "none".into());
    } else if pr.count(CheckState::Fail) > 0 {
        CheckState::Fail
    } else if pass == total {
        CheckState::Pass
    } else {
        CheckState::Running
    };
    let (g, s) = theme.check(state);
    (g, s, format!("{pass}/{total}"))
}

fn step_label(row: &Row, now: i64) -> String {
    if let Some(p) = row.pipeline {
        if let Some(parked) = p.parked_for(now) {
            return format!("parked {}", timefmt::dur(parked));
        }
        if p.is_parked() {
            // Older no-mistakes does not say how long: name the gate instead
            // of the raw status, which is longer than the column.
            return p
                .gate_step()
                .map_or("at a gate".into(), |g| format!("{g} gate"));
        }
        if let Some(a) = &p.active {
            return match p.active_for(now) {
                Some(s) => format!("{} {}", a.step, timefmt::dur(s)),
                None => a.step.clone(),
            };
        }
        return p.outcome.clone().unwrap_or_else(|| p.status.clone());
    }
    // A remote worker's pipeline is not read from here; its own home's
    // reading of it is the state word.
    if row.worker.is_remote_child() {
        return match (row.worker.source.as_str(), row.worker.kind.as_str()) {
            ("run-step", _) => format!("nm {}", row.worker.fm_state),
            (_, "scout") => "scout".into(),
            _ => String::new(),
        };
    }
    match row.worker.kind.as_str() {
        "scout" => "scout".into(),
        _ => String::new(),
    }
}

fn pipe_cells(theme: &Theme, row: &Row) -> Vec<Span<'static>> {
    match row.pipeline {
        Some(p) if !p.steps.is_empty() => {
            let mut v: Vec<Span> = p
                .steps
                .iter()
                .take(PIPE)
                .map(|s| {
                    let (g, st) = theme.step(s.status);
                    span(g, st)
                })
                .collect();
            if p.steps.len() < PIPE {
                v.push(span(" ".repeat(PIPE - p.steps.len()), Style::new()));
            }
            v
        }
        _ => vec![span(" ".repeat(PIPE), Style::new())],
    }
}

/// `2 decisions waiting`.
fn decisions(n: usize) -> String {
    format!("{n} decision{} waiting", if n == 1 { "" } else { "s" })
}

/// What firstmate adds to a second mate's state about its own health
/// (` - pane gone`, `, summary 8d old`), or nothing.
fn second_mate_health(detail: &str) -> &str {
    let mut rest = detail;
    if let Some(i) = rest.rfind(", summary ") {
        let age = &rest[i + ", summary ".len()..];
        if age
            .strip_suffix(" old")
            .is_some_and(|d| !d.is_empty() && !d.contains(' '))
        {
            rest = &rest[..i];
        }
    }
    if let Some(r) = rest.strip_suffix(" - pane gone") {
        rest = r;
    }
    &detail[rest.len()..]
}

/// A second mate's own line: how many workers it runs and where they
/// stand, and how many of its decisions wait for the captain. A stale,
/// blocked or failed second mate says why instead of counting.
fn second_mate_text(row: &Row, all: &[Row]) -> String {
    let health = second_mate_health(&row.worker.detail);
    let broken = match row.state {
        WorkerState::Stale => row.stale.as_ref().map(|s| format!("{}{health}", s.reason)),
        WorkerState::Blocked | WorkerState::Failed => Some(row.worker.detail.clone()),
        _ => None,
    }
    .filter(|t| !t.trim().is_empty());
    let id = row.worker.id.as_str();
    let mine: Vec<&Row> = all
        .iter()
        .filter(|r| r.worker.parent.as_deref() == Some(id))
        .collect();
    let mut parts = Vec::new();
    if let Some(why) = broken {
        parts.push(why);
    } else if mine.is_empty() {
        parts.push(format!("no workers{health}"));
    } else {
        let by: Vec<String> = [Stand::NeedsYou, Stand::Working, Stand::Waiting, Stand::Done]
            .into_iter()
            .filter_map(|st| {
                let n = mine.iter().filter(|r| Stand::of(r.state) == st).count();
                (n > 0).then(|| format!("{n} {}", st.title().to_lowercase()))
            })
            .collect();
        parts.push(format!(
            "{} worker{}: {}{health}",
            mine.len(),
            if mine.len() == 1 { "" } else { "s" },
            by.join(", ")
        ));
    }
    if !row.worker.open_decisions.is_empty() {
        parts.push(decisions(row.worker.open_decisions.len()));
    }
    parts.join(" \u{00b7} ")
}

/// The first line of a note, without the `key=value` fields a status line
/// may end with (`pr=... mode=no-mistakes`), which the columns already show.
fn plain_note(note: &str) -> String {
    let line = note.lines().next().unwrap_or_default().trim();
    let mut words: Vec<&str> = line.split(' ').collect();
    while words.last().is_some_and(|w| {
        w.split_once('=').is_some_and(|(k, _)| {
            !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
    }) {
        words.pop();
    }
    words
        .join(" ")
        .trim_end_matches([',', ';', ' '])
        .to_string()
}

/// A row's second line: a short plain summary of what it is doing, or why
/// it is where it is. `None` when the first line already says it all.
fn now_text(row: &Row, all: &[Row], now: i64) -> Option<String> {
    let w = row.worker;
    if is_second_mate(w) {
        return Some(second_mate_text(row, all));
    }
    let note = w
        .last_event
        .as_ref()
        .map(|e| plain_note(&e.note))
        .filter(|n| !n.is_empty());
    let text = match row.state {
        WorkerState::Done => return None,
        WorkerState::Captain => match note {
            Some(n) => format!("needs you: {n}"),
            None => format!("needs you: {}", decisions(w.open_decisions.len())),
        },
        WorkerState::Stale => {
            let reason = row
                .stale
                .as_ref()
                .map(|s| s.reason.clone())
                .unwrap_or_default();
            match note {
                Some(n) => format!("{reason}; last: {n}"),
                None => reason,
            }
        }
        _ => {
            if let Some(p) = row.pipeline {
                if let Some(a) = &p.active {
                    let ago = p
                        .quiet_for(now)
                        .map(|s| format!(" ({} ago)", timefmt::dur(s)))
                        .unwrap_or_default();
                    return Some(
                        format!("nm {} {}: {}{ago}", a.step, a.round, a.last_activity)
                            .replace("  ", " "),
                    );
                }
                if p.is_parked() {
                    let gate = p.gate_step().map(|g| format!("{g} ")).unwrap_or_default();
                    let parked = p
                        .parked_for(now)
                        .map(|s| format!(", parked {}", timefmt::dur(s)))
                        .unwrap_or_default();
                    return Some(format!("nm {gate}gate: findings {}{parked}", p.findings));
                }
                if let Some(err) = &p.error {
                    return Some(format!("nm {}: {err}", p.status));
                }
            }
            if let Some(until) = w.wait_until.filter(|u| *u > now) {
                let when = timefmt::short_when(until, now);
                return Some(match note.as_deref().and_then(timefmt::until_iso) {
                    // The note already says when; show that time locally.
                    Some(iso) => note.as_deref().unwrap_or_default().replace(iso, &when),
                    None => format!("waiting until {when}: {}", note.unwrap_or_default()),
                });
            }
            match note {
                Some(n) if !matches!(row.state, WorkerState::Idle | WorkerState::Unknown) => n,
                // A second mate's child has no notes; its detail is what it is doing.
                _ if w.parent.is_some() => w.detail.clone(),
                // Working with nothing said: the state word says it.
                _ if row.state == WorkerState::Working => return None,
                _ => w.detail.clone(),
            }
        }
    };
    Some(text).filter(|t| !t.trim().is_empty())
}

/// Rows that changed this recently are drawn as a block of reverse video.
pub const FRESH_SECS: i64 = 10;

/// `changed 3m ago`, highlighted while the change is fresh.
fn changed_tag(t: &Theme, ago: i64) -> (String, Style) {
    let text = format!("changed {} ago", timefmt::dur(ago));
    let style = if ago < FRESH_SECS { t.fresh() } else { t.dim() };
    (text, style)
}

/// The name a row goes by: the task's title where firstmate has one, else
/// its id. A worker of a second mate on this machine carries the second
/// mate's id, since its section does not say whose it is.
fn row_name(row: &Row) -> String {
    let w = row.worker;
    let name = w
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or(&w.id);
    match &w.parent {
        Some(p) if w.host.is_none() => format!("{p}/{name}"),
        _ => name.to_string(),
    }
}

fn roster_row(
    view: &View,
    row: &Row,
    all: &[Row],
    cols: &Cols,
    selected: bool,
    w: usize,
) -> Vec<Line<'static>> {
    let t = &view.theme;
    let wk = row.worker;
    // A done row is one dim line: it is there to be looked up, not watched.
    let done = row.state == WorkerState::Done;
    let quiet = |st: Style| if done { t.dim() } else { st };
    let mut l1: Vec<Span<'static>> = Vec::new();
    l1.push(span(
        if selected {
            format!("{} ", t.cursor())
        } else {
            "  ".into()
        },
        t.bold(),
    ));
    let badge = format!("{} {}", t.state_glyph(row.state), row.state.word());
    l1.push(span(rpad(&badge, 10), t.state(row.state)));
    l1.push(span(" ", Style::new()));
    let name_style = if selected || row.state == WorkerState::Captain {
        t.bold()
    } else {
        quiet(t.plain())
    };
    l1.push(span(rpad(&row_name(row), cols.task), name_style));
    l1.push(span(" ", Style::new()));
    if let Some(p) = cols.project {
        let st = if matches!(row.state, WorkerState::Idle | WorkerState::Unknown) {
            t.dim()
        } else {
            quiet(t.plain())
        };
        l1.push(span(rpad(&wk.project, p), st));
        l1.push(span(" ", Style::new()));
    }
    if cols.pipe {
        l1.extend(pipe_cells(t, row));
        l1.push(span(" ", Style::new()));
    }
    if let Some(s) = cols.step {
        let parked_late = row
            .stale
            .as_ref()
            .is_some_and(|s| s.kind == StaleKind::Parked);
        l1.push(span(
            rpad(&step_label(row, view.snap.now), s),
            if parked_late { t.warn() } else { t.dim() },
        ));
        l1.push(span(" ", Style::new()));
    }
    if done {
        l1.extend(pr_cell(t, row, PRCOL).into_iter().map(|s| {
            let st = s.style;
            s.style(st.patch(t.dim()))
        }));
    } else {
        l1.extend(pr_cell(t, row, PRCOL));
    }
    let age = wk
        .last_event
        .as_ref()
        .and_then(|e| e.age(view.snap.now))
        .map(timefmt::dur)
        .unwrap_or_else(|| "-".into());
    l1.push(span(lpad(&age, AGE), t.dim()));
    let style = match row.state {
        WorkerState::Captain => t.captain(),
        WorkerState::Stale => t.fg(ratatui::style::Color::Yellow),
        WorkerState::Blocked | WorkerState::Failed => t.fg(ratatui::style::Color::Red),
        _ => t.dim(),
    };
    // A row that has just changed says so at the right edge while the
    // change is fresh; the AGE column says how long ago it last did
    // anything after that.
    let key = wk.key();
    let tag = view
        .app
        .changed_ago(&key, view.snap.now)
        .filter(|a| *a < FRESH_SECS)
        .map(|a| changed_tag(t, a));
    let tag_w = tag.as_ref().map_or(0, |(text, _)| text.width() + 1);
    let mut l2 = vec![span(" ".repeat(PREFIX), Style::new())];
    // `↳1/3 `: how many of its subagents, at every depth, are running. It
    // leads the second line, so the name keeps its room and the count sits
    // over the rows of the running ones.
    let subs = match row.subagents {
        Some(Subagents::Read(v)) => v.as_slice(),
        _ => &[],
    };
    let th = view.app.thresholds.subagent_running_secs;
    let running: Vec<&Subagent> = subs
        .iter()
        .filter(|a| a.state(view.snap.now, th) == SubagentState::Running)
        .collect();
    if !subs.is_empty() && !done {
        let count = format!("{}{}/{} ", t.g("\u{21b3}", "+"), running.len(), subs.len());
        let style = if running.is_empty() {
            t.dim()
        } else {
            t.state(WorkerState::Working)
        };
        l2.push(span(count, style));
    }
    let text = now_text(row, all, view.snap.now);
    let with_l2 = text.is_some() || l2.len() > 1 || tag.is_some();
    let note_w = w.saturating_sub(width_of(&l2) + tag_w);
    l2.push(span(rpad(&text.unwrap_or_default(), note_w), style));
    if let Some((text, style)) = tag {
        l2.push(span(" ", Style::new()));
        l2.push(span(text, style));
    }
    let mut out = vec![fit(l1, w)];
    if with_l2 {
        out.push(fit(l2, w));
    }
    // The open detail lists every subagent, so the running ones are not
    // repeated above it.
    if view.app.expanded.contains(&key) {
        out.extend(drawer(view, row, w));
    } else if !done {
        let indent = [span(" ".repeat(PREFIX), Style::new())];
        for a in running {
            out.push(subagent_line(view, &indent, a, true, w));
        }
    }
    out
}

/// `237k`: a token count in a few cells.
fn tokens(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..1_000_000 => format!("{}k", n / 1000),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

/// One subagent under its worker, indented by depth: its state, what it
/// does, its type and model, how long ago it started, and its tokens.
fn subagent_line(
    view: &View,
    prefix: &[Span<'static>],
    a: &Subagent,
    running: bool,
    w: usize,
) -> Line<'static> {
    let t = &view.theme;
    let now = view.snap.now;
    let (glyph, style) = if running {
        (
            t.state_glyph(WorkerState::Working),
            t.state(WorkerState::Working),
        )
    } else {
        (t.state_glyph(WorkerState::Done), t.dim())
    };
    let mut l = prefix.to_vec();
    l.push(span(" ".repeat(2 * (a.depth as usize - 1)), Style::new()));
    l.push(span(format!("{glyph} "), style));
    let facts = [
        a.agent_type.clone(),
        a.model.clone().unwrap_or_default(),
        a.started_at
            .map(|s| timefmt::dur((now - s).max(0)))
            .unwrap_or_default(),
        a.tokens.map(tokens).unwrap_or_default(),
    ]
    .into_iter()
    .filter(|f| !f.is_empty())
    .map(|f| format!("  {f}"))
    .collect::<String>();
    let room = w.saturating_sub(width_of(&l) + facts.width()).max(12);
    let text = if running { t.plain() } else { t.dim() };
    l.push(span(rpad(&a.description, room), text));
    l.push(span(facts, t.dim()));
    fit(l, w)
}

/// Every subagent of a worker for its detail, finished ones dimmed.
fn subagent_lines(
    view: &View,
    row: &Row,
    prefix: &[Span<'static>],
    w: usize,
) -> Vec<Line<'static>> {
    let t = &view.theme;
    let mut head = prefix.to_vec();
    match row.subagents {
        Some(Subagents::Unavailable) => {
            head.push(span(
                format!(
                    "subagent details are not available for {} workers yet",
                    row.worker.harness
                ),
                t.dim(),
            ));
            vec![fit(head, w)]
        }
        Some(Subagents::Read(v)) if !v.is_empty() => {
            head.push(span("subagents", t.dim()));
            let mut out = vec![fit(head, w)];
            let th = view.app.thresholds.subagent_running_secs;
            for a in v {
                let running = a.state(view.snap.now, th) == SubagentState::Running;
                out.push(subagent_line(view, prefix, a, running, w));
            }
            out
        }
        _ => Vec::new(),
    }
}

fn drawer(view: &View, row: &Row, w: usize) -> Vec<Line<'static>> {
    let t = &view.theme;
    let now = view.snap.now;
    let prefix = vec![
        span(" ".repeat(PREFIX), Style::new()),
        span(format!("{} ", t.rail()), t.dim()),
    ];
    let lab = |s: &str| span(format!("{s} "), t.dim());
    let mut out = Vec::new();
    let wk = row.worker;
    let mut head = prefix.clone();
    if let Some(b) = &wk.branch {
        head.extend([
            lab("branch"),
            span(b.clone(), t.plain()),
            span("  ", Style::new()),
        ]);
    }
    if let Some(p) = row.pipeline {
        head.extend([
            lab("run"),
            span(p.run_id.chars().take(8).collect::<String>(), t.plain()),
            span("  ", Style::new()),
            lab("head"),
            span(p.head.clone(), t.plain()),
            span("  ", Style::new()),
            lab("run status"),
            span(p.status.clone(), t.plain()),
        ]);
        if let Some(a) = p.active.as_ref().filter(|a| !a.round.is_empty()) {
            // no-mistakes already words it as `round 2`.
            head.extend([span("  ", Style::new()), span(a.round.clone(), t.plain())]);
        }
    } else {
        head.extend([
            lab(&wk.kind),
            lab(&wk.harness),
            span(wk.detail.clone(), t.dim()),
        ]);
    }
    out.push(fit(head, w));
    if let Some(p) = row.pipeline {
        let items = p
            .steps
            .iter()
            .map(|s| {
                let (g, st) = t.step(s.status);
                let d = if s.status == StepStatus::Running || s.status == StepStatus::Fixing {
                    p.active
                        .as_ref()
                        .filter(|a| a.step == s.name)
                        .and_then(|_| p.active_for(now))
                        .map(timefmt::dur)
                        .unwrap_or_default()
                } else if s.duration_ms > 0 {
                    timefmt::dur_ms(s.duration_ms)
                } else {
                    String::new()
                };
                let mut v = vec![span(format!("{} ", s.name), t.plain()), span(g, st)];
                if s.findings > 0 {
                    v.push(span(format!(" {}f", s.findings), t.warn()));
                }
                if !d.is_empty() {
                    v.push(span(format!(" {d}"), t.dim()));
                }
                v
            })
            .collect();
        out.extend(wrap_items(&prefix, &prefix, items, w));
        let mut f = prefix.clone();
        f.push(lab("findings"));
        let fs = if p.findings == "none" {
            t.good()
        } else {
            t.warn()
        };
        f.push(span(p.findings.clone(), fs));
        if let Some(parked) = p.parked_for(now) {
            let late = parked >= view.app.thresholds.parked_secs;
            f.extend([
                span("  ", Style::new()),
                lab("parked"),
                span(
                    format!(
                        "{}{}",
                        p.gate_step()
                            .map(|g| format!("at {g} "))
                            .unwrap_or_default(),
                        timefmt::dur(parked)
                    ),
                    if late { t.warn() } else { t.plain() },
                ),
            ]);
        }
        if let Some(e) = &p.error {
            f.extend([
                span("  ", Style::new()),
                lab("error"),
                span(e.clone(), t.bad()),
            ]);
        }
        out.push(fit(f, w));
    }
    if let Some(pr) = row.pr {
        let mut pfx = prefix.clone();
        pfx.push(lab(&format!("PR #{} checks", pr.number)));
        let items = pr
            .checks
            .iter()
            .map(|c| {
                let (g, st) = t.check(c.state);
                let mut text = format!("{g} {}", c.name);
                if c.state == CheckState::Running
                    && let Some(s) = c.started_at
                {
                    text.push_str(&format!(" {}", timefmt::dur(now - s)));
                }
                vec![span(text, st)]
            })
            .collect::<Vec<_>>();
        if items.is_empty() {
            let mut l = pfx;
            l.push(span("none reported", t.dim()));
            out.push(fit(l, w));
        } else {
            let mut cont = prefix.clone();
            cont.push(span(
                " ".repeat(width_of(&pfx) - width_of(&prefix)),
                Style::new(),
            ));
            out.extend(wrap_items(&pfx, &cont, items, w));
        }
    }
    if let Some(e) = &wk.last_event {
        let mut l = prefix.clone();
        let ago = e
            .age(now)
            .map(|a| format!("{} ago", timefmt::dur(a)))
            .unwrap_or_default();
        l.push(lab(&format!("last status {ago}")));
        l.push(span(format!("{}: {}", e.state, e.note.trim()), t.plain()));
        out.push(fit(l, w));
    }
    if let Some(u) = wk.wait_until {
        let mut l = prefix.clone();
        l.push(lab("declared wait until"));
        l.push(span(
            timefmt::short_when(u, now),
            if u < now { t.warn() } else { t.plain() },
        ));
        out.push(fit(l, w));
    }
    if let Some(dir) = &wk.worktree {
        let mut l = prefix.clone();
        l.push(lab("worktree"));
        l.push(span(dir.display().to_string(), t.dim()));
        out.push(fit(l, w));
    }
    out.extend(subagent_lines(view, row, &prefix, w));
    out
}

/// The header's counts. `level` 0 is the full form; 1 drops the age of the
/// oldest held call; 2 drops the breakdown of what is stale; 3 also drops an
/// empty `done` count and tightens the gaps. [`summary`] picks the fullest
/// level that fits.
fn summary_at(view: &View, rows: &[Row], level: u8) -> Vec<Span<'static>> {
    let t = &view.theme;
    let count = |s: &[WorkerState]| rows.iter().filter(|r| s.contains(&r.state)).count();
    let mut v: Vec<Span<'static>> = Vec::new();
    let add = |v: &mut Vec<Span<'static>>, text: String, style: Style| {
        if !v.is_empty() {
            v.push(span(if level >= 3 { "  " } else { "   " }, Style::new()));
        }
        v.push(span(text, style));
    };
    let asking = count(&[WorkerState::Captain]);
    if asking > 0 {
        add(
            &mut v,
            format!(" ? {asking} asking you "),
            t.state(WorkerState::Captain),
        );
    }
    let blocked = count(&[WorkerState::Blocked, WorkerState::Failed]);
    if blocked > 0 {
        add(
            &mut v,
            format!("{} {blocked} blocked", t.state_glyph(WorkerState::Blocked)),
            t.bad(),
        );
    }
    let stale = count(&[WorkerState::Stale]);
    if stale > 0 {
        let of = |k: StaleKind| {
            rows.iter()
                .filter(|r| r.stale.as_ref().is_some_and(|s| s.kind == k))
                .count()
        };
        let mut text = format!("! {stale} stale");
        let parts: Vec<String> = [
            (of(StaleKind::Parked), "parked"),
            (of(StaleKind::WaitPassed), "wait over"),
            (of(StaleKind::Quiet), "quiet"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("{n} {what}"))
        .collect();
        if level < 2 && !parts.is_empty() {
            text.push_str(&format!(" ({})", parts.join(", ")));
        }
        add(&mut v, text, t.warn());
    }
    let gate = count(&[WorkerState::Gate]);
    if gate > 0 {
        add(
            &mut v,
            format!("{} {gate} at gate", t.state_glyph(WorkerState::Gate)),
            t.state(WorkerState::Gate),
        );
    }
    add(
        &mut v,
        format!(
            "{} {} working",
            t.state_glyph(WorkerState::Working),
            count(&[WorkerState::Working, WorkerState::Paused])
        ),
        t.state(WorkerState::Working),
    );
    if level < 3 || count(&[WorkerState::Done]) > 0 {
        add(
            &mut v,
            format!(
                "{} {} done",
                t.state_glyph(WorkerState::Done),
                count(&[WorkerState::Done])
            ),
            t.good(),
        );
    }
    add(
        &mut v,
        format!(
            "{} {} idle",
            t.state_glyph(WorkerState::Idle),
            count(&[WorkerState::Idle, WorkerState::Unknown])
        ),
        t.dim(),
    );
    if let Some(f) = &view.snap.fleet
        && f.held().next().is_some()
    {
        let oldest = f.held().filter_map(|h| h.hold_age_days).max();
        let mut text = format!("{} {} held calls", t.flag(), f.held().count());
        if let (Some(d), true) = (oldest, level < 1) {
            text.push_str(&format!(" (oldest {d}d)"));
        }
        add(&mut v, text, t.captain());
    }
    if let Some(h) = &view.snap.host {
        let swap = h.swap_used_pct();
        let mem = h.mem_used_pct();
        if mem >= 85.0 {
            add(
                &mut v,
                format!("{} mem {:.0}%", t.warn_glyph(), mem),
                t.warn(),
            );
        } else if swap >= 50.0 {
            add(
                &mut v,
                format!("{} swap {:.0}%", t.warn_glyph(), swap),
                t.warn(),
            );
        }
    }
    v
}

fn summary(view: &View, rows: &[Row], w: usize) -> Vec<Span<'static>> {
    let mut v = summary_at(view, rows, 0);
    for level in 1..=3 {
        if width_of(&v) <= w {
            break;
        }
        v = summary_at(view, rows, level);
    }
    v
}

/// The footer's gh marker when the rate-limit budget is the news: reads
/// paused until GitHub's reset (`gh limit → 14:48`), or under a tenth of
/// the REST budget left (`gh 7% left`), when reads slow down by themselves.
/// The second says nothing of how old the data is, so the footer keeps the
/// age beside it (`gh 7% left 4m`): the `bool` is whether it does.
fn gh_budget_chip(view: &View) -> Option<(String, bool)> {
    let t = &view.theme;
    let (b, now) = (&view.snap.gh_budget, view.snap.now);
    let paused = [b.core.paused(now), b.graphql.paused(now)]
        .into_iter()
        .flatten()
        .max();
    if let Some(until) = paused {
        return Some((
            format!(
                "gh limit {} {} ",
                t.g("\u{2192}", "->"),
                timefmt::short_when(until, now)
            ),
            false,
        ));
    }
    let c = &b.core;
    (c.limit > 0 && c.reset_at > now && c.remaining * 10 < c.limit)
        .then(|| (format!("gh {}% left ", c.remaining * 100 / c.limit), true))
}

fn age_of(snap: &Snapshot, tier: &str) -> Option<i64> {
    snap.fresh
        .get(tier)
        .and_then(|f| f.ok_at)
        .map(|t| snap.now - t)
}

/// When the fleet was last read and when something last changed in it, so a
/// quiet fleet reads as up to date rather than frozen:
/// `↻ read 4s ago · changed 41m ago`.
fn freshness_cue(view: &View, short: bool) -> (String, Style) {
    let t = &view.theme;
    let now = view.snap.now;
    // The fleet snapshot is what the rows are made of; the footer has the
    // other tiers. A fleet read that is stuck must not hide behind them.
    let Some(read) = age_of(view.snap, "fleet") else {
        return (String::new(), t.dim());
    };
    let changed = view.app.last_change_ago(now).map(timefmt::dur);
    let overdue = read > view.app.read_overdue_secs && !view.app.paused;
    let mark = if overdue {
        format!("{} ", t.warn_glyph())
    } else {
        String::new()
    };
    let text = match (short, changed) {
        (false, Some(c)) => format!(
            " {mark}{} read {} ago \u{b7} changed {c} ago",
            t.refresh(),
            timefmt::dur(read)
        ),
        (false, None) => format!(" {mark}{} read {} ago", t.refresh(), timefmt::dur(read)),
        (true, Some(c)) => format!(
            " {mark}{} {} \u{b7} {}{c}",
            t.refresh(),
            timefmt::dur(read),
            t.g("\u{394}", "chg ")
        ),
        (true, None) => format!(" {mark}{} {}", t.refresh(), timefmt::dur(read)),
    };
    (text, if overdue { t.warn() } else { t.dim() })
}

/// A piece of the roster that scrolls whole: a worker's row (with its
/// drawer), a machine's section rule, or a section's empty state.
struct RosterBlock {
    /// The index of the worker's row in the visible rows.
    row: Option<usize>,
    lines: Vec<Content<'static>>,
}

/// The roster's rows, in one section per machine when remote second mates
/// run on others: this machine first, then each remote machine, each under
/// a rule with its name. A section with nothing to show says so in a line.
fn roster_blocks(
    view: &View,
    rows: &[Row],
    all: &[Row],
    cols: &Cols,
    sel: Option<usize>,
    w: usize,
    host: &str,
) -> Vec<RosterBlock> {
    let t = &view.theme;
    let row_block = |i: usize| RosterBlock {
        row: Some(i),
        lines: roster_row(view, &rows[i], all, cols, Some(i) == sel, w)
            .into_iter()
            .map(Content::Line)
            .collect(),
    };
    let note = |msg: &str| RosterBlock {
        row: None,
        lines: vec![Content::Line(Line::from(span(msg.to_string(), t.dim())))],
    };
    let filtered = |what: &str, place: &str| match view.app.filter {
        crate::app::Filter::All => format!("  no {what}{place}"),
        crate::app::Filter::Active => {
            format!("  nothing active{place} (press f to change the filter)")
        }
        crate::app::Filter::NeedsYou => {
            format!("  nothing needs you{place} (press f to change the filter)")
        }
    };
    // Rows `idx` under a heading for each stand they are in: `NEEDS YOU 2`.
    // A remote machine's second mates lead its section, above the headings.
    let grouped = |idx: Vec<usize>, out: &mut Vec<RosterBlock>| {
        let mut last = None;
        for i in idx.iter().copied() {
            let r = &rows[i];
            if machine_of(view.snap, r.worker).is_some() && is_second_mate(r.worker) {
                out.push(row_block(i));
                continue;
            }
            let st = Stand::of(r.state);
            if last != Some(st) {
                last = Some(st);
                let n = idx
                    .iter()
                    .filter(|j| {
                        let o = &rows[**j];
                        Stand::of(o.state) == st
                            && !(machine_of(view.snap, o.worker).is_some()
                                && is_second_mate(o.worker))
                    })
                    .count();
                let style = match st {
                    Stand::NeedsYou => t.captain(),
                    Stand::Working => t.state(WorkerState::Working),
                    _ => t.dim(),
                }
                .add_modifier(ratatui::style::Modifier::BOLD);
                // The heading scrolls with the group's first row.
                let mut b = row_block(i);
                b.lines.insert(
                    0,
                    Content::Line(Line::from(span(format!("  {} {n}", st.title()), style))),
                );
                out.push(b);
                continue;
            }
            out.push(row_block(i));
        }
    };
    let machines = remote_machines(view.snap);
    if machines.is_empty() {
        if rows.is_empty() {
            return vec![note(&filtered("workers in flight", ""))];
        }
        let mut out = Vec::new();
        grouped((0..rows.len()).collect(), &mut out);
        return out;
    }
    let mut out = Vec::new();
    for m in std::iter::once(None).chain(machines.into_iter().map(Some)) {
        let on = |r: &Row| machine_of(view.snap, r.worker) == m;
        let total = all.iter().filter(|r| on(r)).count();
        out.push(RosterBlock {
            row: None,
            lines: vec![Content::Rule(section_rule(view, m.as_deref(), total, host))],
        });
        let mine: Vec<usize> = (0..rows.len()).filter(|i| on(&rows[*i])).collect();
        if mine.is_empty() {
            out.push(note(&filtered("workers", " on this machine")));
        }
        grouped(mine, &mut out);
    }
    out
}

/// The label set into a machine's section rule: `▣ fm-office · 2 workers`,
/// and a warning when the last read of a remote machine failed.
fn section_rule(view: &View, machine: Option<&str>, total: usize, host: &str) -> Line<'static> {
    let t = &view.theme;
    let name = match machine {
        Some(m) => m.to_string(),
        None => view
            .snap
            .host
            .as_ref()
            .map(|h| h.name.as_str())
            .filter(|n| !n.is_empty())
            .or(Some(host).filter(|h| !h.is_empty()))
            .unwrap_or("this machine")
            .to_string(),
    };
    let mut v = vec![
        span(format!("{} ", t.machine()), t.title()),
        span(name, t.bold()),
    ];
    if machine.is_none() {
        v.push(span(" (this machine)", t.dim()));
    }
    v.push(span(
        format!(
            " {} {total} worker{}",
            t.dot(),
            if total == 1 { "" } else { "s" }
        ),
        t.dim(),
    ));
    if let Some(m) = machine {
        let failed = view
            .snap
            .remotes
            .iter()
            .filter(|r| r.host == m)
            .map(|r| &r.read)
            .chain(
                view.snap
                    .remote_hosts
                    .iter()
                    .filter(|h| h.alias == m)
                    .map(|h| &h.read),
            )
            .any(|r| r.error.is_some());
        if failed {
            v.push(span(
                format!(" {} {} last read failed", t.dot(), t.warn_glyph()),
                t.warn(),
            ));
        }
    }
    Line::from(v)
}

fn roster(view: &View, buf: &mut Buffer, area: Rect, host: &str) {
    let t = &view.theme;
    let w = area.width.saturating_sub(4) as usize;
    let inner_h = area.height.saturating_sub(2) as usize;
    let rows = visible_rows(view.snap, view.app);
    let all = crate::app::all_rows(view.snap, &view.app.thresholds);
    let mut top: Vec<Content> = vec![Content::Line(fit(summary(view, &all, w), w))];
    if let Some(err) = view.snap.fresh.get("fleet").and_then(|f| f.error.clone()) {
        let shown = if view.snap.fleet.is_some() {
            format!("! fleet: {err} (showing the last good snapshot)")
        } else {
            format!("! fleet: {err}")
        };
        top.push(Content::Line(fit(vec![span(shown, t.warn())], w)));
    }
    top.push(Content::Sep);
    let cols = Cols::for_width(w, &rows);
    top.push(Content::Line(cols.header(t)));

    let mut bottom: Vec<Content> = Vec::new();
    if let Some(next) = view.snap.fleet.as_ref().and_then(|f| f.next()) {
        bottom.push(Content::Sep);
        bottom.push(Content::Line(fit(
            vec![
                span("next ", t.dim()),
                span(next.id.clone(), t.bold()),
                span(format!(" - {}", next.title), t.dim()),
            ],
            w,
        )));
    }

    let avail = inner_h.saturating_sub(top.len() + bottom.len());
    let sel = view.app.selected_index(&rows);
    let mut body: Vec<Content> = Vec::new();
    if view.snap.fleet.is_none() {
        body.push(Content::Line(Line::from(span(
            "  reading the fleet (fm-fleet-snapshot.sh --json)...",
            t.dim(),
        ))));
    } else {
        let blocks = roster_blocks(view, &rows, &all, &cols, sel, w, host);
        // Scroll so the selected row, with its drawer, is visible.
        let sel_block = sel.and_then(|s| blocks.iter().position(|b| b.row == Some(s)));
        let mut start = 0;
        if let Some(s) = sel_block {
            let upto: usize = blocks[..=s].iter().map(|b| b.lines.len()).sum();
            if upto > avail {
                let mut acc = upto;
                while start < s && acc > avail {
                    acc -= blocks[start].lines.len();
                    start += 1;
                }
            }
        }
        let rows_in = |bs: &[RosterBlock]| bs.iter().filter(|b| b.row.is_some()).count();
        let above = rows_in(&blocks[..start]);
        let mut below = 0;
        for (i, b) in blocks.iter().enumerate().skip(start) {
            if body.len() + b.lines.len() <= avail {
                body.extend(b.lines.iter().cloned());
            } else if body.is_empty() {
                body.extend(b.lines.iter().take(avail).cloned());
                below = rows_in(&blocks[i + 1..]);
                break;
            } else {
                below = rows_in(&blocks[i..]);
                break;
            }
        }
        if below > 0 || above > 0 {
            let note = match (above, below) {
                (0, n) => format!("  {n} more below"),
                (s, 0) => format!("  {s} more above"),
                (s, n) => format!("  {s} more above, {n} below"),
            };
            if body.len() >= avail && !body.is_empty() {
                body.pop();
            }
            body.push(Content::Line(Line::from(span(note, t.dim()))));
        }
    }
    let pad = avail.saturating_sub(body.len());
    let mut content = top;
    content.extend(body);
    content.extend((0..pad).map(|_| Content::Line(Line::default())));
    content.extend(bottom);

    draw_main(view, buf, area, host, content);
}

/// The main box, which holds the Workers or the Fleet screen: titled with
/// the screen's name, the host, the clock and how fresh the fleet is.
fn draw_main(view: &View, buf: &mut Buffer, area: Rect, host: &str, content: Vec<Content>) {
    let t = &view.theme;
    let mut title = vec![
        span(panel_mark(t, Panel::Roster), t.title()),
        span("crowsnest", t.title()),
        span(format!(" \u{b7} {}", view.app.screen.title()), t.bold()),
    ];
    if !host.is_empty() {
        title.push(span(format!(" firstmate @ {host}"), t.dim()));
    }
    // The long cue when it fits beside the title with room to spare.
    let room =
        (area.width as usize).saturating_sub(width_of(&title) + timefmt::clock(0).width() + 12);
    let (mut cue, mut cue_style) = freshness_cue(view, false);
    if cue.width() > room {
        (cue, cue_style) = freshness_cue(view, true);
    }
    draw_box(
        buf,
        area,
        t,
        title,
        vec![
            span(timefmt::clock(view.snap.now), t.bold()),
            span(cue, cue_style),
        ],
        t.border(),
        content,
    );
}

/// The error of a tier's last read, if it failed.
fn tier_error<'a>(view: &View<'a>, tier: &str) -> Option<&'a str> {
    view.snap.fresh.get(tier)?.error.as_deref()
}

/// The fewest rows a panel gives a failed read's error, even when its
/// readings fill it.
const ERROR_ROWS: usize = 2;

/// A panel's warning for its tier's failed read, wrapped to `w` cells over
/// the panel's `free` rows but no fewer than [`ERROR_ROWS`]:
/// `! runners: Permission denied: …/runners-locked`. Errors lead with their
/// reason, and a word too wide for a row (a long path) keeps its end.
pub(crate) fn tier_error_lines(
    view: &View,
    tier: &str,
    w: usize,
    free: usize,
) -> Vec<Line<'static>> {
    let Some(err) = tier_error(view, tier) else {
        return Vec::new();
    };
    error_lines(view, tier, err, w, free)
}

/// `! <what>: <err>` wrapped as [`tier_error_lines`] wraps a tier's error.
fn error_lines(view: &View, what: &str, err: &str, w: usize, free: usize) -> Vec<Line<'static>> {
    let text = format!("! {what}: {err}");
    let mut rows: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let word = keep_end(word, w);
        match rows.last_mut() {
            Some(row) if row.chars().count() + 1 + word.chars().count() <= w => {
                row.push(' ');
                row.push_str(&word);
            }
            _ => rows.push(word),
        }
    }
    // A message that runs on past the last row is cut there, not dropped.
    let max = free.max(ERROR_ROWS);
    if rows.len() > max {
        let tail = rows.split_off(max - 1).join(" ");
        rows.push(tail);
    }
    rows.into_iter()
        .map(|row| fit(vec![span(row, view.theme.warn())], w))
        .collect()
}

/// `word` cut from the left to `w` chars, from a `/` where one fits:
/// `/tmp/cn-e2e/runners-locked` at 18 is `…/runners-locked`.
fn keep_end(word: &str, w: usize) -> String {
    let n = word.chars().count();
    if n <= w || w < 2 {
        return word.to_string();
    }
    let tail: String = word.chars().skip(n - (w - 1)).collect();
    let tail = match tail.find('/') {
        Some(i) if i > 0 && i + 1 < tail.len() => tail[i..].to_string(),
        _ => tail,
    };
    format!("\u{2026}{tail}")
}

/// The rows one host box takes at most: a border, then load, memory, swap,
/// disks and pressure.
pub(crate) const HOST_BOX_H: u16 = 7;

/// The narrowest a host box gets before the boxes wrap onto another row.
const HOST_MIN_W: u16 = 25;

/// How many host boxes the host panel holds: this machine's, and one per
/// machine a remote second mate runs on.
pub(crate) fn host_boxes(view: &View) -> usize {
    1 + view.snap.remote_hosts.len()
}

/// The host boxes on each row of a panel `w` columns wide: as many side by
/// side as fit at [`HOST_MIN_W`], over as few rows as that allows, and the
/// rows as even as they can be, so a fourth machine makes two rows of two
/// rather than three and one.
fn host_grid(n: usize, w: u16) -> Vec<usize> {
    let n = n.max(1);
    let fit = ((w / HOST_MIN_W) as usize).clamp(1, n);
    let rows = n.div_ceil(fit);
    let per = n.div_ceil(rows);
    (0..rows).map(|r| per.min(n - r * per)).collect()
}

/// A host box's title, readings and right-hand title.
struct HostBox {
    title: Vec<Span<'static>>,
    right: Vec<Span<'static>>,
    lines: Vec<Content<'static>>,
}

/// Box `i` of the host panel, `w` columns wide inside its border with
/// `free` rows for a failed read's error: this machine's at 0, then each
/// remote machine's.
fn host_box(view: &View, i: usize, box_w: u16, free: usize) -> HostBox {
    let t = &view.theme;
    let w = box_w.saturating_sub(4) as usize;
    let trend = |name: &str| view.app.trends.get(name);
    let (name, mark, mut lines, errors, right) = if i == 0 {
        let lines = match &view.snap.host {
            Some(h) => host_lines(view, h, trend(""), w),
            None => Vec::new(),
        };
        let name = view
            .snap
            .host
            .as_ref()
            .map(|h| h.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "here".into());
        let errors: Vec<(String, String)> = tier_error(view, "host")
            .map(|e| ("host".to_string(), e.to_string()))
            .into_iter()
            .collect();
        (name, panel_mark(t, Panel::Host), lines, errors, Vec::new())
    } else {
        let r = &view.snap.remote_hosts[i - 1];
        let lines = match &r.host {
            Some(h) => host_lines(view, h, trend(&r.alias), w),
            None if r.read.error.is_none() => {
                vec![Content::Line(fit(vec![span("not read yet", t.dim())], w))]
            }
            None => Vec::new(),
        };
        let mut errors: Vec<(String, String)> = Vec::new();
        if let Some(e) = &r.read.error {
            errors.push(("host".into(), e.strip_prefix("host: ").unwrap_or(e).into()));
        }
        for f in view.snap.remotes.iter().filter(|f| f.host == r.alias) {
            if let Some(e) = &f.read.error {
                errors.push((f.id.clone(), e.clone()));
            }
        }
        let failed = !errors.is_empty();
        let right = r
            .read
            .ok_at
            .map(|at| timefmt::dur((view.snap.now - at).max(0)))
            .map(|a| {
                vec![span(
                    format!(
                        "{}{} {a}",
                        if failed { t.warn_glyph() } else { "" },
                        t.refresh()
                    ),
                    if failed { t.warn() } else { t.dim() },
                )]
            })
            .unwrap_or_default();
        (r.alias.clone(), "", lines, errors, right)
    };
    // Errors first, so a small box cuts the least needed readings instead.
    let mut warn: Vec<Line> = Vec::new();
    for (what, err) in &errors {
        let free = free.saturating_sub(lines.len() + warn.len());
        warn.extend(error_lines(view, what, err, w, free));
    }
    lines.splice(0..0, warn.into_iter().map(Content::Line));
    // `HOST fm-office` when it fits beside the right-hand title, else the
    // machine's name alone, cut only when even that does not fit.
    let right_w = if right.is_empty() {
        0
    } else {
        width_of(&right) + 3
    };
    let room = (box_w as usize).saturating_sub(4 + right_w);
    let head = mark.width() + "HOST ".len();
    let title = if head + name.width() <= room {
        vec![
            span(mark, t.bold()),
            span("HOST ", t.bold()),
            span(name, t.title()),
        ]
    } else {
        vec![
            span(mark, t.bold()),
            span(trunc(&name, room.saturating_sub(mark.width())), t.title()),
        ]
    };
    HostBox {
        title,
        right,
        lines,
    }
}

/// The height a tile of the host panel wants at `box_w` columns: tile 0 is
/// the runner panel when `runners` leads the tiles, the rest are machines.
fn tile_height(view: &View, tile: usize, box_w: u16, runners: bool) -> u16 {
    match tile.checked_sub(usize::from(runners)) {
        None => HOST_BOX_H,
        Some(b) => (host_box(view, b, box_w, 0).lines.len() as u16 + 2).clamp(3, HOST_BOX_H),
    }
}

/// The rows the host panel needs at `w` columns: each row of tiles as tall
/// as its fullest one. With `runners`, the runner panel is the first tile.
pub(crate) fn host_panel_height(view: &View, w: u16, runners: bool) -> u16 {
    let mut i = 0;
    host_grid(host_boxes(view) + usize::from(runners), w)
        .into_iter()
        .map(|n| {
            let box_w = w / n as u16;
            let h = (i..i + n)
                .map(|b| tile_height(view, b, box_w, runners))
                .max()
                .unwrap_or(3);
            i += n;
            h
        })
        .sum()
}

/// One box per machine, this one first, side by side while they fit and
/// wrapping onto more rows as machines are added. With `runners`, the
/// runner panel takes the first tile.
fn host_panel(view: &View, buf: &mut Buffer, area: Rect, runners: bool) {
    let mut i = 0;
    let mut y = area.y;
    for n in host_grid(host_boxes(view) + usize::from(runners), area.width) {
        let box_w = area.width / n as u16;
        let want = (i..i + n)
            .map(|b| tile_height(view, b, box_w, runners))
            .max()
            .unwrap_or(3);
        let h = want.min(area.bottom().saturating_sub(y));
        if h < 3 {
            break;
        }
        let row = Rect::new(area.x, y, area.width, h);
        let rects = Layout::horizontal((0..n).map(|_| Constraint::Ratio(1, n as u32))).split(row);
        for (b, r) in (i..i + n).zip(rects.iter()) {
            match b.checked_sub(usize::from(runners)) {
                None => runners::panel(view, buf, *r, false),
                Some(m) => {
                    let hb = host_box(view, m, r.width, r.height.saturating_sub(2) as usize);
                    draw_box(
                        buf,
                        *r,
                        &view.theme,
                        hb.title,
                        hb.right,
                        view.theme.border(),
                        hb.lines,
                    );
                }
            }
        }
        i += n;
        y += h;
    }
}

/// The newest of `vals` as a sparkline `n` cells wide, scaled so `top` is
/// full height and coloured as the gauges are; padded on the left while
/// there are fewer readings than cells.
fn sparkline(t: &Theme, vals: &VecDeque<f64>, n: usize, top: f64) -> Vec<Span<'static>> {
    let marks = t.spark();
    let shown: Vec<f64> = vals.iter().rev().take(n).rev().copied().collect();
    // Cells with no reading yet are dots, so a sparkline still filling up
    // does not read as a quiet machine.
    let mut out = vec![span(t.dot().repeat(n - shown.len()), t.dim())];
    for v in shown {
        let level = ((v / top).clamp(0.0, 1.0) * 7.0).round() as usize;
        out.push(span(marks[level], t.used(v.min(100.0))));
    }
    out
}

/// The least load per CPU, in percent, a full-height load sparkline cell
/// stands for.
const LOAD_SPARK_TOP: f64 = 50.0;

/// Add the first of `options` that fits in `w` cells to `line`.
fn add_fitting(line: &mut Vec<Span<'static>>, w: usize, options: Vec<Vec<Span<'static>>>) {
    let used = width_of(line);
    if let Some(o) = options.into_iter().find(|o| used + width_of(o) <= w) {
        line.extend(o);
    }
}

/// The lines of one host reading, `w` columns wide: a gauge for memory and
/// swap, and, from the readings kept in `trend`, a sparkline of the load and,
/// with room, of memory.
fn host_lines(view: &View, h: &Host, trend: Option<&Trend>, w: usize) -> Vec<Content<'static>> {
    let t = &view.theme;
    let mut lines: Vec<Content> = Vec::new();
    // The gauge and sparkline columns line up down the box.
    // A wide box gives its gauges more cells, and memory's sparkline the rest.
    let n = if w >= 48 {
        ((w - 21) * 2 / 3).clamp(14, 24)
    } else {
        w.saturating_sub(21).clamp(4, 14)
    };
    let empty = VecDeque::new();
    let loads = trend.map_or(&empty, |tr| &tr.load);
    let per_cpu = h.load[0] * 100.0 / h.cpus.max(1) as f64;
    let mut l = vec![span("load ", t.plain())];
    // Scaled to the busiest reading, but never so far that a quiet machine's
    // small wobbles fill the cells: full height is at least half its CPUs.
    let top = loads.iter().copied().fold(LOAD_SPARK_TOP, f64::max);
    l.extend(sparkline(t, loads, n, top));
    l.push(span(
        format!(" {:>4.2}", h.load[0]),
        t.used(per_cpu).add_modifier(ratatui::style::Modifier::BOLD),
    ));
    add_fitting(
        &mut l,
        w,
        vec![
            vec![span(
                format!(" {:.2} {:.2}  {} cpu", h.load[1], h.load[2], h.cpus),
                t.dim(),
            )],
            vec![span(format!(" {:.2}  {} cpu", h.load[1], h.cpus), t.dim())],
            vec![span(format!("  {} cpu", h.cpus), t.dim())],
            vec![span(format!(" /{}", h.cpus), t.dim())],
        ],
    );
    lines.push(Content::Line(fit(l, w)));
    let mem = h.mem_used_pct();
    let mut l = vec![span("mem  ", t.plain())];
    l.extend(bar(t, mem, n, t.used(mem)));
    l.push(span(format!(" {:>3.0}%", mem), t.plain()));
    let avail = gib(h.mem_available);
    add_fitting(
        &mut l,
        w,
        vec![
            vec![span(format!(" {avail} avail"), t.dim())],
            vec![span(format!(" {avail}"), t.dim())],
        ],
    );
    if let Some(tr) = trend.filter(|tr| tr.mem.len() > 1) {
        let room = w.saturating_sub(width_of(&l) + 2);
        if room >= 6 {
            l.push(span("  ", Style::new()));
            l.extend(sparkline(t, &tr.mem, room.min(16).min(tr.mem.len()), 100.0));
        }
    }
    lines.push(Content::Line(fit(l, w)));
    if h.swap_total > 0 {
        let swap = h.swap_used_pct();
        let mut l = vec![span("swap ", t.plain())];
        l.extend(bar(t, swap, n, t.used(swap)));
        let warn = if swap >= 50.0 { t.warn_glyph() } else { "" };
        l.push(span(
            format!(" {:>3.0}%{warn}", swap),
            if swap >= 50.0 { t.warn() } else { t.plain() },
        ));
        let free = gib(h.swap_free);
        add_fitting(
            &mut l,
            w,
            vec![
                vec![span(format!(" {free} free"), t.dim())],
                vec![span(format!(" {free}"), t.dim())],
            ],
        );
        lines.push(Content::Line(fit(l, w)));
    }
    let mut d = vec![span("disk", t.plain())];
    for (i, disk) in h.disks.iter().enumerate() {
        let gap = if i == 0 { " " } else { "  " };
        d.push(span(format!("{gap}{} ", disk.mount), t.plain()));
        d.push(span(
            format!("{:.0}%", disk.used_pct),
            t.used(disk.used_pct),
        ));
    }
    lines.push(Content::Line(fit(d, w)));
    if h.psi_mem.is_some() || h.psi_cpu.is_some() {
        let (m, c) = (h.psi_mem.unwrap_or(0.0), h.psi_cpu.unwrap_or(0.0));
        let mut l = vec![span("psi ", t.plain())];
        add_fitting(
            &mut l,
            w,
            vec![
                vec![span(format!(" mem {m:.1}%  cpu {c:.1}%"), t.dim())],
                vec![span(format!(" mem {m:.1}% cpu {c:.1}%"), t.dim())],
                vec![span(format!(" m {m:.1}% c {c:.1}%"), t.dim())],
            ],
        );
        lines.push(Content::Line(fit(l, w)));
    }
    lines
}

/// The usage windows the settings do not hide.
fn shown_usage<'a>(view: &View<'a>) -> Vec<&'a crate::model::QuotaWindow> {
    let s = &view.app.settings;
    view.snap
        .quota
        .iter()
        .filter(|w| !s.usage_hidden(&w.provider, &w.id))
        .collect()
}

/// A panel's hotkey, set before its title like btop's: a superscript digit.
fn panel_mark(t: &Theme, p: Panel) -> &'static str {
    const SUP: [&str; 5] = ["\u{b9}", "\u{b2}", "\u{b3}", "\u{2074}", "\u{2075}"];
    const ASCII: [&str; 5] = ["1 ", "2 ", "3 ", "4 ", "5 "];
    let i = p.key() as usize - 1;
    t.g(SUP[i], ASCII[i])
}

/// Below this percent used a window's run-out projection is shown no finer
/// than the hour: a whole percent of a week is 1.7 hours, so the minutes of
/// a projection made from so little use mean nothing.
const COARSE_PROJECTION_BELOW: f64 = 20.0;

/// A usage bar's cells: narrow, or wide where the panel has room for it.
const BAR_NARROW: usize = 6;
const BAR_WIDE: usize = 12;
/// The most a usage label is given.
const LABEL_MAX: usize = 24;

/// How many cells the usage bars get in a line `w` wide that keeps `fixed`
/// for its other columns: wide only when the longest label (up to the most
/// a label is given) still fits beside it, so labels and the reset column
/// are never cut to widen the bar.
fn usage_bar_cells(w: usize, fixed: usize, longest_label: usize) -> usize {
    let label = longest_label.clamp(6, LABEL_MAX);
    if w >= label + BAR_WIDE + fixed {
        BAR_WIDE
    } else {
        BAR_NARROW
    }
}

/// `pct` rounded to the nearest whole cell of an `n`-cell bar: the usage
/// bars fill in whole cells, without the host gauges' half cell.
fn whole_cells(pct: f64, n: usize) -> f64 {
    if n == 0 {
        return pct;
    }
    (pct.clamp(0.0, 100.0) / 100.0 * n as f64).round() * 100.0 / n as f64
}

fn usage_panel(view: &View, buf: &mut Buffer, area: Rect) {
    let t = &view.theme;
    let w = area.width.saturating_sub(4) as usize;
    let rows = area.height.saturating_sub(2) as usize;
    let q = shown_usage(view);
    let hidden = view.snap.quota.len() - q.len();
    let one_provider = q
        .iter()
        .all(|x| x.provider == q.first().map(|f| f.provider.clone()).unwrap_or_default());
    let mut lines: Vec<Content> = Vec::new();
    if q.is_empty() {
        let msg = match view.snap.fresh.get("quota").and_then(|f| f.error.clone()) {
            Some(e) => trunc(&e, w),
            None if hidden > 0 => "every usage window is hidden".into(),
            None => "no usage windows reported".into(),
        };
        lines.push(Content::Line(Line::from(span(msg, t.dim()))));
    }
    // Most-used windows first, so a nearly spent one is never cut off.
    let mut q = q;
    q.sort_by(|a, b| b.pct_used.total_cmp(&a.pct_used));
    let with_reset = w >= 44;
    // `  ↻ Sat 02:00`, or `  out Fri 12:18` for a window that runs out
    // first. quota-axi reports whole percents, so with little of the window
    // used its projection is only good to the hour: `  out ~Fri 12:00`.
    let out_at = |win: &crate::model::QuotaWindow| {
        win.runs_out_at.map(|o| {
            if win.pct_used < COARSE_PROJECTION_BELOW {
                format!(
                    "  out ~{}",
                    timefmt::short_when(timefmt::nearest_hour(o), view.snap.now)
                )
            } else {
                format!("  out {}", timefmt::short_when(o, view.snap.now))
            }
        })
    };
    let reset_w = q
        .iter()
        .take(rows)
        .filter_map(|w| out_at(w))
        .map(|o| o.width())
        .max()
        .unwrap_or(0)
        .max(13);
    let ahead = |w: &crate::model::QuotaWindow| w.short;
    // A column for the mark of a window that will run out, when one does.
    let mark_w = usize::from(q.iter().take(rows).any(|w| ahead(w)));
    let shown = if q.len() > rows {
        rows.saturating_sub(1)
    } else {
        q.len()
    };
    let label = |win: &crate::model::QuotaWindow| {
        if one_provider {
            win.label.clone()
        } else {
            format!("{} {}", win.provider, win.label)
        }
    };
    // The space, the percentage, the mark and the reset or run-out time.
    let fixed = 6 + mark_w + if with_reset { reset_w } else { 0 };
    let longest = q
        .iter()
        .take(shown)
        .map(|win| label(win).width())
        .max()
        .unwrap_or(0);
    let n = usage_bar_cells(w, fixed, longest);
    let label_w = w.saturating_sub(n + fixed).clamp(6, LABEL_MAX);
    let target = view.app.settings.usage_target;
    for win in q.iter().take(shown) {
        let mut l = vec![
            span(rpad(&label(win), label_w), t.plain()),
            span(" ", Style::new()),
        ];
        l.extend(target_bar(
            t,
            whole_cells(win.pct_used, n),
            n,
            t.used(win.pct_used),
            win.elapsed_pct.filter(|_| target),
        ));
        // Spent faster than its clock runs: it will run out before reset.
        // The mark follows the number, as the host panel's warnings do.
        if ahead(win) {
            l.push(span(format!(" {:>3.0}%", win.pct_used), t.warn()));
            l.push(span(t.warn_glyph(), t.warn()));
        } else {
            l.push(span(format!(" {:>3.0}%", win.pct_used), t.plain()));
            if mark_w > 0 {
                l.push(span(" ", Style::new()));
            }
        }
        if let (Some(o), true) = (out_at(win), with_reset) {
            l.push(span(o, t.warn()));
        } else if let (Some(r), true) = (win.resets_at, with_reset) {
            l.push(span(
                format!(
                    "  {} {}",
                    t.refresh(),
                    timefmt::short_when(r, view.snap.now)
                ),
                t.dim(),
            ));
        }
        lines.push(Content::Line(fit(l, w)));
    }
    if q.len() > shown {
        lines.push(Content::Line(Line::from(span(
            format!("+{} more windows", q.len() - shown),
            t.dim(),
        ))));
    }
    draw_box(
        buf,
        area,
        t,
        vec![
            span(panel_mark(t, Panel::Usage), t.bold()),
            span("USAGE", t.bold()),
        ],
        if hidden > 0 {
            vec![span(format!("{hidden} hidden"), t.dim())]
        } else {
            vec![]
        },
        t.border(),
        lines,
    );
}

/// Backlog items held for the captain, oldest first (wide layout only).
fn held_panel(view: &View, buf: &mut Buffer, area: Rect) {
    let t = &view.theme;
    let w = area.width.saturating_sub(4) as usize;
    let rows = area.height.saturating_sub(2) as usize;
    let held: Vec<&BacklogItem> = view
        .snap
        .fleet
        .as_ref()
        .map(|f| f.held().collect())
        .unwrap_or_default();
    let mut lines = Vec::new();
    if held.is_empty() {
        lines.push(Content::Line(Line::from(span(
            "nothing held for you",
            t.dim(),
        ))));
    }
    // Leave a row for the hint, and one for "+N more" when the list is cut.
    let room = rows.saturating_sub(1);
    let shown = if held.len() > room {
        room.saturating_sub(1)
    } else {
        held.len()
    };
    for h in held.iter().take(shown) {
        let age = h.hold_age_days.map(|d| format!("{d}d")).unwrap_or_default();
        let l = vec![
            span(format!("{} ", t.flag()), t.captain()),
            span(rpad(&h.id, w.saturating_sub(6)), t.plain()),
            span(lpad(&age, 4), t.dim()),
        ];
        lines.push(Content::Line(fit(l, w)));
    }
    if shown < held.len() {
        let more = format!("+{} more", held.len() - shown);
        lines.push(Content::Line(Line::from(span(more, t.dim()))));
    }
    if !held.is_empty() && rows > lines.len() {
        let hint = "answer these in chat with firstmate";
        lines.push(Content::Line(Line::from(span(trunc(hint, w), t.dim()))));
    }
    let count = if held.is_empty() {
        String::new()
    } else {
        format!(" {}", held.len())
    };
    draw_box(
        buf,
        area,
        t,
        {
            let style = t.captain().add_modifier(ratatui::style::Modifier::BOLD);
            vec![
                span(panel_mark(t, Panel::Held), style),
                span(format!("HELD CALLS{count}"), style),
            ]
        },
        vec![],
        t.border(),
        lines,
    );
}

fn footer(view: &View, buf: &mut Buffer, area: Rect) {
    // A terminal too short for the roster's minimum leaves no footer row.
    if area.is_empty() {
        return;
    }
    let t = &view.theme;
    let w = area.width as usize;
    let roster = view.app.settings.shown(Panel::Roster);
    let mut keys: Vec<(&str, &str)> = if view.app.runners_focused(view.snap) {
        let mut k = vec![
            (t.g("\u{2191}\u{2193}", "j/k"), "runner"),
            (t.g("\u{23ce}", "ret"), "detail"),
        ];
        if roster || view.app.runner_detail {
            k.push(("esc", "back"));
        }
        if roster {
            k.push(("tab", "roster"));
        }
        k
    } else if !roster {
        Vec::new()
    } else if view.app.fleet_shown() {
        if view.app.fleet_focus == crate::app::FleetFocus::Projects {
            vec![
                (t.g("\u{2191}\u{2193}", "j/k"), "project"),
                ("tab", "backlog"),
                ("s", "workers"),
            ]
        } else {
            vec![
                (t.g("\u{2191}\u{2193}", "j/k"), "select"),
                (t.g("\u{23ce}", "ret"), "detail"),
                ("tab", "projects"),
                ("s", "workers"),
            ]
        }
    } else {
        let mut k = vec![
            (t.g("\u{2191}\u{2193}", "j/k"), "select"),
            (t.g("\u{23ce}", "ret"), "detail"),
        ];
        if view.app.settings.shown(Panel::Runners) {
            k.push(("tab", "runners"));
        }
        k.push(("s", "fleet"));
        k.push(("f", "filter"));
        k
    };
    keys.extend([
        ("r", "refresh"),
        ("p", "pause"),
        ("o", "options"),
        ("1-5", "panels"),
        ("?", "help"),
        ("q", "quit"),
    ]);
    let mut right: Vec<Span<'static>> = Vec::new();
    if view.app.fleet_shown() {
        if let Some(p) = view
            .snap
            .fleet
            .as_ref()
            .and_then(|f| view.app.fleet_project(f))
        {
            right.push(span(format!("project: {p}  "), t.bold()));
        }
    } else if view.app.filter != crate::app::Filter::All {
        right.push(span(
            format!("filter: {}  ", view.app.filter.label()),
            t.bold(),
        ));
    }
    if view.app.paused {
        right.push(span("PAUSED  ", t.warn()));
    }
    // A panel hidden by default (the runners) is not news.
    let default = crate::config::Settings::default();
    let hidden: Vec<String> = Panel::ALL
        .into_iter()
        .filter(|p| !view.app.settings.shown(*p) && default.shown(*p))
        .map(|p| {
            if t.ascii {
                format!("{}:{}", p.key(), p.name())
            } else {
                format!("{}{}", panel_mark(t, p), p.name())
            }
        })
        .collect();
    let hidden_at = (!hidden.is_empty()).then(|| {
        right.push(span(format!("hidden {}  ", hidden.join(" ")), t.dim()));
        right.len() - 1
    });
    // The local tiers read every few seconds and are only named when they fail.
    for tier in [
        "host",
        "runners",
        "subagents",
        "nm",
        "gh",
        "quota",
        "remote",
    ] {
        let Some(f) = view.snap.fresh.get(tier) else {
            continue;
        };
        if f.error.is_some() {
            right.push(span(format!("{tier} ! "), t.warn()));
        } else if tier == "gh"
            && let Some((chip, with_age)) = gh_budget_chip(view)
        {
            right.push(span(chip, t.warn()));
            if with_age && let Some(a) = age_of(view.snap, tier) {
                right.push(span(format!("{} ", timefmt::dur(a)), t.dim()));
            }
        } else if let Some(a) = age_of(view.snap, tier)
            && !matches!(tier, "host" | "runners" | "subagents")
        {
            right.push(span(format!("{tier} {} ", timefmt::dur(a)), t.dim()));
        }
    }
    // Keys that do not fit are dropped whole, least needed first (help
    // lists them all), rather than cut mid-word.
    let render = |keys: &[(&str, &str)]| {
        let mut left = Vec::new();
        for (k, v) in keys {
            left.push(span(format!(" {k} "), t.key()));
            left.push(span(format!(" {v} "), t.dim()));
        }
        left
    };
    // The config note gets at most half the row, and never the room the
    // other right-hand spans and "? help q quit" need ("q quit" alone when
    // that is the only way to show a failed save). The list of hidden panels
    // gives way to it when that makes it fit.
    let mut reserves = vec![width_of(&render(&[("?", "help"), ("q", "quit")])) + 2];
    if matches!(view.app.config.saved, Some((_, Some(_)))) {
        reserves.push(width_of(&render(&[("q", "quit")])) + 2);
    }
    let mut fewer = right.clone();
    if let Some(i) = hidden_at {
        fewer.remove(i);
    }
    let fits = reserves.iter().find_map(|reserve| {
        [&right, &fewer].into_iter().find_map(|r| {
            let budget = (w / 2).min(w.saturating_sub(width_of(r) + reserve + 2));
            config_note(view, budget)
                .filter(|n| n.width() <= budget)
                .map(|n| (n, r.clone()))
        })
    });
    if let Some((note, r)) = fits {
        right = r;
        right.insert(0, span(format!("{note}  "), t.warn()));
    }
    let rw = width_of(&right);
    for drop in [
        "pause", "refresh", "panels", "filter", "options", "fleet", "workers", "roster", "runners",
        "projects", "backlog", "runner", "detail", "select", "project", "back", "help",
    ] {
        if width_of(&render(&keys)) < w.saturating_sub(rw + 1) {
            break;
        }
        keys.retain(|(_, v)| *v != drop);
    }
    let mut spans = fit(render(&keys), w.saturating_sub(rw + 1)).spans;
    let lw = width_of(&spans);
    spans.push(span(" ".repeat(w.saturating_sub(lw + rw)), Style::new()));
    spans.extend(right);
    buf.set_line(area.x, area.y, &Line::from(spans), area.width);
}

/// A failed save, or else what the config file had wrong, for the footer,
/// in at most `w` columns. A long problem is cut, never the count after it;
/// with too little room for the problem the note is only a short marker.
fn config_note(view: &View, w: usize) -> Option<String> {
    const MIN_TEXT: usize = 8;
    let c = &view.app.config;
    if let Some((_, Some(e))) = &c.saved {
        let head = "! not saved";
        return Some(if w >= head.width() + 2 + MIN_TEXT {
            trunc(&format!("{head}: {e}"), w)
        } else {
            head.to_string()
        });
    }
    let first = c.problems.first()?;
    let head = "! config: ";
    let more = match c.problems.len() {
        1 => String::new(),
        n => format!(" (+{} more)", n - 1),
    };
    let room = w.saturating_sub(head.width() + more.width());
    Some(if room >= MIN_TEXT {
        format!("{head}{}{more}", trunc(first, room))
    } else {
        format!("{head}{} ignored", c.problems.len())
    })
}

fn help(view: &View, buf: &mut Buffer, area: Rect) {
    let t = &view.theme;
    let mut lines: Vec<Content> = Vec::new();
    let key = |k: &str, v: &str| {
        Content::Line(Line::from(vec![
            span(rpad(k, 14), t.bold()),
            span(v.to_string(), t.plain()),
        ]))
    };
    // What the config file had wrong comes first: the footer has room for
    // only one problem.
    let problems = &view.app.config.problems;
    if !problems.is_empty() {
        lines.push(Content::Line(Line::from(span(
            "config.toml entries ignored:",
            t.warn(),
        ))));
        for p in problems {
            lines.push(Content::Line(Line::from(span(format!("  {p}"), t.warn()))));
        }
        lines.push(Content::Sep);
    }
    lines.push(key("up/down j/k", "select a worker (g/G: first/last)"));
    lines.push(key("enter / esc", "open / close its detail (or l / h)"));
    lines.push(key(
        "tab",
        "runner panel; on the Fleet screen, projects or backlog",
    ));
    lines.push(key("s", "switch between the Workers and Fleet screens"));
    lines.push(key("f", "filter workers: all, active, needs you"));
    lines.push(key("r", "refresh everything now"));
    lines.push(key("p", "pause or resume automatic refresh"));
    lines.push(key(
        "o / F2",
        "options: panels, usage, thresholds, refresh, display",
    ));
    lines.push(key(
        "1-5",
        "show or hide roster, runners, host, usage, held calls",
    ));
    lines.push(key("q / ctrl-c", "quit"));
    lines.push(Content::Sep);
    for s in [
        (WorkerState::Captain, "it has an open decision for you"),
        (WorkerState::Blocked, "it reported it is blocked"),
        (WorkerState::Failed, "it or its pipeline failed"),
        (
            WorkerState::Stale,
            "quiet, parked at a gate, or its wait passed",
        ),
        (WorkerState::Gate, "its no-mistakes run is parked at a gate"),
        (WorkerState::Working, "working"),
        (
            WorkerState::Paused,
            "paused, for example on a declared wait",
        ),
        (WorkerState::Done, "reported done"),
        (WorkerState::Unknown, "firstmate cannot tell"),
        (WorkerState::Idle, "nothing in flight"),
    ] {
        lines.push(Content::Line(Line::from(vec![
            span(
                rpad(&format!("{} {}", t.state_glyph(s.0), s.0.word()), 14),
                t.state(s.0),
            ),
            span(s.1, t.plain()),
        ])));
    }
    let (x, _) = t.verdict(crate::lanes::Verdict::Stalled);
    lines.push(Content::Line(Line::from(vec![
        span(rpad("runners", 14), t.bold()),
        span(
            format!(
                "{x} STALLED/DOWN/NOT PICKING UP {} SLOW {} moving {} idle",
                t.warn_glyph(),
                t.verdict(crate::lanes::Verdict::Moving).0,
                t.idle()
            ),
            t.plain(),
        ),
    ])));
    lines.push(Content::Sep);
    for text in [
        "Rows go by where they stand: needs you, working, waiting, done.".to_string(),
        "A row that just changed says so in a block; AGE is its last status.".to_string(),
        format!(
            "{}1/3: subagents running of all; running ones are listed below.",
            t.g("\u{21b3}", "+")
        ),
        "The header: when the fleet was last read, and last changed.".to_string(),
        "One roster section and host box per machine; load sparklines.".to_string(),
    ] {
        lines.push(Content::Line(Line::from(span(text, t.dim()))));
    }
    lines.push(Content::Sep);
    lines.push(Content::Line(Line::from(span(
        "crowsnest only reads. Act on the fleet by talking to firstmate.",
        t.dim(),
    ))));
    lines.push(Content::Line(Line::from(span(
        "Press any key to close.",
        t.dim(),
    ))));
    let w = 72.min(area.width.saturating_sub(4));
    let h = (lines.len() as u16 + 2).min(area.height.saturating_sub(2));
    let r = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    );
    Clear.render(r, buf);
    draw_box(
        buf,
        r,
        t,
        vec![span("HELP", t.title())],
        vec![],
        t.focus_border(),
        lines,
    );
}

/// The roster's place: the Workers screen, or the Fleet screen.
fn main_panel(view: &View, buf: &mut Buffer, area: Rect, host: &str) {
    if view.app.fleet_shown() {
        fleet::panel(view, buf, area, host);
    } else {
        roster(view, buf, area, host);
    }
}

/// Draw one frame.
pub fn draw(frame: &mut Frame, view: &View, host: &str) {
    let area = frame.area();
    render(frame.buffer_mut(), area, view, host);
}

fn draw_panel(view: &View, buf: &mut Buffer, p: Panel, r: Rect, host: &str, with_jobs: bool) {
    match p {
        Panel::Roster => main_panel(view, buf, r, host),
        Panel::Runners => runners::panel(view, buf, r, with_jobs),
        Panel::Host => host_panel(view, buf, r, false),
        Panel::Usage => usage_panel(view, buf, r),
        Panel::Held => held_panel(view, buf, r),
    }
}

/// The fewest rows the roster keeps below 140 columns before the panels
/// under it give way.
const ROSTER_MIN: u16 = 14;

/// The rows the runner panel takes under the roster without host boxes.
const RUNNERS_H: u16 = 7;

/// Render into any buffer (used by the TestBackend snapshot tests).
pub fn render(buf: &mut Buffer, area: Rect, view: &View, host: &str) {
    let [main, foot] = Layout::vertical([Constraint::Min(6), Constraint::Length(1)]).areas(area);
    let settings = &view.app.settings;
    let wide = area.width >= WIDE;
    let roster_shown = settings.shown(Panel::Roster);
    // Where the options menu may sit: over a panel it covers whole, never
    // across the edge of the others.
    let mut menu_area = main;
    // The held calls need the wide layout's right column, or the whole
    // screen once the roster is hidden.
    // The Fleet screen's "waiting on you" holds the held calls.
    let fleet = view.app.fleet_shown();
    let side: Vec<Panel> = Panel::ALL[1..]
        .iter()
        .copied()
        .filter(|p| settings.shown(*p) && (wide || *p != Panel::Held || !roster_shown))
        .filter(|p| !(fleet && *p == Panel::Held))
        .collect();
    if roster_shown && side.is_empty() {
        main_panel(view, buf, main, host);
    } else if roster_shown && wide {
        let [left, right] =
            Layout::horizontal([Constraint::Min(60), Constraint::Length(right_col(view))])
                .areas(main);
        main_panel(view, buf, left, host);
        stack(view, buf, right, &side, host);
        menu_area = left;
    } else if roster_shown {
        // Under the roster, while it keeps its rows: the host boxes, with
        // the runner panel as their first tile when it is shown, and the
        // usage panel to their right with a tile's share of the width.
        let room = main.height.saturating_sub(ROSTER_MIN);
        let with_runners = side.contains(&Panel::Runners);
        let with_usage = side.contains(&Panel::Usage);
        let usage_w = |runners: bool, hosts: bool| -> u16 {
            if !with_usage {
                return 0;
            }
            let tiles = usize::from(runners) + if hosts { host_boxes(view) } else { 0 };
            main.width / (tiles as u16 + 1)
        };
        let band = if side.contains(&Panel::Host) {
            [with_runners, false]
                .into_iter()
                .map(|r| {
                    let h = host_panel_height(view, main.width - usage_w(r, true), r);
                    (r, if with_usage { h.max(RUNNERS_H) } else { h })
                })
                .find(|(_, h)| *h <= room)
        } else {
            None
        };
        let band_h = match band {
            Some((_, h)) => h,
            None if (with_runners || with_usage) && RUNNERS_H <= room => RUNNERS_H,
            None => 0,
        };
        let [roster_area, band_area] =
            Layout::vertical([Constraint::Min(ROSTER_MIN), Constraint::Length(band_h)]).areas(main);
        main_panel(view, buf, roster_area, host);
        menu_area = roster_area;
        if band_h > 0 {
            let runners = band.map_or(with_runners, |(r, _)| r);
            let [left, right] = Layout::horizontal([
                Constraint::Min(0),
                Constraint::Length(usage_w(runners, band.is_some())),
            ])
            .areas(band_area);
            match band {
                Some((r, _)) => host_panel(view, buf, left, r),
                None if runners => runners::panel(view, buf, left, false),
                None => {}
            }
            if with_usage {
                usage_panel(view, buf, right);
            }
        }
    } else if side.is_empty() {
        let msg = trunc(
            "every panel is hidden: press 1-5 to show one, or o for options",
            main.width as usize,
        );
        let x = main.x + main.width.saturating_sub(msg.width() as u16) / 2;
        buf.set_string(x, main.y + main.height / 2, msg, view.theme.dim());
    } else if wide {
        // Lists (runners, held calls) on the left, gauges (host, usage) on the right.
        let (lists, gauges): (Vec<Panel>, Vec<Panel>) = side
            .iter()
            .partition(|p| matches!(p, Panel::Runners | Panel::Held));
        let cols: Vec<Vec<Panel>> = [lists, gauges]
            .into_iter()
            .filter(|c| !c.is_empty())
            .collect();
        let n = cols.len() as u32;
        let rects = Layout::horizontal(cols.iter().map(|_| Constraint::Ratio(1, n))).split(main);
        for (col, r) in cols.iter().zip(rects.iter()) {
            stack(view, buf, *r, col, host);
        }
        menu_area = rects[0];
    } else {
        stack(view, buf, main, &side, host);
    }
    if view.app.runner_detail && view.app.runners_focused(view.snap) {
        runners::detail(view, buf, main);
    }
    footer(view, buf, foot);
    if view.app.help {
        help(view, buf, area);
    }
    if view.app.menu.is_some() {
        menu::draw(view, buf, menu_area);
    }
    if view.theme.ascii {
        ascii_fold(buf, area);
    }
}

/// Panels one above the other in `col`. Each takes the height it needs, and
/// one with a list to show (held calls, else runners, else the last) takes
/// what is left.
fn stack(view: &View, buf: &mut Buffer, col: Rect, panels: &[Panel], host: &str) {
    let filler = [Panel::Held, Panel::Runners]
        .into_iter()
        .find(|p| panels.contains(p))
        .or(panels.last().copied());
    let runner_h = runners::wide_height(view, col.width);
    let usage_h = (shown_usage(view).len().max(1) + 2) as u16;
    let heights = panels.iter().map(|p| match p {
        _ if Some(*p) == filler => Constraint::Min(0),
        Panel::Runners => Constraint::Length(runner_h.min(col.height / 2).max(3)),
        Panel::Host => Constraint::Length(host_panel_height(view, col.width, false)),
        Panel::Usage => Constraint::Length(usage_h),
        Panel::Roster | Panel::Held => Constraint::Min(0),
    });
    let rects = Layout::vertical(heights).split(col);
    for (p, r) in panels.iter().zip(rects.iter()) {
        // A panel squeezed below a border and one line is left out.
        if r.height >= 3 {
            draw_panel(view, buf, *p, *r, host, true);
        }
    }
}

/// `--ascii` promises a screen any terminal font can draw, so fold what is
/// left (ellipses, and whatever the fleet's own text contains) to ASCII.
fn ascii_fold(buf: &mut Buffer, area: Rect) {
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            if !cell.symbol().is_ascii() {
                let folded = match cell.symbol() {
                    "\u{2026}" => "~",
                    "\u{b7}" => ".",
                    "\u{2014}" | "\u{2013}" => "-",
                    _ => "?",
                };
                cell.set_symbol(folded);
            }
        }
    }
}

/// Number of workers asking for the captain, for the terminal title.
pub fn asking(snap: &Snapshot, th: &Thresholds) -> usize {
    crate::app::all_rows(snap, th)
        .iter()
        .filter(|r| r.state == WorkerState::Captain)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_mates_health_is_only_what_the_fleet_reader_appends() {
        assert_eq!(second_mate_health("no active child work"), "");
        assert_eq!(
            second_mate_health("no active child work - pane gone"),
            " - pane gone"
        );
        assert_eq!(
            second_mate_health("running 2 - pane gone, summary 8d old"),
            " - pane gone, summary 8d old"
        );
        assert_eq!(
            second_mate_health("running 2, summary 1h35m old"),
            ", summary 1h35m old"
        );
        assert_eq!(second_mate_health("posted PR, summary on #12"), "");
        assert_eq!(second_mate_health("pane gone - pane gone later"), "");
        assert_eq!(
            second_mate_health("posted PR, summary on #12, summary 2d old"),
            ", summary 2d old"
        );
    }

    /// A bar's text, and the cell its tick is drawn in.
    fn drawn(theme: &Theme, pct: f64, n: usize, target: Option<f64>) -> (String, Option<usize>) {
        let spans = target_bar(theme, pct, n, theme.used(pct), target);
        let text: String = spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(
            text.chars().count(),
            n,
            "a tick takes a cell, not a new one"
        );
        if let Some(tick) = spans.iter().find(|s| s.content == theme.target_glyph()) {
            assert_eq!(tick.style, theme.target(), "the tick has its own colour");
        }
        let tick = text
            .chars()
            .position(|c| c.to_string() == theme.target_glyph());
        (text, tick)
    }

    #[test]
    fn the_target_tick_falls_in_the_cell_of_its_percent() {
        let t = Theme::new(true, false);
        // 92% through the week: the last of 12 cells, past 35% used.
        assert_eq!(
            drawn(&t, 35.0, 12, Some(92.0)),
            (
                "\u{2501}".repeat(4) + &"\u{2500}".repeat(7) + "\u{2502}",
                Some(11)
            )
        );
        // Inside the filled part: 86% used, 79% through.
        assert_eq!(
            drawn(&t, 86.0, 6, Some(79.0)),
            (
                "\u{2501}\u{2501}\u{2501}\u{2501}\u{2502}\u{2500}".into(),
                Some(4)
            )
        );
        // The ends: 0% is the first cell, 100% the last.
        assert_eq!(drawn(&t, 50.0, 6, Some(0.0)).1, Some(0));
        assert_eq!(drawn(&t, 50.0, 6, Some(100.0)).1, Some(5));
        assert_eq!(
            drawn(&t, 100.0, 6, Some(100.0)).0,
            "\u{2501}".repeat(5) + "\u{2502}"
        );
        // A cell holds its percent up to the next one's.
        assert_eq!(bar_cell(49.9, 6), 2);
        assert_eq!(bar_cell(50.0, 6), 3);
        // No target, no tick: the bar as before.
        assert_eq!(
            drawn(&t, 50.0, 6, None),
            (
                "\u{2501}\u{2501}\u{2501}\u{2500}\u{2500}\u{2500}".into(),
                None
            )
        );
    }

    #[test]
    fn the_target_tick_in_ascii() {
        let t = Theme::new(false, true);
        assert_eq!(drawn(&t, 35.0, 6, Some(92.0)).0, "##---|");
        assert_eq!(drawn(&t, 86.0, 6, Some(79.0)).0, "####|-");
    }

    #[test]
    fn usage_bars_widen_only_beside_whole_labels() {
        // 6 for the space and percentage, 13 for the reset.
        let fixed = 6 + 13;
        assert_eq!(usage_bar_cells(29, 6, 17), BAR_NARROW, "a narrow panel");
        assert_eq!(usage_bar_cells(46, fixed, 28), BAR_NARROW, "a long label");
        assert_eq!(usage_bar_cells(17 + 12 + fixed, fixed, 17), BAR_WIDE);
        assert_eq!(usage_bar_cells(17 + 11 + fixed, fixed, 17), BAR_NARROW);
        // A label longer than labels are given only needs that much.
        assert_eq!(usage_bar_cells(LABEL_MAX + 12 + fixed, fixed, 40), BAR_WIDE);
    }
}
