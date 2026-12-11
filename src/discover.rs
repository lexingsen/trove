//! Discovery of conversation histories stored on this machine by code agents.
//!
//! Each provider is a self-contained reader: it knows where the agent keeps its
//! sessions and how to turn them into `DiscoveredSession`s. Discovery is
//! read-only; importing and updating the local library happens in `app.rs`.
//!
//! Supported today:
//!
//! | Provider | Storage |
//! | --- | --- |
//! | Claude Code | `~/.claude/projects/**/*.jsonl` |
//! | Codex | `~/.codex/sessions/**/rollout-*.jsonl` |
//! | Gemini CLI | `~/.gemini/tmp/*/chats/*.json` |
//! | OpenCode | `~/.local/share/opencode/storage/{session,message,part}` |
//! | Zed | `~/Library/Application Support/Zed/threads/threads.db` (zstd) |
//! | Continue | `~/.continue/sessions/*.json` |
//! | Cursor | `state.vscdb` chat/composer keys |
//! | Cline / Roo Code | VS Code `globalStorage/*/tasks/*` |
//! | Aider | `~/.aider.chat.history.md` |
//!
//! Parsers are deliberately tolerant: a malformed line or session is skipped
//! rather than failing the whole provider.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use serde_json::Value;

use crate::model::{Message, Role, truncate_chars};

/// Only the most recent sessions are scanned, to keep a rescan quick.
const MAX_SESSIONS_PER_PROVIDER: usize = 300;
const MAX_FILES_PER_PROVIDER: usize = 400;
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// Upper bound on how much message text is inspected per session when
/// filtering. The title, project and external id are always checked in full;
/// only the message bodies are capped so that typing in the search box stays
/// responsive even with very long histories.
const MAX_SEARCH_CONTENT_CHARS: usize = 2000;

#[derive(Clone, Debug)]
pub struct DiscoveredSession {
    pub provider_id: &'static str,
    pub provider_name: &'static str,
    pub external_id: String,
    pub title: String,
    pub project: Option<String>,
    pub updated_at: i64,
    pub messages: Vec<Message>,
    pub path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct DiscoverReport {
    pub provider_id: &'static str,
    pub provider_name: &'static str,
    pub root: PathBuf,
    pub available: bool,
    pub error: Option<String>,
    pub sessions: Vec<DiscoveredSession>,
}

impl DiscoverReport {
    fn missing(provider_id: &'static str, provider_name: &'static str, root: PathBuf) -> Self {
        Self {
            provider_id,
            provider_name,
            root,
            available: false,
            error: None,
            sessions: Vec::new(),
        }
    }

    fn failed(
        provider_id: &'static str,
        provider_name: &'static str,
        root: PathBuf,
        error: impl Into<String>,
    ) -> Self {
        Self {
            provider_id,
            provider_name,
            root,
            available: true,
            error: Some(error.into()),
            sessions: Vec::new(),
        }
    }

    fn from_sessions(
        provider_id: &'static str,
        provider_name: &'static str,
        root: PathBuf,
        mut sessions: Vec<DiscoveredSession>,
    ) -> Self {
        sessions.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
        sessions.truncate(MAX_SESSIONS_PER_PROVIDER);
        Self {
            provider_id,
            provider_name,
            root,
            available: true,
            error: None,
            sessions,
        }
    }
}

impl DiscoveredSession {
    /// Whether this session matches a free-text `query`.
    ///
    /// Matching is case-insensitive and trims surrounding whitespace. An empty
    /// (or whitespace-only) query matches everything. The title, project name
    /// and external id are checked in full; message bodies are only scanned up
    /// to [`MAX_SEARCH_CONTENT_CHARS`] characters per session to keep UI
    /// filtering cheap.
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        if self.title.to_lowercase().contains(&query) {
            return true;
        }
        if let Some(project) = &self.project
            && project.to_lowercase().contains(&query)
        {
            return true;
        }
        if self.external_id.to_lowercase().contains(&query) {
            return true;
        }

        let mut scanned = 0usize;
        for message in &self.messages {
            let remaining = MAX_SEARCH_CONTENT_CHARS.saturating_sub(scanned);
            if remaining == 0 {
                break;
            }
            let text: String = message.content.chars().take(remaining).collect();
            if text.to_lowercase().contains(&query) {
                return true;
            }
            scanned += text.chars().count();
        }
        false
    }
}

/// In-memory filter applied to discovered sessions before they are shown.
#[derive(Clone, Debug, Default)]
pub struct DiscoverFilter {
    /// Free-text query matched against title, project, external id and content.
    pub query: String,
    /// When set, only sessions from this provider id are kept.
    pub provider: Option<String>,
    /// When true, sessions already present in the library are hidden.
    pub only_pending: bool,
}

/// Returns the sessions matching `filter`, preserving the input order.
///
/// `existing(provider_id, external_id)` reports whether a session has already
/// been imported into the local library; it is only consulted when
/// [`DiscoverFilter::only_pending`] is set.
pub fn filter_sessions<'a>(
    sessions: &'a [DiscoveredSession],
    filter: &DiscoverFilter,
    existing: impl Fn(&str, &str) -> bool,
) -> Vec<&'a DiscoveredSession> {
    sessions
        .iter()
        .filter(|session| {
            let provider_matches = match filter.provider.as_deref() {
                Some(provider) => session.provider_id == provider,
                None => true,
            };
            provider_matches
                && (!filter.only_pending || !existing(session.provider_id, &session.external_id))
                && session.matches(&filter.query)
        })
        .collect()
}

