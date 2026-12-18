//! Remote second mates: a second mate whose home and workers run on another
//! machine, reached over SSH. Which ones exist comes from the watched home's
//! registry (`data/secondmates.md`, as the fleet snapshot reports it); nothing
//! here names a machine, path or project.
//!
//! Two reads per remote, both read-only and bounded by timeouts:
//!
//! - its own fleet, through the watched home's `bin/fm-on.sh <id>
//!   fm-fleet-snapshot.sh --json`, whose workers are shown under its row;
//! - its machine's health, through one `ssh -o BatchMode=yes <alias>` read
//!   of `/proc` and `df`, shown in a host box labelled with the alias.
//!
//! Agent usage is shared between the machines, so it is never read remotely.
//! A remote that cannot be reached keeps its last good data.

use crate::exec::{REMOTE_PART, ReadCommand, valid_remote_path};
use crate::model::{
    Disk, Fleet, Freshness, Host, RemoteFleet, RemoteHost, RemoteSecondmate, Worker,
};
use crate::sources::{fleet, host};
use std::path::Path;

/// One remote second mate's fleet, through the watched home's `fm-on.sh`.
pub fn read_fleet(fm_home: &Path, secondmate: &str) -> Result<Fleet, String> {
    let out = ReadCommand::RemoteFleetSnapshot {
        fm_home: fm_home.to_path_buf(),
        secondmate: secondmate.to_string(),
    }
    .run()
    .map_err(|e| format!("fleet: {e}"))?;
    fleet::parse(&out.stdout).map_err(|e| format!("fleet: {e}"))
}

/// A remote machine's health and the parts of it that could not be read,
/// or why nothing could.
pub type HostRead = Result<(Host, Vec<String>), String>;

/// One read of a remote machine's health, and the parts of it that failed.
pub fn read_host(alias: &str, paths: &[String]) -> HostRead {
    let out = ReadCommand::RemoteHost {
        alias: alias.to_string(),
        paths: paths.to_vec(),
    }
    .run()
    .map_err(|e| format!("host: {e}"))?;
    parse_host(alias, &out.stdout)
}

/// The machines the remote second mates run on, each once, with the paths
/// whose filesystems its box shows: every second mate's home and code root
/// on it (besides `/`, which is always shown) that is safe to quote into
/// the remote read.
pub fn machines(registry: &[RemoteSecondmate]) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for r in registry {
        let i = match out.iter().position(|(a, _)| *a == r.host) {
            Some(i) => i,
            None => {
                out.push((r.host.clone(), Vec::new()));
                out.len() - 1
            }
        };
        for p in [&r.home, &r.root] {
            if valid_remote_path(p) && !out[i].1.contains(p) {
                out[i].1.push(p.clone());
            }
        }
    }
    out
}

/// What one turn read from every remote: each second mate's fleet, and
/// each machine's health.
#[derive(Debug, Default)]
pub struct Turn {
    pub fleets: Vec<(String, Result<Fleet, String>)>,
    pub hosts: Vec<(String, HostRead)>,
}

/// Read every remote at once, each on its own thread, so one machine that
/// does not answer delays no other; every read has its own timeout.
pub fn read_all(fm_home: &Path, registry: &[RemoteSecondmate]) -> Turn {
    let machines = machines(registry);
    std::thread::scope(|scope| {
        let fleets: Vec<_> = registry
            .iter()
            .map(|r| (r.id.clone(), scope.spawn(|| read_fleet(fm_home, &r.id))))
            .collect();
        let hosts: Vec<_> = machines
            .iter()
            .map(|(alias, paths)| (alias.clone(), scope.spawn(|| read_host(alias, paths))))
            .collect();
        Turn {
            fleets: fleets
                .into_iter()
                .map(|(id, h)| (id, h.join().unwrap_or(Err("fleet: read panicked".into()))))
                .collect(),
            hosts: hosts
                .into_iter()
                .map(|(a, h)| (a, h.join().unwrap_or(Err("host: read panicked".into()))))
                .collect(),
        }
    })
}

