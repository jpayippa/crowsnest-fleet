//! The read-only guarantee, end to end: run the real binary against a scratch
//! firstmate home whose every external command is a logging shim, then check
//! that nothing under the home changed and that every command it ran was a
//! read.

use crowsnest::exec::ReadCommand;
use crowsnest::sources::subagents;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

/// Words that would change something if they reached a command line.
const MUTATING: &[&str] = &[
    "abort",
    "approve",
    "cancel",
    "close",
    "create",
    "delete",
    "edit",
    "fix",
    "kill",
    "merge",
    "post",
    "push",
    "rerun",
    "respond",
    "run",
    "send",
    "set",
    "start",
    "steer",
    "stop",
    "update",
    "write",
    "-X",
    "--input",
    "--field",
    "-F",
    "--raw-field",
    "--yes",
    "-y",
];

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            fs::copy(e.path(), dest).unwrap();
        }
    }
}

fn write_exec(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Every file under `dir` with its size, mtime and content.
fn fingerprint(dir: &Path) -> BTreeMap<PathBuf, (u64, std::time::SystemTime, Vec<u8>)> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                stack.push(p.clone());
            }
            let content = if m.is_file() {
                fs::read(&p).unwrap()
            } else {
                Vec::new()
            };
            out.insert(p, (m.len(), m.modified().unwrap(), content));
        }
    }
    out
}

/// One shim call: program name, arguments, working directory.
struct Call {
    program: String,
    args: Vec<String>,
    cwd: String,
    cache: String,
}

/// The calls logged under `log`, one file per call.
fn calls(log: &Path) -> Vec<Call> {
    fs::read_dir(log)
        .unwrap()
        .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
        .map(|l| {
            let l = l.strip_suffix('\n').unwrap_or(&l);
            let mut f = l.split('\u{1e}');
            let mut argv = f.next().unwrap().split('\u{1f}').map(str::to_string);
            Call {
                program: argv.next().unwrap(),
                args: argv.collect(),
                cwd: f.next().unwrap_or_default().to_string(),
                cache: f.next().unwrap_or_default().to_string(),
            }
        })
        .collect()
}

