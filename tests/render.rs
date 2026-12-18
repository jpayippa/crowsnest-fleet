//! Render snapshots: the whole screen, drawn from the recorded fixtures into
//! ratatui's `TestBackend`, at a narrow and a wide size. Review changes with
//! `cargo insta review` (or rerun with `INSTA_UPDATE=always`).

use crowsnest::app::{Action, App, all_rows};
use crowsnest::config::{Overrides, Panel, Setting, Settings};
use crowsnest::model::{
    Check, CheckState, Disk, Fleet, Freshness, Host, Job, LastEvent, LogTail, PrChecks, QueueRead,
    QuotaWindow, RemoteFleet, RemoteHost, RepoHistory, RepoRunners, RunInfo, Runner, RunnerSearch,
    Service, Snapshot, StaleKind, Subagent, Subagents, Thresholds, Worker, WorkerState,
};
use crowsnest::options::Category;
use crowsnest::sources::{fleet, gh, history, nm, quota, remote};
use crowsnest::timefmt::parse_iso;
use crowsnest::ui::{self, View, theme::Theme};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::{Color, Modifier};
use std::sync::Once;

const STALE: i64 = 30 * 60;

fn th() -> Thresholds {
    Thresholds::new(STALE)
}

/// A fresh app that has watched `snap` once, as the running binary does,
/// with the runner panel shown: most of these screens are of runners.
fn app_for(snap: &Snapshot) -> App {
    let mut settings = Settings::default();
    settings.hidden_panels.remove(&Panel::Runners);
    let mut app = App::new(settings, Overrides::default());
    app.observe(snap);
    app
}

/// A fresh app with the default settings, the runner panel hidden, that
/// has watched `snap` once.
fn default_app_for(snap: &Snapshot) -> App {
    let mut app = App::default();
    app.observe(snap);
    app
}

/// Times on screen are local; pin the zone so snapshots match everywhere.
fn utc() {
    static ONCE: Once = Once::new();
    // SAFETY: every test calls this before anything reads the environment
    // or the time zone, and `Once` makes the other threads wait for it.
    ONCE.call_once(|| unsafe { std::env::set_var("TZ", "UTC") });
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// The recorded fleet, with one worker asking the captain for a decision.
fn snapshot() -> Snapshot {
    let json = fixture("fleet-snapshot.json").replacen(
        "\"open_decisions\": []",
        "\"open_decisions\": [{\"key\": \"layout-pick\", \"verb\": \"needs-decision\", \"summary\": \"pick a layout\"}]",
        1,
    );
    let fleet = fleet::parse(&json).unwrap();
    let now = fleet.generated.unwrap() + 40;
    let mut s = Snapshot {
        now,
        fleet: Some(fleet),
        ..Default::default()
    };
    for (id, file) in [
        ("pantry-tour-followups", "nm-status-ci.toon"),
        ("bs-p1a-parity-copy", "nm-status-test.toon"),
    ] {
        s.pipelines
            .insert(id.into(), nm::parse(&fixture(file)).unwrap());
    }
    let urls = ["https://github.com/acme/pantry/pull/122".to_string()];
    for pr in gh::parse_checks(&fixture("gh-checks.json"), &urls)
        .unwrap()
        .0
    {
        s.prs.insert(pr.url.clone(), pr);
    }
    s.runners = vec![
        pantry_runner(now),
        Runner {
            name: "bookshop-runner".into(),
            dir: "/srv/actions-runner-bookshop".into(),
            repo: Some("acme/bookshop".into()),
            scanned_at: Some(now - 3),
            listener_secs: Some(16 * 86_400),
            idle_since: Some(now - 3 * 3600),
            runner_log_at: Some(now - 20),
            ..Default::default()
        },
    ];
    let run = gh::parse_runs(&fixture("gh-runs.json")).unwrap().remove(0);
    let mut jobs = gh::parse_jobs("acme/pantry", &fixture("gh-jobs.json")).unwrap();
    for j in &mut jobs {
        j.run = Some(run.clone());
    }
    // The release PR's lint waits behind the running unit tests.
    jobs.push(queued_job(
        "Lint & typecheck",
        release_run(),
        parse_iso("2026-11-19T14:20:10Z"),
    ));
    let mut cache = history::RepoCache::default();
    for run in gh::parse_runs(&fixture("gh-runs-completed.json")).unwrap() {
        let mut js =
            gh::parse_jobs("acme/pantry", &fixture(&format!("gh-jobs-{}.json", run.id))).unwrap();
        for j in &mut js {
            j.run = Some(run.clone());
        }
        cache.insert(run, js);
    }
    let finished: Vec<Job> = jobs
        .iter()
        .filter(|j| j.status == "completed")
        .cloned()
        .collect();
    s.history
        .insert("acme/pantry".into(), cache.summary(&finished));
    s.history
        .insert("acme/bookshop".into(), RepoHistory::default());
    s.jobs = jobs
        .into_iter()
        .filter(|j| j.status != "completed")
        .collect();
    s.jobs_read_at = Some(now - 25);
    s.gh_runners.insert(
        "acme/pantry".into(),
        RepoRunners {
            read_at: Some(now - 25),
            runners: gh::parse_runners(&fixture("gh-runners.json")).unwrap(),
            ..Default::default()
        },
    );
    s.gh_runners.insert(
        "acme/bookshop".into(),
        RepoRunners {
            read_at: Some(now - 25),
            denied: true,
            ..Default::default()
        },
    );
    s.quota = quota::parse(&fixture("quota.json")).unwrap();
    s.host = Some(Host {
        name: "deckhand".into(),
        load: [3.42, 2.95, 2.71],
        cpus: 16,
        mem_total: 32 << 30,
        mem_available: 9 << 30,
        swap_total: 8 << 30,
        swap_free: 6 << 30,
        disks: vec![
            Disk {
                mount: "/".into(),
                used_pct: 61.0,
            },
            Disk {
                mount: "/home".into(),
                used_pct: 78.0,
            },
        ],
        psi_mem: Some(0.4),
        psi_cpu: Some(6.1),
    });
    for (tier, age) in [
        ("host", 1),
        ("runners", 3),
        ("fleet", 40),
        ("nm", 9),
        ("gh", 25),
        ("quota", 120),
    ] {
        s.fresh.insert(
            tier.into(),
            Freshness {
                ok_at: Some(now - age),
                error: None,
            },
        );
    }
    s
}

/// The pantry runner, 8m into the unit tests of run #309, writing output.
fn pantry_runner(now: i64) -> Runner {
    let started = parse_iso("2026-11-19T14:18:34Z").unwrap();
    Runner {
        name: "pantry-local-runner".into(),
        dir: "/srv/actions-runner-pantry".into(),
        repo: Some("acme/pantry".into()),
        busy: true,
        busy_secs: Some(now - 3 - started),
        scanned_at: Some(now - 3),
        listener_secs: Some(16 * 86_400 + 3 * 3600),
        runner_log_at: Some(now - 32),
        worker_log_at: Some(now - 4),
        step_output_at: Some(now - 1),
        unit: Some("actions-runner-pantry.service".into()),
        service: Some(Service {
            active: "active".into(),
            sub: "running".into(),
            restarts: Some(2),
            error: None,
        }),
        ..Default::default()
    }
}

/// Run #310, the pantry release PR.
fn release_run() -> RunInfo {
    RunInfo {
        id: 44_541_002_310,
        attempt: 1,
        workflow: "CI".into(),
        number: 310,
        event: "pull_request".into(),
        title: "Pantry release 0.4.0".into(),
        branch: "dev".into(),
        sha: "c41d07be93a8f2e6d5c4b3a291807f6e5d4c3b2a".into(),
        pr: Some(124),
        base: Some("main".into()),
        created_at: parse_iso("2026-11-19T14:20:08Z"),
    }
}

fn queued_job(name: &str, run: RunInfo, created: Option<i64>) -> Job {
    Job {
        repo: "acme/pantry".into(),
        name: name.into(),
        status: "queued".into(),
        branch: run.branch.clone(),
        id: 135_700_000_000 + name.len() as u64,
        run_id: run.id,
        workflow: run.workflow.clone(),
        created_at: created,
        labels: vec!["self-hosted".into(), "pantry".into()],
        run: Some(run),
        ..Default::default()
    }
}

fn draw(snap: &Snapshot, app: &App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    let view = View {
        snap,
        app,
        theme: Theme::new(true, false),
    };
    term.draw(|f| ui::draw(f, &view, "deckhand")).unwrap();
    term
}

/// Select `id` and open its detail drawer, through the same actions the keys use.
fn open(snap: &Snapshot, app: &mut App, id: &str) {
    while app.selected.as_deref() != Some(id) {
        app.apply(Action::Down, snap);
    }
    app.apply(Action::Toggle, snap);
}

#[test]
fn narrow_roster() {
    utc();
    let s = snapshot();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 100, 34).backend());
}

#[test]
fn narrow_detail() {
    utc();
    let s = snapshot();
    let mut app = app_for(&s);
    open(&s, &mut app, "pantry-tour-followups");
    insta::assert_snapshot!(draw(&s, &app, 100, 34).backend());
}

#[test]
fn wide_detail() {
    utc();
    let s = snapshot();
    let mut app = app_for(&s);
    open(&s, &mut app, "pantry-tour-followups");
    insta::assert_snapshot!(draw(&s, &app, 170, 44).backend());
}

#[test]
fn ascii_and_help() {
    utc();
    let s = snapshot();
    let mut app = app_for(&s);
    app.help = true;
    let mut term = Terminal::new(TestBackend::new(100, 34)).unwrap();
    let view = View {
        snap: &s,
        app: &app,
        theme: Theme::new(false, true),
    };
    term.draw(|f| ui::draw(f, &view, "deckhand")).unwrap();
    let text = term.backend().to_string();
    let odd: String = text.chars().filter(|c| !c.is_ascii()).collect();
    assert!(odd.is_empty(), "--ascii drew {odd:?}");
    insta::assert_snapshot!(term.backend());
}

#[test]
fn the_captain_row_sorts_first_and_stands_out() {
    utc();
    let s = snapshot();
    let rows = all_rows(&s, &th());
    assert_eq!(rows[0].state, WorkerState::Captain);
    assert_eq!(ui::asking(&s, &th()), 1);
    let term = draw(&s, &app_for(&s), 100, 34);
    let buf = term.backend().buffer();
    // The first roster row starts below the box title and summary lines.
    let (y, x) = (0..buf.area.height)
        .find_map(|y| {
            let line: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
            line.find("CAPTAIN")
                .map(|i| (y, line[..i].chars().count() as u16))
        })
        .expect("a CAPTAIN row is drawn");
    let cell = &buf[(x, y)];
    assert_eq!(cell.fg, Color::Magenta);
    assert!(cell.modifier.contains(Modifier::BOLD));
}

#[test]
fn no_colour_keeps_every_word() {
    utc();
    let s = snapshot();
    let app = app_for(&s);
    let render = |color| {
        let mut term = Terminal::new(TestBackend::new(100, 34)).unwrap();
        let view = View {
            snap: &s,
            app: &app,
            theme: Theme::new(color, false),
        };
        term.draw(|f| ui::draw(f, &view, "deckhand")).unwrap();
        let buf = term.backend().buffer().clone();
        assert!(
            color
                || buf
                    .content
                    .iter()
                    .all(|c| c.fg == Color::Reset && c.bg == Color::Reset)
        );
        term.backend().to_string()
    };
    assert_eq!(
        render(true),
        render(false),
        "colour only ever repeats what the text says"
    );
}

#[test]
fn an_open_drawer_taller_than_the_roster_is_cut_not_dropped() {
    utc();
    let s = snapshot();
    let mut app = app_for(&s);
    open(&s, &mut app, "pantry-tour-followups");
    let text = draw(&s, &app, 100, 24).backend().to_string();
    let row = text
        .lines()
        .position(|l| l.contains("pantry-tour-followups"))
        .expect("the selected row is drawn");
    assert!(
        text.lines()
            .skip(row)
            .any(|l| l.contains("branch fm/pantry-tour-followups")),
        "the drawer starts under its row:\n{text}"
    );
}

// ---------------------------------------------------------------------------
// Stalls and freshness: a gate parked on its worker, a declared wait that has
// passed, and a quiet fleet that must still read as up to date.
// ---------------------------------------------------------------------------

fn worker(id: &str, project: &str, state: &str, note: &str, age: i64, now: i64) -> Worker {
    Worker {
        id: id.into(),
        kind: "ship".into(),
        project: project.into(),
        harness: "claude".into(),
        mode: "no-mistakes".into(),
        fm_state: state.into(),
        source: "status-log".into(),
        branch: Some(format!("fm/{id}")),
        worktree: Some(std::env::temp_dir()),
        last_event: Some(LastEvent {
            state: state.into(),
            note: note.into(),
            age_secs: Some(age),
            at: Some(now - age),
        }),
        ..Default::default()
    }
}

fn parked(secs: i64, now: i64) -> crowsnest::model::Pipeline {
    let mut p = nm::parse(&fixture("nm-status-parked.toon")).unwrap();
    p.parked_secs = Some(secs);
    p.read_at = Some(now);
    p
}

fn checks(n: usize) -> Vec<Check> {
    (0..n)
        .map(|i| Check {
            name: format!("check {i}"),
            state: CheckState::Pass,
            started_at: None,
        })
        .collect()
}

/// The quiet fleet plus the stalls it was missing.
fn stalled() -> Snapshot {
    let mut s = snapshot();
    let now = s.now;
    // The review gate has waited 1h17m on its worker, whose own declared wait
    // ended more than an hour ago.
    let mut stuck = worker(
        "bs-p1c-type-pairing",
        "bookshop",
        "working",
        "paused: review findings, back to answer the gate",
        4800,
        now,
    );
    stuck.wait_until = parse_iso("2026-11-19T13:20Z");
    // Parked at its gate for only four minutes: still a quiet row.
    let mut fresh_gate = worker(
        "bs-p1d-footer-links",
        "bookshop",
        "working",
        "nm review round 1 found 2 issues",
        8400,
        now,
    );
    fresh_gate.pr_url = Some("https://github.com/acme/bookshop/pull/1234".into());
    // No pipeline at all: a worker that said it would be back at 14:02.
    let mut waiting = worker(
        "pantry-nav-refresh",
        "pantry",
        "paused",
        "waiting for runner capacity before re-running the e2e suite",
        1500,
        now,
    );
    waiting.mode = "direct".into();
    waiting.wait_until = parse_iso("2026-11-19T14:02Z");
    // A live step whose time needs every column it has.
    let docs = worker(
        "pantry-rss-feed",
        "pantry",
        "working",
        "nm document round 1",
        60,
        now,
    );
    s.pipelines
        .insert("bs-p1c-type-pairing".into(), parked(77 * 60, now));
    s.pipelines
        .insert("bs-p1d-footer-links".into(), parked(240, now));
    let mut running = nm::parse(&fixture("nm-status-test.toon")).unwrap();
    running.read_at = Some(now);
    running.steps[3].status = crowsnest::model::StepStatus::Completed;
    running.steps[4].status = crowsnest::model::StepStatus::Running;
    if let Some(a) = running.active.as_mut() {
        a.step = "document".into();
        a.active_secs = Some(65 * 60);
    }
    s.pipelines.insert("pantry-rss-feed".into(), running);
    s.prs.insert(
        "https://github.com/acme/bookshop/pull/1234".into(),
        PrChecks {
            url: "https://github.com/acme/bookshop/pull/1234".into(),
            number: 1234,
            state: "OPEN".into(),
            checks: checks(12),
            ..Default::default()
        },
    );
    s.fleet
        .as_mut()
        .unwrap()
        .workers
        .extend([stuck, fresh_gate, waiting, docs]);
    s
}

fn row_text(term: &Terminal<TestBackend>, needle: &str) -> String {
    let text = term.backend().to_string();
    text.lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line has {needle:?}:\n{text}"))
        .to_string()
}

