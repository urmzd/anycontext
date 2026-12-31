//! Private, immutable snapshots of vendor transcripts and their portable JSON representation.
use super::{
    adapter::SessionAdapter,
    adapters,
    ir::{SessionIR, SessionMetaIR},
};
use crate::{
    config,
    error::{AppError, Result},
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, BufReader, Read, Write},
    path::{Path, PathBuf},
};

pub fn reader(path: &Path) -> Result<Box<dyn Read>> {
    let file = fs::File::open(path)?;
    if path.extension().is_some_and(|x| x == "zst") {
        Ok(Box::new(zstd::Decoder::new(file)?))
    } else {
        Ok(Box::new(file))
    }
}

pub fn read_json(path: &Path) -> Result<SessionIR> {
    Ok(serde_json::from_reader(BufReader::new(reader(path)?))?)
}

fn root() -> PathBuf {
    config::shared_sessions_dir().join("archive/v2")
}

#[derive(serde::Serialize)]
pub struct Report {
    pub stored: usize,
    pub unchanged: usize,
    pub failed: usize,
    pub path: PathBuf,
}

pub fn run(source: Option<&str>) -> Result<Report> {
    let tools = match source {
        Some(s) => vec![super::get_adapter(s)?],
        None => adapters::available_session_adapters(),
    };
    let mut report = Report {
        stored: 0,
        unchanged: 0,
        failed: 0,
        path: root(),
    };
    for tool in tools {
        for meta in tool.list_sessions()? {
            match snapshot(tool.as_ref(), &meta) {
                Ok((_, true)) => report.stored += 1,
                Ok((_, false)) => report.unchanged += 1,
                Err(err) => {
                    report.failed += 1;
                    eprintln!("{} {}: {err}", tool.tool_slug(), meta.id);
                }
            }
        }
    }
    Ok(report)
}

/// A JSON export contains full tool output. Publish only a complete, private file.
pub fn export_json(path: &Path, session: &SessionIR) -> Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    if path.extension().is_some_and(|ext| ext == "zst") {
        write_compressed(file.as_file_mut(), session)?;
    } else {
        let mut writer = io::BufWriter::new(file.as_file_mut());
        serde_json::to_writer_pretty(&mut writer, session)?;
        writer.flush()?;
    }
    file.persist(path).map_err(|err| err.error)?;
    Ok(())
}

fn write_compressed(file: impl Write, value: &impl serde::Serialize) -> Result<()> {
    let mut encoder = zstd::Encoder::new(io::BufWriter::new(file), 3)?;
    serde_json::to_writer(&mut encoder, value)?;
    encoder.finish()?.flush()?;
    Ok(())
}

pub fn snapshot(tool: &dyn SessionAdapter, meta: &SessionMetaIR) -> Result<(PathBuf, bool)> {
    let src = meta
        .source_path
        .as_deref()
        .ok_or_else(|| AppError::Other("missing transcript path".into()))?;
    let before = fs::symlink_metadata(src)?;
    if !before.is_file() {
        return Err(AppError::Other("expected a regular transcript".into()));
    }
    let base = root().join(tool.tool_slug());
    fs::create_dir_all(&base)?;
    // Keep distinct files with a shared session ID (including Gemini checkpoints).
    let mut hash = Sha256::new();
    hash.update(src.as_os_str().as_encoded_bytes());
    let origin = hex::encode(hash.clone().finalize());
    hash.update([0]);
    let mut input = fs::File::open(src)?;
    let mut buf = [0; 65536];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    let original_key = hex::encode(hash.clone().finalize());
    // A new child or corrected sidecar changes the normalized snapshot even
    // when the vendor has not appended anything to the parent transcript.
    if !meta.lineage.empty() {
        hash.update(serde_json::to_vec(&meta.lineage)?);
    }
    let dest = base.join(hex::encode(hash.finalize()));
    let json = dest.join("session.json.zst");
    let raw = if tool.tool_slug() == "gemini-cli" {
        "raw.json.zst"
    } else {
        "raw.jsonl.zst"
    };
    if json.is_file() && dest.join(raw).is_file() && dest.join("meta.json").is_file() {
        return Ok((json, false));
    }
    let tmp = tempfile::Builder::new()
        .prefix(".snapshot-")
        .tempdir_in(&base)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700))?;
    }
    let out = tmp.path().join(raw);
    if src.extension().is_some_and(|x| x == "zst") {
        io::copy(&mut fs::File::open(src)?, &mut fs::File::create(out)?)?;
    } else {
        zstd::stream::copy_encode(fs::File::open(src)?, fs::File::create(out)?, 3)?;
    }
    let session = tool.load_from_meta(meta)?;
    let after = fs::metadata(src)?;
    if before.len() != after.len() || before.modified()? != after.modified()? {
        return Err(AppError::Other(
            "transcript changed during capture, retry archive".into(),
        ));
    }
    write_compressed(
        fs::File::create(tmp.path().join("session.json.zst"))?,
        &session,
    )?;
    serde_json::to_writer(fs::File::create(tmp.path().join("meta.json"))?, meta)?;
    fs::write(tmp.path().join("source-key"), original_key)?;
    // Order revisions without relying on directory order or a copied file's mtime.
    let revision = (origin, chrono::Utc::now());
    serde_json::to_writer(
        fs::File::create(tmp.path().join("revision.json"))?,
        &revision,
    )?;
    fs::rename(tmp.path(), dest)?;
    Ok((json, true))
}