#[test]
fn once_reads_everything_and_writes_nothing() {
    let root =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("readonly-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let log = root.join("calls");
    let (home, shims, cache, runners) = (
        root.join("fm"),
        root.join("shims"),
        root.join("cache"),
        root.join("runners"),
    );
    for d in [
        home.join("bin"),
        home.join("state"),
        shims.clone(),
        log.clone(),
        runners.join("actions-runner-pantry"),
        runners.join("actions-runner-bookshop"),
    ] {
        fs::create_dir_all(d).unwrap();
    }
    // The worktrees named in the fixture, relocated under the scratch root.
    let worktrees = root.join("worktrees");
    for wt in [
        "pantry-82978c/2/pantry",
        "bookshop-98774f/2/bookshop",
        "bookshop-98774f/3/bookshop",
    ] {
        fs::create_dir_all(worktrees.join(wt)).unwrap();
    }
    // Claude Code's session files for the pantry worker, where its
    // subagents are read; the earlier session in the folder is older.
    let claude = root.join("claude");
    let sessions = claude
        .join("projects")
        .join(subagents::slug(&worktrees.join("pantry-82978c/2/pantry")));
    copy_dir(
        &Path::new(FIXTURES)
            .join("claude-projects/-home-captain--worktrees-pantry-82978c-2-pantry"),
        &sessions,
    );
    fs::File::options()
        .write(true)
        .open(sessions.join("5f1c0de0-0000-4000-8000-000000000000.jsonl"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(86_400))
        .unwrap();
    let claude_before = fingerprint(&claude);
    fs::write(home.join("state/fleet-ledger.jsonl"), "{}\n").unwrap();
    fs::write(home.join("state/some-task.status"), "working: example\n").unwrap();
    fs::copy(
        format!("{FIXTURES}/runner/.runner"),
        runners.join("actions-runner-pantry/.runner"),
    )
    .unwrap();
    // A second runner whose repository's runner list the token may not read.
    fs::write(
        runners.join("actions-runner-bookshop/.runner"),
        fs::read_to_string(format!("{FIXTURES}/runner/.runner"))
            .unwrap()
            .replace("pantry", "bookshop"),
    )
    .unwrap();

    // Each call logs to its own file: gh reads run in parallel, and writes
    // from concurrent shims to one shared file would interleave.
    let logger = r#"{ printf '%s' "$(basename "$0")"; for a in "$@"; do printf '\037%s' "$a"; done; printf '\036%s\036%s\n' "$PWD" "$FM_SNAPSHOT_CACHE_DIR"; } > "$(mktemp "$CN_LOG/call.XXXXXX")"
"#;
    write_exec(
        &home.join("bin/fm-fleet-snapshot.sh"),
        &format!(
            "{logger}sed \"s#/home/captain/.worktrees#$CN_WORKTREES#g\" \"$CN_FIXTURES/fleet-snapshot.json\"\n"
        ),
    );
    write_exec(
        &shims.join("no-mistakes"),
        &format!(
            r#"{logger}case "$PWD" in
  */pantry-82978c/2/pantry) cat "$CN_FIXTURES/nm-status-ci.toon" ;;
  */bookshop-98774f/2/bookshop) cat "$CN_FIXTURES/nm-status-test.toon" ;;
  *) echo "current_branch: main" ;;
esac
"#
        ),
    );
    // Like `gh api --include`: the status and rate-limit headers first.
    write_exec(
        &shims.join("gh"),
        &format!(
            r#"{logger}head() {{ printf 'HTTP/2.0 %s\r\nX-Ratelimit-Limit: 5000\r\nX-Ratelimit-Remaining: 4321\r\nX-Ratelimit-Reset: 4102444800\r\nX-Ratelimit-Resource: %s\r\n\r\n' "$1" "$2"; }}
case "$*" in
  "api graphql"*) head "200 OK" graphql; cat "$CN_FIXTURES/gh-checks.json" ;;
  *"repos/acme/bookshop/actions/runners"*) head "403 Forbidden" core; echo '{{"message": "Must have admin rights to Repository."}}'; echo "gh: Must have admin rights to Repository. (HTTP 403)" >&2; exit 1 ;;
  *) head "200 OK" core ;;
esac
case "$*" in
  "api graphql"*) ;;
  *"repos/acme/bookshop/"*) echo '{{"total_count": 0, "workflow_runs": []}}' ;;
  *"/actions/runners"*) cat "$CN_FIXTURES/gh-runners.json" ;;
  *"status=completed"*) cat "$CN_FIXTURES/gh-runs-completed.json" ;;
  *"/jobs"*)
    id=$(printf '%s' "$*" | sed -n 's#.*/runs/\([0-9]*\)/jobs.*#\1#p')
    if [ -f "$CN_FIXTURES/gh-jobs-$id.json" ]; then cat "$CN_FIXTURES/gh-jobs-$id.json"; else cat "$CN_FIXTURES/gh-jobs.json"; fi ;;
  *"/actions/runs?"*) cat "$CN_FIXTURES/gh-runs.json" ;;
  *) echo "unexpected" >&2; exit 1 ;;