#[test]
fn a_gate_parked_past_the_threshold_stands_out() {
    utc();
    let s = stalled();
    let rows = all_rows(&s, &th());
    let by = |id: &str| rows.iter().find(|r| r.worker.id == id).unwrap();
    let late = by("bs-p1c-type-pairing");
    assert_eq!(late.state, WorkerState::Stale);
    assert_eq!(late.stale.as_ref().unwrap().kind, StaleKind::Parked);
    let early = by("bs-p1d-footer-links");
    assert_eq!(early.state, WorkerState::Gate);
    // The late gate sorts above the quiet one.
    let pos = |id: &str| rows.iter().position(|r| r.worker.id == id).unwrap();
    assert!(pos("bs-p1c-type-pairing") < pos("bs-p1d-footer-links"));

    let term = draw(&s, &app_for(&s), 120, 46);
    let l1 = row_text(&term, "bs-p1c-type-pairing");
    assert!(l1.contains("! STALE"), "{l1}");
    assert!(l1.contains("parked 1h17m"), "{l1}");
    let text = term.backend().to_string();
    assert!(
        text.contains("parked at review gate for 1h17m, waiting on the worker"),
        "{text}"
    );
    let quiet = row_text(&term, "bs-p1d-footer-links");
    assert!(
        quiet.contains("GATE") && quiet.contains("parked 4m"),
        "{quiet}"
    );
    assert!(text.contains("nm review gate: findings 2 awaiting, parked 4m"));

    // The parked time is drawn in the attention colour; the quiet gate's is not.
    let buf = term.backend().buffer();
    let style_of = |needle: &str| {
        let (y, x) = (0..buf.area.height)
            .find_map(|y| {
                let line: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
                line.find(needle)
                    .map(|i| (y, line[..i].chars().count() as u16))
            })
            .unwrap();
        buf[(x, y)].clone()
    };
    assert_eq!(style_of("parked 1h17m").fg, Color::Yellow);
    assert_ne!(style_of("parked 4m").fg, Color::Yellow);
}

#[test]
fn parked_time_keeps_counting_between_reads_and_crosses_the_threshold() {
    utc();
    let mut s = stalled();
    let now = s.now;
    s.pipelines
        .insert("bs-p1d-footer-links".into(), parked(240, now));
    let state = |s: &Snapshot| {
        all_rows(s, &th())
            .iter()
            .find(|r| r.worker.id == "bs-p1d-footer-links")
            .unwrap()
            .state
    };
    assert_eq!(state(&s), WorkerState::Gate);
    // No new read: six more minutes pass and the 4m gate is now 10m.
    s.now += 6 * 60;
    assert_eq!(state(&s), WorkerState::Stale);
    // The threshold is configurable.
    let patient = Thresholds {
        parked_secs: 3600,
        ..th()
    };
    let rows = all_rows(&s, &patient);
    let r = rows.iter().find(|r| r.worker.id == "bs-p1d-footer-links");
    assert_eq!(r.unwrap().state, WorkerState::Gate);
}

#[test]
fn a_passed_declared_wait_is_flagged() {
    utc();
    let s = stalled();
    let rows = all_rows(&s, &th());
    let r = rows
        .iter()
        .find(|r| r.worker.id == "pantry-nav-refresh")
        .unwrap();
    assert_eq!(r.state, WorkerState::Stale);
    assert_eq!(r.stale.as_ref().unwrap().kind, StaleKind::WaitPassed);
    let term = draw(&s, &app_for(&s), 120, 46);
    let text = term.backend().to_string();
    assert!(text.contains("declared wait ended 25m ago"), "{text}");
    assert!(row_text(&term, "pantry-nav-refresh").contains("! STALE"));
}

#[test]
fn the_header_counts_what_needs_attention() {
    utc();
    let s = stalled();
    let term = draw(&s, &app_for(&s), 180, 46);
    let header = row_text(&term, "asking you");
    // Two stale rows: the parked gate and the passed wait.
    assert!(
        header.contains("! 2 stale (1 parked, 1 wait over)"),
        "{header}"
    );
    assert!(header.contains("1 at gate"), "{header}");
    // Narrow screens keep the count and drop the breakdown.
    let narrow = draw(&s, &app_for(&s), 100, 46);
    let header = row_text(&narrow, "asking you");
    assert!(header.contains("! 2 stale"), "{header}");
    assert!(!header.contains("wait over"), "{header}");
    assert!(header.contains("held calls"), "{header}");
    assert!(!header.contains('\u{2026}'), "{header}");
}

/// A later reading of the quiet fleet, `secs` on: the pantry worker's CI run
/// moves from `ci` to a finished state, and nothing else happens.
fn later(before: &Snapshot, secs: i64) -> Snapshot {
    let mut s = before.clone();
    s.now += secs;
    for f in s.fresh.values_mut() {
        f.ok_at = Some(s.now);
    }
    s
}

#[test]
fn a_changed_row_is_highlighted_then_settles_and_the_header_says_so() {
    utc();
    let before = snapshot();
    let mut app = app_for(&before);
    // Nothing has changed since crowsnest started watching: each row's AGE
    // says when its last status line was, no row repeats it, and the header
    // says the fleet is quiet but read.
    let term = draw(&before, &app, 180, 40);
    let line = row_text(&term, "Pantry: guided-tour");
    assert!(line.contains("41m"), "{line}");
    let text = term.backend().to_string();
    assert!(!text.contains("changed 35m ago"), "{text}");
    assert!(
        text.contains("read 40s ago \u{b7} changed 47s ago"),
        "{text}"
    );

    // Ten seconds later the CI step of bs-p1a moves on.
    let mut after = later(&before, 10);
    {
        let p = after.pipelines.get_mut("bs-p1a-parity-copy").unwrap();
        p.steps[3].status = crowsnest::model::StepStatus::Completed;
        p.steps[4].status = crowsnest::model::StepStatus::Running;
        p.active.as_mut().unwrap().step = "document".into();
    }
    app.observe(&after);
    assert_eq!(app.changed_ago("bs-p1a-parity-copy", after.now), Some(0));
    assert_eq!(app.last_change_ago(after.now), Some(0));
    let term = draw(&after, &app, 180, 40);
    let text = term.backend().to_string();
    assert!(text.contains("read 0s ago \u{b7} changed 0s ago"), "{text}");
    // Only that row carries the highlight: its tag is reverse video.
    let buf = term.backend().buffer();
    let fresh: Vec<u16> = (0..buf.area.height)
        .filter(|&y| {
            (0..buf.area.width).any(|x| {
                let c = &buf[(x, y)];
                c.symbol() == "c" && c.modifier.contains(Modifier::REVERSED) && {
                    let line: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
                    line.contains("changed 0s ago") && c.fg == Color::Green
                }
            })
        })
        .collect();
    assert_eq!(fresh.len(), 1, "one highlighted row: {text}");
    let line: String = (0..buf.area.width)
        .map(|x| buf[(x, fresh[0])].symbol())
        .collect();
    assert!(line.contains("nm document"), "{line}");

    // Half a minute on, the highlight is gone but the time is still there.
    let calm = later(&after, 30);
    app.observe(&calm);
    let term = draw(&calm, &app, 180, 40);
    let text = term.backend().to_string();
    assert!(
        text.contains("read 0s ago \u{b7} changed 30s ago"),
        "{text}"
    );
    let buf = term.backend().buffer();
    assert!(
        buf.content
            .iter()
            .all(|c| !(c.fg == Color::Green && c.modifier.contains(Modifier::REVERSED))),
        "the highlight settles"
    );
}

#[test]
fn an_overdue_fleet_read_is_warned_unless_refresh_is_paused() {
    utc();
    let s = snapshot();
    let mut app = app_for(&s);
    // Only the fleet is overdue: the other tiers keep reading fine.
    let mut old = s.clone();
    old.now += 600;
    for (tier, f) in old.fresh.iter_mut() {
        if tier != "fleet" {
            f.ok_at = Some(old.now - 2);
        }
    }
    app.observe(&old);
    let text = draw(&old, &app, 180, 40).backend().to_string();
    assert!(text.contains("\u{25b2} \u{21bb} read 10m ago"), "{text}");
    // A slow fleet interval raises the bar.
    app.read_overdue_secs = 900;
    let text = draw(&old, &app, 180, 40).backend().to_string();
    assert!(text.contains("\u{21bb} read 10m ago"), "{text}");
    assert!(!text.contains("\u{25b2} \u{21bb}"), "{text}");
    app.read_overdue_secs = 180;
    app.paused = true;
    let text = draw(&old, &app, 180, 40).backend().to_string();
    assert!(text.contains("\u{21bb} read 10m ago"), "{text}");
    assert!(!text.contains("\u{25b2} \u{21bb}"), "{text}");
}

#[test]
fn the_freshness_cue_is_chosen_by_fit() {
    utc();
    let s = stalled();
    let cue = |w| row_text(&draw(&s, &app_for(&s), w, 46), "Workers firstmate");
    assert!(
        cue(100).contains("14:27:06 \u{21bb} read 40s ago \u{b7} changed 47s ago"),
        "{}",
        cue(100)
    );
    assert!(
        cue(60).contains("\u{21bb} 40s \u{b7} \u{394}47s"),
        "{}",
        cue(60)
    );
}

#[test]
fn a_new_worker_is_a_change_and_a_failed_read_is_not() {
    utc();
    let s = snapshot();
    let mut app = app_for(&s);
    let mut t = later(&s, 5);
    t.fleet.as_mut().unwrap().workers.push(worker(
        "pantry-new-task",
        "pantry",
        "working",
        "starting",
        3,
        t.now,
    ));
    app.observe(&t);
    assert_eq!(app.changed_ago("pantry-new-task", t.now), Some(0));
    // A read that failed leaves no fleet; the rows keep their last change.
    let mut gone = later(&t, 20);
    gone.fleet = None;
    app.observe(&gone);
    assert_eq!(app.changed_ago("pantry-new-task", gone.now), Some(20));
}

/// Values that carry a duration or a count must never be cut, whatever the
/// screen width.
#[test]
fn value_columns_never_truncate_at_common_widths() {
    utc();
    let s = stalled();
    for width in [100u16, 160, 200] {
        let term = draw(&s, &app_for(&s), width, 46);
        let text = term.backend().to_string();
        for (needle, why) in [
            ("2h20m", "a long AGE"),
            ("1h20m", "a long AGE"),
            ("#1234 \u{2713} 12/12", "a four-digit PR with its checks"),
            ("document 1h05m", "a step with its time"),
            ("parked 1h17m", "a parked gate"),
            ("parked 4m", "a parked gate"),
        ] {
            assert!(
                text.contains(needle),
                "{why} ({needle:?}) is cut at {width} columns:\n{text}"
            );
        }
        // No value is ever replaced by an ellipsis: only task, project and
        // free text may be cut, and none of the shown rows needs it here.
        for line in text.lines().filter(|l| {
            ["STATE", "STALE", "GATE", "WORKING", "IDLE", "CAPTAIN"]
                .iter()
                .any(|w| l.contains(w))
        }) {
            for cut in [
                "2h2\u{2026}",
                "1h1\u{2026}",
                "1h0\u{2026}",
                "#1\u{2026}",
                "par\u{2026}",
            ] {
                assert!(!line.contains(cut), "{cut:?} at {width}: {line}");
            }
        }
        let header = row_text(&term, "asking you");
        assert!(
            !header.contains('\u{2026}'),
            "header cut at {width}: {header}"
        );
    }
}

#[test]
fn stalled_roster_100() {
    utc();
    let s = stalled();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 100, 46).backend());
}

#[test]
fn stalled_roster_180() {
    utc();
    let s = stalled();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 180, 44).backend());
}

#[test]
fn stalled_detail_shows_the_parked_gate() {
    utc();
    let s = stalled();
    let mut app = app_for(&s);
    open(&s, &mut app, "bs-p1c-type-pairing");
    let term = draw(&s, &app, 140, 46);
    let text = term.backend().to_string();
    assert!(text.contains("parked at review 1h17m"), "{text}");
    assert!(text.contains("declared wait until 13:20"), "{text}");
}

// ---------------------------------------------------------------------------
// Runner lanes: one lane per runner, its verdict in the panel title, and the
// detail view a selected runner opens.
// ---------------------------------------------------------------------------

/// Four runners: pantry busy and moving with a queue, bookshop idle,
/// millwork reported offline by GitHub, and larder past twice its typical
/// time while still writing output.
fn fleet_of_runners() -> Snapshot {
    let mut s = snapshot();
    let now = s.now;
    let mut millwork = Runner {
        name: "millwork-runner".into(),
        dir: "/srv/actions-runner-millwork".into(),
        repo: Some("acme/millwork".into()),
        scanned_at: Some(now - 3),
        listener_secs: Some(2 * 86_400),
        idle_since: Some(now - 40 * 60),
        ..Default::default()
    };
    let mut larder = pantry_runner(now);
    larder.name = "larder-runner".into();
    larder.dir = "/srv/actions-runner-larder".into();
    larder.repo = Some("acme/larder".into());
    larder.busy_secs = Some(52 * 60);
    larder.unit = None;
    larder.service = None;
    let mut slow = queued_job("Build docs site", release_run(), Some(now - 53 * 60));
    slow.repo = "acme/larder".into();
    slow.status = "in_progress".into();
    slow.runner = Some("larder-runner".into());
    slow.started_at = Some(now - 3 - 52 * 60);
    slow.run.as_mut().unwrap().title = "Larder docs refresh".into();
    slow.run.as_mut().unwrap().pr = Some(41);
    s.jobs.push(slow);
    s.history.insert(
        "acme/larder".into(),
        RepoHistory {
            typical: vec![crowsnest::model::Typical {
                workflow: "CI".into(),
                job: "Build docs site".into(),
                step: None,
                secs: 21 * 60,
                samples: 6,
            }],
            ..Default::default()
        },
    );
    s.gh_runners.insert(
        "acme/millwork".into(),
        RepoRunners {
            read_at: Some(now - 25),
            runners: vec![crowsnest::model::GhRunner {
                name: "millwork-runner".into(),
                status: "offline".into(),
                version: "2.338.2".into(),
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    millwork.runner_log_at = Some(now - 41 * 60);
    s.runners.push(millwork);
    s.runners.push(larder);
    s
}

/// The quiet fleet, but pantry is 24m into its unit tests and the
/// setup-node step has written nothing for 14 minutes.
fn stalled_runner() -> Snapshot {
    let mut s = snapshot();
    let now = s.now;
    let r = &mut s.runners[0];
    r.busy_secs = Some(24 * 60 - 3);
    r.step_output_at = Some(now - 14 * 60);
    r.worker_log_at = Some(now - 6);
    // Its processes have used under a CPU-second since the output stopped:
    // a hung download, not a quiet test.
    r.job_cpu = vec![
        (now - 20 * 60, 41_000),
        (now - 10 * 60, 41_300),
        (now, 41_700),
    ];
    let unit = &mut s.jobs[0];
    unit.started_at = Some(now - 24 * 60);
    unit.steps[3].started_at = Some(now - 23 * 60);
    s
}

/// The same silence, but the job's processes are busy: a quiet test suite.
fn quiet_runner() -> Snapshot {
    let mut s = stalled_runner();
    let now = s.now;
    s.runners[0].job_cpu = vec![
        (now - 20 * 60, 41_000),
        (now - 10 * 60, 201_000),
        (now, 380_000),
    ];
    s
}

#[test]
fn a_quiet_job_whose_processes_work_is_not_stalled() {
    utc();
    let s = quiet_runner();
    let text = draw_light(&s, &app_for(&s), 180, 44);
    assert!(text.contains("RUNNERS \u{2713} all moving"), "{text}");
    assert!(text.contains("quiet 14m, cpu busy"), "{text}");
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "pantry-local-runner");
    let text = draw_light(&s, &app, 180, 44);
    assert!(
        text.contains("quiet 14m, job processes busy (2m59s CPU in 10m)"),
        "{text}"
    );
    assert!(text.contains("quiet, not hung"), "{text}");
}

fn draw_light(snap: &Snapshot, app: &App, w: u16, h: u16) -> String {
    draw(snap, app, w, h).backend().to_string()
}

fn lines_with<'a>(text: &'a str, needle: &str) -> Vec<&'a str> {
    text.lines().filter(|l| l.contains(needle)).collect()
}

#[test]
fn a_busy_runner_shows_its_job_progress_and_queue() {
    utc();
    let s = snapshot();
    let text = draw_light(&s, &app_for(&s), 180, 44);
    assert!(text.contains("RUNNERS \u{2713} all moving"), "{text}");
    let head = lines_with(&text, "\u{25d0} pantry")[0];
    assert!(head.contains("\u{2713} moving \u{b7} online"), "{head}");
    assert!(head.contains("q1 6m"), "{head}");
    assert!(
        text.contains("\u{25d0} Unit + e2e tests #122"),
        "the running job, with its PR:\n{text}"
    );
    assert!(
        text.contains("8m \u{2501}\u{2501}"),
        "elapsed then a bar:\n{text}"
    );
    assert!(text.contains("~40m"), "the typical time:\n{text}");
    assert!(
        text.contains("step 4/9 setup-node 8m \u{b7} out 1s ago"),
        "{text}"
    );
    // The release PR's lint waits its turn, with an estimated start: the
    // unit tests typically end 40m after 14:18:34.
    assert!(
        text.contains("\u{25cb} Lint & typecheck #124") && text.contains("wait 6m \u{2192} 14:58"),
        "{text}"
    );
    // The idle runner says when it last ran, and that GitHub would not say
    // whether it is online.
    let idle = lines_with(&text, "\u{25cb} bookshop")[0];
    assert!(idle.contains("idle \u{b7} online ?"), "{idle}");
}

#[test]
fn the_narrow_panel_keeps_the_verdict_and_the_next_start() {
    utc();
    let s = snapshot();
    let text = draw_light(&s, &app_for(&s), 100, 34);
    assert!(text.contains("RUNNERS \u{2713} moving"), "{text}");
    assert!(text.contains("q1 \u{256e}"), "{text}");
    let lines: Vec<&str> = text.lines().collect();
    let pantry = lines
        .iter()
        .position(|l| l.contains("\u{25d0} pantry"))
        .unwrap();
    assert!(
        lines[pantry].contains("\u{2713} moving 8m/40m"),
        "{}",
        lines[pantry]
    );
    // Its queue sits right under it, never under another runner.
    assert!(
        lines[pantry + 1].contains("\u{2514} Lint wait 6m \u{2192} 14:58"),
        "{}",
        lines[pantry + 1]
    );
    assert!(lines[pantry + 2].contains("\u{25cb} bookshop idle"));
}

#[test]
fn a_silent_runner_is_stalled_in_the_panel_title() {
    utc();
    let s = stalled_runner();
    for (w, h) in [(100u16, 34u16), (180, 44)] {
        let text = draw_light(&s, &app_for(&s), w, h);
        assert!(text.contains("RUNNERS \u{2717} 1 stalled"), "{w}:\n{text}");
        let head = lines_with(&text, "\u{2717} pantry")[0];
        assert!(head.contains("STALLED"), "{head}");
        assert!(text.contains("silent 14m"), "{w}:\n{text}");
    }
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "pantry-local-runner");
    let detail = draw_light(&s, &app, 180, 44);
    assert!(
        detail.contains("silent 14m (limit 10m), job processes idle (400ms CPU in 10m)"),
        "{detail}"
    );
    let wide = draw_light(&s, &app_for(&s), 180, 44);
    assert!(wide.contains("wait 6m blocked"), "{wide}");
    // Stalled runners do not count in the roster's stale count yet.
    assert!(row_text(&draw(&s, &app_for(&s), 180, 44), "asking you").contains("1 asking you"));
    assert!(!row_text(&draw(&s, &app_for(&s), 180, 44), "asking you").contains("stale"));
}

