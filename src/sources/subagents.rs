//! Each Claude worker's subagents, read from Claude Code's own session files
//! under `<claude projects root>/<worktree slug>/`. This is the one source
//! that reads a harness's files directly rather than a documented contract
//! (see docs/upstream.md); it only reads.
//!
//! A refresh reads little: each subagent's small `meta.json`, its
//! transcript's size and time, the transcript's first line once, and its
//! tail only when it grew. Prompt and output text are never deserialized:
//! the line structs below carry only a time, a model and token counts.

use crate::model::{Fleet, Subagent, Subagents};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// The first tail read, doubled until a line with token counts turns up.
const TAIL_FIRST: u64 = 64 << 10;
const TAIL_MAX: u64 = 1 << 20;
/// The longest first line read for the start time.
const FIRST_LINE_MAX: u64 = 1 << 20;

/// Claude Code's projects folder: `$CLAUDE_CONFIG_DIR/projects` when that is
/// set, else `~/.claude/projects`.
pub fn projects_root(config_dir: Option<&OsStr>, home: Option<&Path>) -> Option<PathBuf> {
    match config_dir.filter(|d| !d.is_empty()) {
        Some(d) => Some(PathBuf::from(d).join("projects")),
        None => Some(home?.join(".claude").join("projects")),
    }
}

/// The folder name Claude Code gives a working directory: every character
/// that is not an ASCII letter or digit becomes `-`.
pub fn slug(worktree: &Path) -> String {
    worktree
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// A worker whose subagents are read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub harness: String,
    pub worktree: Option<PathBuf>,
}

/// The fleet's own workers: a secondmate's children run in its home, not
/// here.
pub fn targets(fleet: &Fleet) -> Vec<Target> {
    fleet
        .workers
        .iter()
        .filter(|w| w.parent.is_none())
        .map(|w| Target {
            id: w.id.clone(),
            harness: w.harness.clone(),
            worktree: w.worktree.clone(),
        })
        .collect()
}

/// One read of every worker's subagents, and the workers that failed.
pub struct SubagentRead {
    pub subagents: BTreeMap<String, Subagents>,
    pub errors: Vec<String>,
    /// How many workers could not be read at all.
    pub failed: usize,
}

/// What is kept of one transcript between reads.
#[derive(Default)]
struct Seen {
    /// From the first line, once it has been read whole.
    started_at: Option<Option<i64>>,
    /// The size the tail was last read at, and what it said.
    tail_at: Option<u64>,
    model: Option<String>,
    tokens: Option<u64>,
    /// The parent found by searching its siblings for the call that started
    /// it: searched once.
    parent: Option<Option<String>>,
}

/// Reads subagents, keeping what it learned of each transcript so a refresh
/// reads only what changed.
pub struct SubagentReader {
    root: PathBuf,
    seen: HashMap<PathBuf, Seen>,
    /// Each worker's last good reading, kept when a read fails.
    last: BTreeMap<String, Subagents>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Meta {
    agent_type: String,
    description: String,
    tool_use_id: Option<String>,
    spawn_depth: Option<u32>,
    model: Option<String>,
    picked_effort_model: Option<String>,
    finished: bool,
}

#[derive(Deserialize)]
struct FirstLine {
    timestamp: Option<String>,
}

#[derive(Deserialize)]
struct TailLine {
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    model: Option<String>,
    usage: Option<Usage>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Usage {
    input_tokens: u64,
    cache_creation_input_tokens: u64,
    cache_read_input_tokens: u64,
    output_tokens: u64,
}

/// One subagent as listed, before the tree is built.
struct Found {
    agent: Subagent,
    transcript: PathBuf,
    tool_use_id: Option<String>,
}

impl SubagentReader {
    pub fn new(root: PathBuf) -> Self {
        SubagentReader {
            root,
            seen: HashMap::new(),
            last: BTreeMap::new(),
        }
    }