esac
"#
        ),
    );
    write_exec(
        &shims.join("systemctl"),
        &format!(
            "{logger}printf 'LoadState=loaded\\nActiveState=active\\nSubState=running\\nNRestarts=2\\n'\n"
        ),
    );
    write_exec(
        &shims.join("quota-axi"),
        &format!("{logger}cat \"$CN_FIXTURES/quota.json\"\n"),
    );

    // A config file with one entry crowsnest does not know: reported on
    // stderr, never rewritten by a read. It also turns off finding runners
    // from running listeners, so the real runners of the machine the test
    // runs on stay out of the snapshot.
    let config_dir = root.join("config");
    let config = config_dir.join("crowsnest/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(
        &config,
        "[thresholds]\nstale_minutes = 45\n[display]\ntheme = \"amber\"\n[runners]\nprocesses = false\n",
    )
    .unwrap();
    let config_before = fingerprint(&config_dir);

    let before = fingerprint(&home);
    let path = format!(
        "{}:{}",
        shims.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = Command::new(env!("CARGO_BIN_EXE_crowsnest"))
        .args(["--once", "--fm-home"])
        .arg(&home)
        .arg("--cache-dir")
        .arg(&cache)
        .arg("--runner-root")
        .arg(&runners)
        .arg("--runner-unit")
        .arg(format!(
            "{}=actions-runner-pantry.service",
            runners.join("actions-runner-pantry").display()
        ))
        .args(["--disk", "/"])
        .env("PATH", path)
        .env("HOME", &root)
        .env("XDG_CONFIG_HOME", &config_dir)
        .env("CLAUDE_CONFIG_DIR", &claude)
        .env("CN_LOG", &log)
        .env("CN_FIXTURES", FIXTURES)
        .env("CN_WORKTREES", &worktrees)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let snap: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("crowsnest: config: unknown key display.theme"),
        "{stderr}"
    );
    assert!(
        config_before == fingerprint(&config_dir),
        "--once wrote config"
    );

    // Everything was read.
    for tier in ["host", "runners", "fleet", "nm", "gh", "quota", "subagents"] {
        let f = &snap["fresh"][tier];
        assert!(f["error"].is_null(), "{tier}: {}", f["error"]);
        assert!(f["ok_at"].is_i64(), "{tier} was read");
    }
    assert_eq!(snap["fleet"]["workers"].as_array().unwrap().len(), 6);
    assert_eq!(snap["pipelines"].as_object().unwrap().len(), 2);
    assert_eq!(
        snap["prs"]["https://github.com/acme/pantry/pull/122"]["checks"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(snap["runners"][0]["repo"], "acme/bookshop");
    assert_eq!(snap["runners"][1]["repo"], "acme/pantry");
    assert_eq!(snap["jobs"][0]["name"], "Unit + e2e tests");
    assert_eq!(snap["jobs"][0]["run"]["pr"], 122);
    assert_eq!(snap["jobs"][0]["steps"].as_array().unwrap().len(), 9);
    // The runner list is read where the token may, and denied (not an
    // error) where it may not.
    assert_eq!(
        snap["gh_runners"]["acme/pantry"]["runners"][0]["version"],
        "2.338.2"
    );
    assert_eq!(snap["gh_runners"]["acme/bookshop"]["denied"], true);
    assert!(snap["gh_runners"]["acme/bookshop"]["error"].is_null());
    // History: the finished runs, and the jobs already done in the live one.
    let h = &snap["history"]["acme/pantry"];
    assert!(h["error"].is_null(), "{}", h["error"]);
    assert_eq!(h["jobs"].as_array().unwrap().len(), 19);
    assert!(
        h["typical"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["job"] == "Unit + e2e tests" && t["step"].is_null() && t["secs"] == 2400)
    );
    assert_eq!(snap["runners"][1]["unit"], "actions-runner-pantry.service");
    assert_eq!(snap["runners"][1]["service"]["active"], "active");
    assert_eq!(snap["runners"][1]["service"]["restarts"], 2);
    assert_eq!(snap["quota"].as_array().unwrap().len(), 6);
    // The rate-limit counters came with the answers.
    assert_eq!(snap["gh_budget"]["core"]["remaining"], 4321);
    assert_eq!(snap["gh_budget"]["graphql"]["limit"], 5000);
    assert!(snap["gh_budget"]["core"]["paused_until"].is_null());

    // The pantry worker's subagents, in tree order, and nothing written
    // under the Claude folder they were read from.
    let pantry = &snap["subagents"]["pantry-tour-followups"];
    assert_eq!(pantry["kind"], "read");
    let ids: Vec<&str> = pantry["subagents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["a1fixture", "c3fixture", "b2fixture"]);
    assert!(
        claude_before == fingerprint(&claude),
        "a file under the Claude projects folder changed"
    );

    // Nothing under the firstmate home changed, and nothing was added.
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        fingerprint(&home).keys().collect::<Vec<_>>()
    );
    assert!(before == fingerprint(&home), "a file under FM_HOME changed");

    // Every command was a read.
    let calls = calls(&log);
    let programs: Vec<&str> = calls.iter().map(|c| c.program.as_str()).collect();
    for p in [
        "fm-fleet-snapshot.sh",
        "no-mistakes",
        "gh",
        "quota-axi",
        "systemctl",
    ] {
        assert!(programs.contains(&p), "{p} was called: {programs:?}");
    }
    for c in &calls {
        let args: Vec<&str> = c.args.iter().map(String::as_str).collect();
        for a in &args {
            assert!(
                !MUTATING.contains(a),
                "{} {args:?} has mutating word {a}",
                c.program
            );
        }
        match c.program.as_str() {
            "fm-fleet-snapshot.sh" => {
                assert_eq!(args, ["--json"]);
                assert!(
                    Path::new(&c.cache).starts_with(&cache),
                    "summary cache is crowsnest's own"
                );
            }
            "no-mistakes" => {
                assert_eq!(args, ["axi", "status"]);
                assert!(c.cwd.starts_with(worktrees.to_str().unwrap()));
            }
            "gh" => match args.as_slice() {
                ["api", "graphql", "--include", "-f", q] => {
                    assert!(
                        q.starts_with("query=query {") && !q.contains("mutation"),
                        "{q}"
                    )
                }
                ["api", "--method", "GET", "--include", p]
                | ["api", "--method", "GET", "--include", "-H", _, p] => {
                    assert!(
                        ["repos/acme/pantry/actions/", "repos/acme/bookshop/actions/"]
                            .iter()
                            .any(|r| p.starts_with(r)),
                        "{p}"
                    )
                }
                other => panic!("unexpected gh call {other:?}"),
            },
            "systemctl" => assert_eq!(
                args,
                [
                    "--user",
                    "show",
                    "--property=LoadState,ActiveState,SubState,NRestarts",
                    "--",
                    "actions-runner-pantry.service"
                ]
            ),
            "quota-axi" => assert_eq!(args, ["--no-credential-refresh", "--json", "--full"]),
            other => panic!("unexpected program {other}"),
        }
    }
    let _ = fs::remove_dir_all(&root);
}

/// SIMULATED from the live check of finding 3: two runners, one registered
/// to a repository the `gh` login cannot read (GitHub answers 404 to its run
/// lists). The queue of the other must still be read and shown.
#[test]
fn one_unreadable_repository_does_not_blank_the_queue_of_the_others() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("unreadable-repo-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (home, shims, runners) = (root.join("fm"), root.join("shims"), root.join("runners"));
    for d in [
        home.join("bin"),
        home.join("state"),
        shims.clone(),
        runners.join("actions-runner-pantry"),
        runners.join("actions-runner-bookshop"),
    ] {
        fs::create_dir_all(d).unwrap();
    }
    let runner_file = fs::read_to_string(format!("{FIXTURES}/runner/.runner")).unwrap();
    fs::write(runners.join("actions-runner-pantry/.runner"), &runner_file).unwrap();
    // `acme/bookshop` sorts first: it is asked before pantry.
    fs::write(
        runners.join("actions-runner-bookshop/.runner"),
        runner_file.replace("pantry", "bookshop"),
    )
    .unwrap();
    write_exec(
        &home.join("bin/fm-fleet-snapshot.sh"),
        "echo '{\"workers\": [], \"secondmates\": []}'\n",
    );
    write_exec(
        &shims.join("gh"),
        r#"head() { printf 'HTTP/2.0 %s\r\nX-Ratelimit-Limit: 5000\r\nX-Ratelimit-Remaining: 4321\r\nX-Ratelimit-Reset: 4102444800\r\nX-Ratelimit-Resource: core\r\n\r\n' "$1"; }
case "$*" in
  *"repos/acme/bookshop/"*) head "404 Not Found"; echo '{"message": "Not Found"}'; echo "gh: Not Found (HTTP 404)" >&2; exit 1 ;;
  *"/actions/runners"*) head "200 OK"; cat "$CN_FIXTURES/gh-runners.json" ;;
  *"status=completed"*) head "200 OK"; cat "$CN_FIXTURES/gh-runs-completed.json" ;;
  *"/jobs"*) head "200 OK"; cat "$CN_FIXTURES/gh-jobs.json" ;;
  *"/actions/runs?"*) head "200 OK"; cat "$CN_FIXTURES/gh-runs.json" ;;
  *) head "200 OK"; echo '{}' ;;