#[test]
fn offline_and_slow_runners_are_called_out() {
    utc();
    let s = fleet_of_runners();
    let text = draw_light(&s, &app_for(&s), 180, 50);
    // A runner that is down is called down, not stalled; a stalled one
    // (see `runner_stalled_180`) still is stalled.
    assert!(text.contains("RUNNERS \u{2717} 1 down"), "{text}");
    assert!(!text.contains("1 stalled"), "{text}");
    let down = lines_with(&text, "millwork")[0];
    assert!(
        down.contains("\u{2717} millwork") && down.contains("DOWN \u{b7} offline"),
        "{down}"
    );
    let slow = lines_with(&text, "\u{25b2} larder")[0];
    assert!(slow.contains("SLOW"), "{slow}");
    assert!(text.contains("52m \u{2501}"), "{text}");
    // Without the offline runner the worst is the slow one.
    let mut s2 = s.clone();
    s2.gh_runners.remove("acme/millwork");
    let text = draw_light(&s2, &app_for(&s2), 180, 50);
    assert!(text.contains("RUNNERS \u{25b2} 1 slow"), "{text}");
}

/// Tab to the runner panel, down to `name`, and Enter its detail.
fn open_runner(s: &Snapshot, app: &mut App, name: &str) {
    let keys = crowsnest::app::runner_keys(s);
    app.apply(Action::Focus, s);
    while s.runners[app.runner_index(&keys).unwrap()].name != name {
        app.apply(Action::Down, s);
    }
    app.apply(Action::Toggle, s);
}

#[test]
fn enter_on_a_runner_opens_its_detail() {
    utc();
    let s = snapshot();
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "pantry-local-runner");
    let text = draw_light(&s, &app, 100, 34);
    for needle in [
        "RUNNER pantry-local-runner \u{b7} acme/pantry",
        "Esc back",
        "VERDICT  \u{2713} moving  Unit is 8m into a job that usually takes 40m",
        "NOW      CI #309 \u{b7} pull_request \u{b7} #122 fix: per-account",
        "Unit + e2e tests   8m of ~40m",
        "\u{25d0} 4 setup-node 8m (typ 10m20s)",
        "5-9 pending",
        "QUEUE    \u{25cb} Lint & typecheck",
        "next to start ~14:58 when Unit ends",
        "RECENT",
        "HEALTH   listener \u{25cf} up 16d",
        "GitHub online   v2.338.2   labels self-hosted Linux X64 pantry",
        "service actions-runner-pantry.service active, 2 restarts",
    ] {
        assert!(text.contains(needle), "{needle:?} missing:\n{text}");
    }
    // Esc goes back to the panel.
    app.apply(Action::Collapse, &s);
    let text = draw_light(&s, &app, 100, 34);
    assert!(!text.contains("Esc back"), "{text}");
    assert!(text.contains("tab  roster"), "{text}");
}

#[test]
fn the_detail_degrades_without_admin_read_or_a_unit() {
    utc();
    let s = snapshot();
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "bookshop-runner");
    let text = draw_light(&s, &app, 100, 34);
    assert!(
        text.contains("VERDICT  \u{25cb} idle  Idle, nothing queued."),
        "{text}"
    );
    assert!(
        text.contains("GitHub online ? (reading runners needs repo admin)"),
        "{text}"
    );
    assert!(text.contains("service not known"), "{text}");
}

#[test]
fn runner_lanes_100() {
    utc();
    let s = fleet_of_runners();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 100, 34).backend());
}

#[test]
fn runner_lanes_180() {
    utc();
    let s = fleet_of_runners();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 180, 50).backend());
}

#[test]
fn runner_stalled_180() {
    utc();
    let s = stalled_runner();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 180, 44).backend());
}

#[test]
fn runner_detail_100() {
    utc();
    let s = snapshot();
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "pantry-local-runner");
    insta::assert_snapshot!(draw(&s, &app, 100, 34).backend());
}

#[test]
fn runner_detail_stalled_180() {
    utc();
    let s = stalled_runner();
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "pantry-local-runner");
    insta::assert_snapshot!(draw(&s, &app, 180, 44).backend());
}

/// An app with `settings`, opened on the options menu at `category` when
/// one is given, and moved to the row labelled `row`.
fn with_settings(
    snap: &Snapshot,
    settings: Settings,
    overrides: Overrides,
    menu: Option<(Category, &str)>,
) -> App {
    let mut app = App::new(settings, overrides);
    app.observe(snap);
    app.config.path = "~/.config/crowsnest/config.toml".into();
    if let Some((category, row)) = menu {
        app.apply(Action::Options, snap);
        while app.menu.as_ref().unwrap().category != category {
            app.apply(Action::Category { next: true }, snap);
        }
        for _ in 0..20 {
            let items = app.menu_items(snap);
            let i = app.menu.as_ref().unwrap().index(&items);
            if i.is_some_and(|i| items[i].label.trim() == row) {
                break;
            }
            app.apply(Action::Down, snap);
        }
    }
    app
}

/// Settings with only `panels` hidden (the runners are shown unless named)
/// and the `usage` entries hidden.
fn hide(panels: &[Panel], usage: &[&str]) -> Settings {
    let mut s = Settings::default();
    s.hidden_panels.clear();
    s.hidden_panels.extend(panels.iter().copied());
    s.hidden_usage.extend(usage.iter().map(|u| u.to_string()));
    s
}

#[test]
fn options_menu_on_panels_100() {
    utc();
    let s = snapshot();
    let app = with_settings(
        &s,
        hide(&[Panel::Runners], &[]),
        Overrides::default(),
        Some((Category::Panels, "runners")),
    );
    insta::assert_snapshot!(draw(&s, &app, 100, 40).backend());
}

#[test]
fn options_menu_on_usage_180() {
    utc();
    let s = snapshot();
    let app = with_settings(
        &s,
        hide(&[], &["copilot/premium_interactions"]),
        Overrides::default(),
        Some((Category::Usage, "premium interactions")),
    );
    insta::assert_snapshot!(draw(&s, &app, 180, 50).backend());
}

/// The options menu over a usage window, at `cols`. It must leave every
/// other panel's text whole: a cell outside the box's border is a border or
/// a space, never the tail of a cut word.
fn options_menu_at(cols: u16, rows: u16) -> String {
    utc();
    let s = snapshot();
    let app = with_settings(
        &s,
        hide(&[], &["copilot/premium_interactions"]),
        Overrides::default(),
        Some((Category::Usage, "premium interactions")),
    );
    let text = draw(&s, &app, cols, rows).backend().to_string();
    let top = text
        .lines()
        .find(|l| l.contains("OPTIONS"))
        .expect("the menu is open");
    let (_, after) = top
        .rsplit_once('\u{256e}')
        .expect("the box's top right corner");
    if let Some(next) = after.chars().next() {
        assert!(
            !next.is_alphanumeric(),
            "text cut at the box edge ({cols} cols): {top}"
        );
    }
    for cut in ["laude ", "opilot ", "nswer these"] {
        for line in text.lines() {
            if let Some((before, _)) = line.split_once(cut) {
                assert!(
                    !before.ends_with('\u{256e}') && !before.ends_with('\u{2502}'),
                    "{cols} cols: {line}"
                );
            }
        }
    }
    assert!(
        text.contains("Only the premium interactions window of copilot."),
        "{text}"
    );
    text
}

#[test]
fn options_menu_clears_the_side_panels_at_100() {
    insta::assert_snapshot!(options_menu_at(100, 40));
}

#[test]
fn options_menu_clears_the_side_panels_at_140() {
    insta::assert_snapshot!(options_menu_at(140, 44));
}

#[test]
fn options_menu_clears_the_side_panels_at_180() {
    insta::assert_snapshot!(options_menu_at(180, 50));
}

#[test]
fn options_menu_clears_the_side_panels_at_220() {
    insta::assert_snapshot!(options_menu_at(220, 50));
}

#[test]
fn options_menu_shows_flags_as_locked() {
    utc();
    let s = snapshot();
    let mut o = Overrides::default();
    o.set(Setting::StaleMinutes, 45);
    let app = with_settings(
        &s,
        hide(&[], &[]),
        o,
        Some((Category::Thresholds, "stale after")),
    );
    let term = draw(&s, &app, 100, 40);
    let row = row_text(&term, "stale after");
    assert!(row.contains("set by --stale-minutes"), "{row}");
    assert!(
        row.contains("45 min") && !row.contains("\u{25c2} 45"),
        "{row}"
    );
    let about = term.backend().to_string();
    assert!(about.contains("keeps 30 min."), "{about}");
}

#[test]
fn a_hidden_provider_leaves_the_usage_panel() {
    utc();
    let s = snapshot();
    let app = with_settings(&s, hide(&[], &["copilot"]), Overrides::default(), None);
    let term = draw(&s, &app, 100, 34);
    let text = term.backend().to_string();
    assert!(!text.contains("copilot"), "{text}");
    assert!(row_text(&term, "USAGE").contains("3 hidden"));
    assert!(
        row_text(&term, "session").contains("41%"),
        "one provider left: no name"
    );
    insta::assert_snapshot!(term.backend());
}

#[test]
fn panels_hidden_100() {
    utc();
    let s = snapshot();
    let app = with_settings(
        &s,
        hide(&[Panel::Runners], &["copilot/premium_interactions"]),
        Overrides::default(),
        None,
    );
    insta::assert_snapshot!(draw(&s, &app, 100, 34).backend());
}

#[test]
fn panels_hidden_180() {
    utc();
    let s = snapshot();
    let app = with_settings(
        &s,
        hide(&[Panel::Runners, Panel::Host], &[]),
        Overrides::default(),
        None,
    );
    insta::assert_snapshot!(draw(&s, &app, 180, 44).backend());
}

#[test]
fn roster_hidden_180_puts_lists_left_and_gauges_right() {
    utc();
    let s = snapshot();
    let app = with_settings(&s, hide(&[Panel::Roster], &[]), Overrides::default(), None);
    insta::assert_snapshot!(draw(&s, &app, 180, 44).backend());
}

#[test]
fn roster_hidden_100_stacks_the_panels() {
    utc();
    let s = snapshot();
    let app = with_settings(&s, hide(&[Panel::Roster], &[]), Overrides::default(), None);
    let term = draw(&s, &app, 100, 34);
    let text = term.backend().to_string();
    assert!(
        text.contains("HELD CALLS 8"),
        "the held calls get room: {text}"
    );
    insta::assert_snapshot!(term.backend());
}

#[test]
fn a_hidden_roster_leaves_its_keys_out_of_the_footer() {
    utc();
    let s = fleet_of_runners();
    let footer = |app: &App| {
        let text = draw(&s, app, 180, 44).backend().to_string();
        text.lines().last().unwrap().to_string()
    };
    let shown = with_settings(&s, hide(&[], &[]), Overrides::default(), None);
    let f = footer(&shown);
    assert!(
        f.contains(" select ") && f.contains(" tab ") && f.contains(" filter "),
        "{f}"
    );

    // The runners have the keys; there is no roster to filter or Tab to.
    let mut app = with_settings(&s, hide(&[Panel::Roster], &[]), Overrides::default(), None);
    let f = footer(&app);
    assert!(f.contains(" runner ") && f.contains(" detail "), "{f}");
    for gone in [" select ", " filter ", " tab ", " roster ", " esc "] {
        assert!(!f.contains(gone), "{gone:?} in {f}");
    }
    assert!(f.contains(" o ") && f.contains(" options "), "{f}");
    app.apply(Action::Toggle, &s);
    let f = footer(&app);
    assert!(
        f.contains(" esc ") && f.contains(" back "),
        "the detail closes: {f}"
    );

    // Both hidden: only the keys that work anywhere.
    let app = with_settings(
        &s,
        hide(&[Panel::Roster, Panel::Runners], &[]),
        Overrides::default(),
        None,
    );
    let f = footer(&app);
    for gone in [" select ", " runner ", " detail ", " filter ", " tab "] {
        assert!(!f.contains(gone), "{gone:?} in {f}");
    }
    assert!(
        f.contains(" refresh ") && f.contains(" options ") && f.contains(" quit "),
        "{f}"
    );
}

#[test]
fn only_the_roster() {
    utc();
    let s = snapshot();
    let all_but_roster = hide(
        &[Panel::Runners, Panel::Host, Panel::Usage, Panel::Held],
        &[],
    );
    for w in [100, 180] {
        let app = with_settings(&s, all_but_roster.clone(), Overrides::default(), None);
        let term = draw(&s, &app, w, 34);
        let text = term.backend().to_string();
        assert!(!text.contains("HOST"), "{text}");
        let top = row_text(&term, "Workers firstmate");
        assert!(
            top.ends_with("\u{256e}\""),
            "the roster spans the screen: {top}"
        );
        // The runners are hidden by default, which is not news.
        assert!(row_text(&term, "hidden").contains("hidden ³host ⁴usage ⁵held"));
    }
}

#[test]
fn every_panel_hidden_says_how_to_get_one_back() {
    utc();
    let s = snapshot();
    let app = with_settings(&s, hide(&Panel::ALL, &[]), Overrides::default(), None);
    let term = draw(&s, &app, 100, 34);
    row_text(
        &term,
        "every panel is hidden: press 1-5 to show one, or o for options",
    );
}