/// Store a turn's reads. A read that failed keeps the last good data and
/// records its error; remotes no longer in the registry are dropped. Returns
/// each failed read's error and how many reads were made, so the tier fails
/// outright only when every one of them failed.
pub fn apply(
    remotes: &mut Vec<RemoteFleet>,
    hosts: &mut Vec<RemoteHost>,
    registry: &[RemoteSecondmate],
    turn: Turn,
    now: i64,
) -> (Vec<String>, usize) {
    let mut errors = Vec::new();
    let total = turn.fleets.len() + turn.hosts.len();
    let mut fleets: Vec<RemoteFleet> = registry
        .iter()
        .map(|r| {
            let mut kept = remotes
                .iter()
                .find(|f| f.id == r.id && f.host == r.host)
                .cloned()
                .unwrap_or_else(|| RemoteFleet {
                    id: r.id.clone(),
                    host: r.host.clone(),
                    ..Default::default()
                });
            if let Some((_, read)) = turn.fleets.iter().find(|(id, _)| *id == r.id) {
                match read {
                    Ok(f) => {
                        kept.fleet = Some(f.clone());
                        kept.read = Freshness {
                            ok_at: Some(now),
                            error: None,
                        };
                    }
                    Err(e) => {
                        errors.push(format!("{}: {e}", r.id));
                        kept.read.error = Some(e.clone());
                    }
                }
            }
            kept
        })
        .collect();
    let mut machines: Vec<RemoteHost> = machines(registry)
        .into_iter()
        .map(|(alias, _)| {
            let mut kept = hosts
                .iter()
                .find(|h| h.alias == alias)
                .cloned()
                .unwrap_or_else(|| RemoteHost {
                    alias: alias.clone(),
                    ..Default::default()
                });
            if let Some((_, read)) = turn.hosts.iter().find(|(a, _)| *a == alias) {
                match read {
                    Ok((h, part_errors)) => {
                        kept.host = Some(h.clone());
                        kept.read = Freshness {
                            ok_at: Some(now),
                            error: (!part_errors.is_empty()).then(|| part_errors.join("; ")),
                        };
                    }
                    Err(e) => {
                        errors.push(format!("{alias}: {e}"));
                        kept.read.error = Some(e.clone());
                    }
                }
            }
            kept
        })
        .collect();
    std::mem::swap(remotes, &mut fleets);
    std::mem::swap(hosts, &mut machines);
    (errors, total)
}

/// The local fleet with each remote second mate's own workers in place of
/// the children its summary names, right after its row. Each of them names
/// the second mate as its parent and its machine as its host, and has no
/// worktree here: its pipeline lives on that machine and is not read.
/// A remote not read yet, or whose row is gone, leaves the fleet as it is.
pub fn merge(local: &Fleet, remotes: &[RemoteFleet]) -> Fleet {
    let mut out = local.clone();
    for r in remotes {
        let Some(remote) = &r.fleet else {
            continue;
        };
        let Some(pos) = out
            .workers
            .iter()
            .position(|w| w.parent.is_none() && w.kind == "secondmate" && w.id == r.id)
        else {
            continue;
        };
        let rows: Vec<Worker> = remote
            .workers
            .iter()
            .map(|w| Worker {
                parent: Some(r.id.clone()),
                host: Some(r.host.clone()),
                worktree: None,
                ..w.clone()
            })
            .collect();
        out.workers
            .retain(|w| w.parent.as_deref() != Some(r.id.as_str()));
        // Removing the old children never moves rows above the second mate.
        out.workers.splice(pos + 1..pos + 1, rows);
    }
    out
}