/// Sorts discovered sessions by update time. The sort is stable, so sessions
/// with the same timestamp keep their relative order.
pub fn sort_sessions(sessions: &mut [&DiscoveredSession], newest_first: bool) {
    if newest_first {
        sessions.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
    } else {
        sessions.sort_by_key(|session| session.updated_at);
    }
}

/// Scans every provider. Safe to call from a background executor.
#[allow(dead_code)] // kept for tests and future one-shot callers; the UI cancels.
pub fn scan_all() -> Vec<DiscoverReport> {
    scan_all_with(None)
}

/// Like [`scan_all`], but stops early once `cancel` is set.
///
/// The flag is checked before each provider and between files inside each
/// provider. Reports for providers that were already discovered are still
/// returned, possibly with a partial session list.
pub fn scan_all_cancellable(cancel: &AtomicBool) -> Vec<DiscoverReport> {
    scan_all_with(Some(cancel))
}

fn scan_all_with(cancel: Option<&AtomicBool>) -> Vec<DiscoverReport> {
    let scanners: [fn(Option<&AtomicBool>) -> DiscoverReport; 9] = [
        scan_claude_code,
        scan_codex,
        scan_gemini,
        scan_opencode,
        scan_zed,
        scan_continue,
        scan_cursor,
        scan_cline,
        scan_aider,
    ];
    let mut reports = Vec::with_capacity(scanners.len());
    for scanner in scanners {
        if is_cancelled(cancel) {
            break;
        }
        reports.push(scanner(cancel));
    }
    reports
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    matches!(cancel, Some(flag) if flag.load(Ordering::Relaxed))
}

// ==================== paths ====================

fn home_join(parts: &[&str]) -> PathBuf {
    let mut path = crate::store::home_dir();
    for part in parts {
        path.push(part);
    }
    path
}

fn now_ts() -> i64 {
    chrono::Utc::now().timestamp()
}

fn file_mtime(path: &Path) -> i64 {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_else(now_ts)
}

fn read_json(path: &Path) -> Option<Value> {
    let meta = fs::metadata(path).ok()?;
    if meta.len() > MAX_FILE_BYTES {
        return None;
    }
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn read_text(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if meta.len() > MAX_FILE_BYTES {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn parse_rfc3339(value: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|datetime| datetime.timestamp())
}

fn json_timestamp(value: &Value) -> Option<i64> {
    match value {
        Value::String(text) => parse_rfc3339(text),
        Value::Number(number) => {
            let raw = number.as_i64()?;
            // Heuristic: values above 10^12 are milliseconds.
            Some(if raw > 1_000_000_000_000 {
                raw / 1000
            } else {
                raw
            })
        }
        _ => None,
    }
}

/// Collects files with the given extension, newest first, up to `limit`.
fn newest_files(dir: &Path, extension: &str, max_depth: usize, limit: usize) -> Vec<PathBuf> {
    let mut files = Vec::new();
    collect_files(dir, extension, max_depth, &mut files);
    files.sort_by_cached_key(|path| std::cmp::Reverse(file_mtime(path)));
    files.truncate(limit);
    files
}

fn collect_files(dir: &Path, extension: &str, depth: usize, out: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_files(&path, extension, depth - 1, out);
        } else if path
            .extension()
            .map(|ext| ext.eq_ignore_ascii_case(extension))
            .unwrap_or(false)
        {
            out.push(path);
        }
    }
}

fn immediate_dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
        .map(|entry| entry.path())
        .collect()
}

fn first_user_title(messages: &[Message], fallback: &str) -> String {
    messages
        .iter()
        .find(|message| message.role == Role::User)
        .map(|message| truncate_chars(message.content.trim(), 80).replace('\n', " "))
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

fn project_name(path: &str) -> Option<String> {
    let trimmed = path.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    Path::new(trimmed)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
}

/// Extracts plain text from the many content shapes used by agents.
fn extract_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => {
            let mut parts = Vec::new();
            for block in blocks {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    let kind = block.get("type").and_then(Value::as_str).unwrap_or("text");
                    if !matches!(
                        kind,
                        "tool_use" | "tool_result" | "thinking" | "reasoning" | "image"
                    ) {
                        parts.push(text.to_string());
                    }
                } else if let Some(text) = block.as_str() {
                    parts.push(text.to_string());
                }
            }
            parts.join("\n")
        }
        Value::Object(map) => {
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                return text.to_string();
            }
            if let Some(parts) = map.get("parts").and_then(Value::as_array) {
                return extract_text(&Value::Array(parts.clone()));
            }
            String::new()
        }
        _ => String::new(),
    }
}

fn push_message(messages: &mut Vec<Message>, role: Role, content: String) {
    let content = content.trim().to_string();
    if !content.is_empty() {
        messages.push(Message { role, content });
    }
}

// ==================== Claude Code ====================

fn scan_claude_code(cancel: Option<&AtomicBool>) -> DiscoverReport {
    let id = "claude-code";
    let name = "Claude Code";
    let root = home_join(&[".claude", "projects"]);
    if !root.is_dir() {
        return DiscoverReport::missing(id, name, root);
    }

    let files = newest_files(&root, "jsonl", 3, MAX_FILES_PER_PROVIDER);
    let mut sessions = Vec::new();
    for path in files {
        if is_cancelled(cancel) {
            break;
        }
        if let Some(raw) = read_text(&path)
            && let Some(session) = parse_claude_jsonl(&raw, &path)
        {
            sessions.push(session);
        }
    }
    DiscoverReport::from_sessions(id, name, root, sessions)
}