esac
"#,
    );
    let config_dir = root.join("config");
    fs::create_dir_all(config_dir.join("crowsnest")).unwrap();
    fs::write(
        config_dir.join("crowsnest/config.toml"),
        "[runners]\nprocesses = false\n",
    )
    .unwrap();
    let path = format!(
        "{}:{}",
        shims.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = Command::new(env!("CARGO_BIN_EXE_crowsnest"))
        .args(["--once", "--no-quota", "--fm-home"])
        .arg(&home)
        .arg("--cache-dir")
        .arg(root.join("cache"))
        .arg("--runner-root")
        .arg(&runners)
        .args(["--disk", "/"])
        .env("PATH", path)
        .env("HOME", &root)
        .env("XDG_CONFIG_HOME", &config_dir)
        .env("CN_FIXTURES", FIXTURES)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let snap: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    // Pantry's queue is read although bookshop's repository answered 404.
    assert_eq!(snap["jobs"][0]["name"], "Unit + e2e tests");
    let reads = &snap["queue_reads"];
    assert!(reads["acme/pantry"]["error"].is_null(), "{reads}");
    assert!(reads["acme/pantry"]["read_at"].is_i64(), "{reads}");
    assert_eq!(
        reads["acme/bookshop"]["error"], "gh: HTTP 404: Not Found",
        "{reads}"
    );
    assert!(reads["acme/bookshop"]["read_at"].is_null(), "{reads}");
    // A partial error: shown, and the read still counts.
    let gh = &snap["fresh"]["gh"];
    assert_eq!(
        gh["error"], "acme/bookshop queue: gh: HTTP 404: Not Found",
        "{gh}"
    );
    assert!(gh["ok_at"].is_i64(), "{gh}");
    assert!(snap["jobs_read_at"].is_i64());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_allowlist_refuses_writes() {
    let refused = |c: ReadCommand| c.invocation().is_err();
    assert!(refused(ReadCommand::GhGraphql {
        query: "mutation { closePullRequest }".into()
    }));
    assert!(refused(ReadCommand::GhGraphql {
        query: "query { x } mutation { y }".into()
    }));
    assert!(refused(ReadCommand::GhApiGet {
        path: "user".into(),
        etag: None,
    }));
    assert!(refused(ReadCommand::GhApiGet {
        path: "repos/a/b/pulls/1 -X DELETE".into(),
        etag: None,
    }));
    assert!(refused(ReadCommand::GhApiGet {
        path: "repos/a/b/actions/runs".into(),
        etag: Some("\"x\" -X DELETE".into()),
    }));
    assert!(refused(ReadCommand::QuotaAxi {
        providers: vec!["claude --login".into()]
    }));
    assert!(refused(ReadCommand::SystemctlShow {
        unit: "--now".into(),
        user: true
    }));
    assert!(refused(ReadCommand::RemoteFleetSnapshot {
        fm_home: "/fm".into(),
        secondmate: "--stdin".into()
    }));
    assert!(refused(ReadCommand::RemoteHost {
        alias: "fm-office".into(),
        paths: vec!["/srv/x'; rm -rf / #".into()]
    }));
    // Every allowed invocation is free of mutating words.
    let all = [
        ReadCommand::FleetSnapshot {
            fm_home: "/fm".into(),
            cache_dir: "/c".into(),
        },
        ReadCommand::NoMistakesStatus {
            worktree: "/w".into(),
        },
        ReadCommand::GhGraphql {
            query: "query { viewer { login } }".into(),
        },
        ReadCommand::GhApiGet {
            path: "repos/a/b/actions/runs?status=queued".into(),
            etag: None,
        },
        ReadCommand::GhApiGet {
            path: "repos/a/b/actions/runs?status=queued".into(),
            etag: Some("W/\"36458da1f62c\"".into()),
        },
        ReadCommand::QuotaAxi {
            providers: vec!["claude".into()],
        },
        ReadCommand::SystemctlShow {
            unit: "actions-runner-pantry.service".into(),
            user: true,
        },
        ReadCommand::RemoteFleetSnapshot {
            fm_home: "/fm".into(),
            secondmate: "office".into(),
        },
        ReadCommand::RemoteHost {
            alias: "fm-office".into(),
            paths: vec!["/srv/fm-homes/office".into()],
        },
    ];
    for c in all {
        let inv = c.invocation().unwrap();
        assert!(
            inv.args.iter().all(|a| !MUTATING.contains(&a.as_str())),
            "{inv:?}"
        );
    }
}

/// A scratch home whose registry names one remote second mate, `office`, on
/// the machine `fm-office`, with logging shims for `fm-on.sh` and `ssh` that
/// answer as that machine would, or fail as an unreachable one does.
/// Returns the `--once` snapshot and the calls made.
fn run_with_remote(name: &str, reachable: bool) -> (serde_json::Value, Vec<Call>, PathBuf) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("readonly-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (home, shims, log) = (root.join("fm"), root.join("shims"), root.join("calls"));
    // A path the remote worker has on its own machine that also exists
    // here: crowsnest must not read a pipeline from it.
    let lookalike = root.join("worktrees/app-fix");
    for d in [
        home.join("bin"),
        home.join("state"),
        shims.clone(),
        log.clone(),
        lookalike.clone(),
    ] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(home.join("state/office.status"), "working: example\n").unwrap();

    let mut local: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(format!("{FIXTURES}/fleet-snapshot.json")).unwrap(),
    )
    .unwrap();
    local["tasks"].as_array_mut().unwrap().push(serde_json::json!({
        "id": "office", "kind": "secondmate", "mode": "secondmate",
        "remote": {"host": "fm-office", "root": "/srv/firstmate"},
        "current_state": {"state": "unknown", "source": "none", "detail": "remote endpoint liveness not collected by fleet snapshot"},
    }));
    local["secondmate_current"]["registry"]["records"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "office", "home": "/srv/fm-homes/office", "host": "fm-office",
            "root": "/srv/firstmate", "remote": true, "registered": true, "registry_error": null,
        }));
    fs::write(root.join("local.json"), local.to_string()).unwrap();
    let remote = serde_json::json!({
        "schema": "fm-fleet-snapshot.v1",
        "generated": "2026-11-19T14:26:26Z",
        "tasks": [{
            "id": "app-fix", "kind": "ship", "mode": "no-mistakes", "branch": "fm/app-fix",
            "paths": {"worktree": {"path": lookalike, "present": true}},
            "current_state": {"state": "working", "source": "run-step", "detail": "validating"},
            "pr": {"url": "https://github.com/acme/pantry/pull/122"},
        }],
    });
    fs::write(root.join("remote.json"), remote.to_string()).unwrap();

    let logger = r#"{ printf '%s' "$(basename "$0")"; for a in "$@"; do printf '\037%s' "$a"; done; printf '\036%s\036%s\n' "$PWD" "$FM_SNAPSHOT_CACHE_DIR"; } > "$(mktemp "$CN_LOG/call.XXXXXX")"
