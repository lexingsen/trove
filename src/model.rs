//! Domain model for the Trove desktop app.
//!
//! The browser extension reads conversations out of the host page. The desktop
//! app keeps its own local library instead: conversations are imported from
//! Ophel-compatible exports and live next to folders, tags and the prompt
//! library in a single JSON document.

use serde::{Deserialize, Serialize};

pub const INBOX_ID: &str = "inbox";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    System,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

impl Message {
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: content.into(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: Role::Assistant,
            content: content.into(),
        }
    }
}

/// Where a conversation came from, when it was discovered on disk.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Origin {
    /// Stable provider id, e.g. `claude-code`, `codex`, `opencode`.
    pub provider: String,
    /// Session id inside that provider. Together with `provider` it is the
    /// identity used to update an imported conversation instead of duplicating it.
    pub id: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub url: String,
    #[serde(default = "inbox_id")]
    pub folder_id: String,
    #[serde(default)]
    pub tag_ids: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub messages: Vec<Message>,
    #[serde(default)]
    pub origin: Option<Origin>,
}

impl Conversation {
    pub fn word_count(&self) -> usize {
        self.messages
            .iter()
            .map(|m| m.content.chars().filter(|c| !c.is_whitespace()).count())
            .sum()
    }

    pub fn preview(&self) -> String {
        self.messages
            .first()
            .map(|m| first_line(&m.content, 72))
            .unwrap_or_default()
    }
}

/// A conversation that was deleted from the library and is kept in the
/// recycle bin until it is restored or purged.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrashedConversation {
    pub conversation: Conversation,
    /// Unix timestamp (seconds) of when the conversation was deleted.
    pub deleted_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Folder {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub is_default: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tag {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Prompt {
    pub id: String,
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub last_used_at: i64,
    /// How many times the prompt was copied or filled into a draft.
    #[serde(default)]
    pub usage_count: u64,
}

/// An ordered set of prompts for a multi-step workflow. Chains only store ids;
/// prompt content stays single-sourced in [`Prompt`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PromptChain {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub prompt_ids: Vec<String>,
}

/// Reader body-text scale. Stored by name so an older library file keeps
/// loading after the numeric mapping changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FontScale {
    Small,
    #[default]
    Standard,
    Large,
}

impl FontScale {
    pub const ALL: [FontScale; 3] = [FontScale::Small, FontScale::Standard, FontScale::Large];

    /// Multiplier applied to the reader's inherited text size.
    pub fn factor(self) -> f32 {
        match self {
            FontScale::Small => 0.92,
            FontScale::Standard => 1.0,
            FontScale::Large => 1.12,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            FontScale::Small => "小",
            FontScale::Standard => "标准",
            FontScale::Large => "大",
        }
    }
}

/// Reader line-height multiplier.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LineHeight {
    Compact,
    #[default]
    Standard,
    Loose,
}

impl LineHeight {
    pub const ALL: [LineHeight; 3] = [LineHeight::Compact, LineHeight::Standard, LineHeight::Loose];

    pub fn multiplier(self) -> f32 {
        match self {
            LineHeight::Compact => 1.45,
            LineHeight::Standard => 1.65,
            LineHeight::Loose => 1.85,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LineHeight::Compact => "紧凑",
            LineHeight::Standard => "标准",
            LineHeight::Loose => "宽松",
        }
    }
}

/// Maximum width of the centered reader column, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReaderWidth {
    Narrow,
    #[default]
    Standard,
    Wide,
    Full,
}

impl ReaderWidth {
    pub const ALL: [ReaderWidth; 4] = [
        ReaderWidth::Narrow,
        ReaderWidth::Standard,
        ReaderWidth::Wide,
        ReaderWidth::Full,
    ];