fn parse_claude_jsonl(raw: &str, path: &Path) -> Option<DiscoveredSession> {
    let mut messages = Vec::new();
    let mut session_id = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut cwd: Option<String> = None;
    let mut first_ts = 0i64;
    let mut last_ts = 0i64;

    for line in raw.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if value
            .get("isSidechain")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            continue;
        }
        if let Some(found) = value.get("sessionId").and_then(Value::as_str)
            && !found.is_empty()
        {
            session_id = found.to_string();
        }
        if let Some(found) = value.get("cwd").and_then(Value::as_str) {
            cwd = Some(found.to_string());
        }
        if let Some(timestamp) = value
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_rfc3339)
        {
            if first_ts == 0 {
                first_ts = timestamp;
            }
            last_ts = last_ts.max(timestamp);
        }

        let role = match value.get("type").and_then(Value::as_str) {
            Some("user") => Role::User,
            Some("assistant") => Role::Assistant,
            _ => continue,
        };
        let content = value
            .get("message")
            .and_then(|message| message.get("content"))
            .map(extract_text)
            .unwrap_or_default();
        push_message(&mut messages, role, content);
    }

    if messages.is_empty() {
        return None;
    }
    let updated_at = last_ts.max(file_mtime(path));
    let title = first_user_title(&messages, "Claude Code 会话");
    Some(DiscoveredSession {
        provider_id: "claude-code",
        provider_name: "Claude Code",
        external_id: session_id,
        title,
        project: cwd.as_deref().and_then(project_name),
        updated_at: updated_at.max(first_ts),
        messages,
        path: path.to_path_buf(),
    })
}

// ==================== Codex ====================

fn scan_codex(cancel: Option<&AtomicBool>) -> DiscoverReport {
    let id = "codex";
    let name = "Codex";
    let root = home_join(&[".codex", "sessions"]);
    if !root.is_dir() {
        return DiscoverReport::missing(id, name, root);
    }

    let files = newest_files(&root, "jsonl", 5, MAX_FILES_PER_PROVIDER);
    let mut sessions = Vec::new();
    for path in files {
        if is_cancelled(cancel) {
            break;
        }
        if let Some(raw) = read_text(&path)
            && let Some(session) = parse_codex_jsonl(&raw, &path)
        {
            sessions.push(session);
        }
    }
    DiscoverReport::from_sessions(id, name, root, sessions)
}

fn parse_codex_jsonl(raw: &str, path: &Path) -> Option<DiscoveredSession> {
    let mut messages = Vec::new();
    let mut fallback_messages = Vec::new();
    let mut session_id = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut cwd: Option<String> = None;
    let mut first_ts = 0i64;
    let mut last_ts = 0i64;

    for line in raw.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(timestamp) = value
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_rfc3339)
        {
            if first_ts == 0 {
                first_ts = timestamp;
            }
            last_ts = last_ts.max(timestamp);
        }

        match value.get("type").and_then(Value::as_str) {
            Some("session_meta") => {
                let payload = &value["payload"];
                if let Some(found) = payload.get("id").and_then(Value::as_str) {
                    session_id = found.to_string();
                }
                if let Some(found) = payload.get("cwd").and_then(Value::as_str) {
                    cwd = Some(found.to_string());
                }
            }
            Some("event_msg") => {
                let payload = &value["payload"];
                let role = match payload.get("type").and_then(Value::as_str) {
                    Some("user_message") => Role::User,
                    Some("agent_message") => Role::Assistant,
                    _ => continue,
                };
                let content = payload
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                push_message(&mut messages, role, content);
            }
            Some("response_item") => {
                let payload = &value["payload"];
                if payload.get("type").and_then(Value::as_str) != Some("message") {
                    continue;
                }
                let role = match payload.get("role").and_then(Value::as_str) {
                    Some("user") => Role::User,
                    Some("assistant") => Role::Assistant,
                    _ => continue,
                };
                let content = payload.get("content").map(extract_text).unwrap_or_default();
                push_message(&mut fallback_messages, role, content);
            }
            _ => {}
        }
    }

    if messages.is_empty() {
        messages = fallback_messages;
    }
    if messages.is_empty() {
        return None;
    }
    let updated_at = last_ts.max(file_mtime(path));
    let title = first_user_title(&messages, "Codex 会话");
    Some(DiscoveredSession {
        provider_id: "codex",
        provider_name: "Codex",
        external_id: session_id,
        title,
        project: cwd.as_deref().and_then(project_name),
        updated_at: updated_at.max(first_ts),
        messages,
        path: path.to_path_buf(),
    })
}

// ==================== Gemini CLI ====================

fn scan_gemini(cancel: Option<&AtomicBool>) -> DiscoverReport {
    let id = "gemini-cli";
    let name = "Gemini CLI";
    let root = home_join(&[".gemini", "tmp"]);
    if !root.is_dir() {
        return DiscoverReport::missing(id, name, root);
    }

    let mut sessions = Vec::new();
    for project_dir in immediate_dirs(&root) {
        if is_cancelled(cancel) {
            break;
        }
        let chats_dir = project_dir.join("chats");
        if !chats_dir.is_dir() {
            continue;
        }
        let project = fs::read_to_string(project_dir.join(".project_root"))
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        for path in newest_files(&chats_dir, "json", 1, MAX_FILES_PER_PROVIDER) {
            if is_cancelled(cancel) {
                break;
            }
            let Some(value) = read_json(&path) else {
                continue;
            };
            if let Some(session) = parse_gemini_session(&value, &path, project.as_deref()) {
                sessions.push(session);
            }
        }
    }
    DiscoverReport::from_sessions(id, name, root, sessions)
}