/// Parse a [`ReadCommand::RemoteHost`] answer into a host reading named
/// `alias`, and the parts that could not be read. Fails when none of load,
/// memory and disks could be read.
pub fn parse_host(alias: &str, text: &str) -> HostRead {
    let mut parts: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in text.lines() {
        match line.strip_prefix(REMOTE_PART) {
            Some(name) => parts.push((name.trim(), Vec::new())),
            None => {
                if let Some((_, lines)) = parts.last_mut() {
                    lines.push(line);
                }
            }
        }
    }
    let part = |name: &str| {
        parts
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, l)| l.join("\n"))
    };
    if part("end").is_none() {
        return Err("host: incomplete answer".into());
    }
    let mut errors = Vec::new();
    let mut h = Host {
        name: alias.to_string(),
        cpus: part("cpus")
            .and_then(|c| c.trim().parse().ok())
            .unwrap_or(1),
        ..Default::default()
    };
    match part("load").as_deref().and_then(parse_loadavg) {
        Some(l) => h.load = l,
        None => errors.push("load: /proc/loadavg unreadable".to_string()),
    }
    match part("meminfo").as_deref().map(parse_meminfo) {
        Some(m) if m.mem_total > 0 => {
            h.mem_total = m.mem_total;
            h.mem_available = m.mem_available;
            h.swap_total = m.swap_total;
            h.swap_free = m.swap_free;
        }
        _ => errors.push("memory: /proc/meminfo unreadable".to_string()),
    }
    h.disks = part("df").as_deref().map(parse_df).unwrap_or_default();
    if h.disks.is_empty() {
        errors.push("disks: df gave nothing".to_string());
    }
    h.psi_mem = part("psi-memory").as_deref().and_then(host::parse_psi);
    h.psi_cpu = part("psi-cpu").as_deref().and_then(host::parse_psi);
    if errors.len() == host::PARTS {
        return Err(format!("host: {}", errors.join("; ")));
    }
    Ok((h, errors))
}

/// `0.52 0.58 0.59 1/1234 5678` -> the three load averages.
fn parse_loadavg(text: &str) -> Option<[f64; 3]> {
    let mut it = text.split_whitespace().map(|f| f.parse::<f64>().ok());
    Some([it.next()??, it.next()??, it.next()??])
}

#[derive(Default)]
struct Meminfo {
    mem_total: u64,
    mem_available: u64,
    swap_total: u64,
    swap_free: u64,
}

/// `/proc/meminfo`, whose values are in kB, in bytes.
fn parse_meminfo(text: &str) -> Meminfo {
    let mut m = Meminfo::default();
    for line in text.lines() {
        let mut f = line.split_whitespace();
        let (Some(key), Some(v)) = (f.next(), f.next().and_then(|v| v.parse::<u64>().ok())) else {
            continue;
        };
        let bytes = v * 1024;
        match key {
            "MemTotal:" => m.mem_total = bytes,
            "MemAvailable:" => m.mem_available = bytes,
            "SwapTotal:" => m.swap_total = bytes,
            "SwapFree:" => m.swap_free = bytes,
            _ => {}
        }
    }
    m
}