fn snapshot_path(slug: &str, key: &str) -> Result<PathBuf> {
    if key.len() != 64 || !key.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(AppError::Other(
            "expected a snapshot key from search --archived".into(),
        ));
    }
    let current = root().join(slug).join(key).join("session.json.zst");
    if current.exists() {
        return Ok(current);
    }
    Ok(config::shared_sessions_dir()
        .join("archive/v1")
        .join(slug)
        .join(key)
        .join("session.json.zst"))
}

pub fn load(slug: &str, key: &str) -> Result<SessionIR> {
    read_json(&snapshot_path(slug, key)?)
}

/// A pinned key identifies a snapshot directory. Check the transcript against
/// its own metadata as well as the requested tool before forwarding content.
pub fn load_pinned(slug: &str, key: &str) -> Result<SessionIR> {
    let path = snapshot_path(slug, key)?;
    let meta: SessionMetaIR = serde_json::from_slice(&fs::read(path.with_file_name("meta.json"))?)?;
    if meta.tool_slug != slug {
        return Err(AppError::Other("Snapshot identity mismatch".into()));
    }
    checked_session(read_json(&path)?, &meta)
}

pub fn checked_session(session: SessionIR, meta: &SessionMetaIR) -> Result<SessionIR> {
    if session.id != meta.id || session.tool_slug != meta.tool_slug {
        return Err(AppError::Other("Snapshot identity mismatch".into()));
    }
    Ok(session)
}

pub fn list() -> Result<Vec<SessionMetaIR>> {
    let mut rows = Vec::new();
    for tool in adapters::all_session_adapters() {
        let mut upgraded = std::collections::HashSet::new();
        for (legacy, base) in [
            (false, root()),
            (true, config::shared_sessions_dir().join("archive/v1")),
        ] {
            let dir = base.join(tool.tool_slug());
            if !dir.exists() {
                continue;
            }
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                if !entry.file_type()?.is_dir()
                    || entry.file_name().to_string_lossy().starts_with('.')
                {
                    continue;
                }
                if entry.file_name().len() != 64
                    || !entry
                        .file_name()
                        .as_encoded_bytes()
                        .iter()
                        .all(u8::is_ascii_hexdigit)
                {
                    continue;
                }
                if legacy && upgraded.contains(entry.file_name().to_string_lossy().as_ref()) {
                    continue;
                }
                let path = entry.path().join("meta.json");
                let mut meta: SessionMetaIR = match fs::read(&path)
                    .map_err(AppError::from)
                    .and_then(|bytes| Ok(serde_json::from_slice(&bytes)?))
                {
                    Ok(meta) => meta,
                    Err(err) => {
                        eprintln!("Skipping {}: {err}", path.display());
                        continue;
                    }
                };
                meta.tool_slug = tool.tool_slug().into();
                meta.source_path = Some(entry.path().join("session.json.zst"));
                if !legacy && let Ok(key) = fs::read_to_string(entry.path().join("source-key")) {
                    upgraded.insert(key);
                }
                rows.push(meta);
            }
        }
    }
    rows.sort_by_key(|m| std::cmp::Reverse(m.started_at));
    Ok(rows)
}

/// Only collapse revisions captured from the same file. Legacy snapshots
/// without provenance and distinct checkpoints require an explicit key.
pub fn newest_revision(rows: &[SessionMetaIR]) -> Option<&Path> {
    let mut origin = None;
    let mut newest = None;
    let mut tied = false;
    for row in rows {
        let path = row.source_path.as_deref()?;
        if rows.len() == 1 {
            return Some(path);
        }
        let data = fs::read(path.with_file_name("revision.json")).ok()?;
        let (key, captured): (String, chrono::DateTime<chrono::Utc>) =
            serde_json::from_slice(&data).ok()?;
        if origin
            .replace(key.clone())
            .is_some_and(|previous| previous != key)
        {
            return None;
        }
        match newest {
            Some((time, _)) if time > captured => (),
            Some((time, _)) if time == captured => tied = true,
            _ => {
                newest = Some((captured, path));
                tied = false;
            }
        }
    }
    newest.filter(|_| !tied).map(|(_, path)| path)
}