fn parse_gemini_session(
    value: &Value,
    path: &Path,
    project_root: Option<&str>,
) -> Option<DiscoveredSession> {
    let list = value.get("messages")?.as_array()?;
    let mut messages = Vec::new();
    for item in list {
        let kind = item
            .get("type")
            .or_else(|| item.get("role"))
            .and_then(Value::as_str)
            .unwrap_or("assistant");
        let role = match kind {
            "user" | "human" => Role::User,
            "gemini" | "model" | "assistant" => Role::Assistant,
            _ => continue,
        };
        let content = item
            .get("content")
            .or_else(|| item.get("displayContent"))
            .map(extract_text)
            .unwrap_or_default();
        push_message(&mut messages, role, content);
    }
    if messages.is_empty() {
        return None;
    }

    let session_id = value
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().to_string())
                .unwrap_or_default()
        });
    let updated_at = value
        .get("lastUpdated")
        .and_then(Value::as_str)
        .and_then(parse_rfc3339)
        .or_else(|| {
            value
                .get("startTime")
                .and_then(Value::as_str)
                .and_then(parse_rfc3339)
        })
        .unwrap_or_else(|| file_mtime(path));

    Some(DiscoveredSession {
        provider_id: "gemini-cli",
        provider_name: "Gemini CLI",
        external_id: session_id,
        title: first_user_title(&messages, "Gemini CLI 会话"),
        project: project_root.and_then(project_name),
        updated_at,
        messages,
        path: path.to_path_buf(),
    })
}

// ==================== OpenCode ====================

fn scan_opencode(cancel: Option<&AtomicBool>) -> DiscoverReport {
    let id = "opencode";
    let name = "OpenCode";
    let storage = home_join(&[".local", "share", "opencode", "storage"]);
    let root = storage.join("session");
    if !root.is_dir() {
        return DiscoverReport::missing(id, name, root);
    }

    let mut sessions = Vec::new();
    for project_dir in immediate_dirs(&root) {
        if is_cancelled(cancel) {
            break;
        }
        for path in newest_files(&project_dir, "json", 1, MAX_FILES_PER_PROVIDER) {
            if is_cancelled(cancel) {
                break;
            }
            let Some(value) = read_json(&path) else {
                continue;
            };
            if let Some(session) = parse_opencode_session(&value, &path, &storage) {
                sessions.push(session);
            }
        }
    }
    DiscoverReport::from_sessions(id, name, root, sessions)
}

fn parse_opencode_session(value: &Value, path: &Path, storage: &Path) -> Option<DiscoveredSession> {
    let session_id = value.get("id")?.as_str()?.to_string();
    let message_dir = storage.join("message").join(&session_id);
    if !message_dir.is_dir() {
        return None;
    }

    let mut message_files = Vec::new();
    collect_files(&message_dir, "json", 2, &mut message_files);
    let mut ordered = Vec::new();
    for file in message_files {
        if let Some(value) = read_json(&file) {
            let created = value
                .get("time")
                .and_then(|time| time.get("created"))
                .and_then(json_timestamp)
                .unwrap_or(0);
            ordered.push((created, value));
        }
    }
    ordered.sort_by_key(|(created, _)| *created);

    let mut messages = Vec::new();
    for (_, message) in ordered {
        let role = match message.get("role").and_then(Value::as_str) {
            Some("user") => Role::User,
            Some("assistant") => Role::Assistant,
            _ => continue,
        };
        let Some(message_id) = message.get("id").and_then(Value::as_str) else {
            continue;
        };
        let part_dir = storage.join("part").join(message_id);
        let mut parts = Vec::new();
        collect_files(&part_dir, "json", 1, &mut parts);
        let mut text = String::new();
        for part in parts {
            let Some(value) = read_json(&part) else {
                continue;
            };
            if value.get("type").and_then(Value::as_str) == Some("text")
                && let Some(chunk) = value.get("text").and_then(Value::as_str)
            {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(chunk);
            }
        }
        push_message(&mut messages, role, text);
    }
    if messages.is_empty() {
        return None;
    }

    let updated_at = value
        .get("time")
        .and_then(|time| time.get("updated"))
        .and_then(json_timestamp)
        .unwrap_or_else(|| file_mtime(path));
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| first_user_title(&messages, "OpenCode 会话"));

    Some(DiscoveredSession {
        provider_id: "opencode",
        provider_name: "OpenCode",
        external_id: session_id,
        title,
        project: value
            .get("directory")
            .and_then(Value::as_str)
            .and_then(project_name),
        updated_at,
        messages,
        path: path.to_path_buf(),
    })
}

// ==================== Zed ====================

fn zed_threads_db() -> PathBuf {
    if cfg!(target_os = "windows") {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local)
                .join("Zed")
                .join("threads")
                .join("threads.db");
        }
    }
    if cfg!(target_os = "macos") {
        home_join(&[
            "Library",
            "Application Support",
            "Zed",
            "threads",
            "threads.db",
        ])
    } else {
        home_join(&[".local", "share", "zed", "threads", "threads.db"])
    }
}

