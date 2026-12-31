use super::adapters;
use super::ir::SessionMetaIR;
use crate::error::Result;

/// Discover sessions from all available adapters, merged and sorted by date (newest first).
pub fn discover_all_sessions() -> Result<Vec<SessionMetaIR>> {
    discover_where(|_| true)
}

/// Skip unrelated vendor directories before reading their session headers.
pub fn discover_where(include: impl Fn(&str) -> bool) -> Result<Vec<SessionMetaIR>> {
    let mut all = Vec::new();
    for adapter in adapters::available_session_adapters() {
        if include(adapter.tool_slug())
            && let Ok(sessions) = adapter.list_sessions()
        {
            all.extend(sessions);
        }
    }
    all.sort_by_key(|b| std::cmp::Reverse(b.started_at));
    Ok(all)
}