#[test]
fn config_problems_show_in_the_footer() {
    utc();
    let s = snapshot();
    let mut app = with_settings(&s, hide(&[], &[]), Overrides::default(), None);
    app.config.problems = vec![
        "unknown key display.theme".into(),
        "refresh.fleet_seconds must be a whole number from 10 to 3600".into(),
    ];
    let footer = |app: &App| {
        let term = draw(&s, app, 180, 44);
        let text = term.backend().to_string();
        text.lines().last().unwrap().to_string()
    };
    let f = footer(&app);
    assert!(
        f.contains("! config: unknown key display.theme (+1 more)"),
        "{f}"
    );
    let narrow = draw(&s, &app, 100, 34).backend().to_string();
    let f = narrow.lines().last().unwrap();
    assert!(
        f.contains("! config: unknown key display.theme (+1 more)"),
        "100 columns: {f}"
    );
    // A problem too long for the footer is cut; the count after it stays.
    app.config.problems = vec![
        "unknown key thresholds.fleet_seconds".into(),
        "unknown key display.theme".into(),
    ];
    let narrow = draw(&s, &app, 100, 34).backend().to_string();
    let f = narrow.lines().last().unwrap();
    assert!(
        f.contains("! config: unknown key thresholds.fleet_\u{2026} (+1 more)"),
        "100 columns: {f}"
    );
    assert!(f.contains(" ?  help  q  quit "), "100 columns: {f}");
    app.config
        .problems
        .push("refresh.fleet_seconds must be a whole number from 10 to 3600".into());
    // Help lists every problem in full.
    app.help = true;
    let text = draw(&s, &app, 100, 34).backend().to_string();
    assert!(text.contains("config.toml entries ignored:"), "{text}");
    assert!(
        text.contains("refresh.fleet_seconds must be a whole number from 10 to 3600"),
        "{text}"
    );
    app.help = false;
    app.config.saved = Some((s.now, Some("cannot save /x/config.toml: read-only".into())));
    let f = footer(&app);
    assert!(f.contains("! not saved: cannot save"), "{f}");
}

#[test]
fn a_config_problem_leaves_room_for_quit_and_the_freshness_markers() {
    utc();
    let s = snapshot();
    let problems = || -> Vec<String> {
        vec![
            "unknown key thresholds.fleet_seconds".into(),
            "unknown key display.theme".into(),
        ]
    };
    let footer = |app: &App| {
        let text = draw(&s, app, 100, 34).backend().to_string();
        text.lines().last().unwrap().to_string()
    };
    let check = |f: &str| {
        assert!(f.contains(" ?  help  q  quit "), "{f}");
        assert!(f.ends_with("nm 9s gh 25s quota 2m \""), "{f}");
    };

    // The list of hidden panels gives way to the note.
    let mut app = with_settings(
        &s,
        hide(
            &[
                Panel::Roster,
                Panel::Runners,
                Panel::Host,
                Panel::Usage,
                Panel::Held,
            ],
            &[],
        ),
        Overrides::default(),
        None,
    );
    app.config.problems = problems();
    let f = draw(&s, &app, 96, 34).backend().to_string();
    let f = f.lines().last().unwrap();
    check(f);
    assert!(f.contains("! config: unknown key thresholds"), "{f}");
    assert!(f.contains("(+1 more)"), "{f}");

    let mut app = with_settings(
        &s,
        hide(&[Panel::Runners, Panel::Host], &[]),
        Overrides::default(),
        None,
    );
    app.config.problems = problems();
    app.filter = crowsnest::app::Filter::NeedsYou;
    app.paused = true;
    let f = footer(&app);
    check(&f);
    assert!(
        f.contains("filter: needs you") && f.contains("PAUSED"),
        "{f}"
    );
    assert!(
        f.contains("! config: unknown") && f.contains("(+1 more)"),
        "{f}"
    );

    // A failed save from a panel hotkey is never crowded out: "? help"
    // gives way to it.
    app.config.saved = Some((s.now, Some("cannot save /x/config.toml: read-only".into())));
    for width in [100, 80] {
        let f = draw(&s, &app, width, 34).backend().to_string();
        let f = f.lines().last().unwrap();
        assert!(f.contains("! not saved") && f.contains(" q  quit "), "{f}");
        assert!(f.ends_with("nm 9s gh 25s quota 2m \""), "{f}");
    }

    // With the runners focused, "esc back" gives way too.
    let r = fleet_of_runners();
    let mut app = with_settings(&r, hide(&[], &[]), Overrides::default(), None);
    app.apply(Action::Focus, &r);
    assert!(app.runners_focused(&r));
    app.filter = crowsnest::app::Filter::NeedsYou;
    app.paused = true;
    app.config.saved = Some((r.now, Some("cannot save /x/config.toml: read-only".into())));
    let f = draw(&r, &app, 80, 34).backend().to_string();
    let f = f.lines().last().unwrap();
    assert!(f.contains("! not saved") && f.contains(" q  quit "), "{f}");

    let mut app = with_settings(
        &s,
        hide(&[Panel::Runners, Panel::Host], &[]),
        Overrides::default(),
        None,
    );
    app.config.saved = Some((s.now, Some("cannot save /x/config.toml: read-only".into())));
    let f = footer(&app);
    check(&f);
    assert!(f.contains("! not saved: cannot save"), "{f}");
}

#[test]
fn the_menu_never_panics_and_says_when_it_has_no_room() {
    utc();
    let s = snapshot();
    let mut items_long = s.clone();
    // More usage windows than the box has rows for: the selection scrolls.
    for i in 0..30 {
        items_long.quota.push(QuotaWindow {
            provider: "extra".into(),
            id: format!("w{i}"),
            label: format!("window {i}"),
            ..Default::default()
        });
    }
    let mut app = with_settings(
        &items_long,
        hide(&Panel::ALL, &[]),
        Overrides::default(),
        Some((Category::Usage, "")),
    );
    app.apply(Action::Bottom, &items_long);
    for (w, h) in [
        (180, 50),
        (100, 40),
        (60, 20),
        (49, 16),
        (40, 12),
        (20, 6),
        (8, 3),
        (1, 1),
    ] {
        let term = draw(&items_long, &app, w, h);
        let text = term.backend().to_string();
        if w >= 60 {
            assert!(
                text.contains("window 29"),
                "{w}x{h} scrolls to the selection:\n{text}"
            );
        } else if w >= 40 {
            assert!(text.contains("larger"), "{w}x{h}:\n{text}");
        }
    }
    let ascii = {
        let mut term = Terminal::new(TestBackend::new(100, 40)).unwrap();
        let view = View {
            snap: &s,
            app: &with_settings(
                &s,
                hide(&[], &[]),
                Overrides::default(),
                Some((Category::Panels, "host")),
            ),
            theme: Theme::new(false, true),
        };
        term.draw(|f| ui::draw(f, &view, "deckhand")).unwrap();
        term.backend().to_string()
    };
    let odd: String = ascii.chars().filter(|c| !c.is_ascii()).collect();
    assert!(odd.is_empty(), "--ascii drew {odd:?}");
    assert!(ascii.contains("| > 3 host"), "{ascii}");
}

/// The quiet fleet, but firstmate has already reported pantry-tour-followups
/// done while its pipeline is still waiting on CI.
fn done_with_live_ci() -> Snapshot {
    let mut s = snapshot();
    let w = s
        .fleet
        .as_mut()
        .unwrap()
        .workers
        .iter_mut()
        .find(|w| w.id == "pantry-tour-followups")
        .unwrap();
    w.fm_state = "done".into();
    w.open_decisions.clear();
    if let Some(e) = w.last_event.as_mut() {
        e.state = "done".into();
        e.note = "PR https://github.com/acme/pantry/pull/122 checks green".into();
    }
    s
}

/// A host read where the disk list failed, keeping the last good values.
fn host_read_failed() -> Snapshot {
    let mut s = snapshot();
    s.fresh.get_mut("host").unwrap().error =
        Some("disks: cannot list mounts: Permission denied".into());
    s
}

/// A runner read where the root cannot be listed and nothing was found.
fn runner_read_failed() -> Snapshot {
    let mut s = snapshot();
    s.runners.clear();
    s.jobs.clear();
    s.gh_runners.clear();
    s.history.clear();
    s.fresh.get_mut("runners").unwrap().error = Some("Permission denied: /srv/runners".into());
    s
}

/// A runner read whose root sits deep enough to fill a narrow panel's row.
fn runner_read_failed_long_path() -> Snapshot {
    let mut s = runner_read_failed();
    s.fresh.get_mut("runners").unwrap().error =
        Some("Permission denied: /home/pantry/ci/self-hosted/actions-runners-locked".into());
    s
}

#[test]
fn a_reported_done_with_a_running_pipeline_shows_the_step_not_done() {
    utc();
    let s = done_with_live_ci();
    let rows = all_rows(&s, &th());
    let row = rows
        .iter()
        .find(|r| r.worker.id == "pantry-tour-followups")
        .unwrap();
    assert_eq!(row.state, WorkerState::Working);
    let text = draw(&s, &app_for(&s), 180, 44).backend().to_string();
    let line = row_text(&draw(&s, &app_for(&s), 180, 44), "Pantry: guided-tour");
    assert!(line.contains("ci"), "{line}");
    assert!(!line.contains("DONE"), "{line}");
    assert!(!text.contains("1 done"), "{text}");
}

#[test]
fn a_finished_pipeline_leaves_a_reported_done_done() {
    utc();
    let mut s = done_with_live_ci();
    s.pipelines.get_mut("pantry-tour-followups").unwrap().status = "completed".into();
    let rows = all_rows(&s, &th());
    let row = rows
        .iter()
        .find(|r| r.worker.id == "pantry-tour-followups")
        .unwrap();
    assert_eq!(row.state, WorkerState::Done);
}

#[test]
fn done_with_live_ci_100() {
    utc();
    let s = done_with_live_ci();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 100, 34).backend());
}

#[test]
fn done_with_live_ci_180() {
    utc();
    let s = done_with_live_ci();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 180, 44).backend());
}

#[test]
fn a_failed_host_read_is_shown_in_the_panel_and_the_footer() {
    utc();
    let s = host_read_failed();
    for (w, h) in [(100, 34), (180, 44)] {
        let text = draw(&s, &app_for(&s), w, h).backend().to_string();
        assert!(text.contains("! host: disks: cannot list"), "{w}:\n{text}");
        assert!(text.contains("host !"), "{w}:\n{text}");
        // The last good values stay up.
        assert!(text.contains("3.42"), "{w}:\n{text}");
    }
}

#[test]
fn a_failed_runner_read_is_shown_in_the_panel_and_the_footer() {
    utc();
    let s = runner_read_failed();
    for (w, h) in [(100, 34), (180, 44)] {
        let text = draw(&s, &app_for(&s), w, h).backend().to_string();
        assert!(
            text.contains("! runners: Permission denied:") && text.contains("/srv/runners"),
            "{w}:\n{text}"
        );
        assert!(text.contains("runners !"), "{w}:\n{text}");
        assert!(!text.contains("no self-hosted runners found"), "{text}");
    }
}

#[test]
fn a_long_runner_root_keeps_the_reason_and_the_end_of_the_path() {
    utc();
    let s = runner_read_failed_long_path();
    let text = draw(&s, &app_for(&s), 100, 34).backend().to_string();
    assert!(text.contains("Permission denied"), "{text}");
    assert!(text.contains("\u{2026}/actions-runners-locked"), "{text}");
}

#[test]
fn a_runner_warning_uses_the_rows_the_panel_has_free() {
    utc();
    let mut s = runner_read_failed();
    s.fresh.get_mut("runners").unwrap().error = Some(
        "Permission denied: /srv/runners; not a runner file: /srv/runners/actions-runner-2/.runner"
            .into(),
    );
    let text = draw(&s, &app_for(&s), 100, 34).backend().to_string();
    // Past two rows: the second error's reason and the end of its path.
    assert!(text.contains("not a runner"), "{text}");
    assert!(text.contains("/.runner"), "{text}");
}

#[test]
fn runner_read_failed_long_path_100() {
    utc();
    let s = runner_read_failed_long_path();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 100, 34).backend());
}

#[test]
fn host_read_failed_100() {
    utc();
    let s = host_read_failed();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 100, 34).backend());
}

#[test]
fn host_read_failed_180() {
    utc();
    let s = host_read_failed();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 180, 44).backend());
}

#[test]
fn runner_read_failed_100() {
    utc();
    let s = runner_read_failed();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 100, 34).backend());
}

#[test]
fn runner_read_failed_180() {
    utc();
    let s = runner_read_failed();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 180, 44).backend());
}

/// No runner found, and what discovery looked at.
fn no_runners(search: RunnerSearch) -> Snapshot {
    let mut s = snapshot();
    s.runners.clear();
    s.jobs.clear();
    s.gh_runners.clear();
    s.history.clear();
    s.runner_search = Some(search);
    s
}

fn looked_in_home() -> RunnerSearch {
    RunnerSearch {
        processes: true,
        roots: vec!["/home/crew".into()],
        names: vec!["actions-runner*".into()],
        ..Default::default()
    }
}

fn crew_app(s: &Snapshot) -> App {
    let mut app = app_for(s);
    app.home = Some("/home/crew".into());
    app
}

#[test]
fn an_empty_runner_panel_names_where_it_looked_100() {
    utc();
    let s = no_runners(looked_in_home());
    insta::assert_snapshot!(draw(&s, &crew_app(&s), 100, 34).backend());
}

#[test]
fn an_empty_runner_panel_names_where_it_looked_180() {
    utc();
    let s = no_runners(RunnerSearch {
        roots: vec!["/home/crew".into(), "/srv/runners".into()],
        names: vec!["actions-runner*".into(), "gh-*".into()],
        pinned: 1,
        ..looked_in_home()
    });
    insta::assert_snapshot!(draw(&s, &crew_app(&s), 180, 50).backend());
}

#[test]
fn the_empty_state_says_only_what_discovery_did() {
    utc();
    let text = |search: RunnerSearch| {
        let s = no_runners(search);
        draw_light(&s, &crew_app(&s), 180, 50)
    };
    // Before the first read there is nothing to say yet.
    let mut s = no_runners(looked_in_home());
    s.runner_search = None;
    let t = draw_light(&s, &crew_app(&s), 180, 50);
    assert!(t.contains("no self-hosted runners found"), "{t}");
    assert!(!t.contains("looked at"), "{t}");

    let t = text(looked_in_home());
    for needle in [
        "no self-hosted runners found",
        "looked at:",
        "\u{b7} listeners: none running",
        "\u{b7} ~ for actions-runner*",
        "o > runners to change",
    ] {
        assert!(t.contains(needle), "{needle:?}:\n{t}");
    }
    // Processes switched off: it says so rather than claiming a look.
    let t = text(RunnerSearch {
        processes: false,
        ..looked_in_home()
    });
    assert!(t.contains("\u{b7} listeners: off"), "{t}");
    // Listeners were there but none had a runner folder above it.
    let t = text(RunnerSearch {
        listeners: 2,
        unlocated: 2,
        ..looked_in_home()
    });
    assert!(t.contains("\u{b7} 2 listeners, no .runner"), "{t}");
    // Folders outside the home keep their path; no folder says so.
    let t = text(RunnerSearch {
        roots: vec!["/srv/runners".into()],
        names: vec!["ci-*".into()],
        ..looked_in_home()
    });
    assert!(t.contains("\u{b7} /srv/runners for ci-*"), "{t}");
    let t = text(RunnerSearch {
        roots: vec![],
        ..looked_in_home()
    });
    assert!(t.contains("\u{b7} no folder to search"), "{t}");
    // With runners, the panel is not the empty state.
    let s = snapshot();
    let t = draw_light(&s, &crew_app(&s), 180, 50);
    assert!(!t.contains("looked at"), "{t}");
}

/// Settings with every `[runners]` list filled.
fn runner_settings() -> Settings {
    let mut s = Settings::default();
    s.runners.roots = vec!["~/ci".into(), "/srv/runners".into()];
    s.runners.names = vec!["actions-runner*".into(), "gh-*".into()];
    s.runners.units.insert(
        "~/ci/actions-runner-app".into(),
        "actions-runner-app.service".into(),
    );
    s
}

#[test]
fn options_menu_runners_100() {
    utc();
    let s = snapshot();
    let app = with_settings(
        &s,
        runner_settings(),
        Overrides::default(),
        Some((Category::Runners, "from processes")),
    );
    insta::assert_snapshot!(draw(&s, &app, 100, 40).backend());
}

#[test]
fn options_menu_runners_180() {
    utc();
    let s = snapshot();
    let mut o = Overrides::default();
    o.runner_roots.push("/flag/runners".into());
    let app = with_settings(
        &s,
        hide(&[], &[]),
        o,
        Some((Category::Runners, "add folder")),
    );
    insta::assert_snapshot!(draw(&s, &app, 180, 50).backend());
}