    pub fn read(&mut self, targets: &[Target]) -> SubagentRead {
        let mut out = SubagentRead {
            subagents: BTreeMap::new(),
            errors: Vec::new(),
            failed: 0,
        };
        let mut live = Vec::new();
        for t in targets {
            let read = if t.harness != "claude" {
                Ok(Subagents::Unavailable)
            } else if let Some(wt) = &t.worktree {
                self.read_worker(wt, &mut live, &mut out.errors, &t.id)
                    .map(Subagents::Read)
            } else {
                Ok(Subagents::Read(Vec::new()))
            };
            match read {
                Ok(s) => {
                    out.subagents.insert(t.id.clone(), s);
                }
                Err(e) => {
                    out.failed += 1;
                    out.errors.push(format!("{}: {e}", t.id));
                    if let Some(prev) = self.last.get(&t.id) {
                        out.subagents.insert(t.id.clone(), prev.clone());
                    }
                }
            }
        }
        // Forget transcripts of sessions no longer read.
        self.seen.retain(|p, _| live.contains(p));
        self.last.clone_from(&out.subagents);
        out
    }

    /// The subagents of the newest session in the worktree's folder.
    fn read_worker(
        &mut self,
        worktree: &Path,
        live: &mut Vec<PathBuf>,
        errors: &mut Vec<String>,
        id: &str,
    ) -> io::Result<Vec<Subagent>> {
        let dir = self.root.join(slug(worktree));
        let Some(session) = newest_session(&dir)? else {
            return Ok(Vec::new());
        };
        let sub = dir.join(session).join("subagents");
        let entries = match fs::read_dir(&sub) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut found = Vec::new();
        for entry in entries {
            let name = entry?.file_name();
            let Some(agent) = name
                .to_str()
                .and_then(|n| n.strip_prefix("agent-")?.strip_suffix(".meta.json"))
            else {
                continue;
            };
            match self.read_agent(&sub, agent) {
                Ok(Some(f)) => {
                    live.push(f.transcript.clone());
                    found.push(f);
                }
                // Not written yet, or removed while listing.
                Ok(None) => {}
                Err(e) => errors.push(format!("{id}: agent-{agent}: {e}")),
            }
        }
        self.resolve_parents(&found);
        Ok(tree(found, &self.seen))
    }

    fn read_agent(&mut self, dir: &Path, id: &str) -> io::Result<Option<Found>> {
        let meta_path = dir.join(format!("agent-{id}.meta.json"));
        let transcript = dir.join(format!("agent-{id}.jsonl"));
        let (meta, info) = match (fs::read(&meta_path), fs::metadata(&transcript)) {
            (Ok(m), Ok(i)) => (m, i),
            (Err(e), _) | (_, Err(e)) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            (Err(e), _) | (_, Err(e)) => return Err(e),
        };
        let meta: Meta = serde_json::from_slice(&meta)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let written_at = info
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let size = info.len();
        let seen = self.seen.entry(transcript.clone()).or_default();
        if seen.started_at.is_none() {
            seen.started_at = first_time(&transcript)?;
        }
        if seen.tail_at != Some(size) {
            let (model, tokens) = tail(&transcript, size)?;
            seen.tail_at = Some(size);
            // A tail with no call yet keeps what an earlier one found.
            if tokens.is_some() {
                seen.model = model;
                seen.tokens = tokens;
            }
        }
        Ok(Some(Found {
            agent: Subagent {
                id: id.to_string(),
                depth: meta.spawn_depth.unwrap_or(1).max(1),
                description: meta.description,
                agent_type: meta.agent_type,
                model: seen
                    .model
                    .clone()
                    .or(meta.picked_effort_model)
                    .or(meta.model),
                started_at: seen.started_at.flatten(),
                written_at,
                finished: meta.finished,
                tokens: seen.tokens,
            },
            transcript,
            tool_use_id: meta.tool_use_id,
        }))
    }