fn scan_zed(cancel: Option<&AtomicBool>) -> DiscoverReport {
    let id = "zed";
    let name = "Zed";
    let db = zed_threads_db();
    if !db.is_file() {
        return DiscoverReport::missing(id, name, db);
    }

    let result = (|| -> Result<Vec<DiscoveredSession>, String> {
        let conn =
            rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(|error| error.to_string())?;
        let mut statement = conn
            .prepare("SELECT id, summary, data, updated_at FROM threads")
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(|error| error.to_string())?;

        let mut sessions = Vec::new();
        for row in rows.flatten() {
            if is_cancelled(cancel) {
                break;
            }
            let (thread_id, summary, data, updated_at) = row;
            let Ok(json_bytes) = zstd::stream::decode_all(&data[..]) else {
                continue;
            };
            let Ok(value) = serde_json::from_slice::<Value>(&json_bytes) else {
                continue;
            };
            let Some(messages) = parse_zed_messages(&value) else {
                continue;
            };
            if messages.is_empty() {
                continue;
            }
            let title = value
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_string)
                .filter(|title| !title.trim().is_empty())
                .unwrap_or(summary);
            sessions.push(DiscoveredSession {
                provider_id: "zed",
                provider_name: "Zed",
                external_id: thread_id,
                title: if title.trim().is_empty() {
                    first_user_title(&messages, "Zed 会话")
                } else {
                    title
                },
                project: None,
                updated_at: parse_rfc3339(&updated_at).unwrap_or_else(now_ts),
                messages,
                path: db.clone(),
            });
        }
        Ok(sessions)
    })();

    match result {
        Ok(sessions) => DiscoverReport::from_sessions(id, name, db, sessions),
        Err(error) => DiscoverReport::failed(id, name, db, error),
    }
}

fn parse_zed_messages(value: &Value) -> Option<Vec<Message>> {
    let list = value.get("messages")?.as_array()?;
    let mut messages = Vec::new();
    for item in list {
        let Some(object) = item.as_object() else {
            continue;
        };
        let (role, body) = if let Some(body) = object.get("User") {
            (Role::User, body)
        } else if let Some(body) = object.get("Agent") {
            (Role::Assistant, body)
        } else {
            continue;
        };
        let mut text = String::new();
        if let Some(blocks) = body.get("content").and_then(Value::as_array) {
            for block in blocks {
                if let Some(chunk) = block.get("Text").and_then(Value::as_str) {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(chunk);
                }
            }
        }
        push_message(&mut messages, role, text);
    }
    Some(messages)
}

// ==================== Continue ====================

fn scan_continue(cancel: Option<&AtomicBool>) -> DiscoverReport {
    let id = "continue";
    let name = "Continue";
    let root = home_join(&[".continue", "sessions"]);
    if !root.is_dir() {
        return DiscoverReport::missing(id, name, root);
    }

    let mut sessions = Vec::new();
    for path in newest_files(&root, "json", 1, MAX_FILES_PER_PROVIDER) {
        if is_cancelled(cancel) {
            break;
        }
        if path.file_name().and_then(|name| name.to_str()) == Some("sessions.json") {
            continue;
        }
        let Some(value) = read_json(&path) else {
            continue;
        };
        if let Some(session) = parse_continue_session(&value, &path) {
            sessions.push(session);
        }
    }
    DiscoverReport::from_sessions(id, name, root, sessions)
}

fn parse_continue_session(value: &Value, path: &Path) -> Option<DiscoveredSession> {
    let history = value
        .get("history")
        .and_then(Value::as_array)
        .or_else(|| value.get("messages").and_then(Value::as_array))?;
    let mut messages = Vec::new();
    for item in history {
        let message = item.get("message").unwrap_or(item);
        let role = match message.get("role").and_then(Value::as_str) {
            Some("user") => Role::User,
            Some("assistant") => Role::Assistant,
            _ => continue,
        };
        let content = message.get("content").map(extract_text).unwrap_or_default();
        push_message(&mut messages, role, content);
    }
    if messages.is_empty() {
        return None;
    }

    let session_id = value
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().to_string())
                .unwrap_or_default()
        });
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| first_user_title(&messages, "Continue 会话"));

    Some(DiscoveredSession {
        provider_id: "continue",
        provider_name: "Continue",
        external_id: session_id,
        title,
        project: value
            .get("workspaceDirectory")
            .and_then(Value::as_str)
            .and_then(project_name),
        updated_at: file_mtime(path),
        messages,
        path: path.to_path_buf(),
    })
}

// ==================== Cursor ====================

fn cursor_roots() -> Vec<PathBuf> {
    if cfg!(target_os = "windows") {
        if let Ok(roaming) = std::env::var("APPDATA") {
            return vec![PathBuf::from(roaming).join("Cursor").join("User")];
        }
    }
    if cfg!(target_os = "macos") {
        vec![home_join(&[
            "Library",
            "Application Support",
            "Cursor",
            "User",
        ])]
    } else {
        vec![home_join(&[".config", "Cursor", "User"])]
    }
}

fn scan_cursor(cancel: Option<&AtomicBool>) -> DiscoverReport {
    let id = "cursor";
    let name = "Cursor";
    let roots = cursor_roots();
    let root = roots
        .first()
        .cloned()
        .unwrap_or_else(|| home_join(&["Cursor"]));
    if !root.is_dir() {
        return DiscoverReport::missing(id, name, root);
    }

    let mut db_paths = vec![root.join("globalStorage").join("state.vscdb")];
    let workspace_root = root.join("workspaceStorage");
    for workspace in immediate_dirs(&workspace_root) {
        if is_cancelled(cancel) {
            break;
        }
        let db = workspace.join("state.vscdb");
        if db.is_file() {
            db_paths.push(db);
        }
    }

    let mut sessions = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut error = None;
    for db in db_paths {
        if is_cancelled(cancel) {
            break;
        }
        if !db.is_file() {
            continue;
        }
        match read_cursor_db(&db, cancel) {
            Ok(mut found) => {
                for session in found.drain(..) {
                    if seen.insert(session.external_id.clone()) {
                        sessions.push(session);
                    }
                }
            }
            Err(found) => error = Some(found),
        }
    }

    let mut report = DiscoverReport::from_sessions(id, name, root, sessions);
    if report.sessions.is_empty()
        && let Some(error) = error
    {
        report.error = Some(error);
    }
    report
}