    pub fn max_width(self) -> f32 {
        match self {
            ReaderWidth::Narrow => 620.0,
            ReaderWidth::Standard => 720.0,
            ReaderWidth::Wide => 820.0,
            ReaderWidth::Full => 1200.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ReaderWidth::Narrow => "窄",
            ReaderWidth::Standard => "标准",
            ReaderWidth::Wide => "宽",
            ReaderWidth::Full => "满宽",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub dark: bool,
    #[serde(default = "default_accent")]
    pub accent: usize,
    /// Surface palette index (default, paper, cool gray, high contrast).
    #[serde(default)]
    pub surface: usize,
    #[serde(default = "default_true")]
    pub outline_visible: bool,
    /// When true, the dark/light mode follows the window (macOS) appearance;
    /// `dark` then only records the last applied mode.
    #[serde(default)]
    pub follow_system_theme: bool,
    #[serde(default)]
    pub font_scale: FontScale,
    #[serde(default)]
    pub line_height: LineHeight,
    #[serde(default)]
    pub reader_width: ReaderWidth,
    #[serde(default)]
    pub last_conversation: Option<String>,
    #[serde(default)]
    pub webdav_url: String,
    #[serde(default)]
    pub webdav_user: String,
    #[serde(default)]
    pub webdav_password: String,
    /// How WebDAV downloads resolve conversations that changed on both sides:
    /// `"newer"` (default), `"local"` or `"remote"`.
    #[serde(default = "default_webdav_conflict")]
    pub webdav_conflict: String,
    /// When true, the app merges from WebDAV once at startup.
    #[serde(default)]
    pub webdav_auto_sync: bool,
}

fn default_webdav_conflict() -> String {
    "newer".to_string()
}

fn default_true() -> bool {
    true
}

fn default_accent() -> usize {
    0
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dark: false,
            accent: 0,
            surface: 0,
            outline_visible: true,
            follow_system_theme: false,
            font_scale: FontScale::Standard,
            line_height: LineHeight::Standard,
            reader_width: ReaderWidth::Standard,
            last_conversation: None,
            webdav_url: String::new(),
            webdav_user: String::new(),
            webdav_password: String::new(),
            webdav_conflict: default_webdav_conflict(),
            webdav_auto_sync: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Library {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub folders: Vec<Folder>,
    #[serde(default)]
    pub tags: Vec<Tag>,
    #[serde(default)]
    pub prompts: Vec<Prompt>,
    #[serde(default)]
    pub prompt_chains: Vec<PromptChain>,
    #[serde(default)]
    pub conversations: Vec<Conversation>,
    /// Recycle bin. `serde(default)` keeps libraries written before the bin
    /// existed loadable.
    #[serde(default)]
    pub trash: Vec<TrashedConversation>,
    /// Manual conversation order. Empty means "never reordered"; entries are
    /// conversation ids and only affect the relative order of shows.
    #[serde(default)]
    pub conversation_order: Vec<String>,
    #[serde(default)]
    pub settings: Settings,
}

fn default_version() -> u32 {
    1
}

fn inbox_id() -> String {
    INBOX_ID.to_string()
}

impl Default for Library {
    fn default() -> Self {
        Self {
            version: 1,
            folders: vec![Folder {
                id: INBOX_ID.into(),
                name: "收件箱".into(),
                icon: "📥".into(),
                is_default: true,
            }],
            tags: Vec::new(),
            prompts: Vec::new(),
            prompt_chains: Vec::new(),
            conversations: Vec::new(),
            trash: Vec::new(),
            conversation_order: Vec::new(),
            settings: Settings::default(),
        }
    }
}

impl Library {
    pub fn conversation(&self, id: &str) -> Option<&Conversation> {
        self.conversations.iter().find(|c| c.id == id)
    }

    pub fn conversation_mut(&mut self, id: &str) -> Option<&mut Conversation> {
        self.conversations.iter_mut().find(|c| c.id == id)
    }

    pub fn folder(&self, id: &str) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }

    pub fn tag(&self, id: &str) -> Option<&Tag> {
        self.tags.iter().find(|t| t.id == id)
    }

    pub fn folder_count(&self, folder_id: &str) -> usize {
        self.conversations
            .iter()
            .filter(|c| c.folder_id == folder_id)
            .count()
    }

    pub fn prompt_count(&self) -> usize {
        self.prompts.len()
    }

    /// Conversations ordered the way the sidebar shows them: pinned first,
    /// then most recently updated.
    pub fn ordered_conversations<'a>(&'a self, folder_id: Option<&str>) -> Vec<&'a Conversation> {
        let mut list: Vec<&Conversation> = self
            .conversations
            .iter()
            .filter(|c| folder_id.is_none_or(|id| c.folder_id == id))
            .collect();
        let position = |id: &str| {
            self.conversation_order
                .iter()
                .position(|candidate| candidate == id)
                .unwrap_or(usize::MAX)
        };
        list.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| position(&a.id).cmp(&position(&b.id)))
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        });
        list
    }

    /// Moves `dragged` before `target` in the manual order. On the first
    /// reorder the current visual order is captured, so items that were never
    /// dragged keep their place instead of jumping.
    pub fn reorder_conversation(&mut self, dragged: &str, target: &str) -> bool {
        if dragged == target {
            return false;
        }
        if self.conversation_order.is_empty() {
            self.conversation_order = self
                .ordered_conversations(None)
                .iter()
                .map(|conversation| conversation.id.clone())
                .collect();
        }
        if !self.conversation_order.iter().any(|id| id == dragged) {
            self.conversation_order.push(dragged.to_string());
        }
        let Some(from) = self.conversation_order.iter().position(|id| id == dragged) else {
            return false;
        };
        let dragged_id = self.conversation_order.remove(from);
        let Some(to) = self.conversation_order.iter().position(|id| id == target) else {
            self.conversation_order.insert(from, dragged_id);
            return false;
        };
        self.conversation_order.insert(to, dragged_id);
        true
    }

    pub fn prompt_categories(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .prompts
            .iter()
            .map(|p| p.category.clone())
            .filter(|c| !c.is_empty())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    pub fn add_conversation(&mut self, conversation: Conversation) -> String {
        let id = conversation.id.clone();
        self.conversations.push(conversation);
        // Once the user has a manual order, keep new items at its end rather
        // than ranking them above or below unpredictably.
        if !self.conversation_order.is_empty()
            && !self
                .conversation_order
                .iter()
                .any(|existing| existing == &id)
        {
            self.conversation_order.push(id.clone());
        }
        id
    }

    pub fn add_folder(&mut self, name: &str, icon: &str) -> String {
        let id = format!("folder_{}", short_id());
        self.folders.push(Folder {
            id: id.clone(),
            name: name.trim().to_string(),
            icon: icon.to_string(),
            is_default: false,
        });
        id
    }

    pub fn add_tag(&mut self, name: &str, color: &str) -> String {
        let id = format!("tag_{}", short_id());
        self.tags.push(Tag {
            id: id.clone(),
            name: name.trim().to_string(),
            color: color.to_string(),
        });
        id
    }

    // ==================== Recycle bin ====================

    /// Moves the conversations with the given ids into the recycle bin,
    /// keeping their full contents. Returns how many conversations were moved;
    /// unknown ids are ignored.
    pub fn move_to_trash(&mut self, ids: &[String], deleted_at: i64) -> usize {
        let wanted: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut moved = 0;
        let mut remaining = Vec::with_capacity(self.conversations.len());
        for conversation in self.conversations.drain(..) {
            if wanted.contains(conversation.id.as_str()) {
                self.trash.push(TrashedConversation {
                    conversation,
                    deleted_at,
                });
                moved += 1;
            } else {
                remaining.push(conversation);
            }
        }
        self.conversations = remaining;
        moved
    }

    /// Restores the trashed conversations with the given ids. Entries whose id
    /// is already present in the library are dropped from the bin instead of
    /// creating a duplicate. Returns how many conversations were restored.
    pub fn restore_from_trash(&mut self, ids: &[String]) -> usize {
        let wanted: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut restored = 0;
        let mut remaining = Vec::with_capacity(self.trash.len());
        for item in self.trash.drain(..) {
            if !wanted.contains(item.conversation.id.as_str()) {
                remaining.push(item);
                continue;
            }
            if self
                .conversations
                .iter()
                .any(|c| c.id == item.conversation.id)
            {
                // Already live; drop the stale trash copy.
                continue;
            }
            self.conversations.push(item.conversation);
            restored += 1;
        }
        self.trash = remaining;
        restored
    }

    /// Removes trash entries deleted at or before `older_than` (a Unix
    /// timestamp in seconds). Returns how many entries were purged.
    #[allow(dead_code)] // reserved for scheduled retention; UI keeps explicit control.
    pub fn purge_trash(&mut self, older_than: i64) -> usize {
        let before = self.trash.len();
        self.trash.retain(|item| item.deleted_at > older_than);
        before - self.trash.len()
    }

    /// Empties the recycle bin. Returns how many entries were removed.
    pub fn empty_trash(&mut self) -> usize {
        let removed = self.trash.len();
        self.trash.clear();
        removed
    }
}

