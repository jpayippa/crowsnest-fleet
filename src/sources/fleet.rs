//! Firstmate's fleet: `bin/fm-fleet-snapshot.sh --json` (schema
//! `fm-fleet-snapshot.v1`). This is firstmate's documented machine contract;
//! crowsnest never reads firstmate's state files directly.

use crate::exec::valid_route as safe_name;
use crate::model::{
    BacklogItem, BacklogState, Fleet, LastEvent, RemoteSecondmate, ScoutReport, Worker,
};
use crate::timefmt;
use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const SCHEMA: &str = "fm-fleet-snapshot.v1";

#[derive(Deserialize, Default)]
#[serde(default)]
struct Snapshot {
    schema: String,
    generated: String,
    backlog: Backlog,
    tasks: Vec<Task>,
    scout_reports: Vec<Report>,
    secondmate_current: SecondmateCurrent,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Report {
    id: String,
    path: PathBuf,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Backlog {
    records: Vec<Record>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Record {
    id: Option<String>,
    title: Option<String>,
    state: Option<String>,
    structured: bool,
    kind: Option<String>,
    repo: Option<String>,
    captain_actionable: bool,
    hold_kind: Option<String>,
    hold_reason: Option<String>,
    hold_until: Option<String>,
    hold_age_days: Option<i64>,
    blocked_reason: Option<String>,
    unresolved_blocker_ids: Vec<String>,
    pr_url: Option<String>,
    report_path: Option<String>,
    body_lines: Vec<String>,
    links: Vec<serde_json::Value>,
    since: Option<String>,
    completion: Completion,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Completion {
    date: Option<String>,
    verb: Option<String>,
}

impl Record {
    /// The backlog item, or `None` for a row firstmate could not structure
    /// or one in a state crowsnest does not know.
    fn item(&self) -> Option<BacklogItem> {
        let state = match self.state.as_deref()? {
            "in_flight" => BacklogState::InFlight,
            "queued" => BacklogState::Queued,
            "done" => BacklogState::Done,
            _ => return None,
        };
        let id = self.id.clone().filter(|_| self.structured)?;
        let completed = [&self.completion.verb, &self.completion.date]
            .into_iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        Some(BacklogItem {
            id,
            title: self.title.clone().unwrap_or_default(),
            state,
            kind: self.kind.clone(),
            project: self.repo.clone(),
            captain_actionable: self.captain_actionable,
            hold_kind: self.hold_kind.clone(),
            hold_reason: self.hold_reason.clone(),
            hold_until: self.hold_until.clone(),
            hold_age_days: self.hold_age_days,
            blocked_reason: self.blocked_reason.clone(),
            blockers: self.unresolved_blocker_ids.clone(),
            pr_url: self.pr_url.clone(),
            report_path: self.report_path.clone(),
            notes: self.body_lines.clone(),
            links: self.links.iter().map(link_text).collect(),
            since: self.since.clone(),
            completed: (!completed.is_empty()).then_some(completed),
        })
    }
}

/// A backlog link as text: the string itself, or an object's url.
fn link_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Object(m) => ["url", "href", "path", "id"]
            .iter()
            .find_map(|k| m.get(*k).and_then(|x| x.as_str()).map(str::to_string))
            .unwrap_or_else(|| v.to_string()),
        other => other.to_string(),
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Task {
    id: String,
    kind: String,
    harness: String,
    mode: String,
    branch: Option<String>,
    project: Option<String>,
    paths: Paths,
    current_state: CurrentState,
    endpoint: Endpoint,
    pr: Pr,
    hints: Hints,
    backlog: Option<Record>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Paths {
    status_log: StatusLog,
    worktree: PathEntry,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct StatusLog {
    last_event: Option<Event>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Event {
    state: String,
    note: String,
    raw: String,
    age_seconds: Option<i64>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct PathEntry {
    path: Option<PathBuf>,
    present: bool,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CurrentState {
    state: String,
    source: String,
    detail: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Endpoint {
    exists: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Pr {
    url: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Hints {
    pending_decision: serde_json::Value,
    blocked_event: serde_json::Value,
    open_decisions: Vec<serde_json::Value>,
}

fn truthy(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
        serde_json::Value::String(s) => s == "true" || s == "1",
        _ => false,
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SecondmateCurrent {
    registry: Registry,
    records: Vec<SecondmateRecord>,
}

/// Firstmate's own parse of the home's `data/secondmates.md`.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Registry {
    records: Vec<RegistryRecord>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RegistryRecord {
    id: String,
    host: Option<String>,
    root: Option<String>,
    home: Option<String>,
    remote: bool,
    registry_error: serde_json::Value,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SecondmateRecord {
    id: String,
    current: SecondmateState,
    active_children: Vec<Child>,
    freshness: SecondmateFreshness,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SecondmateState {
    state: String,
    reason: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SecondmateFreshness {
    age_seconds: Option<i64>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Child {
    id: String,
    kind: String,
    state: String,
    repo: Option<String>,
    name: Option<String>,
    source: String,
    doing: String,
}

/// Keys of the open decisions that wait on the captain. Firstmate's fold
/// also carries open `blocked` events in the same list, keyed by `verb`.
fn captain_decisions(list: &[serde_json::Value]) -> Vec<String> {
    list.iter()
        .filter(|v| {
            v.get("verb")
                .and_then(|x| x.as_str())
                .unwrap_or("needs-decision")
                == "needs-decision"
        })
        .map(decision_key)
        .collect()
}

fn decision_key(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Object(m) => ["key", "id", "summary"]
            .iter()
            .find_map(|k| m.get(*k).and_then(|x| x.as_str()).map(str::to_string))
            .unwrap_or_else(|| "decision".into()),
        other => other.to_string(),
    }
}

fn base_name(p: &Path) -> String {
    p.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Parse `fm-fleet-snapshot.sh --json` output.
pub fn parse(json: &str) -> Result<Fleet, String> {
    let snap: Snapshot =
        serde_json::from_str(json).map_err(|e| format!("invalid snapshot JSON: {e}"))?;
    if snap.schema != SCHEMA {
        return Err(format!(
            "unsupported fleet schema {:?} (crowsnest reads {SCHEMA})",
            snap.schema
        ));
    }
    let secondmates: std::collections::HashMap<&str, &SecondmateRecord> = snap
        .secondmate_current
        .records
        .iter()
        .map(|r| (r.id.as_str(), r))
        .collect();

    let generated = timefmt::parse_iso(&snap.generated);
    let mut workers = Vec::new();
    for t in &snap.tasks {
        let last = t
            .paths
            .status_log
            .last_event
            .as_ref()
            .filter(|e| !e.raw.is_empty());
        let mut w = Worker {
            id: t.id.clone(),
            kind: t.kind.clone(),
            project: t
                .backlog
                .as_ref()
                .and_then(|b| b.repo.clone())
                .or_else(|| t.project.as_deref().map(|p| base_name(Path::new(p))))
                .unwrap_or_default(),
            harness: t.harness.clone(),
            mode: t.mode.clone(),
            title: t.backlog.as_ref().and_then(|b| b.title.clone()),
            fm_state: t.current_state.state.clone(),
            source: t.current_state.source.clone(),
            detail: t.current_state.detail.clone(),
            branch: t.branch.clone(),
            worktree: t
                .paths
                .worktree
                .path
                .clone()
                .filter(|_| t.paths.worktree.present),
            pr_url: t.pr.url.clone(),
            open_decisions: captain_decisions(&t.hints.open_decisions),
            blocked_event: truthy(&t.hints.blocked_event),
            last_event: last.map(|e| LastEvent {
                state: e.state.clone(),
                note: e.note.clone(),
                age_secs: e.age_seconds,
                at: generated.zip(e.age_seconds).map(|(g, a)| g - a),
            }),
            wait_until: last.and_then(|e| timefmt::find_until(&e.raw)),
            parent: None,
            endpoint_exists: t.endpoint.exists,
            host: None,
        };
        if truthy(&t.hints.pending_decision) && w.open_decisions.is_empty() {
            w.open_decisions.push("decision".into());
        }
        if t.kind == "secondmate" {
            w.project = "2nd mate".into();
            if let Some(rec) = secondmates.get(t.id.as_str()) {
                w.fm_state = rec.current.state.clone();
                w.detail = match rec.current.state.as_str() {
                    "no_active_work" => "no active child work".into(),
                    other => rec
                        .current
                        .reason
                        .clone()
                        .unwrap_or_else(|| other.replace('_', " ")),
                };
                if w.endpoint_exists == Some(false) {
                    w.detail.push_str(" - pane gone");
                }
                if let Some(age) = rec.freshness.age_seconds.filter(|a| *a > 3600) {
                    w.detail
                        .push_str(&format!(", summary {} old", timefmt::dur(age)));
                }
                workers.push(w);
                for c in &rec.active_children {
                    workers.push(Worker {
                        id: c.id.clone(),
                        kind: c.kind.clone(),
                        project: c.repo.clone().unwrap_or_default(),
                        title: c.name.clone(),
                        fm_state: c.state.clone(),
                        source: c.source.clone(),
                        detail: c.doing.clone(),
                        parent: Some(t.id.clone()),
                        ..Default::default()
                    });
                }
                continue;
            }
        }
        workers.push(w);
    }

    // A scout whose task is still live has a report waiting for the
    // captain; a done one's report shows in its backlog item instead.
    let reports = snap
        .scout_reports
        .iter()
        .filter_map(|r| {
            let w = workers
                .iter()
                .find(|w| w.id == r.id && w.parent.is_none())?;
            Some(ScoutReport {
                id: r.id.clone(),
                path: r.path.clone(),
                project: w.project.clone(),
            })
        })
        .collect();

    let remote_secondmates = snap
        .secondmate_current
        .registry
        .records
        .iter()
        .filter_map(remote_secondmate)
        .collect();

    Ok(Fleet {
        generated,
        workers,
        backlog: snap
            .backlog
            .records
            .iter()
            .filter_map(Record::item)
            .collect(),
        reports,
        remote_secondmates,
    })
}

/// A registry entry for a second mate on another machine, when every part
/// of its route is safe to hand to `fm-on.sh` and `ssh`: the same checks
/// `fm-on.sh` makes before it connects. Local entries and unsafe or
/// erroneous ones are left out.
fn remote_secondmate(r: &RegistryRecord) -> Option<RemoteSecondmate> {
    if !r.remote || !r.registry_error.is_null() || !safe_name(&r.id) {
        return None;
    }
    let host = r.host.clone().filter(|h| safe_name(h))?;
    let root = r.root.clone().filter(|p| fm_on_path(p))?;
    let home = r.home.clone().filter(|p| fm_on_path(p))?;
    Some(RemoteSecondmate {
        id: r.id.clone(),
        host,
        root,
        home,
    })
}

/// A remote path as `fm-on.sh` accepts one: absolute, with no traversal,
/// no empty components and no control characters.
fn fm_on_path(p: &str) -> bool {
    p.starts_with('/')
        && !p.contains("//")
        && p.split('/').all(|c| c != "." && c != "..")
        && !p.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../tests/fixtures/fleet-snapshot.json");

    #[test]
    fn parses_the_recorded_snapshot() {
        let fleet = parse(FIXTURE).expect("fixture parses");
        let ids: Vec<&str> = fleet.workers.iter().map(|w| w.id.as_str()).collect();
        assert!(ids.contains(&"pantry-tour-followups"), "{ids:?}");
        let w = fleet
            .workers
            .iter()
            .find(|w| w.id == "pantry-tour-followups")
            .unwrap();
        assert_eq!(w.kind, "ship");
        assert_eq!(w.mode, "no-mistakes");
        assert_eq!(w.project, "pantry");
        assert_eq!(w.fm_state, "working");
        assert_eq!(w.source, "run-step");
        assert!(w.pr_url.as_deref().unwrap().ends_with("/pull/122"));
        assert!(w.worktree.is_some());
        assert!(w.wait_until.is_some(), "until parsed from the status line");

        let sm = fleet
            .workers
            .iter()
            .find(|w| w.kind == "secondmate")
            .unwrap();
        assert_eq!(sm.fm_state, "no_active_work");
        assert!(sm.detail.contains("pane gone"));

        assert_eq!(fleet.held().count(), 8);
        assert_eq!(fleet.held().next().unwrap().hold_age_days, Some(8));
        assert_eq!(fleet.next().unwrap().id, "pantry-release-0-4-0");
        assert_eq!(fleet.backlog.len(), 13);
        assert!(
            fleet.reports.is_empty(),
            "no scout report is for a live task"
        );
    }

    /// The fixture with a done item, an unstructured row, and a scout report
    /// for a live task and for a finished one.
    fn with_backlog_extras() -> String {
        let mut v: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
        let records = v["backlog"]["records"].as_array_mut().unwrap();
        records.push(serde_json::json!({
            "id": "pantry-audit", "title": "Audit the pantry", "state": "done",
            "kind": "scout", "repo": "pantry", "structured": true,
            "captain_actionable": false, "report_path": "data/pantry-audit/report.md",
            "body_lines": ["read the audit"], "links": ["https://example.com/a", {"url": "https://example.com/b"}],
            "completion": {"date": "2026-11-18", "verb": "reported"}
        }));
        records.push(serde_json::json!({"id": "loose", "state": "queued", "structured": false}));
        v["scout_reports"] = serde_json::json!([
            {"id": "fleet-tui-dashboard", "path": "/fm/data/fleet-tui-dashboard/report.md", "kind": "scout"},
            {"id": "pantry-audit", "path": "/fm/data/pantry-audit/report.md", "kind": "scout"}
        ]);
        v.to_string()
    }

    #[test]
    fn reads_the_backlog_and_waiting_reports() {
        let fleet = parse(&with_backlog_extras()).unwrap();
        assert!(
            fleet.backlog.iter().all(|b| b.id != "loose"),
            "an unstructured row is dropped"
        );
        let done = fleet
            .backlog
            .iter()
            .find(|b| b.id == "pantry-audit")
            .unwrap();
        assert_eq!(done.state, BacklogState::Done);
        assert_eq!(done.project.as_deref(), Some("pantry"));
        assert_eq!(done.completed.as_deref(), Some("reported 2026-11-18"));
        assert_eq!(done.notes, ["read the audit"]);
        assert_eq!(
            done.links,
            ["https://example.com/a", "https://example.com/b"]
        );
        let held = fleet
            .backlog
            .iter()
            .find(|b| b.id == "webshop-shop-price-ids-2")
            .unwrap();
        assert_eq!(held.state, BacklogState::Queued);
        assert_eq!(held.hold_kind.as_deref(), Some("captain"));
        // Only the report of a live task waits; the done one's shows in its
        // backlog item.
        let ids: Vec<&str> = fleet.reports.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["fleet-tui-dashboard"]);
        assert_eq!(fleet.reports[0].project, "crowsnest");
    }

    #[test]
    fn open_decisions_mark_the_captain() {
        let json = FIXTURE.replacen(
            "\"open_decisions\": []",
            "\"open_decisions\": [{\"key\": \"board-review\", \"verb\": \"needs-decision\", \"summary\": \"pick a layout\"}, {\"key\": \"\", \"verb\": \"blocked\", \"summary\": \"x\"}]",
            1,
        );
        let fleet = parse(&json).unwrap();
        assert_eq!(
            fleet.workers[0].open_decisions,
            vec!["board-review".to_string()]
        );
        assert!(
            !fleet.workers[0].blocked_event,
            "blocked_event comes from hints, not the list"
        );
    }

    /// The registry part of a snapshot: one local, one remote, and remote
    /// entries whose routes are unsafe or that firstmate could not parse.
    fn with_registry(records: &str) -> String {
        let mut v: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
        v["secondmate_current"]["registry"]["records"] =
            serde_json::from_str(&format!("[{records}]")).unwrap();
        v.to_string()
    }

    #[test]
    fn remote_secondmates_come_from_the_registry() {
        // The recorded snapshot names two local second mates and no remote one.
        assert!(parse(FIXTURE).unwrap().remote_secondmates.is_empty());
        let json = with_registry(
            r#"
            {"id": "millwork", "home": "/h/millwork", "host": null, "root": null, "remote": false, "registry_error": null},
            {"id": "office", "home": "/srv/fm-homes/office", "host": "fm-office", "root": "/srv/firstmate", "remote": true, "registry_error": null},
            {"id": "bad-host", "home": "/srv/h", "host": "-oProxyCommand=x", "root": "/srv/fm", "remote": true, "registry_error": null},
            {"id": "bad-path", "home": "/srv/../etc", "host": "fm-b", "root": "/srv/fm", "remote": true, "registry_error": null},
            {"id": "spaced", "home": "/srv/fm homes/it's", "host": "fm-c", "root": "/srv/fm", "remote": true, "registry_error": null},
            {"id": "control", "home": "/srv/a\u0007b", "host": "fm-c", "root": "/srv/fm", "remote": true, "registry_error": null},
            {"id": "relative", "home": "homes/x", "host": "fm-d", "root": "/srv/fm", "remote": true, "registry_error": null},
            {"id": "no-host", "home": "/srv/h", "host": null, "root": "/srv/fm", "remote": true, "registry_error": null},
            {"id": "broken", "home": "/srv/h", "host": "fm-e", "root": "/srv/fm", "remote": true, "registry_error": "malformed"}
            "#,
        );
        let fleet = parse(&json).unwrap();
        assert_eq!(
            fleet.remote_secondmates,
            vec![
                RemoteSecondmate {
                    id: "office".into(),
                    host: "fm-office".into(),
                    root: "/srv/firstmate".into(),
                    home: "/srv/fm-homes/office".into(),
                },
                RemoteSecondmate {
                    id: "spaced".into(),
                    host: "fm-c".into(),
                    root: "/srv/fm".into(),
                    home: "/srv/fm homes/it's".into(),
                }
            ]
        );
    }

    #[test]
    fn route_names_and_paths_are_checked() {
        for ok in ["office", "fm-arch-dev", "a.b_c-1"] {
            assert!(safe_name(ok), "{ok}");
        }
        for bad in ["", "-x", "a b", "a;b", "a/b", "a$b"] {
            assert!(!safe_name(bad), "{bad:?}");
        }
        for ok in [
            "/",
            "/home/me/firstmate-homes/office",
            "/srv/fm+1@x",
            "/home/me/fm homes/office",
            "/a'b~:,=",
        ] {
            assert!(fm_on_path(ok), "{ok}");
        }
        for bad in ["", "rel/x", "/a//b", "/a/../b", "/a/./b", "/a\nb", "/a\tb"] {
            assert!(!fm_on_path(bad), "{bad:?}");
        }
    }

    #[test]
    fn rejects_other_schemas() {
        let err = parse("{\"schema\": \"fm-fleet-snapshot.v9\"}").unwrap_err();
        assert!(err.contains("unsupported fleet schema"));
        assert!(parse("not json").is_err());
    }
}