"#;
    write_exec(
        &home.join("bin/fm-fleet-snapshot.sh"),
        &format!("{logger}cat \"$CN_ROOT/local.json\"\n"),
    );
    let (fm_on, ssh) = if reachable {
        (
            "cat \"$CN_ROOT/remote.json\"\n".to_string(),
            "cat \"$CN_FIXTURES/remote-host.txt\"\n".to_string(),
        )
    } else {
        let refused =
            "echo 'ssh: connect to host fm-office port 22: Connection timed out' >&2; exit 255\n";
        (refused.to_string(), refused.to_string())
    };
    write_exec(&home.join("bin/fm-on.sh"), &format!("{logger}{fm_on}"));
    write_exec(&shims.join("ssh"), &format!("{logger}{ssh}"));
    write_exec(
        &shims.join("no-mistakes"),
        &format!("{logger}echo \"current_branch: main\"\n"),
    );
    let config_dir = root.join("config");
    fs::create_dir_all(config_dir.join("crowsnest")).unwrap();
    fs::write(
        config_dir.join("crowsnest/config.toml"),
        "[runners]\nprocesses = false\n",
    )
    .unwrap();

    let before = fingerprint(&home);
    let path = format!(
        "{}:{}",
        shims.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = Command::new(env!("CARGO_BIN_EXE_crowsnest"))
        .args([
            "--once",
            "--no-github",
            "--no-quota",
            "--disk",
            "/",
            "--fm-home",
        ])
        .arg(&home)
        .arg("--cache-dir")
        .arg(root.join("cache"))
        .arg("--runner-root")
        .arg(root.join("no-runners"))
        .env("PATH", path)
        .env("HOME", &root)
        .env("XDG_CONFIG_HOME", &config_dir)
        .env("CN_LOG", &log)
        .env("CN_ROOT", &root)
        .env("CN_FIXTURES", FIXTURES)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(before == fingerprint(&home), "a file under FM_HOME changed");
    let snap: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let calls = calls(&log);
    // Every remote read is the documented one, with nothing forwarded.
    for c in &calls {
        let args: Vec<&str> = c.args.iter().map(String::as_str).collect();
        for a in &args {
            assert!(
                !MUTATING.contains(a),
                "{} {args:?} has mutating word {a}",
                c.program
            );
        }
        match c.program.as_str() {
            "fm-fleet-snapshot.sh" => assert_eq!(args, ["--json"]),
            "fm-on.sh" => assert_eq!(args, ["office", "fm-fleet-snapshot.sh", "--json"]),
            "ssh" => {
                let n = args.len();
                assert_eq!(args[n - 3..n - 1], ["--", "fm-office"]);
                for o in [
                    "BatchMode=yes",
                    "ForwardAgent=no",
                    "ClearAllForwardings=yes",
                ] {
                    assert!(args.contains(&o), "{args:?}");
                }
                let script = args[n - 1];
                assert!(script.contains("df -P -k / '/srv/fm-homes/office' '/srv/firstmate'"));
                for verb in ["rm ", "mv ", "kill", "tee", ">"] {
                    assert!(
                        !script.replace("2>/dev/null", "").contains(verb),
                        "{verb} in {script}"
                    );
                }
            }
            "no-mistakes" => assert!(
                !c.cwd.starts_with(lookalike.to_str().unwrap()),
                "a remote worker's pipeline was read here"
            ),
            other => panic!("unexpected program {other}"),
        }
    }
    (snap, calls, root)
}