#[test]
fn typing_a_runner_entry_shows_the_prompt_and_what_is_wrong() {
    utc();
    let s = snapshot();
    let mut app = with_settings(
        &s,
        runner_settings(),
        Overrides::default(),
        Some((Category::Runners, "add unit")),
    );
    app.apply(Action::Change { up: true }, &s);
    for c in "~/ci/a=".chars() {
        app.apply(Action::Type(c), &s);
    }
    let t = draw_light(&s, &app, 100, 40);
    for needle in ["DIR=UNIT: ~/ci/a=\u{258f}", "enter  add", "esc  cancel"] {
        assert!(t.contains(needle), "{needle:?}:\n{t}");
    }
    assert!(
        t.contains("A runner directory and its systemd unit"),
        "the line under the prompt says what it takes:\n{t}"
    );
    assert!(!t.contains("option  \u{2190}\u{2192}"), "{t}");
    app.apply(Action::Commit, &s);
    let t = draw_light(&s, &app, 100, 40);
    assert!(t.contains("that is not a systemd unit name"), "{t}");
    insta::assert_snapshot!(draw(&s, &app, 100, 40).backend());
}

#[test]
fn a_long_entry_keeps_its_end_in_view() {
    utc();
    let s = snapshot();
    let mut app = with_settings(
        &s,
        hide(&[], &[]),
        Overrides::default(),
        Some((Category::Runners, "add folder")),
    );
    app.apply(Action::Change { up: true }, &s);
    for c in "/srv/a-very-long-folder-name/that/keeps/going/and-going/until/the-end-of-it".chars() {
        app.apply(Action::Type(c), &s);
    }
    let t = draw_light(&s, &app, 100, 40);
    assert!(t.contains("until/the-end-of-it\u{258f}"), "{t}");
    assert!(t.contains("\u{2026}"), "{t}");
}

/// The recorded usage, but the claude week is `left`% left, `ahead` of its
/// clock, and quota-axi projects it runs out at `out`.
fn ahead_week_with(left: u32, out: &str) -> Snapshot {
    let mut s = snapshot();
    let json = fixture("quota.json")
        .replacen(
            "\"percentRemaining\": 65,\n          \"pace\": {\n            \"status\": \"behind\",",
            &format!("\"percentRemaining\": {left},\n          \"pace\": {{\n            \"status\": \"ahead\","),
            1,
        )
        .replacen("2026-11-22T06:11:43.000Z", out, 1);
    s.quota = quota::parse(&json).unwrap();
    s
}

/// 86% of the week spent with 21% of its time left: spent faster than its
/// clock, it runs out before it resets.
fn ahead_week() -> Snapshot {
    ahead_week_with(14, "2026-11-20T12:18:42.000Z")
}

#[test]
fn a_window_spent_faster_than_its_clock_says_when_it_runs_out() {
    utc();
    let s = ahead_week();
    let wide = draw_light(&s, &app_for(&s), 180, 50);
    let week = lines_with(&wide, "claude week");
    assert!(
        week[0].contains("\u{2500}  86%\u{25b2}  out Fri 12:18"),
        "{wide}"
    );
    // Windows on or under pace keep their reset time, in the same column.
    assert!(
        lines_with(&wide, "claude session")[0].contains(" 41%   \u{21bb} 15:20"),
        "{wide}"
    );
    let narrow = draw_light(&s, &app_for(&s), 100, 34);
    assert!(
        lines_with(&narrow, "claude week")[0].contains("86%\u{25b2}"),
        "{narrow}"
    );
    insta::assert_snapshot!(draw(&s, &app_for(&s), 180, 50).backend());
}

#[test]
fn usage_bars_tick_where_an_even_pace_would_be() {
    utc();
    let s = snapshot();
    let full = "\u{2501}";
    let empty = "\u{2500}";
    let tick = "\u{2502}";
    // The side panels' width: 6 cells. The session is 87% through its
    // time with 41% used, the week 79% through.
    let narrow = draw_light(&s, &app_for(&s), 100, 34);
    let session = format!("{}{}{tick}  41%", full.repeat(2), empty.repeat(3));
    assert!(
        lines_with(&narrow, "claude session")[0].contains(&session),
        "{narrow}"
    );
    // With the roster hidden the panel has room for 12 cells, and the labels
    // and reset times keep theirs.
    let roomy = with_settings(&s, hide(&[Panel::Roster], &[]), Overrides::default(), None);
    let term = draw(&s, &roomy, 180, 44);
    let wide = term.backend().to_string();
    let session = format!(
        "claude session           {}{}{tick}{empty}  41%  \u{21bb} 15:20",
        full.repeat(5),
        empty.repeat(5)
    );
    assert!(
        lines_with(&wide, "claude session")[0].contains(&session),
        "{wide}"
    );
    // Copilot gives no time for its windows: no tick.
    assert!(
        lines_with(&wide, "copilot chat")[0].contains(&format!("{}   0%", empty.repeat(12))),
        "{wide}"
    );
    // The tick has a colour of its own, one per claude window.
    let buf = term.backend().buffer();
    let ticks = (0..buf.area.height)
        .flat_map(|y| (0..buf.area.width).map(move |x| &buf[(x, y)]))
        .filter(|c| {
            c.symbol() == tick && c.fg == Color::Cyan && c.modifier.contains(Modifier::BOLD)
        })
        .count();
    assert_eq!(ticks, 3, "{wide}");
    // Turned off, the bars are as before.
    let mut off = hide(&[Panel::Roster], &[]);
    off.usage_target = false;
    let plain = draw_light(
        &s,
        &with_settings(&s, off, Overrides::default(), None),
        180,
        44,
    );
    let session = format!("{}{}  41%", full.repeat(5), empty.repeat(7));
    assert!(
        lines_with(&plain, "claude session")[0].contains(&session),
        "{plain}"
    );
}

#[test]
fn the_usage_options_keep_the_target_row_without_windows() {
    utc();
    let mut s = snapshot();
    s.quota.clear();
    let app = with_settings(
        &s,
        Settings::default(),
        Overrides::default(),
        Some((Category::Usage, "target")),
    );
    let text = draw_light(&s, &app, 180, 50);
    let target = lines_with(&text, " target ");
    assert!(target[0].contains("\u{25c2} on "), "{text}");
    assert!(text.contains("no usage windows reported yet"), "{text}");
}

#[test]
fn a_run_out_projected_from_little_use_is_shown_to_the_hour() {
    utc();
    // 4% of the week used: whole percents make the minutes meaningless.
    let s = ahead_week_with(96, "2026-11-20T11:49:00.000Z");
    let wide = draw_light(&s, &app_for(&s), 180, 50);
    assert!(
        lines_with(&wide, "claude week")[0].contains("\u{2500}   4%\u{25b2}  out ~Fri 12:00"),
        "{wide}"
    );
    // 20% used is no longer coarse.
    let s = ahead_week_with(80, "2026-11-20T11:49:00.000Z");
    let wide = draw_light(&s, &app_for(&s), 180, 50);
    assert!(
        lines_with(&wide, "claude week")[0].contains("out Fri 11:49"),
        "{wide}"
    );
}

/// The runners fleet while GitHub refuses for rate limit: the limit was
/// reached 4 minutes ago and resets in 21.
fn rate_limited() -> Snapshot {
    let mut s = fleet_of_runners();
    let now = s.now;
    s.gh_budget.core = crowsnest::model::RateLimit {
        limit: 5000,
        remaining: 0,
        reset_at: now + 21 * 60,
        read_at: Some(now - 4 * 60),
        paused_until: Some(now + 21 * 60),
    };
    s.jobs_read_at = Some(now - 4 * 60 - 25);
    s
}

#[test]
fn a_rate_limit_pause_says_until_when_and_how_old_the_queue_is() {
    utc();
    let s = rate_limited();
    let wide = draw_light(&s, &app_for(&s), 180, 50);
    assert!(
        wide.contains("\u{25b2} GitHub limit: resumes 14:48, data 4m old"),
        "{wide}"
    );
    assert!(wide.contains("gh limit \u{2192} 14:48"), "{wide}");
    assert!(!wide.contains("gh !"), "{wide}");
    let narrow = draw_light(&s, &app_for(&s), 100, 34);
    assert!(
        narrow.contains("\u{25b2} GitHub limit, resumes 14:48"),
        "{narrow}"
    );
    // Once the reset passes, both go.
    let mut after = s.clone();
    after.now += 22 * 60;
    let text = draw_light(&after, &app_for(&after), 180, 50);
    assert!(!text.contains("GitHub limit"), "{text}");
    assert!(!text.contains("gh limit"), "{text}");
}

#[test]
fn rate_limited_100() {
    utc();
    let s = rate_limited();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 100, 34).backend());
}

#[test]
fn rate_limited_180() {
    utc();
    let s = rate_limited();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 180, 50).backend());
}

#[test]
fn a_low_budget_is_shown_in_the_footer() {
    utc();
    let mut s = fleet_of_runners();
    s.gh_budget.core = crowsnest::model::RateLimit {
        limit: 5000,
        remaining: 380,
        reset_at: s.now + 900,
        ..Default::default()
    };
    let text = draw_light(&s, &app_for(&s), 180, 50);
    assert!(text.contains("gh 7% left 25s"), "{text}");
    // The age stays beside the chip when the footer is narrow too.
    let narrow = draw_light(&s, &app_for(&s), 100, 34);
    assert!(narrow.contains("gh 7% left 25s"), "{narrow}");
    s.gh_budget.core.remaining = 600;
    let text = draw_light(&s, &app_for(&s), 180, 50);
    assert!(!text.contains("% left"), "{text}");
    assert!(text.contains("gh 25s"), "{text}");
}

/// SIMULATED: the budget is low, so the gh tier waits 14 minutes between
/// reads instead of the configured 60 s.
fn slowed() -> Snapshot {
    let mut s = fleet_of_runners();
    let now = s.now;
    s.gh_budget.core = crowsnest::model::RateLimit {
        limit: 5000,
        remaining: 380,
        reset_at: now + 3000,
        ..Default::default()
    };
    s.gh_budget.slowed = Some(crowsnest::model::Slowed {
        every: 14 * 60,
        next_at: now + 10 * 60,
    });
    s.jobs_read_at = Some(now - 4 * 60 - 25);
    s.fresh.get_mut("gh").unwrap().ok_at = Some(now - 4 * 60 - 25);
    s
}

#[test]
fn slowed_reads_say_when_the_next_is_due_and_how_old_the_queue_is() {
    utc();
    let s = slowed();
    let wide = draw_light(&s, &app_for(&s), 180, 50);
    assert!(
        wide.contains("\u{25b2} GitHub reads slowed: next 14:37, data 4m old"),
        "{wide}"
    );
    assert!(wide.contains("gh 7% left 4m"), "{wide}");
    let narrow = draw_light(&s, &app_for(&s), 100, 34);
    assert!(narrow.contains("GitHub slowed, next 14:37"), "{narrow}");
    assert!(narrow.contains("gh 7% left 4m"), "{narrow}");
    // Once the next read is due the row is gone, and a pause says its own.
    let mut due = s.clone();
    due.gh_budget.slowed.as_mut().unwrap().next_at = due.now - 1;
    assert!(!draw_light(&due, &app_for(&due), 180, 50).contains("reads slowed"));
    let mut off = s.clone();
    off.gh_budget.slowed = None;
    assert!(!draw_light(&off, &app_for(&off), 180, 50).contains("reads slowed"));
    let mut paused = rate_limited();
    paused.gh_budget.slowed = s.gh_budget.slowed;
    let text = draw_light(&paused, &app_for(&paused), 180, 50);
    assert!(text.contains("GitHub limit: resumes"), "{text}");
    assert!(!text.contains("reads slowed"), "{text}");
}

#[test]
fn slowed_100() {
    utc();
    let s = slowed();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 100, 34).backend());
}

#[test]
fn slowed_180() {
    utc();
    let s = slowed();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 180, 50).backend());
}

#[test]
fn a_failed_gh_read_is_not_hidden_by_the_budget_chip() {
    utc();
    let mut s = fleet_of_runners();
    s.gh_budget.core = crowsnest::model::RateLimit {
        limit: 5000,
        remaining: 380,
        reset_at: s.now + 900,
        ..Default::default()
    };
    s.fresh.get_mut("gh").unwrap().error = Some("gh: HTTP 401: Bad credentials".into());
    let text = draw_light(&s, &app_for(&s), 180, 50);
    assert!(text.contains("gh !"), "{text}");
    assert!(!text.contains("% left"), "{text}");
    let mut s = rate_limited();
    s.fresh.get_mut("gh").unwrap().error = Some("gh: HTTP 502".into());
    let text = draw_light(&s, &app_for(&s), 180, 50);
    assert!(text.contains("gh !"), "{text}");
    assert!(!text.contains("gh limit"), "{text}");
}

#[test]
fn runs_past_one_page_are_disclosed() {
    utc();
    let mut s = snapshot();
    s.gh_budget.runs_unread.insert("acme/pantry".into(), 3);
    let wide = draw_light(&s, &app_for(&s), 180, 50);
    assert!(wide.contains("queue 1 +3 runs unread"), "{wide}");
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "pantry-local-runner");
    let detail = draw_light(&s, &app, 180, 44);
    assert!(
        detail.contains(
            "+3 more active runs not read: of the queued runs and of the running runs, only the 100 newest and the 100 oldest are read"
        ),
        "{detail}"
    );
    // Jobs past a run's first page are counted the same way, and the
    // sentence is whole at a narrow width too.
    s.gh_budget.jobs_unread.insert("acme/pantry".into(), 1);
    let wide = draw_light(&s, &app_for(&s), 180, 50);
    assert!(wide.contains("+3 runs, 1 job unread"), "{wide}");
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "pantry-local-runner");
    let narrow = draw_light(&s, &app, 100, 44);
    let flat = narrow
        .replace(['\u{2502}', '"'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        flat.contains("only the 100 newest and the 100 oldest are read"),
        "{narrow}"
    );
    assert!(
        flat.contains("+1 more job not read: only the first 100 jobs of a run are read"),
        "{narrow}"
    );
}

/// The runners fleet with log tails: pantry's worker is in setup-node with
/// its process running, and millwork's listener keeps failing to connect.
fn with_log_tails() -> Snapshot {
    let mut s = fleet_of_runners();
    let now = s.now;
    let started = parse_iso("2026-11-19T14:18:42Z").unwrap();
    for r in &mut s.runners {
        match r.name.as_str() {
            "pantry-local-runner" => {
                r.worker_tail = Some(LogTail {
                    step: Some((started, "Run actions/setup-node@v4".into())),
                    process_running: true,
                    ..Default::default()
                });
                r.runner_tail = Some(LogTail {
                    state: Some((
                        parse_iso("2026-11-19T14:18:34Z").unwrap(),
                        "Running job: Unit + e2e tests".into(),
                    )),
                    ..Default::default()
                });
            }
            "millwork-runner" => {
                r.runner_tail = Some(LogTail {
                    state: Some((now - 2 * 3600, "Listening for Jobs".into())),
                    error_since: Some(now - 61 * 60),
                    error: Some((now - 41 * 60, "Error: Conflict.".into())),
                    failure_since: Some(now - 61 * 60),
                    failure_at: Some(now - 20),
                    ..Default::default()
                });
            }
            _ => {}
        }
    }
    s
}

#[test]
fn log_tails_name_the_step_and_the_listener_s_errors() {
    utc();
    let s = with_log_tails();
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "pantry-local-runner");
    let text = draw_light(&s, &app, 100, 34);
    assert!(
        text.contains(
            "worker log: step \"Run actions/setup-node@v4\" since 14:18, process running"
        ),
        "{text}"
    );
    assert!(
        text.contains("Running job: Unit + e2e tests since 14:18 \u{b7} log 32s ago"),
        "{text}"
    );
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "millwork-runner");
    let text = draw_light(&s, &app, 180, 44);
    assert!(
        text.contains("runner log 41m ago: console error since 13:26: Error: Conflict."),
        "{text}"
    );
    let wide = draw_light(&s, &app_for(&s), 180, 50);
    assert!(
        wide.contains("runner log: console error since 13:26"),
        "{wide}"
    );
    let narrow = draw_light(&s, &app_for(&s), 100, 34);
    assert!(narrow.contains("\u{2514} log: console error"), "{narrow}");
    // A worker log from the job before is not this job's step.
    let mut old = s.clone();
    old.runners[0].worker_tail.as_mut().unwrap().step = Some((
        parse_iso("2026-11-19T13:00:00Z").unwrap(),
        "Old step".into(),
    ));
    let mut app = app_for(&old);
    open_runner(&old, &mut app, "pantry-local-runner");
    assert!(!draw_light(&old, &app, 100, 34).contains("worker log: step"));
}