    /// Find, once, the sibling whose transcript holds the call that started
    /// each nested subagent.
    fn resolve_parents(&mut self, found: &[Found]) {
        for f in found.iter().filter(|f| f.agent.depth > 1) {
            if self
                .seen
                .get(&f.transcript)
                .is_some_and(|s| s.parent.is_some())
            {
                continue;
            }
            let parent = f.tool_use_id.as_deref().and_then(|call| {
                found
                    .iter()
                    .filter(|p| p.agent.depth + 1 == f.agent.depth)
                    .find(|p| contains(&p.transcript, call.as_bytes()).unwrap_or(false))
                    .map(|p| p.agent.id.clone())
            });
            self.seen.entry(f.transcript.clone()).or_default().parent = Some(parent);
        }
    }
}

/// The newest `<session>.jsonl` directly in `dir`, by modification time:
/// the worker's live session. Pool slots are reused, so older sessions in
/// the same folder belong to earlier tasks.
fn newest_session(dir: &Path) -> io::Result<Option<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut best: Option<(std::time::SystemTime, String)> = None;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(".jsonl")) else {
            continue;
        };
        let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else {
            continue;
        };
        if best.as_ref().is_none_or(|(t, _)| modified > *t) {
            best = Some((modified, stem.to_string()));
        }
    }
    Ok(best.map(|(_, s)| s))
}

/// The time of a transcript's first line, once that line is complete:
/// `None` while it is still being written.
fn first_time(path: &Path) -> io::Result<Option<Option<i64>>> {
    let mut line = Vec::new();
    BufReader::new(File::open(path)?.take(FIRST_LINE_MAX)).read_until(b'\n', &mut line)?;
    if line.last() != Some(&b'\n') {
        return Ok(None);
    }
    let time = serde_json::from_slice::<FirstLine>(&line)
        .ok()
        .and_then(|l| l.timestamp)
        .and_then(|t| crate::timefmt::parse_iso(&t));
    Ok(Some(time))
}

/// The model and token total of the last model call in a transcript of
/// `size` bytes, read from its tail.
fn tail(path: &Path, size: u64) -> io::Result<(Option<String>, Option<u64>)> {
    let mut file = File::open(path)?;
    let mut want = TAIL_FIRST;
    loop {
        let n = want.min(size);
        file.seek(SeekFrom::Start(size - n))?;
        let mut buf = Vec::with_capacity(n as usize);
        (&mut file).take(n).read_to_end(&mut buf)?;
        // The first line of a cut read is partial.
        let start = if n == size {
            0
        } else {
            buf.iter()
                .position(|b| *b == b'\n')
                .map_or(buf.len(), |i| i + 1)
        };
        for line in buf[start..].split(|b| *b == b'\n').rev() {
            if !line.windows(7).any(|w| w == b"\"usage\"") {
                continue;
            }
            if let Ok(TailLine {
                message:
                    Some(Message {
                        model,
                        usage: Some(u),
                    }),
            }) = serde_json::from_slice(line)
            {
                let total = u.input_tokens
                    + u.cache_creation_input_tokens
                    + u.cache_read_input_tokens
                    + u.output_tokens;
                return Ok((model, Some(total)));
            }
        }
        if n == size || want >= TAIL_MAX {
            return Ok((None, None));
        }
        want *= 2;
    }
}

/// Whether the file holds `needle`, read in chunks.
fn contains(path: &Path, needle: &[u8]) -> io::Result<bool> {
    let mut file = File::open(path)?;
    let mut buf = vec![0; 64 << 10];
    let mut keep = 0;
    loop {
        let n = file.read(&mut buf[keep..])?;
        if n == 0 {
            return Ok(false);
        }
        let end = keep + n;
        if buf[..end].windows(needle.len()).any(|w| w == needle) {
            return Ok(true);
        }
        // Keep the end, in case the needle straddles two chunks.
        keep = (needle.len() - 1).min(end);
        buf.copy_within(end - keep..end, 0);
    }
}