pub fn short_id() -> String {
    let id = uuid::Uuid::new_v4().to_string();
    id.replace('-', "")[..12].to_string()
}

pub fn first_line(text: &str, max_chars: usize) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with("> "))
        .or_else(|| text.lines().map(str::trim).find(|line| !line.is_empty()))
        .unwrap_or("");
    truncate_chars(line.trim_start_matches(['#', ' ']).trim(), max_chars)
}

pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut result = String::new();
    for (index, ch) in text.chars().enumerate() {
        if index >= max_chars {
            result.push('…');
            break;
        }
        result.push(ch);
    }
    if result.is_empty() {
        String::new()
    } else {
        result
    }
}

// ==================== Outline ====================

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutlineKind {
    UserQuery,
    Heading,
}

#[derive(Clone, Debug)]
pub struct OutlineEntry {
    pub level: u8,
    pub text: String,
    pub message: usize,
    pub kind: OutlineKind,
    /// Full heading (or first line) used to locate the anchor inside the
    /// rendered message when the outline item is clicked. `text` is shortened
    /// for display and would otherwise stop matching long headings.
    pub anchor: String,
}

/// Builds the outline the way the extension does: every user turn is an
/// anchor, and the headings inside assistant answers become nested branches.
pub fn outline_for(conversation: &Conversation) -> Vec<OutlineEntry> {
    let mut entries = Vec::new();
    for (message_index, message) in conversation.messages.iter().enumerate() {
        match message.role {
            Role::User => {
                let text = first_line(&message.content, 48);
                entries.push(OutlineEntry {
                    level: 1,
                    anchor: text.clone(),
                    text,
                    message: message_index,
                    kind: OutlineKind::UserQuery,
                });
            }
            Role::Assistant => {
                for (hash_level, heading) in markdown_headings(&message.content) {
                    entries.push(OutlineEntry {
                        level: (hash_level + 1).min(6),
                        text: truncate_chars(&heading, 60),
                        anchor: heading,
                        message: message_index,
                        kind: OutlineKind::Heading,
                    });
                }
            }
            Role::System => {}
        }
    }
    entries
}