#[test]
fn a_console_event_line_is_stamped_at_its_time_not_since() {
    utc();
    let mut s = with_log_tails();
    let now = s.now;
    for (line, shown) in [
        (
            "Job Unit completed with result: Succeeded",
            "Job Unit completed with result: Succeeded at 12:27 \u{b7} log 41m ago",
        ),
        (
            "Runner reconnected.",
            "Runner reconnected at 12:27 \u{b7} log 41m ago",
        ),
    ] {
        for r in &mut s.runners {
            if r.name == "millwork-runner" {
                let t = r.runner_tail.as_mut().unwrap();
                t.state = Some((now - 2 * 3600, line.into()));
                t.failure_at = Some(now - 6 * 60);
            }
        }
        let mut app = app_for(&s);
        open_runner(&s, &mut app, "millwork-runner");
        let text = draw_light(&s, &app, 100, 40);
        assert!(text.contains(shown), "{text}");
        assert!(!text.contains(" since 12:27"), "{text}");
        assert!(!text.contains("reconnected. "), "{text}");
    }
}

#[test]
fn a_console_error_ends_by_the_clock_and_a_long_reason_wraps() {
    utc();
    let mut s = with_log_tails();
    let now = s.now;
    let long = "Resource temporarily unavailable (broker.actions.githubusercontent.com:443).";
    // REPLAY of the real message of 2026-10-29: the detail wraps it under
    // its label instead of cutting it off at 100 columns.
    for r in &mut s.runners {
        if r.name == "millwork-runner" {
            r.runner_tail.as_mut().unwrap().error = Some((now - 41 * 60, long.into()));
        }
    }
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "millwork-runner");
    let text = draw_light(&s, &app, 100, 40);
    assert!(
        text.contains(
            "runner log 41m ago: console error since 13:26: Resource temporarily unavailable"
        ),
        "{text}"
    );
    assert!(
        text.contains("(broker.actions.githubusercontent.com:443)."),
        "{text}"
    );
    assert!(!text.contains("connect error"), "{text}");
    // The newest failing attempt is 6 minutes old: the listener got through
    // (it prints nothing when it does), so nothing is shown, in the detail,
    // on its lane or in the narrow panel.
    for r in &mut s.runners {
        if r.name == "millwork-runner" {
            r.runner_tail.as_mut().unwrap().failure_at = Some(now - 6 * 60);
        }
    }
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "millwork-runner");
    let text = draw_light(&s, &app, 100, 40);
    // The listener's last line is hours old: its own time is given, and the
    // log file's age is a separate thing.
    assert!(
        text.contains("Listening for Jobs since 12:27 \u{b7} log 41m ago"),
        "{text}"
    );
    assert!(!text.contains("log 41m ago: Listening"), "{text}");
    assert!(!text.contains("console error"), "{text}");
    assert!(!draw_light(&s, &app_for(&s), 180, 50).contains("console error"));
    assert!(!draw_light(&s, &app_for(&s), 100, 34).contains("log: console error"));
    // Failing attempts with no console line in view: retrying.
    for r in &mut s.runners {
        if r.name == "millwork-runner" {
            let t = r.runner_tail.as_mut().unwrap();
            t.state = None;
            t.error = None;
            t.error_since = None;
            t.failure_since = Some(now - 4 * 60);
            t.failure_at = Some(now - 15);
        }
    }
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "millwork-runner");
    let text = draw_light(&s, &app, 100, 40);
    assert!(
        text.contains("runner log 41m ago: listener retrying since 14:23"),
        "{text}"
    );
    assert!(draw_light(&s, &app_for(&s), 100, 34).contains("log: retrying"));
}

/// The runners fleet where bookshop's repository cannot be read, as
/// REPLAYED from the live check of a runner registered to a repository the
/// `gh` login cannot see: pantry's queue is fine.
fn with_unreadable_repository() -> Snapshot {
    let mut s = fleet_of_runners();
    let now = s.now;
    s.queue_reads.insert(
        "acme/pantry".into(),
        QueueRead {
            read_at: Some(now - 25),
            error: None,
        },
    );
    s.queue_reads.insert(
        "acme/bookshop".into(),
        QueueRead {
            read_at: None,
            error: Some("gh: HTTP 404: Not Found".into()),
        },
    );
    s.fresh.insert(
        "gh".into(),
        Freshness {
            ok_at: Some(now - 25),
            error: Some("acme/bookshop queue: gh: HTTP 404: Not Found".into()),
        },
    );
    s
}

#[test]
fn an_unreadable_repository_says_queue_not_read_not_empty() {
    utc();
    let s = with_unreadable_repository();
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "bookshop-runner");
    let text = draw_light(&s, &app, 100, 40);
    assert!(text.contains("Idle, queue not read."), "{text}");
    assert!(
        text.contains("QUEUE    not read: gh: HTTP 404: Not Found"),
        "{text}"
    );
    assert!(!text.contains("nothing queued"), "{text}");
    assert!(!text.contains("QUEUE    empty"), "{text}");
    // The other repository's runner still has its queue.
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "pantry-local-runner");
    let text = draw_light(&s, &app, 100, 40);
    assert!(text.contains("Lint & typecheck"), "{text}");
    assert!(!text.contains("queue not read"), "{text}");
    // A repository that was read and has nothing queued is empty.
    let mut ok = s.clone();
    ok.queue_reads.get_mut("acme/bookshop").unwrap().error = None;
    ok.queue_reads.get_mut("acme/bookshop").unwrap().read_at = Some(ok.now - 25);
    let mut app = app_for(&ok);
    open_runner(&ok, &mut app, "bookshop-runner");
    let text = draw_light(&ok, &app, 100, 40);
    assert!(text.contains("QUEUE    empty"), "{text}");
    // The jobs of a repository whose latest read failed are shown, with
    // the reason and a note that they are old.
    let mut stale = s.clone();
    stale.queue_reads.get_mut("acme/pantry").unwrap().error = Some("gh: HTTP 502".into());
    let mut app = app_for(&stale);
    open_runner(&stale, &mut app, "pantry-local-runner");
    let text = draw_light(&stale, &app, 100, 44);
    assert!(text.contains("Lint & typecheck"), "{text}");
    assert!(
        text.contains("queue not read: gh: HTTP 502; the jobs above are from the last good read"),
        "{text}"
    );
    // Without GitHub the queue was never read either.
    let mut off = fleet_of_runners();
    off.fresh.remove("gh");
    off.jobs_read_at = None;
    let mut app = app_for(&off);
    open_runner(&off, &mut app, "bookshop-runner");
    let text = draw_light(&off, &app, 100, 40);
    assert!(text.contains("not read (--no-github)"), "{text}");
}

#[test]
fn runner_log_tails_100() {
    utc();
    let s = with_log_tails();
    let mut app = app_for(&s);
    open_runner(&s, &mut app, "pantry-local-runner");
    insta::assert_snapshot!(draw(&s, &app, 100, 34).backend());
}

#[test]
fn runner_log_tails_180() {
    utc();
    let s = with_log_tails();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 180, 50).backend());
}

#[test]
fn options_menu_refresh_has_the_github_cadence() {
    utc();
    let s = snapshot();
    let app = with_settings(
        &s,
        hide(&[], &[]),
        Overrides::default(),
        Some((Category::Refresh, "GitHub every")),
    );
    let text = draw_light(&s, &app, 100, 40);
    assert!(text.contains("GitHub every"), "{text}");
    assert!(text.contains("60 s"), "{text}");
    insta::assert_snapshot!(draw(&s, &app, 100, 40).backend());
}

/// The fleet with bookshop's runner idle for 3 hours after its last job, and
/// systemd having restarted its unit `restarts` times.
fn idle_after_a_run(restarts: u32) -> Snapshot {
    let mut s = fleet_of_runners();
    let now = s.now;
    s.history
        .get_mut("acme/bookshop")
        .unwrap()
        .jobs
        .push(crowsnest::model::DoneJob {
            runner: "bookshop-runner".into(),
            workflow: "CI".into(),
            name: "Unit".into(),
            label: "#7".into(),
            conclusion: "success".into(),
            created_at: Some(now - 3 * 3600 - 600),
            started_at: Some(now - 3 * 3600 - 300),
            completed_at: Some(now - 3 * 3600),
        });
    for r in &mut s.runners {
        if r.name == "bookshop-runner" {
            r.service = Some(Service {
                active: "active".into(),
                restarts: Some(restarts),
                ..Default::default()
            });
        }
    }
    s
}

#[test]
fn the_restart_count_drops_the_ran_age_whole_instead_of_cutting_it() {
    utc();
    let lane = |text: &str| -> String {
        lines_with(text, "bookshop")
            .into_iter()
            .find(|l| l.contains("idle"))
            .map(|l| l[l.find("bookshop").unwrap()..].to_string())
            .unwrap_or_else(|| panic!("no idle bookshop lane in\n{text}"))
    };
    // With room, the age and the count are both there.
    let s = idle_after_a_run(1);
    let wide = draw_light(&s, &app_for(&s), 180, 50);
    assert!(lane(&wide).contains("ran  3h ago"), "{}", lane(&wide));
    assert!(lane(&wide).contains("\u{21ba}1"), "{}", lane(&wide));
    // With little room, a count that long takes it and the age goes whole.
    for restarts in [265, 4169] {
        let s = idle_after_a_run(restarts);
        for (w, h) in [(100, 34), (180, 50)] {
            let text = draw_light(&s, &app_for(&s), w, h);
            let l = lane(&text);
            assert!(l.contains(&format!("{restarts}")), "{w}: {l}");
            // Whole, or not there at all: never `ran 3\u{2026}` or `ra\u{2026}`.
            let cut = l.contains('\u{2026}');
            let whole = l.contains("ran  3h");
            assert!(!cut && (whole || !l.contains("ran")), "{w}: {l}");
        }
    }
}

#[test]
fn the_restart_count_drops_the_elapsed_time_of_a_busy_lane_whole_too() {
    utc();
    let mut s = fleet_of_runners();
    for r in &mut s.runners {
        if r.name == "pantry-local-runner" {
            r.service.as_mut().unwrap().restarts = Some(4169);
        }
    }
    let lane = |text: &str| -> String {
        lines_with(text, "pantry ")
            .into_iter()
            .find(|l| l.contains("moving"))
            .map(|l| {
                l[l.find("pantry ").unwrap()..]
                    .split("\u{2502}\u{2502}")
                    .next()
                    .unwrap()
                    .to_string()
            })
            .unwrap_or_else(|| panic!("no busy pantry lane in\n{text}"))
    };
    let text = draw_light(&s, &app_for(&s), 100, 34);
    let l = lane(&text);
    assert!(l.contains("\u{21ba}4169"), "{l}");
    // The verdict and the count are whole; the time that did not fit is gone.
    assert!(l.contains("moving") && !l.contains('\u{2026}'), "{l}");
    assert!(!l.contains("8m/40m"), "{l}");
    // With room it is there.
    s.runners
        .iter_mut()
        .for_each(|r| r.service.as_mut().map_or((), |sv| sv.restarts = Some(2)));
    assert!(lane(&draw_light(&s, &app_for(&s), 100, 34)).contains("8m/40m"));
}

/// The recorded fleet with a remote second mate, `office`, on the machine
/// `fm-office`: two of its own workers read through its home, and that
/// machine's health.
fn with_remote() -> Snapshot {
    let mut s = snapshot();
    let now = s.now;
    let mut local = s.fleet.take().unwrap();
    local.workers.push(Worker {
        id: "office".into(),
        kind: "secondmate".into(),
        project: "2nd mate".into(),
        mode: "secondmate".into(),
        fm_state: "unknown".into(),
        detail: "remote endpoint liveness not collected by fleet snapshot".into(),
        ..Default::default()
    });
    let mut gate = worker(
        "app-reschedule-fix",
        "app",
        "parked",
        "validating the reschedule fix",
        20 * 60,
        now,
    );
    gate.source = "run-step".into();
    gate.pr_url = Some("https://github.com/acme/pantry/pull/122".into());
    // The remote machine's paths mean nothing here.
    gate.worktree = Some("/srv/worktrees/app-reschedule-fix".into());
    let mut scout = worker(
        "glpi-audit",
        "glpi",
        "working",
        "reading the audit log schema",
        4 * 60,
        now,
    );
    scout.kind = "scout".into();
    scout.mode = "scout".into();
    scout.source = "pane".into();
    scout.detail = "harness busy (claude-hook)".into();
    let remote_fleet = Fleet {
        workers: vec![gate, scout],
        ..Default::default()
    };
    s.remotes = vec![RemoteFleet {
        id: "office".into(),
        host: "fm-office".into(),
        fleet: Some(remote_fleet),
        read: Freshness {
            ok_at: Some(now - 20),
            error: None,
        },
    }];
    s.remote_hosts = vec![RemoteHost {
        alias: "fm-office".into(),
        host: Some(
            remote::parse_host("fm-office", &fixture("remote-host.txt"))
                .unwrap()
                .0,
        ),
        read: Freshness {
            ok_at: Some(now - 20),
            error: None,
        },
    }];
    s.fresh.insert(
        "remote".into(),
        Freshness {
            ok_at: Some(now - 20),
            error: None,
        },
    );
    s.fleet = Some(remote::merge(&local, &s.remotes));
    s
}

/// The same, after the remote machine stopped answering.
fn with_remote_unreachable() -> Snapshot {
    let mut s = with_remote();
    let refused = "exit 255: ssh: connect to host fm-office port 22: Connection timed out";
    s.remotes[0].read.error = Some(format!("fleet: {refused}"));
    s.remote_hosts[0].read.error = Some(format!("host: {refused}"));
    s.fresh.get_mut("remote").unwrap().error = Some("office: fleet: ...".into());
    s
}

#[test]
fn remote_second_mate_100() {
    utc();
    let s = with_remote();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 100, 40).backend());
}

#[test]
fn remote_second_mate_180() {
    utc();
    let s = with_remote();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 180, 50).backend());
}

#[test]
fn a_remote_second_mates_workers_sit_under_its_row() {
    utc();
    let s = with_remote();
    let local = s.host.as_ref().unwrap().name.clone();
    for (w, h) in [(100, 40), (180, 50)] {
        let text = draw(&s, &default_app_for(&s), w, h).backend().to_string();
        let at = |needle: &str| {
            text.find(needle)
                .unwrap_or_else(|| panic!("{needle} missing at {w}:\n{text}"))
        };
        // Under the second mate, working before waiting.
        assert!(at("glpi-audit") > at(" office "), "{w}:\n{text}");
        assert!(at("app-reschedule-fix") > at("glpi-audit"), "{w}");
        // Its own home's state and its PR's checks, read here.
        let gate = row_text(&draw(&s, &default_app_for(&s), w, h), "app-reschedule-fix");
        assert!(
            gate.contains("GATE") && gate.contains("nm parked"),
            "{gate}"
        );
        assert!(gate.contains("#122"), "{gate}");
        // Both machines have a host box; usage stays one panel.
        assert!(text.contains(&format!("HOST {local}")), "{w}:\n{text}");
        assert!(text.contains("HOST fm-office"), "{w}:\n{text}");
        assert!(text.contains("1.25"), "remote load at {w}:\n{text}");
        assert!(text.contains("3.42"), "local load at {w}:\n{text}");
        assert_eq!(text.matches("USAGE").count(), 1, "{w}:\n{text}");
        assert!(text.contains("remote 20s"), "{w}:\n{text}");
    }
    // A remote pipeline is never read here, so a local task of the same name
    // does not lend it one.
    let rows = all_rows(&s, &th());
    let gate = rows
        .iter()
        .find(|r| r.worker.key() == "office/app-reschedule-fix")
        .unwrap();
    assert!(gate.pipeline.is_none());
    assert_eq!(gate.state, WorkerState::Gate);
}

#[test]
fn an_unreachable_remote_keeps_its_last_rows_and_says_why() {
    utc();
    let s = with_remote_unreachable();
    for (w, h) in [(100, 40), (180, 50)] {
        let text = draw(&s, &app_for(&s), w, h).backend().to_string();
        assert!(text.contains("remote !"), "{w}:\n{text}");
        assert!(text.contains("! host: exit"), "{w}:\n{text}");
        // The last good rows and readings stay up.
        assert!(text.contains("glpi-audit"), "{w}:\n{text}");
        assert!(text.contains("1.25"), "{w}:\n{text}");
        // The local panels are untouched.
        assert!(!text.contains("host !"), "{w}:\n{text}");
        assert!(text.contains("3.42"), "{w}:\n{text}");
    }
}