/// `df -P -k` lines, each filesystem once, in the order asked: how much of
/// it is used, as the local host panel counts it (all but what is
/// available).
fn parse_df(text: &str) -> Vec<Disk> {
    let mut out: Vec<Disk> = Vec::new();
    for line in text.lines().filter(|l| !l.starts_with("Filesystem")) {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 6 {
            continue;
        }
        let (Ok(total), Ok(avail)) = (f[1].parse::<u64>(), f[3].parse::<u64>()) else {
            continue;
        };
        let mount = f[5..].join(" ");
        if total == 0 || out.iter().any(|d| d.mount == mount) {
            continue;
        }
        out.push(Disk {
            mount,
            used_pct: total.saturating_sub(avail) as f64 * 100.0 / total as f64,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = include_str!("../../tests/fixtures/remote-host.txt");

    fn registry() -> Vec<RemoteSecondmate> {
        vec![RemoteSecondmate {
            id: "office".into(),
            host: "fm-office".into(),
            root: "/srv/firstmate".into(),
            home: "/srv/fm-homes/office".into(),
        }]
    }

    #[test]
    fn parses_a_remote_host_answer() {
        let (h, errors) = parse_host("fm-office", ANSWER).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(h.name, "fm-office");
        assert_eq!(h.cpus, 8);
        assert_eq!(h.load, [1.25, 0.98, 0.71]);
        assert_eq!(h.mem_total, 32_768_000 * 1024);
        assert_eq!(h.mem_available, 20_480_000 * 1024);
        assert_eq!(h.swap_total, 8_388_604 * 1024);
        assert_eq!(h.swap_free, 8_000_000 * 1024);
        assert_eq!(h.psi_mem, Some(0.12));
        assert_eq!(h.psi_cpu, Some(3.5));
        // `/` and the home share a filesystem; the code root is on another.
        let mounts: Vec<&str> = h.disks.iter().map(|d| d.mount.as_str()).collect();
        assert_eq!(mounts, ["/", "/srv"]);
        assert!((h.disks[0].used_pct - 40.0).abs() < 0.01);
        assert!((h.disks[1].used_pct - 75.0).abs() < 0.01);
    }

    #[test]
    fn a_partial_answer_keeps_what_was_read() {
        // A machine without pressure files or swap, whose df failed.
        let text = ANSWER
            .lines()
            .filter(|l| !l.starts_with("some ") && !l.starts_with("full "))
            .filter(|l| !l.starts_with("/dev/") && !l.starts_with("Filesystem"))
            .collect::<Vec<_>>()
            .join("\n");
        let (h, errors) = parse_host("fm-office", &text).unwrap();
        assert_eq!(errors, ["disks: df gave nothing"]);
        assert_eq!(h.psi_mem, None);
        assert!(h.mem_total > 0);
        // An answer cut short is not trusted at all.
        let cut = &ANSWER[..ANSWER.find("@@crowsnest df").unwrap()];
        assert!(parse_host("fm-office", cut).is_err());
        assert!(parse_host("fm-office", "").is_err());
        // Nothing readable at all is a failed read.
        let empty = "@@crowsnest load\n@@crowsnest meminfo\n@@crowsnest df\n@@crowsnest end\n";
        assert!(parse_host("fm-office", empty).is_err());
    }

    #[test]
    fn machines_are_read_once_with_every_path_on_them() {
        let mut reg = registry();
        reg.push(RemoteSecondmate {
            id: "lab".into(),
            host: "fm-office".into(),
            root: "/srv/firstmate".into(),
            home: "/srv/fm-homes/lab".into(),
        });
        reg.push(RemoteSecondmate {
            id: "rack".into(),
            host: "fm-rack".into(),
            root: "/opt/fm".into(),
            home: "/opt/fm-home".into(),
        });
        // A path fm-on.sh accepts but that cannot be quoted into the read is
        // left out of the machine's disks, not the machine.
        reg.push(RemoteSecondmate {
            id: "spaced".into(),
            host: "fm-rack".into(),
            root: "/opt/fm".into(),
            home: "/opt/fm homes/it's".into(),
        });
        let found = machines(&reg);
        for (alias, paths) in &found {
            let read = ReadCommand::RemoteHost {
                alias: alias.clone(),
                paths: paths.clone(),
            };
            assert!(read.invocation().is_ok(), "{alias}: {paths:?}");
        }
        assert_eq!(
            found,
            vec![
                (
                    "fm-office".to_string(),
                    vec![
                        "/srv/fm-homes/office".to_string(),
                        "/srv/firstmate".to_string(),
                        "/srv/fm-homes/lab".to_string()
                    ]
                ),
                (
                    "fm-rack".to_string(),
                    vec!["/opt/fm-home".to_string(), "/opt/fm".to_string()]
                ),
            ]
        );
    }

    fn w(id: &str, kind: &str, parent: Option<&str>) -> Worker {
        Worker {
            id: id.into(),
            kind: kind.into(),
            fm_state: "working".into(),
            parent: parent.map(str::to_string),
            ..Default::default()
        }
    }

    fn local() -> Fleet {
        Fleet {
            workers: vec![
                w("ship-a", "ship", None),
                w("office", "secondmate", None),
                // What the second mate's summary says it has running.
                w("summary-child", "ship", Some("office")),
                w("millwork", "secondmate", None),
                w("mill-child", "ship", Some("millwork")),
            ],
            ..Default::default()
        }
    }

    fn remote_fleet() -> Fleet {
        let mut a = w("ship-a", "ship", None);
        a.worktree = Some("/srv/worktrees/ship-a".into());
        a.mode = "no-mistakes".into();
        a.pr_url = Some("https://github.com/acme/app/pull/7".into());
        Fleet {
            workers: vec![a, w("scout-b", "scout", None)],
            ..Default::default()
        }
    }

    #[test]
    fn remote_workers_replace_the_summary_children_under_their_second_mate() {
        let remotes = vec![RemoteFleet {
            id: "office".into(),
            host: "fm-office".into(),
            fleet: Some(remote_fleet()),
            read: Freshness::default(),
        }];
        let merged = merge(&local(), &remotes);
        let keys: Vec<String> = merged.workers.iter().map(Worker::key).collect();
        assert_eq!(
            keys,
            [
                "ship-a",
                "office",
                "office/ship-a",
                "office/scout-b",
                "millwork",
                "mill-child"
            ]
        );
        let remote_a = &merged.workers[2];
        assert!(remote_a.is_remote_child());
        assert_eq!(remote_a.host.as_deref(), Some("fm-office"));
        assert_eq!(remote_a.worktree, None, "never read here");
        assert_eq!(remote_a.mode, "no-mistakes");
        assert!(remote_a.pr_url.is_some(), "its PR is read like any other");
        // A local second mate's children, and the local ship of the same
        // name, are untouched.
        assert!(!merged.workers[0].is_remote_child());
        assert!(!merged.workers[5].is_remote_child());
        assert_eq!(merged.workers[5].parent.as_deref(), Some("millwork"));
    }

    #[test]
    fn a_remote_not_read_yet_or_without_a_row_changes_nothing() {
        let unread = vec![RemoteFleet {
            id: "office".into(),
            host: "fm-office".into(),
            ..Default::default()
        }];
        let ids = |f: &Fleet| f.workers.iter().map(Worker::key).collect::<Vec<_>>();
        assert_eq!(ids(&merge(&local(), &unread)), ids(&local()));
        let gone = vec![RemoteFleet {
            id: "retired".into(),
            host: "fm-office".into(),
            fleet: Some(remote_fleet()),
            read: Freshness::default(),
        }];
        assert_eq!(ids(&merge(&local(), &gone)), ids(&local()));
    }

    fn good_turn() -> Turn {
        Turn {
            fleets: vec![("office".into(), Ok(remote_fleet()))],
            hosts: vec![(
                "fm-office".into(),
                parse_host("fm-office", ANSWER).map_err(|e| e.to_string()),
            )],
        }
    }

    #[test]
    fn an_unreachable_remote_keeps_its_last_good_data_and_says_why() {
        let (mut remotes, mut hosts) = (Vec::new(), Vec::new());
        let (errors, total) = apply(&mut remotes, &mut hosts, &registry(), good_turn(), 100);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(total, 2);
        assert_eq!(remotes[0].read.ok_at, Some(100));
        assert_eq!(hosts[0].read.ok_at, Some(100));

        let refused = "exit 255: ssh: connect to host fm-office port 22: Connection timed out";
        let down = Turn {
            fleets: vec![("office".into(), Err(format!("fleet: {refused}")))],
            hosts: vec![("fm-office".into(), Err(format!("host: {refused}")))],
        };
        let (errors, total) = apply(&mut remotes, &mut hosts, &registry(), down, 200);
        assert_eq!(total, 2);
        assert_eq!(errors.len(), 2, "every read failed: {errors:?}");
        assert!(
            errors[0].starts_with("office: fleet: exit 255"),
            "{errors:?}"
        );
        assert!(
            errors[1].starts_with("fm-office: host: exit 255"),
            "{errors:?}"
        );
        // The last good readings stay, with when they were made.
        assert_eq!(remotes[0].fleet.as_ref().unwrap().workers.len(), 2);
        assert_eq!(remotes[0].read.ok_at, Some(100));
        assert!(remotes[0].read.error.is_some());
        assert_eq!(hosts[0].host.as_ref().unwrap().cpus, 8);
        assert_eq!(hosts[0].read.ok_at, Some(100));
        assert!(
            hosts[0]
                .read
                .error
                .as_deref()
                .unwrap()
                .contains("timed out")
        );
        // The merged fleet still shows the remote's workers.
        let merged = merge(&local(), &remotes);
        assert!(merged.workers.iter().any(|w| w.key() == "office/scout-b"));

        // It recovers on the next good read.
        let (errors, _) = apply(&mut remotes, &mut hosts, &registry(), good_turn(), 300);
        assert!(errors.is_empty());
        assert_eq!(remotes[0].read.error, None);
        assert_eq!(hosts[0].read.ok_at, Some(300));
    }

    #[test]
    fn a_remote_dropped_from_the_registry_is_forgotten() {
        let (mut remotes, mut hosts) = (Vec::new(), Vec::new());
        apply(&mut remotes, &mut hosts, &registry(), good_turn(), 100);
        let (errors, total) = apply(&mut remotes, &mut hosts, &[], Turn::default(), 200);
        assert_eq!((errors.len(), total), (0, 0));
        assert!(remotes.is_empty() && hosts.is_empty());
    }
}