#[test]
fn remote_second_mates_are_read_through_fm_on_and_ssh_only() {
    let (snap, calls, root) = run_with_remote("remote", true);
    let programs: Vec<&str> = calls.iter().map(|c| c.program.as_str()).collect();
    assert!(
        programs.contains(&"fm-on.sh") && programs.contains(&"ssh"),
        "{programs:?}"
    );
    let f = &snap["fresh"]["remote"];
    assert!(f["error"].is_null(), "{}", f["error"]);
    // The remote worker sits right after its second mate, marked as remote.
    let workers = snap["fleet"]["workers"].as_array().unwrap();
    let at = workers.iter().position(|w| w["id"] == "office").unwrap();
    let child = &workers[at + 1];
    assert_eq!(child["id"], "app-fix");
    assert_eq!(child["parent"], "office");
    assert_eq!(child["host"], "fm-office");
    assert!(child["worktree"].is_null());
    assert!(snap["pipelines"].get("app-fix").is_none());
    // The machine's health, labelled with its alias; usage is never read.
    let h = &snap["remote_hosts"][0];
    assert_eq!(h["alias"], "fm-office");
    assert_eq!(h["host"]["cpus"], 8);
    assert_eq!(h["host"]["disks"].as_array().unwrap().len(), 2);
    assert!(snap["quota"].as_array().unwrap().is_empty());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_unreachable_remote_is_flagged_and_the_local_fleet_still_shows() {
    let (snap, _, root) = run_with_remote("remote-down", false);
    let err = snap["fresh"]["remote"]["error"].as_str().unwrap();
    assert!(err.contains("office: fleet: exit 255"), "{err}");
    assert!(err.contains("fm-office: host: exit 255"), "{err}");
    // The local tiers are untouched by it.
    for tier in ["host", "fleet"] {
        assert!(snap["fresh"][tier]["error"].is_null(), "{tier}");
    }
    let workers = snap["fleet"]["workers"].as_array().unwrap();
    assert!(workers.iter().any(|w| w["id"] == "office"));
    assert!(!workers.iter().any(|w| w["id"] == "app-fix"));
    assert!(snap["remote_hosts"][0]["host"].is_null());
    let _ = fs::remove_dir_all(&root);
}