fn read_cursor_db(
    db: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<DiscoveredSession>, String> {
    let conn =
        rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|error| error.to_string())?;
    let mut statement = conn
        .prepare(
            "SELECT key, value FROM ItemTable \
             WHERE key LIKE '%aichat%' OR key LIKE '%composer%' OR key LIKE '%chatdata%'",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
        })
        .map_err(|error| error.to_string())?;

    let updated_at = file_mtime(db);
    let mut sessions = Vec::new();
    for row in rows.flatten() {
        if is_cancelled(cancel) {
            break;
        }
        let (key, bytes) = row;
        let Ok(raw) = String::from_utf8(bytes) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        sessions.extend(parse_cursor_value(&key, &value, db, updated_at));
    }
    Ok(sessions)
}

fn parse_cursor_value(
    key: &str,
    value: &Value,
    db: &Path,
    updated_at: i64,
) -> Vec<DiscoveredSession> {
    let mut sessions = Vec::new();

    if let Some(tabs) = value.get("tabs").and_then(Value::as_array) {
        for tab in tabs {
            let id = tab
                .get("tabId")
                .or_else(|| tab.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| key.to_string());
            let mut messages = Vec::new();
            if let Some(bubbles) = tab.get("bubbles").and_then(Value::as_array) {
                for bubble in bubbles {
                    let role = match bubble.get("type").and_then(Value::as_str) {
                        Some("user") => Role::User,
                        Some("ai") | Some("assistant") => Role::Assistant,
                        _ => continue,
                    };
                    let content = bubble
                        .get("text")
                        .or_else(|| bubble.get("richText"))
                        .map(extract_text)
                        .unwrap_or_default();
                    push_message(&mut messages, role, content);
                }
            }
            if messages.is_empty() {
                continue;
            }
            let title = tab
                .get("chatTitle")
                .and_then(Value::as_str)
                .map(str::to_string)
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| first_user_title(&messages, "Cursor 会话"));
            sessions.push(DiscoveredSession {
                provider_id: "cursor",
                provider_name: "Cursor",
                external_id: format!("tab:{id}"),
                title,
                project: None,
                updated_at,
                messages,
                path: db.to_path_buf(),
            });
        }
        return sessions;
    }

    if key.starts_with("composerData:") {
        let id = key.trim_start_matches("composerData:").to_string();
        let conversation = value
            .get("conversation")
            .and_then(Value::as_array)
            .or_else(|| value.get("messages").and_then(Value::as_array));
        let Some(conversation) = conversation else {
            return sessions;
        };
        let mut messages = Vec::new();
        for item in conversation {
            let kind = item
                .get("type")
                .and_then(Value::as_i64)
                .or_else(|| item.get("type").and_then(Value::as_str).map(|_| 0));
            let role = match kind {
                Some(1) => Role::User,
                Some(2) => Role::Assistant,
                _ => match item.get("role").and_then(Value::as_str) {
                    Some("user") => Role::User,
                    Some("assistant") => Role::Assistant,
                    _ => continue,
                },
            };
            let content = item
                .get("text")
                .or_else(|| item.get("content"))
                .map(extract_text)
                .unwrap_or_default();
            push_message(&mut messages, role, content);
        }
        if !messages.is_empty() {
            sessions.push(DiscoveredSession {
                provider_id: "cursor",
                provider_name: "Cursor",
                external_id: format!("composer:{id}"),
                title: first_user_title(&messages, "Cursor 会话"),
                project: None,
                updated_at,
                messages,
                path: db.to_path_buf(),
            });
        }
    }

    sessions
}

// ==================== Cline / Roo Code ====================

fn vscode_bases() -> Vec<PathBuf> {
    let apps = ["Code", "Cursor", "Windsurf", "VSCodium"];
    let windows_root = if cfg!(target_os = "windows") {
        std::env::var("APPDATA").ok().map(PathBuf::from)
    } else {
        None
    };
    let mac = cfg!(target_os = "macos");
    apps.into_iter()
        .map(|app| {
            if let Some(base) = &windows_root {
                base.join(app).join("User")
            } else if mac {
                home_join(&["Library", "Application Support", app, "User"])
            } else {
                home_join(&[".config", app, "User"])
            }
        })
        .collect()
}

fn vscode_global_storage_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = vscode_bases()
        .into_iter()
        .map(|base| base.join("globalStorage"))
        .filter(|base| base.is_dir())
        .collect();
    roots.push(home_join(&[
        ".vscode-server",
        "data",
        "User",
        "globalStorage",
    ]));
    roots
}

fn scan_cline(cancel: Option<&AtomicBool>) -> DiscoverReport {
    let id = "cline";
    let name = "Cline / Roo Code";
    let mut sessions = Vec::new();
    let mut any_available = false;
    let mut root = vscode_bases()
        .into_iter()
        .next()
        .map(|base| {
            base.join("globalStorage")
                .join("saoudrizwan.claude-dev")
                .join("tasks")
        })
        .unwrap_or_else(|| home_join(&["globalStorage"]));

    for base in vscode_global_storage_roots() {
        if is_cancelled(cancel) {
            break;
        }
        for extension in [
            "saoudrizwan.claude-dev",
            "rooveterinaryinc.roo-cline",
            "cline.cline",
        ] {
            if is_cancelled(cancel) {
                break;
            }
            let tasks = base.join(extension).join("tasks");
            if !tasks.is_dir() {
                continue;
            }
            any_available = true;
            root = tasks.clone();
            for task_dir in immediate_dirs(&tasks) {
                if is_cancelled(cancel) {
                    break;
                }
                let Some(session) = parse_cline_task(&task_dir) else {
                    continue;
                };
                sessions.push(session);
            }
        }
    }

    if !any_available {
        return DiscoverReport::missing(id, name, root);
    }
    DiscoverReport::from_sessions(id, name, root, sessions)
}