#[test]
fn without_remotes_there_is_one_host_box() {
    utc();
    let s = snapshot();
    let text = draw(&s, &app_for(&s), 180, 44).backend().to_string();
    assert_eq!(text.matches("HOST").count(), 1, "{text}");
    assert!(!text.contains("remote"), "{text}");
}

/// The recorded fleet with `n` remote machines (0 to 3), each with a
/// second mate whose own workers were read through its home: `office` on
/// `fm-office`, then `lab` on `build-lab-01` and `garage` on `fm-garage`.
fn with_remotes(n: usize) -> Snapshot {
    if n == 0 {
        return snapshot();
    }
    let mut s = with_remote();
    let now = s.now;
    let mut local = s.fleet.clone().unwrap();
    // The merged fleet holds office's workers; start again from its own rows.
    local.workers.retain(|w| !w.is_remote_child());
    let more = [
        ("lab", "build-lab-01", 2.85, 12_u64, 6.0, 88.0),
        ("garage", "fm-garage", 0.12, 4, 1.0, 22.0),
    ];
    for (id, alias, load, cpus, avail_gib, disk) in more.into_iter().take(n - 1) {
        local.workers.push(Worker {
            id: id.into(),
            kind: "secondmate".into(),
            project: "2nd mate".into(),
            mode: "secondmate".into(),
            fm_state: "unknown".into(),
            detail: "remote endpoint liveness not collected by fleet snapshot".into(),
            ..Default::default()
        });
        let workers = if id == "lab" {
            vec![
                worker(
                    "lab-nightly-soak",
                    "lab",
                    "working",
                    "soak run 3 of 5",
                    90,
                    now,
                ),
                worker(
                    "lab-flaky-retry",
                    "lab",
                    "blocked",
                    "needs a token",
                    15 * 60,
                    now,
                ),
            ]
        } else {
            Vec::new()
        };
        s.remotes.push(RemoteFleet {
            id: id.into(),
            host: alias.into(),
            fleet: Some(Fleet {
                workers,
                ..Default::default()
            }),
            read: Freshness {
                ok_at: Some(now - 35),
                error: None,
            },
        });
        s.remote_hosts.push(RemoteHost {
            alias: alias.into(),
            host: Some(Host {
                name: alias.into(),
                load: [load, load * 0.9, load * 0.8],
                cpus: cpus as usize,
                mem_total: 64 << 30,
                mem_available: (avail_gib * (1u64 << 30) as f64) as u64,
                swap_total: 0,
                swap_free: 0,
                disks: vec![Disk {
                    mount: "/".into(),
                    used_pct: disk,
                }],
                psi_mem: None,
                psi_cpu: None,
            }),
            read: Freshness {
                ok_at: Some(now - 35),
                error: None,
            },
        });
    }
    s.fleet = Some(remote::merge(&local, &s.remotes));
    s
}

/// A default app that has watched `snap` after a dozen earlier host
/// readings, so each host box has a load and memory history to draw.
fn watched_app_for(snap: &Snapshot) -> App {
    let mut app = App::default();
    let wave = [
        0.2, 0.35, 0.5, 0.8, 1.0, 0.9, 0.6, 0.4, 0.45, 0.7, 0.85, 0.95,
    ];
    for (k, f) in wave.iter().enumerate() {
        let back = (wave.len() - k) as i64 * 60;
        let mut s = snap.clone();
        s.now -= back;
        if let Some(h) = s.host.as_mut() {
            h.load[0] *= f;
            h.mem_available = (h.mem_available as f64 * (1.6 - f * 0.6)) as u64;
        }
        if let Some(fr) = s.fresh.get_mut("host") {
            fr.ok_at = fr.ok_at.map(|t| t - back);
        }
        for r in &mut s.remote_hosts {
            if let Some(h) = r.host.as_mut() {
                h.load[0] *= 1.4 - f;
            }
            r.read.ok_at = r.read.ok_at.map(|t| t - back);
        }
        app.observe(&s);
    }
    app.observe(snap);
    app
}

#[test]
fn multi_device_layouts() {
    utc();
    for n in [0, 1, 3] {
        let s = with_remotes(n);
        let app = watched_app_for(&s);
        for (w, h) in [(80, 50), (120, 50), (180, 50)] {
            insta::assert_snapshot!(
                format!("multi_device_{n}_remote_{w}"),
                draw(&s, &app, w, h).backend()
            );
        }
    }
}

#[test]
fn the_roster_has_a_section_per_machine_in_the_host_boxes_order() {
    utc();
    let s = with_remotes(3);
    for w in [80, 120, 180] {
        let text = draw_light(&s, &default_app_for(&s), w, 60);
        let at = |needle: &str| {
            text.find(needle)
                .unwrap_or_else(|| panic!("{needle} missing at {w}:\n{text}"))
        };
        // This machine first, then each remote one, each listing only its
        // own work.
        assert!(
            at("\u{25a3} deckhand") < at("\u{25a3} fm-office"),
            "{w}:\n{text}"
        );
        assert!(
            at("\u{25a3} fm-office") < at("\u{25a3} build-lab-01"),
            "{w}"
        );
        assert!(
            at("\u{25a3} build-lab-01") < at("\u{25a3} fm-garage"),
            "{w}"
        );
        assert!(at("TUI dashboard") < at("\u{25a3} fm-office"), "{w}");
        assert!(at("glpi-audit") > at("\u{25a3} fm-office"), "{w}");
        assert!(at("glpi-audit") < at("\u{25a3} build-lab-01"), "{w}");
        assert!(at("lab-flaky") > at("\u{25a3} build-lab-01"), "{w}");
        // The second mate's own row leads its machine's section.
        assert!(at(" garage ") > at("\u{25a3} fm-garage"), "{w}:\n{text}");
        // One box per machine, named in full; no runner box by default.
        for name in [
            "HOST deckhand",
            "HOST fm-office",
            "HOST build-lab-01",
            "HOST fm-garage",
        ] {
            assert!(text.contains(name), "{name} at {w}:\n{text}");
        }
        assert!(!text.contains("RUNNERS"), "{w}:\n{text}");
        // Usage is one panel, a box, however many machines there are.
        assert_eq!(text.matches("USAGE").count(), 1, "{w}:\n{text}");
        assert!(text.contains("USAGE \u{2500}"), "{w}:\n{text}");
    }
}

#[test]
fn an_empty_section_says_so_in_one_line() {
    utc();
    let s = with_remotes(3);
    let mut app = default_app_for(&s);
    app.apply(Action::Filter, &s);
    app.apply(Action::Filter, &s);
    let text = draw_light(&s, &app, 80, 50);
    // Nothing on fm-garage needs the captain, but its section stays.
    let garage = text.find("\u{25a3} fm-garage").expect(&text);
    assert!(
        text[garage..].contains("nothing needs you on this machine"),
        "{text}"
    );
}

#[test]
fn selection_moves_across_the_sections() {
    utc();
    let s = with_remotes(3);
    let mut app = default_app_for(&s);
    let rows = crowsnest::app::visible_rows(&s, &app);
    for _ in 0..rows.len() {
        app.apply(Action::Down, &s);
    }
    // The last row is the last machine's.
    assert_eq!(app.selected.as_deref(), Some("garage"));
    app.apply(Action::Toggle, &s);
    let text = draw_light(&s, &app, 80, 50);
    assert!(row_text_in(&text, "garage").contains('\u{25b8}'), "{text}");
}

fn row_text_in<'a>(text: &'a str, needle: &str) -> &'a str {
    text.lines()
        .find(|l| l.contains(&format!(" {needle} ")))
        .unwrap_or_else(|| panic!("no line has {needle:?}:\n{text}"))
}

#[test]
fn host_boxes_wrap_into_rows_as_machines_are_added() {
    utc();
    let box_tops = |text: &str| -> Vec<usize> {
        text.lines()
            .enumerate()
            .filter(|(_, l)| l.contains("HOST "))
            .map(|(i, _)| i)
            .collect()
    };
    let rows_of = |n: usize, w: u16| {
        let s = with_remotes(n);
        let text = draw_light(&s, &default_app_for(&s), w, 50);
        let mut tops = box_tops(&text);
        let boxes = text.matches("HOST ").count();
        tops.dedup();
        (boxes, tops.len())
    };
    // At 80 columns two machines sit side by side, four make two rows of two.
    assert_eq!(rows_of(1, 80), (2, 1));
    assert_eq!(rows_of(3, 80), (4, 2));
    // At 120 the usage panel beside them takes a tile's share of the width,
    // so four still make two rows of two.
    assert_eq!(rows_of(3, 120), (4, 2));
    // In the wide layout's right-hand column, two to a row.
    assert_eq!(rows_of(3, 180), (4, 2));
}

#[test]
fn ascii_mode_draws_the_new_layout_in_ascii() {
    utc();
    let s = with_remotes(3);
    let app = watched_app_for(&s);
    for w in [80, 120] {
        let mut term = Terminal::new(TestBackend::new(w, 50)).unwrap();
        let view = View {
            snap: &s,
            app: &app,
            theme: Theme::new(false, true),
        };
        term.draw(|f| ui::draw(f, &view, "deckhand")).unwrap();
        let text = term.backend().to_string();
        assert!(text.is_ascii(), "{w}:\n{text}");
        assert!(text.contains("+- # fm-office"), "{w}:\n{text}");
        assert!(text.contains("4 USAGE"), "{w}:\n{text}");
    }
}