/// Subagents in tree order: each one followed by those it started, siblings
/// by start time. A nested one whose parent was not found goes under the
/// latest subagent one level up that started before it.
fn tree(found: Vec<Found>, seen: &HashMap<PathBuf, Seen>) -> Vec<Subagent> {
    let start = |a: &Subagent| (a.started_at.unwrap_or(i64::MAX), a.id.clone());
    let mut agents: Vec<Subagent> = found.iter().map(|f| f.agent.clone()).collect();
    agents.sort_by_key(start);
    let parent_of = |a: &Subagent| -> Option<String> {
        if a.depth <= 1 {
            return None;
        }
        let f = found.iter().find(|f| f.agent.id == a.id)?;
        seen.get(&f.transcript)
            .and_then(|s| s.parent.clone().flatten())
            .or_else(|| {
                agents
                    .iter()
                    .filter(|p| p.depth + 1 == a.depth && p.started_at <= a.started_at)
                    .max_by_key(|p| start(p))
                    .map(|p| p.id.clone())
            })
    };
    let parents: Vec<Option<String>> = agents.iter().map(parent_of).collect();
    let mut out = Vec::with_capacity(agents.len());
    fn visit(i: usize, agents: &[Subagent], parents: &[Option<String>], out: &mut Vec<Subagent>) {
        out.push(agents[i].clone());
        for (j, p) in parents.iter().enumerate() {
            if p.as_deref() == Some(agents[i].id.as_str()) {
                visit(j, agents, parents, out);
            }
        }
    }
    for (i, p) in parents.iter().enumerate() {
        // Roots, and nested ones whose parent is not listed.
        if p.as_ref()
            .is_none_or(|p| !agents.iter().any(|a| &a.id == p))
        {
            visit(i, &agents, &parents, &mut out);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SubagentState;
    use std::time::{Duration, SystemTime};

    const FIXTURE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/claude-projects"
    );
    const WORKTREE: &str = "/home/captain/.worktrees/pantry-82978c/2/pantry";
    const LIVE: &str = "5f1c0de0-0000-4000-8000-000000000001";
    const OLD: &str = "5f1c0de0-0000-4000-8000-000000000000";

    /// A copy of the fixture, with the earlier session older than the live
    /// one (a checkout does not keep file times).
    fn scratch(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("crowsnest-subagents-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        copy(Path::new(FIXTURE), &root);
        let dir = root.join(slug(Path::new(WORKTREE)));
        let at = |p: PathBuf, secs: u64| {
            File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(SystemTime::now() - Duration::from_secs(secs))
                .unwrap();
        };
        at(dir.join(format!("{OLD}.jsonl")), 86_400);
        at(dir.join(format!("{LIVE}.jsonl")), 5);
        root
    }

    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let dest = to.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                copy(&e.path(), &dest);
            } else {
                fs::copy(e.path(), dest).unwrap();
            }
        }
    }

    fn target(harness: &str, worktree: Option<&str>) -> Target {
        Target {
            id: "pantry-tour-followups".into(),
            harness: harness.into(),
            worktree: worktree.map(PathBuf::from),
        }
    }

    fn read(reader: &mut SubagentReader) -> Vec<Subagent> {
        let r = reader.read(&[target("claude", Some(WORKTREE))]);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        match r.subagents["pantry-tour-followups"].clone() {
            Subagents::Read(v) => v,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_slug_is_the_worktree_with_every_other_character_a_dash() {
        assert_eq!(
            slug(Path::new("/home/x/.treehouse/a-1/b")),
            "-home-x--treehouse-a-1-b"
        );
        assert_eq!(
            projects_root(None, Some(Path::new("/home/x"))),
            Some(PathBuf::from("/home/x/.claude/projects"))
        );
        assert_eq!(
            projects_root(Some(OsStr::new("/cfg")), Some(Path::new("/home/x"))),
            Some(PathBuf::from("/cfg/projects"))
        );
        assert_eq!(projects_root(Some(OsStr::new("")), None), None);
    }

    #[test]
    fn reads_the_live_sessions_subagents_as_a_tree() {
        let root = scratch("tree");
        let mut reader = SubagentReader::new(root.clone());
        let agents = read(&mut reader);
        let ids: Vec<(&str, u32)> = agents.iter().map(|a| (a.id.as_str(), a.depth)).collect();
        // The nested one sits under the agent whose transcript started it,
        // not under the latest one before it; the earlier session is left
        // out.
        assert_eq!(ids, [("a1fixture", 1), ("c3fixture", 2), ("b2fixture", 1)]);
        let a1 = &agents[0];
        assert_eq!(a1.description, "Survey the pantry schema");
        assert_eq!(a1.agent_type, "general-purpose");
        assert_eq!(a1.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(a1.tokens, Some(2 + 1608 + 235_552 + 3618));
        assert_eq!(
            a1.started_at,
            crate::timefmt::parse_iso("2026-11-19T14:01:01Z")
        );
        assert!(a1.finished);
        // The last line is cut mid-write: the call before it counts.
        let b2 = &agents[2];
        assert_eq!(b2.tokens, Some(5 + 2000 + 40_000 + 800));
        assert_eq!(b2.model.as_deref(), Some("claude-sonnet-5"));
        // No model call yet: the model the harness picked.
        let c3 = &agents[1];
        assert_eq!(c3.tokens, None);
        assert_eq!(c3.model.as_deref(), Some("claude-haiku-5"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn running_is_unfinished_and_written_within_the_threshold() {
        let root = scratch("state");
        let agents = read(&mut SubagentReader::new(root.clone()));
        let b2 = agents.iter().find(|a| a.id == "b2fixture").unwrap();
        let a1 = agents.iter().find(|a| a.id == "a1fixture").unwrap();
        let at = b2.written_at;
        assert_eq!(b2.state(at + 60, 120), SubagentState::Running);
        assert_eq!(b2.state(at + 121, 120), SubagentState::Finished);
        assert_eq!(a1.state(a1.written_at, 120), SubagentState::Finished);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_grown_transcript_is_read_again_from_its_tail() {
        let root = scratch("grow");
        let mut reader = SubagentReader::new(root.clone());
        read(&mut reader);
        let path = root
            .join(slug(Path::new(WORKTREE)))
            .join(LIVE)
            .join("subagents/agent-b2fixture.jsonl");
        let mut text = fs::read_to_string(&path).unwrap();
        text.push_str(
            "ing)\"}]}}\n{\"type\":\"assistant\",\"timestamp\":\"2026-11-19T14:08:00Z\",\"message\":{\"model\":\"claude-sonnet-5\",\"usage\":{\"input_tokens\":1,\"output_tokens\":9}}}\n",
        );
        fs::write(&path, text).unwrap();
        let b2 = read(&mut reader)
            .into_iter()
            .find(|a| a.id == "b2fixture")
            .unwrap();
        assert_eq!(b2.tokens, Some(10));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn other_harnesses_and_missing_folders() {
        let root = scratch("other");
        let mut reader = SubagentReader::new(root.clone());
        let r = reader.read(&[
            target("codex", Some(WORKTREE)),
            Target {
                id: "no-worktree".into(),
                ..target("claude", None)
            },
            Target {
                id: "no-session".into(),
                ..target("claude", Some("/nowhere/at/all"))
            },
        ]);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.subagents["pantry-tour-followups"], Subagents::Unavailable);
        assert_eq!(r.subagents["no-worktree"], Subagents::Read(Vec::new()));
        assert_eq!(r.subagents["no-session"], Subagents::Read(Vec::new()));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_long_tail_is_read_in_growing_pieces() {
        let root = scratch("long");
        let path = root.join("long.jsonl");
        let call = "{\"message\":{\"model\":\"m\",\"usage\":{\"input_tokens\":7}}}\n";
        let filler = format!("{{\"pad\":\"{}\"}}\n", "x".repeat(100 << 10));
        fs::write(&path, format!("{call}{filler}")).unwrap();
        let size = fs::metadata(&path).unwrap().len();
        assert_eq!(tail(&path, size).unwrap(), (Some("m".into()), Some(7)));
        assert!(contains(&path, b"\"input_tokens\":7").unwrap());
        assert!(!contains(&path, b"toolu_absent").unwrap());
        let _ = fs::remove_dir_all(root);
    }
}