/// ATX headings outside fenced code blocks.
pub fn markdown_headings(text: &str) -> Vec<(u8, String)> {
    let mut headings = Vec::new();
    let mut in_fence = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) {
            let rest = &trimmed[hashes..];
            if rest.starts_with(' ') {
                let heading = rest.trim().trim_end_matches('#').trim();
                if !heading.is_empty() {
                    headings.push((hashes as u8, heading.to_string()));
                }
            }
        }
    }
    headings
}

// ==================== Seed library ====================

pub fn seed_library() -> Library {
    let now = chrono::Utc::now().timestamp();
    let mut library = Library::default();

    for (id, name, icon) in [
        ("folder_study", "学习", "📚"),
        ("folder_work", "工作", "💼"),
        ("folder_ideas", "灵感", "✨"),
    ] {
        library.folders.push(Folder {
            id: id.into(),
            name: name.into(),
            icon: icon.into(),
            is_default: false,
        });
    }

    for (id, name, color) in [
        ("tag_important", "重要", "#ef4444"),
        ("tag_todo", "待整理", "#f59e0b"),
        ("tag_rust", "Rust", "#8b5cf6"),
        ("tag_product", "产品", "#10b981"),
    ] {
        library.tags.push(Tag {
            id: id.into(),
            name: name.into(),
            color: color.into(),
        });
    }

    library.prompts = seed_prompts();
    library.conversations = seed_conversations(now);
    library.settings.last_conversation = Some("conv_charts_math".into());
    library
}

fn seed_prompts() -> Vec<Prompt> {
    let definitions: [(&str, &str, &str, bool); 7] = [
        (
            "把草稿改成编辑风格",
            "你是资深编辑。请把下面的草稿改写成简洁、克制、可发布的编辑风格：\n\n- 去掉口号式表达和 AI 套话\n- 保留原意与事实，不添加新信息\n- 段落之间用自然的逻辑衔接\n\n草稿：\n{{草稿}}",
            "写作",
            true,
        ),
        (
            "三段式摘要",
            "用三段总结下面的内容：\n\n1. 一句话结论\n2. 三条支撑要点\n3. 一个值得追问的问题\n\n内容：\n{{内容}}",
            "写作",
            false,
        ),
        (
            "苏格拉底式追问",
            "围绕「{{主题}}」连续追问我 5 个问题，每次只问一个，等待我回答后再问下一个。问题要逐步深入，不要一次给出答案。",
            "学习",
            true,
        ),
        (
            "代码审查清单",
            "审查这段代码，按以下顺序给出结论：\n\n1. 正确性风险（具体到行）\n2. 边界条件与错误处理\n3. 可读性与命名\n4. 性能上的明显问题\n\n只报告你能从代码中确认的问题；不确定的单独标注。\n\n```\n{{代码}}\n```",
            "编程",
            false,
        ),
        (
            "解释这段代码",
            "解释下面代码的执行流程。先说它解决什么问题，再按执行顺序讲关键分支，最后指出一个容易误解的地方。\n\n```\n{{代码}}\n```",
            "编程",
            false,
        ),
        (
            "需求澄清五问",
            "在读 PRD 之前，先列出为完成「{{需求}}」必须确认的 5 个问题，按对交付影响从大到小排序，并说明每个问题不确认会导致什么返工。",
            "产品",
            false,
        ),
        (
            "提取可复用知识",
            "从这段对话里提取可复用的知识条目。每条写成「结论 + 适用条件 + 反例」，不要复述对话原文。\n\n{{对话}}",
            "学习",
            false,
        ),
    ];

    definitions
        .into_iter()
        .enumerate()
        .map(|(index, (title, content, category, pinned))| Prompt {
            id: format!("prompt_seed_{index}"),
            title: title.into(),
            content: content.into(),
            category: category.into(),
            pinned,
            last_used_at: 0,
            usage_count: 0,
        })
        .collect()
}

