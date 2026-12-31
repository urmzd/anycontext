//! Read-only Markdown exports. They are never live sessions or resume targets.
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use rayon::prelude::*;
use regex::Regex;
use sha2::{Digest, Sha256};

use super::ir::*;
use crate::{
    config::shared_sessions_dir,
    error::{AppError, Result},
};

// Only the conversation export directories. Never scan unrelated notes, raw
// attachments, or memory files next to them.
const SOURCES: &[&str] = &[
    "claude-code",
    "codex",
    "claude-code-cloud",
    "claude-ai",
    "chatgpt",
];

fn root() -> PathBuf {
    shared_sessions_dir().join("history")
}

pub fn sources() -> Vec<String> {
    let dir = root();
    SOURCES
        .iter()
        .filter(|s| !dir.is_symlink() && dir.join(s).symlink_metadata().is_ok_and(|m| m.is_dir()))
        .map(|s| s.to_string())
        .collect()
}

fn files(slug: &str) -> impl Iterator<Item = PathBuf> {
    walkdir::WalkDir::new(root().join(slug))
        .follow_root_links(false)
        .max_depth(12)
        .into_iter()
        .filter_entry(|e| {
            e.file_name() != "raw" && !e.file_name().to_string_lossy().starts_with('.')
        })
        .filter_map(std::result::Result::ok)
        .filter(|e| {
            e.file_type().is_file()
                && e.file_name() != "INDEX.md"
                && e.path().extension().is_some_and(|x| x == "md")
        })
        .map(|e| e.into_path())
}

fn date(s: &str, utc: bool) -> Option<DateTime<Utc>> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc));
    }
    let naive = NaiveDateTime::parse_from_str(s.trim_end_matches(" UTC"), "%Y-%m-%d %H:%M").ok()?;
    if utc || s.ends_with(" UTC") {
        Some(naive.and_utc())
    } else {
        Local
            .from_local_datetime(&naive)
            .single()
            .map(|t| t.to_utc())
    }
}

// Require an exact speaker line followed by an exporter timestamp. Ordinary
// Markdown headings inside an answer are not turns.
static TURN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?m)^## (User|Claude|ChatGPT|Codex|Assistant)\r?\n\r?\n",
        r"\*([0-9][0-9T:+. Z-]{15,39}(?: UTC)?)\*\r?\n\r?\n"
    ))
    .unwrap()
});

fn field<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines()
        .find_map(|line| {
            line.strip_prefix("- ")?
                .strip_prefix(name)?
                .strip_prefix(": ")
        })
        .map(str::trim)
        .filter(|v| !v.is_empty() && *v != "-")
}

fn metadata(slug: &str, path: &Path, text: &str) -> Option<SessionMetaIR> {
    let (head, _) = text.split_once("\n## ")?;
    let title = head.lines().next()?.strip_prefix("# ")?;
    let id = ["Thread id", "Conversation id", "Session id", "Record ID"]
        .iter()
        .find_map(|label| field(head, label))?;
    let created = field(head, "Created")?;
    let started_at = date(created, false)?;
    let first = TURN.captures(text)?;
    date(&first[2], created.ends_with(" UTC"))?;
    let first_prompt = (&first[1] == "User").then(|| {
        text[first.get(0).unwrap().end()..]
            .trim_start()
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(100)
            .collect()
    });
    Some(SessionMetaIR {
        lineage: Default::default(),
        id: id.to_string(),
        tool_slug: slug.into(),
        cwd: field(head, "Folder").map(str::to_owned),
        project: field(head, "Repos").map(str::to_owned),
        started_at: Some(started_at),
        first_prompt,
        // Some exporters use the complete first prompt as the title.
        summary: Some(title.chars().take(240).collect()),
        source_path: Some(path.to_path_buf()),
    })
}