fn parse_cline_task(task_dir: &Path) -> Option<DiscoveredSession> {
    let task_id = task_dir.file_name()?.to_string_lossy().to_string();
    let mut messages = Vec::new();

    let api_path = task_dir.join("api_conversation_history.json");
    if let Some(Value::Array(items)) = read_json(&api_path) {
        for item in items {
            let role = match item.get("role").and_then(Value::as_str) {
                Some("user") => Role::User,
                Some("assistant") => Role::Assistant,
                _ => continue,
            };
            let content = item.get("content").map(extract_text).unwrap_or_default();
            push_message(&mut messages, role, content);
        }
    }

    if messages.is_empty()
        && let Some(Value::Array(items)) = read_json(&task_dir.join("ui_messages.json"))
    {
        for item in items {
            let kind = item
                .get("say")
                .or_else(|| item.get("ask"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let role = if kind == "user_feedback" {
                Role::User
            } else {
                Role::Assistant
            };
            let content = item
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            push_message(&mut messages, role, content);
        }
    }

    if messages.is_empty() {
        return None;
    }
    let updated_at = file_mtime(task_dir);
    let title = read_json(&task_dir.join("task_metadata.json"))
        .and_then(|value| {
            value
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| first_user_title(&messages, "Cline 任务"));

    Some(DiscoveredSession {
        provider_id: "cline",
        provider_name: "Cline / Roo Code",
        external_id: task_id,
        title,
        project: None,
        updated_at,
        messages,
        path: task_dir.to_path_buf(),
    })
}

// ==================== Aider ====================

fn scan_aider(cancel: Option<&AtomicBool>) -> DiscoverReport {
    let id = "aider";
    let name = "Aider";
    let root = home_join(&[".aider.chat.history.md"]);
    if !root.is_file() {
        return DiscoverReport::missing(id, name, root);
    }

    let mut sessions = Vec::new();
    if !is_cancelled(cancel)
        && let Some(raw) = read_text(&root)
        && let Some(session) = parse_aider_history(&raw, &root)
    {
        sessions.push(session);
    }
    DiscoverReport::from_sessions(id, name, root, sessions)
}

fn parse_aider_history(raw: &str, path: &Path) -> Option<DiscoveredSession> {
    let mut messages = Vec::new();
    let mut current_user: Option<String> = None;
    let mut assistant = String::new();

    let flush = |user: &mut Option<String>, assistant: &mut String, messages: &mut Vec<Message>| {
        if let Some(user) = user.take() {
            push_message(messages, Role::User, user);
        }
        push_message(messages, Role::Assistant, assistant.clone());
        assistant.clear();
    };

    for line in raw.lines() {
        if let Some(prompt) = line.strip_prefix("#### ") {
            flush(&mut current_user, &mut assistant, &mut messages);
            current_user = Some(prompt.trim().to_string());
            continue;
        }
        if line.starts_with("> ") || line.starts_with("# aider chat") {
            continue;
        }
        if current_user.is_some() {
            assistant.push_str(line);
            assistant.push('\n');
        }
    }
    flush(&mut current_user, &mut assistant, &mut messages);

    if messages.is_empty() {
        return None;
    }
    Some(DiscoveredSession {
        provider_id: "aider",
        provider_name: "Aider",
        external_id: path.to_string_lossy().to_string(),
        title: first_user_title(&messages, "Aider 会话"),
        project: None,
        updated_at: file_mtime(path),
        messages,
        path: path.to_path_buf(),
    })
}

// ==================== tests ====================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_claude_jsonl_and_skips_tool_blocks() {
        let raw = r#"{"type":"user","sessionId":"s1","cwd":"/Users/me/proj","timestamp":"2026-01-01T10:00:00Z","message":{"role":"user","content":"第一个问题"}}
{"type":"assistant","isSidechain":false,"timestamp":"2026-01-01T10:00:05Z","message":{"role":"assistant","content":[{"type":"text","text":"回答"},{"type":"tool_use","text":"ignore"}]}}
{"type":"assistant","isSidechain":true,"message":{"role":"assistant","content":[{"type":"text","text":"子代理"}]}}"#;
        let session = parse_claude_jsonl(raw, Path::new("/tmp/s1.jsonl")).unwrap();
        assert_eq!(session.external_id, "s1");
        assert_eq!(session.project.as_deref(), Some("proj"));
        assert_eq!(session.messages.len(), 2);
        assert_eq!(session.messages[1].content, "回答");
    }

    #[test]
    fn parses_codex_event_messages() {
        let raw = r#"{"timestamp":"2026-01-01T10:00:00Z","type":"session_meta","payload":{"id":"c1","cwd":"/Users/me/repo"}}
{"timestamp":"2026-01-01T10:00:01Z","type":"event_msg","payload":{"type":"user_message","message":"修复 bug"}}
{"timestamp":"2026-01-01T10:00:02Z","type":"event_msg","payload":{"type":"agent_message","message":"已修复"}}"#;
        let session = parse_codex_jsonl(raw, Path::new("/tmp/c1.jsonl")).unwrap();
        assert_eq!(session.external_id, "c1");
        assert_eq!(session.messages.len(), 2);
        assert_eq!(session.messages[1].content, "已修复");
    }

    #[test]
    fn parses_gemini_session() {
        let value: Value = serde_json::from_str(
            r#"{"sessionId":"g1","lastUpdated":"2026-01-01T10:00:00Z","messages":[{"type":"user","content":"你好"},{"type":"gemini","content":[{"text":"你好！"}]}]}"#,
        )
        .unwrap();
        let session =
            parse_gemini_session(&value, Path::new("/tmp/g1.json"), Some("/Users/me/ai")).unwrap();
        assert_eq!(session.external_id, "g1");
        assert_eq!(session.project.as_deref(), Some("ai"));
        assert_eq!(session.messages.len(), 2);
    }

    #[test]
    fn parses_zed_thread_json() {
        let value: Value = serde_json::from_str(
            r#"{"title":"线程","messages":[{"User":{"id":"u","content":[{"Text":"问题"}]}},{"Agent":{"content":[{"Thinking":{"text":"想"}},{"Text":"回答"}]}}]}"#,
        )
        .unwrap();
        let messages = parse_zed_messages(&value).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1].content, "回答");
    }

    #[test]
    fn parses_aider_history() {
        let raw = "# aider chat started at 2026-01-01\n\n#### 帮我改代码\n改好了\n\n#### 再改一处\n也改好了\n";
        let session = parse_aider_history(raw, Path::new("/tmp/.aider.chat.history.md")).unwrap();
        assert_eq!(session.messages.len(), 4);
    }

    fn sample(
        provider_id: &'static str,
        external_id: &str,
        title: &str,
        project: Option<&str>,
        updated_at: i64,
        contents: &[&str],
    ) -> DiscoveredSession {
        DiscoveredSession {
            provider_id,
            provider_name: "Test",
            external_id: external_id.to_string(),
            title: title.to_string(),
            project: project.map(str::to_string),
            updated_at,
            messages: contents
                .iter()
                .map(|content| Message {
                    role: Role::User,
                    content: (*content).to_string(),
                })
                .collect(),
            path: PathBuf::from("/tmp/test-session.jsonl"),
        }
    }

    #[test]
    fn matches_title_project_external_id_and_content_case_insensitively() {
        let session = sample(
            "claude-code",
            "ext-42",
            "Fix parser bug",
            Some("Ophel"),
            10,
            &["hello world"],
        );
        assert!(session.matches(""));
        assert!(session.matches("   "));
        assert!(session.matches("  FIX parser "));
        assert!(session.matches("ophel"));
        assert!(session.matches("EXT-42"));
        assert!(session.matches("HELLO"));
        assert!(!session.matches("missing"));
    }

    #[test]
    fn matches_only_scans_first_two_thousand_content_chars() {
        let early = format!("{}needle", "a".repeat(1990));
        let late = format!("{}haystack", "b".repeat(2500));
        let session = sample("claude-code", "ext", "title", None, 1, &[&early, &late]);
        assert!(session.matches("needle"));
        // The second message starts after the 2000-char scan budget.
        assert!(!session.matches("haystack"));
    }

    fn existing(provider_id: &str, external_id: &str) -> bool {
        provider_id == "claude-code" && external_id == "a"
    }

    #[test]
    fn filters_by_provider_pending_and_query_preserving_order() {
        let sessions = [
            sample("claude-code", "a", "Alpha", None, 30, &[]),
            sample("codex", "b", "Beta", None, 20, &[]),
            sample("claude-code", "c", "Gamma", None, 10, &[]),
        ];

        let filter = DiscoverFilter {
            query: String::new(),
            provider: Some("claude-code".to_string()),
            only_pending: true,
        };
        let ids: Vec<&str> = filter_sessions(&sessions, &filter, existing)
            .iter()
            .map(|session| session.external_id.as_str())
            .collect();
        assert_eq!(ids, vec!["c"]);

        let filter = DiscoverFilter {
            query: "beta".to_string(),
            ..Default::default()
        };
        let ids: Vec<&str> = filter_sessions(&sessions, &filter, existing)
            .iter()
            .map(|session| session.external_id.as_str())
            .collect();
        assert_eq!(ids, vec!["b"]);
    }

    #[test]
    fn sorts_sessions_by_update_time_in_both_directions() {
        let sessions = [
            sample("claude-code", "a", "A", None, 30, &[]),
            sample("codex", "b", "B", None, 10, &[]),
            sample("cline", "c", "C", None, 20, &[]),
        ];
        let mut refs: Vec<&DiscoveredSession> = sessions.iter().collect();

        sort_sessions(&mut refs, true);
        let ids: Vec<&str> = refs.iter().map(|s| s.external_id.as_str()).collect();
        assert_eq!(ids, vec!["a", "c", "b"]);

        sort_sessions(&mut refs, false);
        let ids: Vec<&str> = refs.iter().map(|s| s.external_id.as_str()).collect();
        assert_eq!(ids, vec!["b", "c", "a"]);
    }

    #[test]
    fn cancellable_scan_stops_immediately_when_flag_is_preset() {
        let cancel = AtomicBool::new(true);
        let reports = scan_all_cancellable(&cancel);
        assert!(reports.is_empty());
    }
}

#[cfg(test)]
mod smoke {
    use super::*;

    #[test]
    #[ignore = "depends on the local machine's agent histories"]
    fn scans_local_histories() {
        let reports = scan_all();
        for report in &reports {
            println!(
                "{:<20} available={} sessions={:>3} root={} err={:?}",
                report.provider_name,
                report.available,
                report.sessions.len(),
                report.root.display(),
                report.error
            );
            for session in report.sessions.iter().take(2) {
                println!(
                    "    [{}] {} msgs={} project={:?}",
                    session.external_id,
                    session.title,
                    session.messages.len(),
                    session.project
                );
            }
        }
    }
}