fn seed_conversations(now: i64) -> Vec<Conversation> {
    vec![
        Conversation {
            id: "conv_async_runtime".into(),
            title: "Rust 异步运行时选型：Tokio、async-std 与 smol".into(),
            source: "Claude".into(),
            url: "https://claude.ai/chat/async-runtime".into(),
            folder_id: "folder_study".into(),
            tag_ids: vec!["tag_rust".into(), "tag_important".into()],
            pinned: true,
            created_at: now - 86_400 * 3,
            updated_at: now - 3600 * 5,
            messages: vec![
                Message::user(
                    "我有一个命令行工具，需要并发抓取几百个 URL，再按顺序汇总结果。Tokio、async-std 和 smol 该怎么选？",
                ),
                Message::assistant(
                    r#"## 先看约束

选运行时之前，先确认三件事：是否依赖特定生态、是否需要多线程调度、二进制体积有多敏感。

- **生态**：`reqwest`、`tonic`、`axum` 都以 Tokio 为主接口，换运行时通常要换库。
- **调度**：三者都支持多线程 executor，但 Tokio 的 work-stealing 调度器最成熟。
- **体积**：smol 的依赖最轻，适合小工具。

## 三种方案

### Tokio

默认选择。它的优势不是 API，而是周边：

```rust
let client = reqwest::Client::new();
let urls = vec!["https://example.com"; 300];
let mut tasks = Vec::new();
for url in urls {
    tasks.push(client.get(url).send());
}
let results = futures::future::join_all(tasks).await;
```

注意 `join_all` 会一次性建 300 个连接，生产环境要用 `buffer_unordered` 控并发。

### async-std

API 更接近标准库，但生态在收缩。新项目除非已有代码，不建议作为起点。

### smol

组合式设计，`smol::block_on` 加 `futures-lite` 就能跑。适合库作者和极小工具，但缺少 Tokio 那样的诊断工具。

## 我的建议

用 Tokio，把并发上限显式写成配置项：

```rust
use futures::stream::{self, StreamExt};

let results: Vec<_> = stream::iter(urls)
    .map(|url| client.get(url).send())
    .buffer_unordered(16)
    .collect()
    .await;
```

最后一点：先测量。如果几百个请求的耗时主要花在网络而不是调度上，运行时之间的差异会小到不值得纠结。"#,
                ),
                Message::user("buffer_unordered 里如果某个请求失败了，其他请求会取消吗？"),
                Message::assistant(
                    r#"不会。`buffer_unordered` 只负责限制同时进行中的 future 数量，单个 future 返回 `Err` 只是该元素的结果变成 `Err`，其余任务继续执行。

### 两种处理策略

1. **全部收集**：用 `collect::<Vec<Result<_>>>()`，最后统一统计失败数。适合「尽量抓，失败可容忍」。
2. **快速失败**：在流里加 `try_buffer_unordered`，遇到第一个错误就短路，并丢弃尚未完成的 future。

### 取消语义

真正需要取消时，用 `CancellationToken`（tokio-util）显式广播，别指望流自动中断：

```rust
let token = CancellationToken::new();
let child = token.child_token();
tokio::select! {
    _ = token.cancelled() => {}
    result = fetch_all(&child) => { /* ... */ }
}
```

**容易踩的坑**：`select!` 分支里已经完成一半的请求不会自动回滚，需要自己决定重试还是记录部分结果。"#,
                ),
            ],
            origin: None,
        },
        Conversation {
            id: "conv_knowledge_base".into(),
            title: "如何把 AI 对话整理成可复用的知识库".into(),
            source: "ChatGPT".into(),
            url: "https://chat.openai.com/c/knowledge-base".into(),
            folder_id: "folder_work".into(),
            tag_ids: vec!["tag_product".into(), "tag_todo".into()],
            pinned: false,
            created_at: now - 86_400 * 9,
            updated_at: now - 86_400,
            messages: vec![
                Message::user(
                    "我每天和 AI 聊很多，但内容都沉在历史记录里。想把有价值的对话整理成知识库，有没有可执行的方法？",
                ),
                Message::assistant(
                    r#"## 核心问题

对话是线性的，知识是结构化的。整理的本质是把「按时间排列的文本」转成「按主题排列的结论」。

## 三步流程

### 一、先决定什么值得留下

不是每段对话都值得整理。用三个问题筛：

- 这段对话产出了我以后会再用的结论吗？
- 结论有适用条件吗？条件写得出来吗？
- 三个月后我还能看懂当时的上下文吗？

三问有一问答不上来，就不要整理。

### 二、把对话拆成知识条目

一条知识 = 结论 + 适用条件 + 反例。例如：

> 用 `buffer_unordered` 控制并发时，单个请求失败不会取消其余请求；需要整体取消时应使用 `CancellationToken`。反例：`try_buffer_unordered` 会在首个错误处短路。

### 三、给条目建立入口

知识库能不能用，取决于三个月后能不能找到它。最小可用的入口有三个：

1. **主题文件夹**：按领域分，不按来源分。
2. **标签**：跨文件夹的横切维度，比如「待验证」「已过时」。
3. **全文搜索**：兜底，不要指望分类一次做对。

## 不要做的事

- 不要按 AI 平台建文件夹。平台会换，知识不会。
- 不要保存完整对话原文作为条目。原文是证据，不是知识。
- 不要一开始就设计复杂分类。先积累 20 条，再归纳。"#,
                ),
                Message::user("那对话原文还要保留吗？"),
                Message::assistant(
                    r#"要，但角色不同：**原文是证据，条目是结论**。

### 保留原文的理由

- 结论可能被误读或过度概括，需要回看上下文。
- 适用条件是后补的，补的时候要核对原始说法。
- 有些对话本身就是过程记录，未来可能复用推理路径。

### 建议的存储方式

| 内容 | 存法 | 入口 |
| --- | --- | --- |
| 对话原文 | 按月归档的 Markdown 导出 | 全文搜索 |
| 知识条目 | 独立文件，一条一文件 | 文件夹 + 标签 |
| 引用关系 | 条目里放原文链接与锚点 | 双向链接 |

这张表里最关键的是**引用关系**。没有它，原文和条目会逐渐失去对应，知识库就退化成另一个聊天记录仓库。"#,
                ),
            ],
            origin: None,
        },
        Conversation {
            id: "conv_gpui_layout".into(),
            title: "GPUI 布局系统速览".into(),
            source: "Gemini".into(),
            url: "https://gemini.google.com/app/gpui-layout".into(),
            folder_id: "folder_study".into(),
            tag_ids: vec!["tag_rust".into()],
            pinned: false,
            created_at: now - 86_400 * 2,
            updated_at: now - 3600 * 30,
            messages: vec![
                Message::user("GPUI 的布局和 CSS Flexbox 有什么对应关系？"),
                Message::assistant(
                    r#"## 基本对应

GPUI 的布局模型是 Flexbox 的子集，元素默认是块级，`div().flex()` 打开 Flex 上下文。

- `flex_row` / `flex_col` 对应 `flex-direction`
- `justify_between` 对应 `justify-content: space-between`
- `items_center` 对应 `align-items: center`
- `gap_2` 对应 `gap: 8px`（间距单位是 4px 的倍数）

## 三个差异

### 一、没有百分比

宽度用 `w(px(260.))`、`flex_1()`、`w_full()` 这类明确值。响应式靠读取窗口尺寸重算，不靠 CSS 媒体查询。

```rust
let wide = window.viewport_size().width > px(900.);
div().when(wide, |el| el.w(px(280.))).when(!wide, |el| el.w(px(220.)))
```

### 二、样式是值不是层叠

没有选择器优先级。每个元素的样式在构建时确定，主题色通过 `cx.theme()` 读取，所以主题切换要触发重绘而不是替换样式表。

### 三、文本测量是显式的

文本换行依赖字体系统和可用宽度。需要单行省略时用 `.truncate()`，需要多行时交给容器宽度。

## 实践建议

先把布局写成固定尺寸的骨架，再接数据和交互。GPUI 的调试反馈很快，骨架阶段就能看出间距和层级问题。"#,
                ),
                Message::user("那自适应窗口宽度一般怎么做？"),
                Message::assistant(
                    r#"## 三种做法

### 一、读窗口尺寸

在 `render` 里读 `window.viewport_size()`，按断点选不同布局。简单直接，适合两档切换。

### 二、交给 flex

让主内容 `flex_1()`、侧栏固定宽度，窗口变窄时内容区先收缩。这是最省事的默认方案。

### 三、可拖拽分栏

用 `h_resizable` 和 `resizable_panel` 把侧栏宽度交给用户，同时设最小宽度防止拖没。

```rust
h_resizable("main")
    .child(resizable_panel().size(px(260.)).size_range(px(200.)..px(360.)))
    .child(resizable_panel())
```

推荐组合：**侧栏可拖拽 + 主内容弹性 + 窄窗口隐藏大纲**。"#,
                ),
            ],
            origin: None,
        },
        Conversation {
            id: "conv_charts_math".into(),
            title: "图表与公式：并发请求处理".into(),
            source: "Claude".into(),
            url: String::new(),
            folder_id: "folder_study".into(),
            tag_ids: vec!["tag_rust".into()],
            pinned: false,
            created_at: now - 86_400,
            updated_at: now,
            messages: vec![
                Message::user("画一个并发请求处理的流程，并用公式说明总耗时。"),
                Message::assistant(
                    r#"## 处理流程

```mermaid
flowchart TD
    A[收到请求] --> B{令牌桶有配额?}
    B -- 是 --> C[发起抓取]
    B -- 否 --> D[排队等待]
    C --> E[汇总结果]
    D --> B
```

## 总耗时

设请求数为 `N`，并发上限为 `C`，单次请求平均耗时为 `L`。忽略排队与调度开销时：

$$
T_{\text{total}} \approx \frac{N}{C} \times L
$$

这个式子说明：**先把并发上限调到网络能承受的最大值，再优化单次请求耗时**。如果 `L` 主要由下游服务决定，继续加并发只会让排队时间上升。

### 什么时候式子不成立

- `N < C`：总耗时约等于 `L`，并发上限没有作用。
- 下游有严格限流：有效并发小于 `C`，应以限流值为准。
- 请求耗时方差很大：长尾请求会占住配额，实际耗时高于估算。"#,
                ),
            ],
            origin: None,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_marks_user_turns_and_nests_headings() {
        let conversation = Conversation {
            id: "c".into(),
            title: "t".into(),
            source: "Claude".into(),
            url: String::new(),
            folder_id: INBOX_ID.into(),
            tag_ids: Vec::new(),
            pinned: false,
            created_at: 0,
            updated_at: 0,
            messages: vec![
                Message::user("第一个问题"),
                Message::assistant("# 一级\n\n## 二级\n\n```rust\n# 不是标题\n```"),
            ],
            origin: None,
        };
        let outline = outline_for(&conversation);
        assert_eq!(outline.len(), 3);
        assert_eq!(outline[0].kind, OutlineKind::UserQuery);
        assert_eq!(outline[0].level, 1);
        assert_eq!(outline[1].text, "一级");
        assert_eq!(outline[1].anchor, "一级");
        assert_eq!(outline[0].anchor, "第一个问题");
        assert_eq!(outline[1].level, 2);
        assert_eq!(outline[2].level, 3);
        assert_eq!(outline[2].message, 1);
    }

    #[test]
    fn manual_order_moves_dragged_conversation_before_target() {
        let mut library = Library {
            conversations: vec![
                conversation("a", "A"),
                conversation("b", "B"),
                conversation("c", "C"),
            ],
            ..Library::default()
        };
        // Unordered libraries start from the current visual order.
        let initial: Vec<&str> = library
            .ordered_conversations(None)
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(initial, vec!["a", "b", "c"]);

        assert!(library.reorder_conversation("c", "a"));
        let reordered: Vec<&str> = library
            .ordered_conversations(None)
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(reordered, vec!["c", "a", "b"]);

        // A new conversation joins the end of an established manual order.
        library.add_conversation(conversation("d", "D"));
        let with_new: Vec<&str> = library
            .ordered_conversations(None)
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(with_new, vec!["c", "a", "b", "d"]);
    }

    #[test]
    fn prompt_chains_round_trip_and_default_when_missing() {
        let library: Library = serde_json::from_str(
            r#"{"prompt_chains":[{"id":"chain_1","name":"流程","prompt_ids":["p1","p2"]}]}"#,
        )
        .expect("chains should deserialize");
        assert_eq!(library.prompt_chains.len(), 1);
        assert_eq!(library.prompt_chains[0].name, "流程");
        assert_eq!(library.prompt_chains[0].prompt_ids, vec!["p1", "p2"]);

        let legacy: Library =
            serde_json::from_str(r#"{"conversations":[]}"#).expect("legacy library");
        assert!(legacy.prompt_chains.is_empty());
        assert!(legacy.conversation_order.is_empty());
    }

    #[test]
    fn settings_deserialize_with_reading_preference_defaults() {
        let library: Library = serde_json::from_str(r#"{"settings":{"dark":true}}"#)
            .expect("settings with only known fields should load");
        let settings = library.settings;
        assert!(settings.dark);
        assert!(!settings.follow_system_theme);
        assert_eq!(settings.font_scale, FontScale::Standard);
        assert_eq!(settings.line_height, LineHeight::Standard);
        assert_eq!(settings.reader_width, ReaderWidth::Standard);
    }

    #[test]
    fn settings_deserialize_explicit_reading_preferences() {
        let library: Library = serde_json::from_str(
            r#"{"settings":{"follow_system_theme":true,"font_scale":"small","line_height":"loose","reader_width":"wide"}}"#,
        )
        .expect("reading preferences should round-trip by name");
        let settings = library.settings;
        assert!(settings.follow_system_theme);
        assert_eq!(settings.font_scale, FontScale::Small);
        assert_eq!(settings.line_height, LineHeight::Loose);
        assert_eq!(settings.reader_width, ReaderWidth::Wide);
    }

    #[test]
    fn reading_preference_options_map_to_expected_values() {
        assert_eq!(FontScale::Small.factor(), 0.92);
        assert_eq!(FontScale::Standard.factor(), 1.0);
        assert_eq!(FontScale::Large.factor(), 1.12);

        assert_eq!(LineHeight::Compact.multiplier(), 1.45);
        assert_eq!(LineHeight::Standard.multiplier(), 1.65);
        assert_eq!(LineHeight::Loose.multiplier(), 1.85);

        assert_eq!(ReaderWidth::Narrow.max_width(), 620.0);
        assert_eq!(ReaderWidth::Standard.max_width(), 720.0);
        assert_eq!(ReaderWidth::Wide.max_width(), 820.0);

        for option in FontScale::ALL {
            assert!(!option.label().is_empty());
        }
        for option in LineHeight::ALL {
            assert!(!option.label().is_empty());
        }
        for option in ReaderWidth::ALL {
            assert!(!option.label().is_empty());
        }
    }

    fn conversation(id: &str, title: &str) -> Conversation {
        Conversation {
            id: id.into(),
            title: title.into(),
            source: String::new(),
            url: String::new(),
            folder_id: INBOX_ID.into(),
            tag_ids: Vec::new(),
            pinned: false,
            created_at: 0,
            updated_at: 0,
            messages: vec![Message::user("hello")],
            origin: None,
        }
    }

    #[test]
    fn move_to_trash_moves_only_matching_conversations() {
        let mut library = Library::default();
        library.conversations.push(conversation("a", "A"));
        library.conversations.push(conversation("b", "B"));
        library.conversations.push(conversation("c", "C"));

        let moved = library.move_to_trash(&["a".to_string(), "c".to_string()], 100);

        assert_eq!(moved, 2);
        assert_eq!(library.conversations.len(), 1);
        assert_eq!(library.conversations[0].id, "b");
        assert_eq!(library.trash.len(), 2);
        assert_eq!(library.trash[0].conversation.title, "A");
        assert_eq!(library.trash[1].conversation.title, "C");
        assert!(library.trash.iter().all(|item| item.deleted_at == 100));
    }

    #[test]
    fn move_to_trash_ignores_unknown_ids_and_counts_each_conversation_once() {
        let mut library = Library::default();
        library.conversations.push(conversation("a", "A"));

        let moved = library.move_to_trash(&["a".to_string(), "a".to_string(), "missing".into()], 1);

        assert_eq!(moved, 1);
        assert_eq!(library.conversations.len(), 0);
        assert_eq!(library.trash.len(), 1);
    }

    #[test]
    fn restore_from_trash_restores_full_conversation() {
        let mut library = Library::default();
        library.conversations.push(conversation("a", "A"));
        library.move_to_trash(&["a".to_string()], 42);

        let restored = library.restore_from_trash(&["a".to_string()]);

        assert_eq!(restored, 1);
        assert!(library.trash.is_empty());
        assert_eq!(library.conversations.len(), 1);
        assert_eq!(library.conversations[0].id, "a");
        assert_eq!(library.conversations[0].title, "A");
        assert_eq!(library.conversations[0].messages.len(), 1);
    }

    #[test]
    fn restore_from_trash_drops_duplicate_entries_already_in_library() {
        let mut library = Library::default();
        library.conversations.push(conversation("a", "A"));
        library.move_to_trash(&["a".to_string()], 1);
        // The id reappeared in the live library (e.g. re-imported).
        library.conversations.push(conversation("a", "A again"));

        let restored = library.restore_from_trash(&["a".to_string()]);

        assert_eq!(restored, 0, "nothing is added when the id already exists");
        assert!(library.trash.is_empty(), "the stale trash entry is dropped");
        assert_eq!(library.conversations.len(), 1);
        assert_eq!(library.conversations[0].title, "A again");
    }

    #[test]
    fn restore_from_trash_leaves_unrequested_entries() {
        let mut library = Library::default();
        library.conversations.push(conversation("a", "A"));
        library.conversations.push(conversation("b", "B"));
        library.move_to_trash(&["a".to_string(), "b".to_string()], 1);

        let restored = library.restore_from_trash(&["b".to_string()]);

        assert_eq!(restored, 1);
        assert_eq!(library.trash.len(), 1);
        assert_eq!(library.trash[0].conversation.id, "a");
        assert_eq!(library.conversations.len(), 1);
        assert_eq!(library.conversations[0].id, "b");
    }

    #[test]
    fn purge_trash_deletes_entries_at_or_before_cutoff() {
        let mut library = Library::default();
        library.conversations.push(conversation("a", "A"));
        library.conversations.push(conversation("b", "B"));
        library.conversations.push(conversation("c", "C"));
        library.move_to_trash(&["a".to_string()], 100);
        library.move_to_trash(&["b".to_string()], 200);
        library.move_to_trash(&["c".to_string()], 300);

        let purged = library.purge_trash(200);

        assert_eq!(purged, 2, "cutoff is inclusive");
        assert_eq!(library.trash.len(), 1);
        assert_eq!(library.trash[0].conversation.id, "c");
    }

    #[test]
    fn empty_trash_removes_everything() {
        let mut library = Library::default();
        library.conversations.push(conversation("a", "A"));
        library.conversations.push(conversation("b", "B"));
        library.move_to_trash(&["a".to_string(), "b".to_string()], 1);

        assert_eq!(library.empty_trash(), 2);
        assert!(library.trash.is_empty());
        assert_eq!(library.empty_trash(), 0);
    }

    #[test]
    fn library_without_trash_field_still_loads() {
        let library: Library = serde_json::from_str(
            r#"{"version":1,"folders":[],"tags":[],"prompts":[],"conversations":[]}"#,
        )
        .expect("library written before the recycle bin should load");
        assert!(library.trash.is_empty());
    }

    #[test]
    fn trash_round_trips_through_json() {
        let mut library = Library::default();
        library.conversations.push(conversation("a", "A"));
        assert_eq!(library.move_to_trash(&["a".to_string()], 123), 1);

        let json = serde_json::to_string(&library).expect("serialize library");
        let decoded: Library = serde_json::from_str(&json).expect("deserialize library");

        assert_eq!(decoded.trash.len(), 1);
        assert_eq!(decoded.trash[0].conversation.id, "a");
        assert_eq!(decoded.trash[0].conversation.title, "A");
        assert_eq!(decoded.trash[0].deleted_at, 123);
        assert!(decoded.conversations.is_empty());
    }
}