/// With `CROWSNEST_CAPTURE` set to a directory, write plain-text captures of
/// the default layout there, for review.
#[test]
fn capture_layouts() {
    let Ok(dir) = std::env::var("CROWSNEST_CAPTURE") else {
        return;
    };
    utc();
    for n in [0, 1, 3] {
        let s = with_remotes(n);
        let app = watched_app_for(&s);
        for (w, h) in [(80, 50), (120, 50), (180, 50)] {
            let term = draw(&s, &app, w, h);
            let buf = term.backend().buffer();
            let mut text = String::new();
            for y in 0..h {
                for x in 0..w {
                    text.push_str(buf[(x, y)].symbol());
                }
                text.push('\n');
            }
            std::fs::write(format!("{dir}/layout-{n}-remote-{w}x{h}.txt"), text).unwrap();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn subagent(
    id: &str,
    depth: u32,
    description: &str,
    agent_type: &str,
    model: Option<&str>,
    started_at: i64,
    written_at: i64,
    finished: bool,
    tokens: Option<u64>,
) -> Subagent {
    Subagent {
        id: id.into(),
        depth,
        description: description.into(),
        agent_type: agent_type.into(),
        model: model.map(str::to_string),
        started_at: Some(started_at),
        written_at,
        finished,
        tokens,
    }
}

/// The recorded fleet with subagents read: the pantry worker runs two (one
/// nested) and has one finished, a bookshop worker has only a finished one,
/// and the other bookshop worker runs on codex.
fn with_subagents() -> Snapshot {
    let mut s = snapshot();
    add_subagents(&mut s);
    s
}

fn add_subagents(s: &mut Snapshot) {
    let now = s.now;
    s.subagents.insert(
        "pantry-tour-followups".into(),
        Subagents::Read(vec![
            subagent(
                "a1",
                1,
                "Survey the pantry schema",
                "general-purpose",
                Some("claude-opus-5-5"),
                now - 1800,
                now - 30,
                false,
                Some(237_412),
            ),
            subagent(
                "c3",
                2,
                "Check one table",
                "Explore",
                Some("claude-haiku-5"),
                now - 600,
                now - 10,
                false,
                Some(18_200),
            ),
            subagent(
                "b2",
                1,
                "Draft the release notes",
                "general-purpose",
                Some("claude-sonnet-5"),
                now - 3600,
                now - 1500,
                true,
                Some(1_204_000),
            ),
        ]),
    );
    s.subagents.insert(
        "bs-p1a-parity-copy".into(),
        Subagents::Read(vec![subagent(
            "d4",
            1,
            "Compare the copy deck",
            "general-purpose",
            None,
            now - 7200,
            now - 5000,
            true,
            None,
        )]),
    );
    let fleet = s.fleet.as_mut().unwrap();
    let codex = fleet
        .workers
        .iter_mut()
        .find(|w| w.id == "bs-p1b-headers-hero")
        .unwrap();
    codex.harness = "codex".into();
    s.subagents
        .insert("bs-p1b-headers-hero".into(), Subagents::Unavailable);
}

#[test]
fn subagents_on_the_roster_100() {
    utc();
    let s = with_subagents();
    insta::assert_snapshot!(draw(&s, &app_for(&s), 100, 34).backend());
}

#[test]
fn subagents_in_the_detail_180() {
    utc();
    let s = with_subagents();
    let mut app = app_for(&s);
    open(&s, &mut app, "pantry-tour-followups");
    insta::assert_snapshot!(draw(&s, &app, 180, 44).backend());
}

#[test]
fn a_worker_row_counts_running_of_all_its_subagents() {
    utc();
    let s = with_subagents();
    let term = draw(&s, &app_for(&s), 180, 44);
    assert!(row_text(&term, "nm ci round 2").contains("\u{21b3}2/3"));
    assert!(row_text(&term, "nm test starting").contains("\u{21b3}0/1"));
    // No count for a worker whose harness has no reader, nor for one with
    // no subagents.
    assert!(!row_text(&term, "no-mistakes fix round").contains('\u{21b3}'));
    assert!(!row_text(&term, "needs you: promoted").contains('\u{21b3}'));
    // Only running subagents get a row, the nested one indented further.
    let text = term.backend().to_string();
    let survey = row_text(&term, "Survey the pantry schema");
    let check = row_text(&term, "Check one table");
    let indent = |l: &str| l.find(['\u{25d0}', '\u{25cf}']).unwrap();
    assert_eq!(indent(&check), indent(&survey) + 2, "{text}");
    assert!(
        survey.contains("claude-opus-5-5") && survey.contains("30m") && survey.contains("237k")
    );
    assert!(!text.contains("Draft the release notes"), "{text}");
    assert!(!text.contains("Compare the copy deck"), "{text}");
}

#[test]
fn the_running_threshold_applies_at_once() {
    utc();
    let s = with_subagents();
    let mut app = app_for(&s);
    app.thresholds.subagent_running_secs = 20;
    let term = draw(&s, &app, 180, 44);
    assert!(row_text(&term, "nm ci round 2").contains("\u{21b3}1/3"));
    assert!(
        !term
            .backend()
            .to_string()
            .contains("Survey the pantry schema")
    );
}

#[test]
fn the_detail_lists_every_subagent_or_says_why_it_cannot() {
    utc();
    let s = with_subagents();
    let mut app = app_for(&s);
    open(&s, &mut app, "pantry-tour-followups");
    let text = draw(&s, &app, 180, 44).backend().to_string();
    assert!(text.contains("Draft the release notes"), "{text}");
    assert!(text.contains("1.2M"), "{text}");
    let mut app = app_for(&s);
    open(&s, &mut app, "bs-p1b-headers-hero");
    let term = draw(&s, &app, 180, 44);
    row_text(
        &term,
        "subagent details are not available for codex workers yet",
    );
}

/// The recorded fleet with a fuller backlog: a scout whose report waits,
/// a held and a blocked queued item, and two done ones.
fn fleet_view() -> Snapshot {
    let mut v: serde_json::Value = serde_json::from_str(&fixture("fleet-snapshot.json")).unwrap();
    let mut scout = v["tasks"][0].clone();
    scout["id"] = "notes-pr-review".into();
    scout["kind"] = "scout".into();
    scout["mode"] = "plain".into();
    scout["project"] = "/home/captain/firstmate/projects/notes-plugin".into();
    scout["backlog"] = serde_json::Value::Null;
    scout["pr"]["url"] = serde_json::Value::Null;
    v["tasks"].as_array_mut().unwrap().push(scout);
    let records = v["backlog"]["records"].as_array_mut().unwrap();
    for r in [
        serde_json::json!({
            "id": "pantry-search", "title": "Search across pantry lists", "state": "queued",
            "repo": "pantry", "kind": "ship", "structured": true,
            "hold_kind": "until", "hold_reason": "after the 0.4.0 release", "hold_until": "2026-12-01",
            "body_lines": ["Full-text search over list names and items.", "Keep it client-side for now."]
        }),
        serde_json::json!({
            "id": "bookshop-cart", "title": "Cart and checkout", "state": "queued",
            "repo": "bookshop", "kind": "ship", "structured": true,
            "blocked_reason": "needs the payment provider keys",
            "unresolved_blocker_ids": ["bookshop-vps-shared-deploy"]
        }),
        serde_json::json!({
            "id": "pantry-audit", "title": "Audit the pantry data model", "state": "done",
            "repo": "pantry", "kind": "scout", "structured": true,
            "report_path": "data/pantry-audit/report.md",
            "completion": {"date": "2026-11-18", "verb": "reported"}
        }),
        serde_json::json!({
            "id": "bookshop-header-fonts", "title": "Header fonts", "state": "done",
            "repo": "bookshop", "kind": "ship", "structured": true,
            "pr_url": "https://github.com/acme/bookshop/pull/88",
            "completion": {"date": "2026-11-17", "verb": "merged"}
        }),
    ] {
        records.push(r);
    }
    let mut s = snapshot();
    s.fleet = Some(fleet::parse(&v.to_string()).unwrap());
    s
}

fn on_fleet(s: &Snapshot) -> App {
    let mut app = app_for(s);
    app.apply(Action::Screen, s);
    app
}

#[test]
fn fleet_screen_100() {
    utc();
    let s = fleet_view();
    insta::assert_snapshot!(draw(&s, &on_fleet(&s), 100, 34).backend());
}

#[test]
fn fleet_screen_180() {
    utc();
    let s = fleet_view();
    insta::assert_snapshot!(draw(&s, &on_fleet(&s), 180, 44).backend());
}

#[test]
fn fleet_detail_180() {
    utc();
    let s = fleet_view();
    let mut app = on_fleet(&s);
    app.apply(Action::Focus, &s);
    while app.backlog.as_deref() != Some("pantry-search") {
        app.apply(Action::Down, &s);
    }
    app.apply(Action::Toggle, &s);
    insta::assert_snapshot!(draw(&s, &app, 180, 44).backend());
}

#[test]
fn the_title_names_the_screen_and_f_switches_it() {
    utc();
    let s = fleet_view();
    let mut app = app_for(&s);
    let title = |app: &App| {
        draw(&s, app, 180, 44)
            .backend()
            .to_string()
            .lines()
            .next()
            .unwrap()
            .to_string()
    };
    assert!(title(&app).contains("crowsnest \u{b7} Workers"));
    app.apply(Action::Screen, &s);
    let text = draw(&s, &app, 180, 44).backend().to_string();
    assert!(title(&app).contains("crowsnest \u{b7} Fleet"));
    // The Fleet screen's waiting group holds the held calls: no box for them.
    assert!(!text.contains("HELD CALLS"), "{text}");
    assert!(text.contains("WAITING ON YOU 9"), "{text}");
}

#[test]
fn a_selected_project_filters_the_backlog() {
    utc();
    let s = fleet_view();
    let mut app = on_fleet(&s);
    while app.project.as_deref() != Some("pantry") {
        app.apply(Action::Down, &s);
    }
    let term = draw(&s, &app, 180, 44);
    let text = term.backend().to_string();
    for shown in ["pantry-storage-r2", "pantry-search", "pantry-audit"] {
        assert!(text.contains(shown), "{shown}: {text}");
    }
    for hidden in [
        "webshop-release-dev-to-main",
        "bookshop-cart",
        "notes-pr-review",
    ] {
        assert!(!text.contains(hidden), "{hidden}: {text}");
    }
    assert!(row_text(&term, "project: pantry").contains("s  workers"));
    // Every count of the project's row.
    let row = row_text(&term, "\u{25b8} pantry");
    let counts: Vec<&str> = row.split_whitespace().skip(3).take(4).collect();
    assert_eq!(counts, ["1", "1", "3", "1"], "{row}");
}

/// Without remote machines the board still names each stand once, in
/// the README's order: NEEDS YOU, WORKING, WAITING, DONE.
#[test]
fn a_local_only_board_names_each_stand_once_in_order() {
    utc();
    let s = stalled();
    assert!(crowsnest::app::remote_machines(&s).is_empty());
    let text = draw_light(&s, &app_for(&s), 100, 60);
    let order = ["NEEDS YOU", "WORKING", "WAITING", "DONE"];
    let seen: Vec<usize> = text
        .lines()
        .filter_map(|l| {
            let t = l.trim_matches(|c| matches!(c, '"' | '\u{2502}' | ' '));
            order.iter().position(|h| {
                t.strip_prefix(h)
                    .is_some_and(|n| n.trim().parse::<usize>().is_ok())
            })
        })
        .collect();
    assert!(seen.len() >= 3, "{text}");
    assert!(seen.windows(2).all(|p| p[0] < p[1]), "{seen:?}\n{text}");
}

/// The README's picture of the Workers screen.
#[test]
fn readme_workers_100() {
    utc();
    let mut s = stalled();
    add_subagents(&mut s);
    insta::assert_snapshot!(draw(&s, &app_for(&s), 100, 44).backend());
}

/// The remote fleet as the live board showed it: a second mate whose own
/// status names a worker's PR and whose open decisions wait for the
/// captain, and done rows with PRs on both machines.
fn board() -> Snapshot {
    let mut s = with_remote();
    let now = s.now;
    let glpi_pr = "https://github.com/acme/glpi/pull/37";
    let fleet = s.fleet.as_mut().unwrap();
    let office = fleet
        .workers
        .iter_mut()
        .find(|w| w.id == "office" && w.parent.is_none())
        .unwrap();
    office.pr_url = Some(glpi_pr.into());
    office.open_decisions = vec![
        "captain-hold-checkpoint-milestone-docs-reconcile-1".into(),
        "captain-hold-checkpoint-verify-env-secret-matches-live-1".into(),
    ];
    let mut glpi = worker(
        "glpi-vite-bump",
        "glpi",
        "done",
        &format!(
            "PR {glpi_pr} retargeted to dev, checks green pr={glpi_pr} mode=no-mistakes yolo=off"
        ),
        60,
        now,
    );
    glpi.title = Some("Bump Vite in pocket-glpi".into());
    glpi.parent = Some("office".into());
    glpi.host = Some("fm-office".into());
    glpi.pr_url = Some(glpi_pr.into());
    let mut landed = worker(
        "crowsnest-upstream-pr",
        "crowsnest",
        "done",
        "PR https://github.com/acme/crowsnest/pull/22",
        95 * 60,
        now,
    );
    landed.pr_url = Some("https://github.com/acme/crowsnest/pull/22".into());
    fleet.workers.extend([glpi, landed]);
    s
}

/// Each line of the roster with `needle`, by its index in `text`.
fn line_of(text: &str, needle: &str) -> usize {
    text.lines()
        .position(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line has {needle:?}:\n{text}"))
}

#[test]
fn board_80() {
    utc();
    let s = board();
    insta::assert_snapshot!(draw(&s, &default_app_for(&s), 80, 45).backend());
}

#[test]
fn board_100() {
    utc();
    let s = board();
    insta::assert_snapshot!(draw(&s, &default_app_for(&s), 100, 40).backend());
}

#[test]
fn board_180() {
    utc();
    let s = board();
    insta::assert_snapshot!(draw(&s, &default_app_for(&s), 180, 50).backend());
}

#[test]
fn each_machine_groups_its_rows_by_where_they_stand() {
    utc();
    let s = board();
    for (w, h) in [(80, 60), (100, 60), (180, 60)] {
        let text = draw_light(&s, &default_app_for(&s), w, h);
        let at = |needle: &str| line_of(&text, needle);
        // This machine: needs you, working, waiting, then done.
        assert!(at("NEEDS YOU 1") < at("WORKING 3"), "{w}:\n{text}");
        assert!(at("WORKING 3") < at("WAITING 2"), "{w}:\n{text}");
        assert!(at("WAITING 2") < at("DONE 1"), "{w}:\n{text}");
        assert!(at("DONE 1") < at("\u{25a3} fm-office"), "{w}:\n{text}");
        // The remote machine: its second mate first, then its groups.
        assert!(at(" office ") < at("glpi-audit"), "{w}:\n{text}");
        assert!(at("glpi-audit") < at("app-reschedule-fix"), "{w}:\n{text}");
        assert!(at("app-reschedule-fix") < at("Bump Vite"), "{w}:\n{text}");
        // A done row is one line: the next is another row or the end.
        for done in ["crowsnest-upstream-pr", "Bump Vite"] {
            let next = text.lines().nth(at(done) + 1).unwrap();
            assert!(
                !next.starts_with(&format!("\u{2502}{}", " ".repeat(14)))
                    || next.trim_matches(['\u{2502}', ' ']).is_empty(),
                "{done} at {w} has a second line: {next}\n{text}"
            );
        }
        // Its fields are left off: the PR column has the PR.
        assert!(!text.contains("mode=no-mistakes"), "{w}:\n{text}");
    }
}

#[test]
fn a_done_row_is_dim() {
    utc();
    let s = board();
    let term = draw(&s, &default_app_for(&s), 180, 50);
    let y = line_of(&term.backend().to_string(), "crowsnest-upstream-pr") as u16;
    let buf = term.backend().buffer();
    let name_x = (0..buf.area.width)
        .find(|&x| buf[(x, y)].symbol() == "c" && buf[(x + 1, y)].symbol() == "r")
        .unwrap();
    assert!(
        buf[(name_x, y)].modifier.contains(Modifier::DIM),
        "{}",
        term.backend()
    );
}

#[test]
fn a_second_mate_shows_its_workers_and_decisions_not_a_childs_pr() {
    utc();
    let s = board();
    for (w, h) in [(80, 60), (180, 60)] {
        let text = draw_light(&s, &default_app_for(&s), w, h);
        let row = at_line(&text, " office ");
        assert!(!row.contains("#37"), "{w}: {row}");
        let next = text.lines().nth(line_of(&text, " office ") + 1).unwrap();
        assert!(
            next.contains("3 workers: 1 working, 1 waiting, 1 done \u{b7} 2 decisions waiting"),
            "{w}: {next}"
        );
        assert!(!text.contains("captain-hold"), "{w}:\n{text}");
        // The worker the PR is its own still shows it.
        assert!(at_line(&text, "Bump Vite").contains("#37"), "{w}:\n{text}");
    }
}

#[test]
fn a_second_mate_keeps_its_health_and_says_why_when_broken() {
    utc();
    let mut s = board();
    let text = draw_light(&s, &default_app_for(&s), 80, 60);
    let next = |text: &str, name: &str| {
        text.lines()
            .nth(line_of(text, name) + 1)
            .unwrap()
            .to_string()
    };
    // A dead pane and an old summary are not hidden behind the count.
    assert!(
        next(&text, " millwork ").contains("no workers - pane gone"),
        "{text}"
    );
    assert!(
        next(&text, " timesheet ").contains("no workers - pane gone, summary 8d old"),
        "{text}"
    );
    // Blocked, it says why instead of counting.
    let mill = s
        .fleet
        .as_mut()
        .unwrap()
        .workers
        .iter_mut()
        .find(|w| w.id == "millwork")
        .unwrap();
    mill.fm_state = "blocked".into();
    mill.detail = "waiting on the deploy key - pane gone".into();
    let text = draw_light(&s, &default_app_for(&s), 80, 60);
    let line = next(&text, " millwork ");
    assert!(
        line.contains("waiting on the deploy key - pane gone"),
        "{text}"
    );
    assert!(!line.contains("no workers"), "{text}");
}

#[test]
fn a_local_second_mates_worker_carries_its_id() {
    utc();
    let mut s = board();
    let now = s.now;
    let fleet = s.fleet.as_mut().unwrap();
    for (parent, host) in [("millwork", None), ("office", Some("fm-office"))] {
        let mut w = worker("fix-login", "shop", "working", "on it", 30, now);
        w.title = Some("Fix login".into());
        w.parent = Some(parent.into());
        w.host = host.map(Into::into);
        fleet.workers.push(w);
    }
    let text = draw_light(&s, &default_app_for(&s), 180, 60);
    assert!(text.contains("millwork/Fix login"), "{text}");
    // A remote one is named by its machine's section.
    assert!(!text.contains("office/Fix login"), "{text}");
    assert_eq!(text.matches("Fix login").count(), 2, "{text}");
}

/// A local second mate's worker has no status log; what it is doing comes
/// only from the second mate's summary, so its row still says it.
#[test]
fn a_local_second_mates_worker_says_what_it_is_doing() {
    utc();
    let mut s = board();
    s.fleet.as_mut().unwrap().workers.push(Worker {
        id: "fix-login".into(),
        kind: "ship".into(),
        project: "shop".into(),
        title: Some("Fix login".into()),
        fm_state: "working".into(),
        source: "status-log".into(),
        detail: "rewriting the session check".into(),
        parent: Some("millwork".into()),
        ..Default::default()
    });
    let text = draw_light(&s, &default_app_for(&s), 180, 60);
    let next = text
        .lines()
        .nth(line_of(&text, "millwork/Fix login") + 1)
        .unwrap();
    assert!(next.contains("rewriting the session check"), "{text}");
}

fn at_line<'a>(text: &'a str, needle: &str) -> &'a str {
    text.lines().nth(line_of(text, needle)).unwrap()
}

#[test]
fn a_row_goes_by_its_title() {
    utc();
    let s = board();
    let text = draw_light(&s, &default_app_for(&s), 180, 50);
    assert!(
        text.contains("TUI dashboard: live status of crewmates"),
        "{text}"
    );
    assert!(!text.contains("CAPTAIN  fleet-tui-dashboard"), "{text}");
}

#[test]
fn the_pipeline_column_shows_only_while_a_run_exists() {
    utc();
    let mut s = board();
    let text = draw_light(&s, &default_app_for(&s), 180, 50);
    assert!(at_line(&text, "STATE").contains("PIPELINE"), "{text}");
    // A row with no run has no strip, and says nothing of one.
    assert!(!text.contains("not run"), "{text}");
    assert!(
        !at_line(&text, "Bookshop phase 1b").contains("\u{b7}\u{b7}\u{b7}"),
        "{text}"
    );
    // With only remote runs, which have no strip, a narrow board keeps
    // their step.
    s.pipelines.clear();
    let narrow = draw_light(&s, &default_app_for(&s), 80, 60);
    assert!(at_line(&narrow, "STATE").contains("PIPELINE"), "{narrow}");
    assert!(
        at_line(&narrow, "app-reschedule-fix").contains("nm parked"),
        "{narrow}"
    );
    for w in &mut s.fleet.as_mut().unwrap().workers {
        w.source = "status-log".into();
    }
    let text = draw_light(&s, &default_app_for(&s), 180, 50);
    let head = at_line(&text, "STATE");
    assert!(
        !head.contains("PIPELINE") && !head.contains("STEP"),
        "{text}"
    );
}

#[test]
fn a_quiet_working_row_has_no_second_line() {
    utc();
    let mut s = board();
    let now = s.now;
    let mut busy = worker("quiet-one", "pantry", "working", "", 30, now);
    busy.source = "pane".into();
    busy.detail = "harness busy (claude-hook)".into();
    busy.mode = "manual".into();
    s.fleet.as_mut().unwrap().workers.push(busy);
    let text = draw_light(&s, &default_app_for(&s), 180, 60);
    let next = text.lines().nth(line_of(&text, "quiet-one") + 1).unwrap();
    assert!(!next.contains("working"), "{next}\n{text}");
    assert!(!text.contains("(agent busy)"), "{text}");
}

#[test]
fn the_arrows_follow_the_board_top_to_bottom() {
    utc();
    let s = board();
    let mut app = default_app_for(&s);
    let n = crowsnest::app::visible_rows(&s, &app).len();
    let mut last = 0;
    for i in 0..n {
        let text = draw_light(&s, &app, 180, 60);
        let at = text
            .lines()
            .position(|l| l.contains('\u{25b8}'))
            .unwrap_or_else(|| panic!("no cursor at {i}:\n{text}"));
        assert!(i == 0 || at > last, "row {i} is above the last:\n{text}");
        last = at;
        app.apply(Action::Down, &s);
    }
}

/// The README's remote second mates example: three remote machines at 120
/// columns, tall enough for every section.
#[test]
fn readme_remote_sections_120() {
    utc();
    let s = with_remotes(3);
    insta::assert_snapshot!(draw(&s, &watched_app_for(&s), 120, 64).backend());
}