fn header(slug: &str, path: &Path) -> Option<SessionMetaIR> {
    const INITIAL: usize = 16 * 1024;
    const MAX_HEADER: usize = 1024 * 1024;
    let mut file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(INITIAL as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    let meta = metadata(slug, path, &String::from_utf8_lossy(&bytes));
    if meta.is_some() || bytes.len() < INITIAL || !bytes.starts_with(b"# ") {
        return meta;
    }
    // A long title can push the ID and first speaker beyond the fast path.
    file.take((MAX_HEADER - INITIAL) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    metadata(slug, path, &String::from_utf8_lossy(&bytes))
}

pub fn list(sources: &[String]) -> Vec<SessionMetaIR> {
    let mut rows: Vec<_> = sources
        .iter()
        .flat_map(|slug| {
            let paths: Vec<_> = files(slug).collect();
            paths
                .into_par_iter()
                .filter_map(|p| header(slug, &p))
                .collect::<Vec<_>>()
        })
        .collect();
    rows.sort_by(|a, b| {
        b.started_at
            .cmp(&a.started_at)
            .then(a.source_path.cmp(&b.source_path))
    });
    // Exports can contain identical copies in several folders. Never equate
    // changed documents merely because they share a session ID.
    let mut seen = HashSet::new();
    let mut duplicates = HashSet::new();
    for m in &rows {
        let key = (m.tool_slug.clone(), m.id.clone());
        if !seen.insert(key.clone()) {
            duplicates.insert(key);
        }
    }
    let mut contents = HashSet::new();
    rows.retain(|m| {
        !duplicates.contains(&(m.tool_slug.clone(), m.id.clone()))
            || m.source_path
                .as_deref()
                .and_then(|p| fs::read(p).ok())
                .is_none_or(|b| contents.insert((m.tool_slug.clone(), Sha256::digest(b))))
    });
    rows
}

pub fn load(meta: &SessionMetaIR) -> Result<SessionIR> {
    let path = meta
        .source_path
        .as_ref()
        .ok_or_else(|| AppError::SessionNotFound(meta.id.clone()))?;
    let text = fs::read_to_string(path)?;
    let fresh = metadata(&meta.tool_slug, path, &text)
        .filter(|m| m.id == meta.id)
        .ok_or_else(|| AppError::Other("History document changed during search".into()))?;
    let head = text.split_once("\n## ").unwrap().0;
    let utc = field(head, "Created").is_some_and(|s| s.ends_with(" UTC"));
    let mut turns = TURN
        .captures_iter(&text)
        .filter_map(|c| {
            let role = if &c[1] == "User" {
                RoleIR::User
            } else {
                RoleIR::Assistant
            };
            Some((c.get(0)?.range(), role, date(&c[2], utc)?))
        })
        .peekable();
    let mut messages = Vec::new();
    while let Some((range, role, time)) = turns.next() {
        let end = turns.peek().map_or(text.len(), |(next, _, _)| next.start);
        let body = text[range.end..end].trim();
        if !body.is_empty() {
            messages.push(MessageIR {
                role,
                timestamp: Some(time),
                content: vec![ContentBlockIR::Text {
                    text: body.to_string(),
                }],
            });
        }
    }
    Ok(SessionIR {
        id: fresh.id,
        lineage: Default::default(),
        tool_slug: fresh.tool_slug,
        cwd: fresh.cwd,
        project: fresh.project,
        started_at: fresh.started_at,
        ended_at: messages.last().and_then(|m| m.timestamp),
        first_prompt: fresh.first_prompt,
        summary: fresh.summary,
        messages,
        model: field(head, "Model").map(str::to_owned),
        branch: field(head, "Branch").map(str::to_owned),
        files_touched: Vec::new(),
        tools_used: Vec::new(),
        delegations: Vec::new(),
        extensions: Default::default(),
    })
}

// A key selects one file even if another export has the same ID. No user
// input or Markdown text is interpolated as a path or shell command.
pub fn key(path: &Path) -> String {
    hex::encode(Sha256::digest(path.as_os_str().as_encoded_bytes()))
}

pub fn export(slug: &str, requested: &str) -> Result<SessionIR> {
    let slug = if slug == "claude" {
        "claude-code"
    } else {
        slug
    };
    if sources().iter().any(|s| s == slug)
        && let Some(path) = files(slug).find(|p| key(p) == requested)
        && let Some(meta) = header(slug, &path)
    {
        return load(&meta);
    }
    Err(AppError::Other(
        "Expected a document key from session search --history".into(),
    ))
}
