//! Application shell: a four-pane knowledge workspace.
//!
//! Navigation rail, conversation library (folders, tags, search), reader, and
//! live outline. Prompts and settings replace the reader while the library
//! column shows prompt categories.

use std::collections::HashMap;
use std::path::PathBuf;

use base64::Engine as _;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::discover::{self, DiscoverReport, DiscoveredSession};
use crate::find::FindMatch;
use crate::import;
use crate::message_list::MessageList;
use crate::model::{
    Conversation, FontScale, INBOX_ID, Library, LineHeight, Message, Origin, OutlineEntry,
    OutlineKind, Prompt, PromptChain, ReaderWidth, Role, Tag, outline_for, short_id,
    truncate_chars,
};
use crate::store;
use crate::sync::{self, ConflictStrategy, MergePlan};
use crate::theme;

const NAV_WIDTH: f32 = 180.;
const LIBRARY_WIDTH: f32 = 300.;
const OUTLINE_WIDTH: f32 = 264.;
/// Below this window width the outline column is hidden automatically so the
/// reader keeps a usable column at the 1120px minimum window size. The user's
/// `outline_visible` preference is left untouched and applies again once the
/// window is wide enough.
const OUTLINE_AUTO_HIDE_WIDTH: f32 = 1280.;
const TAG_COLORS: [&str; 6] = [
    "#ef4444", "#f59e0b", "#10b981", "#3b82f6", "#8b5cf6", "#ec4899",
];

use crate::conversation_list::{ConversationCard, ConversationList};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewMode {
    Conversations,
    Discover,
    Prompts,
    Settings,
}

gpui_kit::actions!(
    ophel,
    [
        OphelSwitchLibrary,
        OphelSwitchDiscover,
        OphelSwitchPrompts,
        OphelSwitchSettings,
        OphelFocusSearch,
        OphelImportFiles,
        OphelNewPrompt,
        OphelToggleTheme,
        OphelToggleOutline,
        OphelZen,
        OphelFind,
        OphelCloseModal
    ]
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExportFormat {
    Markdown,
    Json,
    Txt,
    Html,
    Pdf,
    LongImage,
}

#[derive(Clone)]
struct FolderDrag {
    id: String,
    name: String,
}

#[derive(Clone)]
pub(crate) struct ConversationDrag {
    pub(crate) id: String,
    pub(crate) title: String,
}

pub(crate) struct DragPreview {
    pub(crate) label: String,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .px_3()
            .py_2()
            .max_w(px(260.))
            .rounded(px(8.))
            .bg(theme.popover)
            .border_1()
            .border_color(theme.primary.opacity(0.5))
            .shadow_lg()
            .child(
                div()
                    .truncate()
                    .text_xs()
                    .text_color(theme.foreground)
                    .child(self.label.clone()),
            )
    }
}

#[derive(Clone)]
enum Modal {
    NewFolder {
        name: Entity<InputState>,
    },
    NewTag {
        name: Entity<InputState>,
        color: usize,
    },
    Tags {
        conversation: String,
        selected: Vec<String>,
    },
    MoveToFolder {
        ids: Vec<String>,
    },
    FolderEditor {
        id: String,
        name: Entity<InputState>,
        icon: Entity<InputState>,
    },
    TagEditor {
        id: String,
        name: Entity<InputState>,
        color: usize,
    },
    Export {
        conversation: String,
    },
    PromptEditor {
        id: Option<String>,
        title: Entity<InputState>,
        category: Entity<InputState>,
        content: Entity<TextareaState>,
    },
    PromptFill {
        prompt_id: String,
        vars: Vec<(String, Entity<InputState>)>,
    },
    ConfirmDeleteConversations {
        ids: Vec<String>,
        title: Option<String>,
    },
    ConfirmDeletePrompt {
        prompt: String,
        title: String,
    },
    RenameConversation {
        id: String,
        title: Entity<InputState>,
    },
    ChainEditor {
        id: Option<String>,
        name: Entity<InputState>,
        selected: Vec<String>,
    },
    Trash,
    Backups,
    ConfirmRestoreBackup {
        date: chrono::NaiveDate,
    },
    SyncResult {
        plan: MergePlan,
    },
}

pub struct OphelApp {
    library: Library,
    view: ViewMode,
    selected_conversation: Option<String>,
    selected_folder: Option<String>,
    selected_tag: Option<String>,
    search: Entity<InputState>,
    prompt_search: Entity<InputState>,
    outline_search: Entity<InputState>,
    webdav_url: Entity<InputState>,
    webdav_user: Entity<InputState>,
    webdav_password: Entity<InputState>,
    prompt_category: Option<String>,
    message_list: Entity<MessageList>,
    conversation_list: Entity<ConversationList>,
    shown_conversation: Option<(String, i64, usize)>,
    search_index: HashMap<String, (i64, String)>,
    outline_collapsed: std::collections::HashSet<usize>,
    outline_active: Option<usize>,
    outline_seen_top: usize,
    /// Whether the outline column is currently on screen. Scroll reporting only
    /// notifies the shell when there is something to highlight; without this
    /// guard every pause in scrolling rebuilt the whole reader just to update
    /// an invisible outline.
    outline_present: bool,
    outline_cache: Option<(String, i64, Vec<OutlineEntry>)>,
    find_open: bool,
    find_input: Entity<InputState>,
    find_matches: Vec<FindMatch>,
    find_index: usize,
    find_history: Vec<String>,
    focus_handle: FocusHandle,
    modal: Option<Modal>,
    discover_reports: Vec<DiscoverReport>,
    discover_scanned: bool,
    discover_scanning: bool,
    discover_search: Entity<InputState>,
    discover_provider: Option<String>,
    discover_only_pending: bool,
    discover_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Distraction-free reader: nav, library and outline columns are hidden
    /// until the user exits. Not persisted, so a restart always shows the full
    /// workspace.
    zen: bool,
    /// Set after the first render so optional startup sync runs at most once.
    webdav_auto_attempted: bool,
    selection_mode: bool,
    selection: std::collections::HashSet<String>,
    undo_delete: Option<Vec<String>>,
    undo_seq: u64,
    /// Debounced save state for high-frequency actions such as switching the
    /// selected conversation.
    save_dirty: bool,
    save_seq: u64,
    notice: Option<String>,
    notice_seq: u64,
    _subscriptions: Vec<Subscription>,
}

fn mod_key_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    }
}

fn mono_font_family() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Cascadia Mono"
    } else {
        "monospace"
    }
}

fn shortcut_key_width_for(mac: bool) -> f32 {
    if mac { 72. } else { 104. }
}

fn shortcut_key_width() -> f32 {
    shortcut_key_width_for(cfg!(target_os = "macos"))
}

fn shortcut_defs_for(mac: bool) -> [(&'static str, &'static str); 12] {
    if mac {
        [
            ("⌘ 1", "对话"),
            ("⌘ 2", "本地历史"),
            ("⌘ 3", "提示词"),
            ("⌘ 4", "设置"),
            ("⌘ K", "聚焦搜索"),
            ("⌘ F", "会话内查找"),
            ("⌘ O", "导入对话"),
            ("⌘ N", "新建提示词"),
            ("⇧ ⌘ T", "切换主题"),
            ("⇧ ⌘ O", "显示/隐藏大纲"),
            ("⇧ ⌘ Z", "沉浸阅读"),
            ("Esc", "关闭弹窗 / 退出沉浸"),
        ]
    } else {
        [
            ("Ctrl 1", "对话"),
            ("Ctrl 2", "本地历史"),
            ("Ctrl 3", "提示词"),
            ("Ctrl 4", "设置"),
            ("Ctrl K", "聚焦搜索"),
            ("Ctrl F", "会话内查找"),
            ("Ctrl O", "导入对话"),
            ("Ctrl N", "新建提示词"),
            ("Ctrl Shift T", "切换主题"),
            ("Ctrl Shift O", "显示/隐藏大纲"),
            ("Ctrl Shift Z", "沉浸阅读"),
            ("Esc", "关闭弹窗 / 退出沉浸"),
        ]
    }
}

fn shortcut_defs() -> [(&'static str, &'static str); 12] {
    shortcut_defs_for(cfg!(target_os = "macos"))
}

impl OphelApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (mut library, load_error) = store::load();
        // Follow system: derive the applied mode from the window appearance and
        // keep the stored flag in sync so switching following off keeps the
        // currently visible mode.
        let system_dark = theme::dark_for_appearance(window.appearance());
        if library.settings.follow_system_theme {
            library.settings.dark = system_dark;
        }
        let dark = library.settings.dark;
        let accent = library.settings.accent;
        theme::apply(cx, dark, accent, library.settings.surface);

        let selected_conversation = library
            .settings
            .last_conversation
            .clone()
            .filter(|id| library.conversation(id).is_some())
            .or_else(|| {
                library
                    .ordered_conversations(None)
                    .first()
                    .map(|c| c.id.clone())
            });

        let search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索对话、内容或来源"));
        let prompt_search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索提示词"));
        let outline_search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索大纲"));
        let find_input = cx.new(|cx| InputState::new(window, cx).placeholder("在对话中查找"));
        let discover_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索标题、项目或内容"));
        let webdav_url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("WebDAV 地址，例如 https://dav.example.com/ophel")
        });
        let webdav_user = cx.new(|cx| InputState::new(window, cx).placeholder("用户名"));
        let webdav_password =
            cx.new(|cx| InputState::new(window, cx).placeholder("密码").masked(true));
        webdav_url.update(cx, |state, cx| {
            state.set_value(library.settings.webdav_url.clone(), window, cx)
        });
        webdav_user.update(cx, |state, cx| {
            state.set_value(library.settings.webdav_user.clone(), window, cx)
        });
        webdav_password.update(cx, |state, cx| {
            state.set_value(library.settings.webdav_password.clone(), window, cx)
        });

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(
            &search,
            window,
            |_this, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &prompt_search,
            window,
            |_this, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &outline_search,
            window,
            |_this, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &discover_search,
            window,
            |_this, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &find_input,
            window,
            |this, _, event: &InputEvent, _window, cx| match event {
                InputEvent::Change => this.refresh_find_matches(true, cx),
                InputEvent::PressEnter { shift, .. } => {
                    this.find_step(if *shift { -1 } else { 1 }, cx);
                }
                _ => {}
            },
        ));

        let start_view = std::env::var("TROVE_START_VIEW")
            .or_else(|_| std::env::var("OPHEL_START_VIEW"))
            .ok();
        let start_view = match start_view.as_deref() {
            Some("prompts") => ViewMode::Prompts,
            Some("settings") => ViewMode::Settings,
            Some("discover") => ViewMode::Discover,
            _ => ViewMode::Conversations,
        };

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let weak_self = cx.entity().downgrade();
        let message_list = cx.new(|_| MessageList::new(weak_self));
        let weak_self = cx.entity().downgrade();
        let conversation_list = cx.new(|_| ConversationList::new(weak_self));

        // macOS appearance changes (System Settings or automatic day/night).
        // Only react while following; manual modes are untouched.
        let appearance_entity = cx.entity().downgrade();
        subscriptions.push(window.observe_window_appearance(move |window, cx| {
            let dark = theme::dark_for_appearance(window.appearance());
            let _ = appearance_entity.update(cx, |this, cx| {
                if !this.library.settings.follow_system_theme {
                    return;
                }
                if this.library.settings.dark == dark {
                    return;
                }
                this.library.settings.dark = dark;
                theme::apply(
                    cx,
                    dark,
                    this.library.settings.accent,
                    this.library.settings.surface,
                );
                this.persist();
                cx.notify();
            });
        }));

        Self {
            library,
            view: start_view,
            selected_conversation,
            selected_folder: None,
            selected_tag: None,
            search,
            prompt_search,
            outline_search,
            webdav_url,
            webdav_user,
            webdav_password,
            prompt_category: None,
            message_list,
            conversation_list,
            shown_conversation: None,
            search_index: HashMap::new(),
            outline_collapsed: std::collections::HashSet::new(),
            outline_active: None,
            outline_seen_top: 0,
            outline_present: true,
            outline_cache: None,
            find_open: false,
            find_input,
            find_matches: Vec::new(),
            find_index: 0,
            find_history: Vec::new(),
            focus_handle,
            modal: None,
            discover_reports: Vec::new(),
            discover_scanned: false,
            discover_scanning: false,
            discover_search,
            discover_provider: None,
            discover_only_pending: false,
            discover_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            zen: false,
            webdav_auto_attempted: false,
            selection_mode: false,
            selection: std::collections::HashSet::new(),
            undo_delete: None,
            undo_seq: 0,
            save_dirty: false,
            save_seq: 0,
            notice: load_error,
            notice_seq: 0,
            _subscriptions: subscriptions,
        }
    }

    // ==================== state helpers ====================

    fn persist(&self) {
        let sender = save_queue();
        let _ = sender.send(self.library.clone());
    }

    /// Coalesces frequent saves (conversation switching, pin toggles from
    /// repeated clicks) into one snapshot. The clone and channel send happen
    /// only after the burst settles, so browsing does not copy the whole
    /// library on every click.
    fn deferred_persist(&mut self, cx: &mut Context<Self>) {
        self.save_dirty = true;
        self.save_seq += 1;
        let seq = self.save_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let _ = this.update(cx, |this, _| {
                if this.save_seq == seq && this.save_dirty {
                    this.save_dirty = false;
                    let sender = save_queue();
                    let _ = sender.send(this.library.clone());
                }
            });
        })
        .detach();
    }

    pub(crate) fn apply_reader_top(&mut self, top: usize, cx: &mut Context<Self>) {
        if top == self.outline_seen_top {
            return;
        }
        self.outline_seen_top = top;
        self.outline_active = Some(top);
        // The scroll position is only rendered by the outline column. When it
        // is hidden (zen mode, preference off, or a narrow window) notifying
        // the shell would rebuild the reader for nothing.
        if self.outline_present {
            cx.notify();
        }
    }

    // ==================== in-conversation find ====================

    /// Recompute message-level matches for the current query. `jump` moves the
    /// reader to the first hit, which is what typing in the find bar should do.
    fn refresh_find_matches(&mut self, jump: bool, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).value().to_string();
        let messages = self
            .selected_conversation
            .as_deref()
            .and_then(|id| self.library.conversation(id))
            .map(|conversation| conversation.messages.as_slice())
            .unwrap_or(&[]);
        self.find_matches = crate::find::find_matches(messages, &query);
        let highlight = (!query.trim().is_empty()).then(|| query.trim().to_string());
        self.message_list
            .update(cx, |list, cx| list.set_highlight(highlight, cx));
        self.find_index = 0;
        if self.find_open && jump && !self.find_matches.is_empty() {
            self.jump_to_find_match(0, cx);
        } else {
            cx.notify();
        }
    }

    fn find_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).value().to_string();
        self.remember_find(&query);
        let len = self.find_matches.len();
        if len == 0 {
            return;
        }
        let current = self.find_index.min(len - 1);
        let next = if delta < 0 {
            (current + len - ((-delta) as usize % len)) % len
        } else {
            (current + delta as usize) % len
        };
        self.find_index = next;
        self.jump_to_find_match(next, cx);
    }

    fn jump_to_find_match(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((target, occurrence)) = self
            .find_matches
            .get(index)
            .map(|hit| (hit.message_index, hit.occurrence_index))
        else {
            return;
        };
        self.message_list.update(cx, |list, cx| {
            list.reveal_occurrence(target, occurrence, cx)
        });
        self.outline_seen_top = target;
        self.outline_active = Some(target);
        cx.notify();
    }

    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.view = ViewMode::Conversations;
        self.find_open = true;
        self.refresh_find_matches(true, cx);
        let handle = self.find_input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find_open {
            return;
        }
        let query = self.find_input.read(cx).value().to_string();
        self.remember_find(&query);
        self.find_open = false;
        self.message_list
            .update(cx, |list, cx| list.set_highlight(None, cx));
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn remember_find(&mut self, query: &str) {
        let query = query.trim();
        if query.is_empty() {
            return;
        }
        self.find_history.retain(|entry| entry != query);
        self.find_history.insert(0, query.to_string());
        self.find_history.truncate(6);
    }

    fn set_find_query(&mut self, query: String, window: &mut Window, cx: &mut Context<Self>) {
        self.find_input
            .update(cx, |state, cx| state.set_value(query, window, cx));
        self.refresh_find_matches(true, cx);
        let handle = self.find_input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    fn toast(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.notice_seq += 1;
        let seq = self.notice_seq;
        self.notice = Some(message.into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |this, cx| {
                if this.notice_seq == seq {
                    this.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn select_conversation(&mut self, id: String, cx: &mut Context<Self>) {
        let changed = self.selected_conversation.as_deref() != Some(id.as_str());
        if changed {
            self.outline_collapsed.clear();
            self.outline_active = Some(0);
            self.outline_seen_top = 0;
        }
        self.selected_conversation = Some(id.clone());
        self.library.settings.last_conversation = Some(id);
        self.view = ViewMode::Conversations;
        if changed {
            self.deferred_persist(cx);
        }
        if changed && self.find_open {
            self.refresh_find_matches(false, cx);
        }
        cx.notify();
    }

    pub(crate) fn selection_mode_active(&self) -> bool {
        self.selection_mode
    }

    pub(crate) fn toggle_conversation_selection(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.selection.remove(id) {
            self.selection.insert(id.to_string());
        }
        if self.selection.is_empty() {
            self.selection_mode = false;
        }
        cx.notify();
    }

    pub(crate) fn reorder_conversations(
        &mut self,
        dragged: &str,
        target: &str,
        cx: &mut Context<Self>,
    ) {
        if self.library.reorder_conversation(dragged, target) {
            self.persist();
            cx.notify();
        }
    }

    fn toggle_pin(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(conversation) = self.library.conversation_mut(id) {
            conversation.pinned = !conversation.pinned;
        }
        self.persist();
        cx.notify();
    }

    fn toggle_tag(&mut self, conversation_id: &str, tag_id: &str, cx: &mut Context<Self>) {
        if let Some(conversation) = self.library.conversation_mut(conversation_id) {
            if let Some(index) = conversation.tag_ids.iter().position(|id| id == tag_id) {
                conversation.tag_ids.remove(index);
            } else {
                conversation.tag_ids.push(tag_id.to_string());
            }
        }
        self.persist();
        cx.notify();
    }

    fn move_ids_to_folder(&mut self, ids: &[String], folder_id: &str, cx: &mut Context<Self>) {
        for id in ids {
            if let Some(conversation) = self.library.conversation_mut(id) {
                conversation.folder_id = folder_id.to_string();
            }
        }
        let folder_name = self
            .library
            .folder(folder_id)
            .map(|folder| folder.name.clone())
            .unwrap_or_else(|| "文件夹".into());
        self.modal = None;
        self.selection.clear();
        self.selection_mode = false;
        self.persist();
        self.toast(
            format!("已移动 {} 个对话到「{}」", ids.len(), folder_name),
            cx,
        );
    }

    fn delete_conversations(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let removed = self
            .library
            .move_to_trash(&ids, chrono::Utc::now().timestamp());
        if removed == 0 {
            self.modal = None;
            return;
        }
        if self
            .selected_conversation
            .as_ref()
            .is_some_and(|selected| ids.contains(selected))
        {
            self.selected_conversation = self
                .library
                .ordered_conversations(None)
                .first()
                .map(|conversation| conversation.id.clone());
            self.outline_collapsed.clear();
        }
        if self.find_open {
            self.refresh_find_matches(false, cx);
        }
        self.selection.retain(|id| !ids.contains(id));
        if self.selection.is_empty() {
            self.selection_mode = false;
        }
        self.undo_seq += 1;
        let seq = self.undo_seq;
        self.undo_delete = Some(ids.clone());
        self.modal = None;
        self.persist();
        cx.notify();

        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(8)).await;
            let _ = this.update(cx, |this, cx| {
                if this.undo_seq == seq {
                    this.undo_delete = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn merge_selected(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let chosen: Vec<Conversation> = self
            .library
            .conversations
            .iter()
            .filter(|conversation| ids.contains(&conversation.id))
            .cloned()
            .collect();
        if chosen.len() < 2 {
            return;
        }

        let mut messages: Vec<Message> = Vec::new();
        for conversation in &chosen {
            messages.push(Message {
                role: Role::System,
                content: format!("— 来自《{}》 —", conversation.title),
            });
            messages.extend(conversation.messages.iter().cloned());
        }

        let now = chrono::Utc::now().timestamp();
        let created_at = chosen
            .iter()
            .map(|conversation| conversation.created_at)
            .min()
            .unwrap_or(now);
        let title = format!(
            "{} 等 {} 个对话（合并）",
            truncate_chars(&chosen[0].title, 24),
            chosen.len()
        );
        let merged = Conversation {
            id: format!("conv_{}", short_id()),
            title,
            source: "合并".into(),
            url: String::new(),
            folder_id: INBOX_ID.to_string(),
            tag_ids: Vec::new(),
            pinned: false,
            created_at,
            updated_at: now,
            messages,
            origin: None,
        };

        let moved = self.library.move_to_trash(&ids, now);
        let merged_id = merged.id.clone();
        self.library.add_conversation(merged);
        self.selected_conversation = Some(merged_id.clone());
        self.library.settings.last_conversation = Some(merged_id);
        self.selection.clear();
        self.selection_mode = false;
        self.outline_collapsed.clear();
        self.outline_active = Some(0);
        self.outline_seen_top = 0;
        self.find_matches.clear();
        self.find_index = 0;
        self.persist();
        self.toast(
            format!("已合并为 1 个对话，{moved} 个原对话已移入回收站"),
            cx,
        );
        cx.notify();
    }

    fn restore_deleted(&mut self, cx: &mut Context<Self>) {
        let Some(ids) = self.undo_delete.take() else {
            return;
        };
        let count = self.library.restore_from_trash(&ids);
        self.undo_seq += 1;
        self.persist();
        self.toast(format!("已恢复 {count} 个对话"), cx);
        cx.notify();
    }

    fn restore_trash(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let count = self.library.restore_from_trash(&ids);
        if count == 0 {
            return;
        }
        if self.selected_conversation.is_none() {
            self.selected_conversation = ids.first().cloned();
            if let Some(id) = self.selected_conversation.clone() {
                self.library.settings.last_conversation = Some(id);
            }
        }
        if self.find_open {
            self.refresh_find_matches(false, cx);
        }
        self.persist();
        self.toast(format!("已恢复 {count} 个对话"), cx);
        cx.notify();
    }

    fn purge_trash(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let before = self.library.trash.len();
        self.library
            .trash
            .retain(|entry| !ids.contains(&entry.conversation.id));
        let removed = before - self.library.trash.len();
        if removed == 0 {
            return;
        }
        self.persist();
        self.toast(format!("已永久删除 {removed} 个对话"), cx);
        cx.notify();
    }

    fn empty_trash(&mut self, cx: &mut Context<Self>) {
        let removed = self.library.empty_trash();
        if removed == 0 {
            return;
        }
        self.persist();
        self.toast(format!("已清空回收站，共 {removed} 个对话"), cx);
        cx.notify();
    }

    fn restore_backup(&mut self, date: chrono::NaiveDate, cx: &mut Context<Self>) {
        match store::restore_backup(date) {
            Ok(library) => {
                self.apply_restored_library(library, cx);
                self.modal = None;
                self.toast(format!("已从 {} 的备份还原", date.format("%Y-%m-%d")), cx);
            }
            Err(error) => {
                self.toast(format!("还原备份失败：{error}"), cx);
            }
        }
    }

    /// Replace the whole library after a backup restore and reset every piece
    /// of UI state that points into the old data.
    fn apply_restored_library(&mut self, library: Library, cx: &mut Context<Self>) {
        self.library = library;
        self.selected_conversation = self
            .library
            .ordered_conversations(None)
            .first()
            .map(|conversation| conversation.id.clone());
        self.selected_folder = None;
        self.selected_tag = None;
        self.selection.clear();
        self.selection_mode = false;
        self.undo_delete = None;
        self.outline_collapsed.clear();
        self.outline_active = Some(0);
        self.outline_seen_top = 0;
        self.outline_cache = None;
        self.search_index.clear();
        self.shown_conversation = None;
        self.find_matches.clear();
        self.find_index = 0;
        if let Some(id) = self.selected_conversation.clone() {
            self.library.settings.last_conversation = Some(id);
        }
        theme::apply(
            cx,
            self.library.settings.dark,
            self.library.settings.accent,
            self.library.settings.surface,
        );
        self.persist();
        cx.notify();
    }

    fn open_rename_conversation(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(conversation) = self.library.conversation(&id).cloned() else {
            return;
        };
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("对话标题"));
        title.update(cx, |state, cx| {
            state.set_value(conversation.title.clone(), window, cx)
        });
        title.update(cx, |state, cx| state.focus(window, cx));
        self.modal = Some(Modal::RenameConversation { id, title });
        cx.notify();
    }

    fn rename_conversation(&mut self, id: &str, title: String, cx: &mut Context<Self>) {
        let title = title.trim();
        if title.is_empty() {
            self.toast("标题不能为空", cx);
            return;
        }
        if let Some(conversation) = self.library.conversation_mut(id) {
            conversation.title = title.to_string();
            conversation.updated_at = chrono::Utc::now().timestamp();
        }
        self.modal = None;
        self.persist();
        self.toast("对话已重命名", cx);
        cx.notify();
    }

    fn open_folder_editor(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.library.folder(&id).cloned() else {
            return;
        };
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("文件夹名称"));
        let icon = cx.new(|cx| InputState::new(window, cx).placeholder("图标，例如 📚"));
        name.update(cx, |state, cx| {
            state.set_value(folder.name.clone(), window, cx)
        });
        icon.update(cx, |state, cx| {
            state.set_value(folder.icon.clone(), window, cx)
        });
        name.update(cx, |state, cx| state.focus(window, cx));
        self.modal = Some(Modal::FolderEditor { id, name, icon });
        cx.notify();
    }

    fn open_tag_editor(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tag) = self.library.tag(&id).cloned() else {
            return;
        };
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("标签名称"));
        name.update(cx, |state, cx| {
            state.set_value(tag.name.clone(), window, cx)
        });
        name.update(cx, |state, cx| state.focus(window, cx));
        let color = TAG_COLORS
            .iter()
            .position(|hex| hex.eq_ignore_ascii_case(&tag.color))
            .unwrap_or(3);
        self.modal = Some(Modal::TagEditor { id, name, color });
        cx.notify();
    }

    fn delete_tag(&mut self, id: &str, cx: &mut Context<Self>) {
        self.library.tags.retain(|tag| tag.id != id);
        for conversation in &mut self.library.conversations {
            conversation.tag_ids.retain(|tag_id| tag_id != id);
        }
        if self.selected_tag.as_deref() == Some(id) {
            self.selected_tag = None;
        }
        self.modal = None;
        self.persist();
        self.toast("标签已删除", cx);
    }

    fn delete_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(folder) = self.library.folder(id) else {
            return;
        };
        if folder.is_default {
            self.toast("默认文件夹不能删除", cx);
            return;
        }
        for conversation in &mut self.library.conversations {
            if conversation.folder_id == id {
                conversation.folder_id = INBOX_ID.to_string();
            }
        }
        self.library.folders.retain(|folder| folder.id != id);
        if self.selected_folder.as_deref() == Some(id) {
            self.selected_folder = None;
        }
        self.modal = None;
        self.persist();
        self.toast("文件夹已删除，对话已移入收件箱", cx);
    }

    fn reorder_folder(&mut self, dragged: &str, target: &str, cx: &mut Context<Self>) {
        if dragged == target {
            return;
        }
        let mut order: Vec<String> = self
            .library
            .folders
            .iter()
            .map(|folder| folder.id.clone())
            .collect();
        let Some(source) = order.iter().position(|id| id == dragged) else {
            return;
        };
        let dragged_id = order.remove(source);
        let Some(target_index) = order.iter().position(|id| id == target) else {
            return;
        };
        order.insert(target_index, dragged_id);
        let mut reordered = Vec::new();
        for id in order {
            if let Some(folder) = self.library.folders.iter().find(|folder| folder.id == id) {
                reordered.push(folder.clone());
            }
        }
        self.library.folders = reordered;
        self.persist();
        cx.notify();
    }

    fn merge_library(&mut self, incoming: Library, strategy: ConflictStrategy) -> MergePlan {
        let plan = sync::apply_merge(&mut self.library, incoming, strategy);
        if plan.conversations_added > 0
            || plan.conversations_updated > 0
            || plan.folders_added > 0
            || plan.tags_added > 0
            || plan.prompts_added > 0
            || plan.chains_added > 0
        {
            self.persist();
        }
        plan
    }

    fn conflict_strategy(&self) -> ConflictStrategy {
        match self.library.settings.webdav_conflict.as_str() {
            "local" => ConflictStrategy::PreferLocal,
            "remote" => ConflictStrategy::PreferRemote,
            _ => ConflictStrategy::PreferNewer,
        }
    }

    fn pick_library_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择 Ophel 备份文件（library.json）".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.first() else {
                return;
            };
            let parsed = std::fs::read_to_string(path)
                .map_err(|error| error.to_string())
                .and_then(|raw| {
                    serde_json::from_str::<Library>(&raw).map_err(|error| error.to_string())
                });
            let _ = this.update_in(cx, |this, _window, cx| match parsed {
                Ok(library) => {
                    let strategy = this.conflict_strategy();
                    let plan = this.merge_library(library, strategy);
                    this.toast(
                        format!(
                            "备份已合并：新增 {} 个，更新 {} 个对话",
                            plan.conversations_added, plan.conversations_updated
                        ),
                        cx,
                    );
                }
                Err(error) => this.toast(format!("备份读取失败：{error}"), cx),
            });
        })
        .detach();
    }

    fn export_library_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let directory = store::data_dir();
        let receiver = cx.prompt_for_new_path(&directory, Some("trove-backup.json"));
        let Ok(json) = serde_json::to_string_pretty(&self.library) else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let result = std::fs::write(&path, json).map_err(|error| error.to_string());
            let _ = this.update_in(cx, |this, _window, cx| match result {
                Ok(()) => this.toast(format!("备份已保存到 {}", path.display()), cx),
                Err(error) => this.toast(format!("备份保存失败：{error}"), cx),
            });
        })
        .detach();
    }

    fn export_library_html(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let directory = store::data_dir();
        let receiver = cx.prompt_for_new_path(&directory, Some("trove-library.html"));
        let html = crate::export::library_to_html(&self.library);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let result = std::fs::write(&path, html).map_err(|error| error.to_string());
            let _ = this.update_in(cx, |this, _window, cx| match result {
                Ok(()) => this.toast(format!("HTML 已保存到 {}", path.display()), cx),
                Err(error) => this.toast(format!("HTML 导出失败：{error}"), cx),
            });
        })
        .detach();
    }

    fn export_library_pdf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let directory = store::data_dir();
        let receiver = cx.prompt_for_new_path(&directory, Some("trove-library.pdf"));
        let library = self.library.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let target = path.clone();
            let task = cx
                .background_executor()
                .spawn(async move { crate::pdf_export::library_to_pdf(&library, &target) });
            let result = task.await;
            let _ = this.update_in(cx, |this, _window, cx| match result {
                Ok(()) => this.toast(format!("PDF 已保存到 {}", path.display()), cx),
                Err(error) => this.toast(format!("PDF 导出失败：{error}"), cx),
            });
        })
        .detach();
    }

    fn webdav_endpoint(&self, cx: &App) -> Option<(String, String)> {
        let url = self.webdav_url.read(cx).value().trim().to_string();
        if url.is_empty() {
            return None;
        }
        let user = self.webdav_user.read(cx).value().to_string();
        let password = self.webdav_password.read(cx).value().to_string();
        let endpoint = format!("{}/trove-library.json", url.trim_end_matches('/'));
        let auth = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"))
        );
        Some((endpoint, auth))
    }

    fn persist_webdav_settings(&mut self, cx: &App) {
        self.library.settings.webdav_url = self.webdav_url.read(cx).value().trim().to_string();
        self.library.settings.webdav_user = self.webdav_user.read(cx).value().to_string();
        self.library.settings.webdav_password = self.webdav_password.read(cx).value().to_string();
        self.persist();
    }

    fn webdav_upload(&mut self, cx: &mut Context<Self>) {
        let Some((endpoint, auth)) = self.webdav_endpoint(cx) else {
            self.toast("请先填写 WebDAV 地址", cx);
            return;
        };
        self.persist_webdav_settings(cx);
        let Ok(json) = serde_json::to_string_pretty(&self.library) else {
            return;
        };
        self.toast("正在上传到 WebDAV…", cx);
        let task = cx.background_executor().spawn(async move {
            ureq::put(&endpoint)
                .header("Authorization", &auth)
                .header("Content-Type", "application/json")
                .send(json.as_bytes())
                .map(|_| ())
                .map_err(|error| error.to_string())
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => this.toast("已上传到 WebDAV", cx),
                Err(error) => this.toast(format!("上传失败：{error}"), cx),
            });
        })
        .detach();
    }

    fn webdav_download(&mut self, cx: &mut Context<Self>) {
        let Some((endpoint, auth)) = self.webdav_endpoint(cx) else {
            self.toast("请先填写 WebDAV 地址", cx);
            return;
        };
        self.persist_webdav_settings(cx);
        let strategy = self.conflict_strategy();
        self.toast("正在从 WebDAV 下载…", cx);
        let task = cx.background_executor().spawn(async move {
            let body = ureq::get(&endpoint)
                .header("Authorization", &auth)
                .call()
                .map_err(|error| error.to_string())?
                .body_mut()
                .read_to_string()
                .map_err(|error| error.to_string())?;
            serde_json::from_str::<Library>(&body).map_err(|error| error.to_string())
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(library) => {
                    let plan = this.merge_library(library, strategy);
                    let summary = format!(
                        "同步完成：新增 {} 个，更新 {} 个对话",
                        plan.conversations_added, plan.conversations_updated
                    );
                    if plan.conflicts.is_empty() {
                        this.toast(summary, cx);
                    } else {
                        this.toast(
                            format!("{summary}，{} 个冲突已按策略处理", plan.conflicts.len()),
                            cx,
                        );
                        this.modal = Some(Modal::SyncResult { plan });
                    }
                    if this.find_open {
                        this.refresh_find_matches(false, cx);
                    }
                    cx.notify();
                }
                Err(error) => this.toast(format!("下载失败：{error}"), cx),
            });
        })
        .detach();
    }

    fn filtered_conversations(&mut self, cx: &App) -> Vec<ConversationCard> {
        let raw = self.search.read(cx).value().to_string();
        let query = SearchQuery::parse(&raw);

        // Searching walks every message. Build a lowercase index once per
        // conversation revision instead of reallocating the full text on
        // every keystroke.
        if !query.terms.is_empty() {
            let mut missing = Vec::new();
            for conversation in &self.library.conversations {
                let fresh = self
                    .search_index
                    .get(&conversation.id)
                    .is_some_and(|(revision, _)| *revision == conversation.updated_at);
                if !fresh {
                    missing.push((
                        conversation.id.clone(),
                        conversation.updated_at,
                        search_text(conversation),
                    ));
                }
            }
            for (id, revision, text) in missing {
                self.search_index.insert(id, (revision, text));
            }
        }

        let folder_scope = if let Some(folder) = &query.folder {
            match self.library.folders.iter().find(|candidate| {
                candidate.name.eq_ignore_ascii_case(folder)
                    || candidate.id.eq_ignore_ascii_case(folder)
            }) {
                Some(folder) => Some(folder.id.clone()),
                None => return Vec::new(),
            }
        } else {
            self.selected_folder.clone()
        };

        let tag_scope = if let Some(tag) = &query.tag {
            match self.library.tags.iter().find(|candidate| {
                candidate.name.eq_ignore_ascii_case(tag) || candidate.id.eq_ignore_ascii_case(tag)
            }) {
                Some(tag) => Some(tag.id.clone()),
                None => return Vec::new(),
            }
        } else {
            self.selected_tag.clone()
        };

        self.library
            .ordered_conversations(folder_scope.as_deref())
            .into_iter()
            .filter(|conversation| {
                tag_scope
                    .as_ref()
                    .is_none_or(|tag| conversation.tag_ids.iter().any(|id| id == tag))
            })
            .filter(|conversation| {
                query
                    .date
                    .as_ref()
                    .is_none_or(|filter| filter.matches(conversation.updated_at))
            })
            .filter(|conversation| {
                if query.terms.is_empty() {
                    return true;
                }
                let haystack = self
                    .search_index
                    .get(&conversation.id)
                    .map(|(_, text)| text.as_str())
                    .unwrap_or("");
                query
                    .terms
                    .iter()
                    .all(|term| fuzzy_contains_lower(haystack, term))
            })
            .map(|conversation| ConversationCard {
                id: conversation.id.clone(),
                title: conversation.title.clone(),
                preview: conversation.preview(),
                source: conversation.source.clone(),
                pinned: conversation.pinned,
                updated_at: conversation.updated_at,
            })
            .collect()
    }

    fn filtered_prompts(&self, cx: &App) -> Vec<Prompt> {
        let query = self.prompt_search.read(cx).value().to_lowercase();
        let category = self.prompt_category.as_deref();
        let mut prompts: Vec<Prompt> = self
            .library
            .prompts
            .iter()
            .filter(|prompt| category.is_none_or(|category| prompt.category == category))
            .filter(|prompt| {
                if query.is_empty() {
                    return true;
                }
                prompt.title.to_lowercase().contains(&query)
                    || prompt.content.to_lowercase().contains(&query)
                    || prompt.category.to_lowercase().contains(&query)
            })
            .cloned()
            .collect();
        prompts.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.last_used_at.cmp(&a.last_used_at))
        });
        prompts
    }

    // ==================== actions ====================

    fn pick_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("选择要导入的对话文件（Markdown / JSON）".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let _ = this.update_in(cx, |this, _window, cx| {
                    this.import_paths(paths, cx);
                });
            }
        })
        .detach();
    }

    fn import_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut added = 0usize;
        let mut first_new = None;
        let mut last_error = None;
        for path in paths {
            match import::import_file(&path) {
                Ok(conversations) => {
                    for conversation in conversations {
                        if first_new.is_none() {
                            first_new = Some(conversation.id.clone());
                        }
                        self.library.add_conversation(conversation);
                        added += 1;
                    }
                }
                Err(error) => last_error = Some(error),
            }
        }

        if added > 0 {
            self.persist();
            if let Some(id) = first_new {
                self.selected_conversation = Some(id);
                if self.find_open {
                    self.refresh_find_matches(false, cx);
                }
            }
            self.view = ViewMode::Conversations;
            self.toast(format!("已导入 {added} 个对话"), cx);
        } else if let Some(error) = last_error {
            self.toast(error, cx);
        }
        cx.notify();
    }

    fn copy_text(&mut self, text: String, message: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.toast(message, cx);
    }

    fn export_conversation(
        &mut self,
        id: String,
        format: ExportFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(conversation) = self.library.conversation(&id).cloned() else {
            return;
        };
        let (content, extension) = match format {
            ExportFormat::Markdown => (conversation_to_markdown(&conversation), "md"),
            ExportFormat::Json => (conversation_to_json(&conversation), "json"),
            ExportFormat::Txt => (conversation_to_txt(&conversation), "txt"),
            ExportFormat::Html => (crate::export::conversation_to_html(&conversation), "html"),
            ExportFormat::Pdf => (String::new(), "pdf"),
            ExportFormat::LongImage => (String::new(), "png"),
        };
        self.modal = None;
        let directory = store::data_dir();
        let suggested = format!("{}.{extension}", sanitize_filename(&conversation.title));
        let receiver = cx.prompt_for_new_path(&directory, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let path = match receiver.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => return,
                Ok(Err(error)) => {
                    let _ = this.update_in(cx, |this, _window, cx| {
                        this.toast(format!("无法打开保存对话框：{error}"), cx);
                    });
                    return;
                }
                Err(error) => {
                    let _ = this.update_in(cx, |this, _window, cx| {
                        this.toast(format!("保存对话框异常：{error}"), cx);
                    });
                    return;
                }
            };
            let result = match format {
                ExportFormat::Pdf => {
                    let target = path.clone();
                    let task = cx.background_executor().spawn(async move {
                        crate::pdf_export::conversation_to_pdf(&conversation, &target)
                    });
                    task.await
                }
                ExportFormat::LongImage => {
                    let target = path.clone();
                    let task = cx.background_executor().spawn(async move {
                        crate::image_export::conversation_to_long_image(&conversation, &target)
                            .map(|_| ())
                    });
                    task.await
                }
                _ => std::fs::write(&path, content).map_err(|error| error.to_string()),
            };
            let _ = this.update_in(cx, |this, _window, cx| match result {
                Ok(()) => this.toast(format!("已导出到 {}", path.display()), cx),
                Err(error) => this.toast(format!("导出失败：{error}"), cx),
            });
        })
        .detach();
    }

    fn export_selected_markdown(
        &mut self,
        ids: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        let content = crate::export::batch_markdown(&self.library, &ids);
        let directory = store::data_dir();
        let suggested = format!("ophel-export-{}.md", chrono::Local::now().format("%Y%m%d"));
        let receiver = cx.prompt_for_new_path(&directory, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| match receiver.await {
            Ok(Ok(Some(path))) => match std::fs::write(&path, content) {
                Ok(()) => {
                    let _ = this.update_in(cx, |this, _window, cx| {
                        this.toast(format!("已导出到 {}", path.display()), cx);
                    });
                }
                Err(error) => {
                    let _ = this.update_in(cx, |this, _window, cx| {
                        this.toast(format!("导出失败：{error}"), cx);
                    });
                }
            },
            Ok(Ok(None)) => {}
            Ok(Err(error)) => {
                let _ = this.update_in(cx, |this, _window, cx| {
                    this.toast(format!("无法打开保存对话框：{error}"), cx);
                });
            }
            Err(error) => {
                let _ = this.update_in(cx, |this, _window, cx| {
                    this.toast(format!("保存对话框异常：{error}"), cx);
                });
            }
        })
        .detach();
    }

    fn export_selected_zip(
        &mut self,
        ids: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        let library = self.library.clone();
        let directory = store::data_dir();
        let suggested = format!("ophel-export-{}.zip", chrono::Local::now().format("%Y%m%d"));
        let receiver = cx.prompt_for_new_path(&directory, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let target = path.clone();
            let task = cx
                .background_executor()
                .spawn(async move { crate::export::batch_zip(&library, &ids, &target) });
            let result = task.await;
            let _ = this.update_in(cx, |this, _window, cx| match result {
                Ok(count) => {
                    this.toast(format!("已导出 {count} 个对话到 {}", path.display()), cx);
                }
                Err(error) => this.toast(format!("导出失败：{error}"), cx),
            });
        })
        .detach();
    }

    fn export_selected_pdf(
        &mut self,
        ids: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        let conversations: Vec<Conversation> = self
            .library
            .ordered_conversations(None)
            .into_iter()
            .filter(|conversation| ids.contains(&conversation.id))
            .cloned()
            .collect();
        if conversations.is_empty() {
            return;
        }
        let directory = store::data_dir();
        let suggested = format!("ophel-export-{}.pdf", chrono::Local::now().format("%Y%m%d"));
        let receiver = cx.prompt_for_new_path(&directory, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let count = conversations.len();
            let target = path.clone();
            let task = cx.background_executor().spawn(async move {
                let refs: Vec<&Conversation> = conversations.iter().collect();
                crate::pdf_export::conversations_to_pdf(&refs, "Trove 导出", &target)
            });
            let result = task.await;
            let _ = this.update_in(cx, |this, _window, cx| match result {
                Ok(()) => this.toast(format!("已导出 {count} 个对话到 {}", path.display()), cx),
                Err(error) => this.toast(format!("PDF 导出失败：{error}"), cx),
            });
        })
        .detach();
    }

    fn open_prompt_editor(
        &mut self,
        prompt: Option<Prompt>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("提示词标题"));
        let category = cx.new(|cx| InputState::new(window, cx).placeholder("分类（可选）"));
        let content = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder("提示词内容，使用 {{变量}} 插入占位符")
        });

        if let Some(prompt) = &prompt {
            title.update(cx, |state, cx| {
                state.set_value(prompt.title.clone(), window, cx)
            });
            category.update(cx, |state, cx| {
                state.set_value(prompt.category.clone(), window, cx)
            });
            content.update(cx, |state, cx| {
                state.set_value(prompt.content.clone(), window, cx)
            });
        }

        title.update(cx, |state, cx| state.focus(window, cx));
        self.modal = Some(Modal::PromptEditor {
            id: prompt.map(|p| p.id),
            title,
            category,
            content,
        });
        cx.notify();
    }

    fn save_prompt(
        &mut self,
        id: Option<String>,
        title: Entity<InputState>,
        category: Entity<InputState>,
        content: Entity<TextareaState>,
        cx: &mut Context<Self>,
    ) {
        let title_value = title.read(cx).value().to_string().trim().to_string();
        let category_value = category.read(cx).value().to_string().trim().to_string();
        let content_value = content.read(cx).value().to_string();

        if title_value.is_empty() {
            self.toast("标题不能为空", cx);
            return;
        }
        if content_value.trim().is_empty() {
            self.toast("内容不能为空", cx);
            return;
        }

        match id {
            Some(id) => {
                if let Some(prompt) = self.library.prompts.iter_mut().find(|p| p.id == id) {
                    prompt.title = title_value;
                    prompt.category = category_value;
                    prompt.content = content_value;
                }
            }
            None => {
                let id = format!("prompt_{}", short_id());
                self.library.prompts.push(Prompt {
                    id,
                    title: title_value,
                    content: content_value,
                    category: category_value,
                    pinned: false,
                    last_used_at: 0,
                    usage_count: 0,
                });
            }
        }
        self.modal = None;
        self.persist();
        self.toast("提示词已保存", cx);
    }

    fn open_chain_editor(
        &mut self,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chain = id
            .as_ref()
            .and_then(|id| {
                self.library
                    .prompt_chains
                    .iter()
                    .find(|chain| &chain.id == id)
            })
            .cloned();
        let name =
            cx.new(|cx| InputState::new(window, cx).placeholder("链名称，例如「需求澄清流程」"));
        if let Some(chain) = &chain {
            name.update(cx, |state, cx| {
                state.set_value(chain.name.clone(), window, cx)
            });
        }
        name.update(cx, |state, cx| state.focus(window, cx));
        let selected = chain.map(|chain| chain.prompt_ids).unwrap_or_default();
        self.modal = Some(Modal::ChainEditor { id, name, selected });
        cx.notify();
    }

    fn save_chain(
        &mut self,
        id: Option<String>,
        name: String,
        selected: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let name = name.trim();
        if name.is_empty() {
            self.toast("链名称不能为空", cx);
            return;
        }
        if selected.is_empty() {
            self.toast("至少选择一条提示词", cx);
            return;
        }
        match id {
            Some(id) => {
                if let Some(chain) = self
                    .library
                    .prompt_chains
                    .iter_mut()
                    .find(|chain| chain.id == id)
                {
                    chain.name = name.to_string();
                    chain.prompt_ids = selected;
                }
            }
            None => self.library.prompt_chains.push(PromptChain {
                id: format!("chain_{}", short_id()),
                name: name.to_string(),
                prompt_ids: selected,
            }),
        }
        self.modal = None;
        self.persist();
        self.toast("提示词链已保存", cx);
        cx.notify();
    }

    fn use_chain(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(chain) = self
            .library
            .prompt_chains
            .iter()
            .find(|chain| chain.id == id)
            .cloned()
        else {
            return;
        };
        let mut parts = Vec::new();
        let mut used = Vec::new();
        for prompt_id in &chain.prompt_ids {
            if let Some(prompt) = self
                .library
                .prompts
                .iter()
                .find(|prompt| &prompt.id == prompt_id)
            {
                parts.push(prompt.content.clone());
                used.push(prompt_id.clone());
            }
        }
        if parts.is_empty() {
            self.toast("这条链里还没有可用的提示词", cx);
            return;
        }
        let now = chrono::Utc::now().timestamp();
        for prompt_id in used {
            if let Some(entry) = self
                .library
                .prompts
                .iter_mut()
                .find(|prompt| prompt.id == prompt_id)
            {
                entry.last_used_at = now;
                entry.usage_count += 1;
            }
        }
        self.persist();
        self.copy_text(
            parts.join("\n\n---\n\n"),
            &format!("已复制「{}」的 {} 条提示词", chain.name, parts.len()),
            cx,
        );
    }

    fn delete_chain(&mut self, id: &str, cx: &mut Context<Self>) {
        let before = self.library.prompt_chains.len();
        self.library.prompt_chains.retain(|chain| chain.id != id);
        if before == self.library.prompt_chains.len() {
            return;
        }
        self.persist();
        self.toast("提示词链已删除", cx);
        cx.notify();
    }

    fn use_prompt(&mut self, prompt: Prompt, window: &mut Window, cx: &mut Context<Self>) {
        let vars = template_vars(&prompt.content);
        if vars.is_empty() {
            if let Some(entry) = self.library.prompts.iter_mut().find(|p| p.id == prompt.id) {
                entry.last_used_at = chrono::Utc::now().timestamp();
                entry.usage_count += 1;
            }
            self.persist();
            self.copy_text(prompt.content, "提示词已复制", cx);
            return;
        }

        let inputs = vars
            .iter()
            .map(|var| {
                let placeholder = format!("填写 {var}");
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                (var.clone(), input)
            })
            .collect::<Vec<_>>();

        if let Some((_, first)) = inputs.first() {
            first.update(cx, |state, cx| state.focus(window, cx));
        }

        self.modal = Some(Modal::PromptFill {
            prompt_id: prompt.id,
            vars: inputs,
        });
        cx.notify();
    }

    fn copy_filled_prompt(
        &mut self,
        prompt_id: &str,
        vars: Vec<(String, Entity<InputState>)>,
        cx: &mut Context<Self>,
    ) {
        let Some(prompt) = self
            .library
            .prompts
            .iter()
            .find(|p| p.id == prompt_id)
            .cloned()
        else {
            return;
        };
        let values = vars
            .into_iter()
            .map(|(name, input)| (name, input.read(cx).value().to_string()))
            .collect::<Vec<_>>();
        let text = render_template(&prompt.content, &values);
        if let Some(entry) = self.library.prompts.iter_mut().find(|p| p.id == prompt_id) {
            entry.last_used_at = chrono::Utc::now().timestamp();
            entry.usage_count += 1;
        }
        self.persist();
        self.modal = None;
        self.copy_text(text, "已复制填充后的提示词", cx);
    }

    // ==================== render ====================

    fn nav_column(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let background = theme.sidebar;
        let border = theme.sidebar_border;
        let foreground = theme.sidebar_foreground;
        let muted = theme.muted_foreground;
        let primary = theme.primary;
        let dark = theme.mode.is_dark();

        let brand = h_flex()
            .px_3()
            .pt_4()
            .pb_3()
            .gap_2()
            .child(
                div()
                    .size(px(30.))
                    .rounded(px(9.))
                    .bg(primary)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(white())
                    .text_lg()
                    .font_semibold()
                    .child("O"),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap_0p5()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_semibold()
                            .text_color(foreground)
                            .child("Trove"),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child("对话知识库"),
                    ),
            );

        let nav = v_flex()
            .px_2()
            .gap_1()
            .child(self.nav_item(
                "nav-conversations",
                "对话",
                IconName::MessageSquare,
                self.view == ViewMode::Conversations,
                "library",
                cx,
            ))
            .child(self.nav_item(
                "nav-discover",
                "本地历史",
                IconName::FolderSearch,
                self.view == ViewMode::Discover,
                "discover",
                cx,
            ))
            .child(self.nav_item(
                "nav-prompts",
                "提示词",
                IconName::Quote,
                self.view == ViewMode::Prompts,
                "prompts",
                cx,
            ))
            .child(self.nav_item(
                "nav-settings",
                "设置",
                IconName::Settings,
                self.view == ViewMode::Settings,
                "settings",
                cx,
            ));

        v_flex()
            .w(px(NAV_WIDTH))
            .h_full()
            .flex_shrink_0()
            .rounded(px(12.))
            .border_1()
            .border_color(border.opacity(0.7))
            .bg(background)
            .overflow_hidden()
            .text_color(foreground)
            .child(brand)
            .child(nav)
            .child(div().flex_1())
            .child(
                v_flex()
                    .p_2()
                    .gap_1()
                    .child(
                        Button::new("zen-toggle")
                            .w_full()
                            .label("沉浸阅读")
                            .icon(IconName::Maximize2)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.view = ViewMode::Conversations;
                                this.zen = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("theme-toggle")
                            .w_full()
                            .label(if dark { "浅色模式" } else { "深色模式" })
                            .icon(if dark { IconName::Sun } else { IconName::Moon })
                            .on_click(cx.listener(|this, _, _, cx| {
                                // A manual pick wins over following the system.
                                this.library.settings.follow_system_theme = false;
                                this.library.settings.dark = !cx.theme().mode.is_dark();
                                theme::apply(
                                    cx,
                                    this.library.settings.dark,
                                    this.library.settings.accent,
                                    this.library.settings.surface,
                                );
                                this.persist();
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    fn library_column(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let background = theme.sidebar;
        let border = theme.sidebar_border;
        let foreground = theme.sidebar_foreground;
        let muted = theme.muted_foreground;
        let primary = theme.primary;

        let mut body: Vec<AnyElement> = Vec::new();
        match self.view {
            ViewMode::Conversations => {
                body.push(
                    div()
                        .px_3()
                        .pt_3()
                        .child(Input::new(&self.search).cleanable(true))
                        .into_any_element(),
                );
                if let Some(tag_id) = self.selected_tag.clone() {
                    let tag_name = self
                        .library
                        .tag(&tag_id)
                        .map(|tag| tag.name.clone())
                        .unwrap_or_else(|| "标签".into());
                    let color = self
                        .library
                        .tag(&tag_id)
                        .map(tag_color)
                        .unwrap_or_else(|| primary);
                    body.push(
                        h_flex()
                            .mx_3()
                            .mt_2()
                            .px_2()
                            .h(px(26.))
                            .gap_2()
                            .rounded(px(7.))
                            .bg(color.opacity(0.12))
                            .child(div().size(px(6.)).rounded(px(3.)).bg(color))
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(color)
                                    .child(format!("标签：{tag_name}")),
                            )
                            .child(
                                div()
                                    .id("clear-tag-filter")
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(muted)
                                    .child("清除")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.selected_tag = None;
                                        cx.notify();
                                    })),
                            )
                            .into_any_element(),
                    );
                }
                body.push(self.folders_tabs(cx));
                let conversations = self.filtered_conversations(cx);
                body.push(
                    h_flex()
                        .px_4()
                        .pt_4()
                        .pb_2()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(muted)
                                .child("对话"),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(format!("{}", conversations.len())),
                                )
                                .child(
                                    div()
                                        .id("selection-toggle")
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(primary)
                                        .child(if self.selection_mode {
                                            "取消"
                                        } else {
                                            "选择"
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.selection_mode = !this.selection_mode;
                                            if !this.selection_mode {
                                                this.selection.clear();
                                            }
                                            cx.notify();
                                        })),
                                ),
                        )
                        .into_any_element(),
                );
                if self.selection_mode {
                    let ids: Vec<String> = self.selection.iter().cloned().collect();
                    let count = ids.len();
                    body.push(
                        h_flex()
                            .mx_3()
                            .mb_1()
                            .px_2()
                            .py_1()
                            .gap_2()
                            .rounded(px(7.))
                            .bg(primary.opacity(0.07))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(foreground)
                                    .child(format!("已选 {count}")),
                            )
                            .child(div().flex_1())
                            .child(
                                Button::new("batch-move")
                                    .compact()
                                    .icon(IconName::FolderInput)
                                    .tooltip("移动到文件夹")
                                    .disabled(count == 0)
                                    .on_click(cx.listener({
                                        let ids = ids.clone();
                                        move |this, _, _, cx| {
                                            if ids.is_empty() {
                                                return;
                                            }
                                            this.modal =
                                                Some(Modal::MoveToFolder { ids: ids.clone() });
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("batch-export")
                                    .compact()
                                    .icon(IconName::Download)
                                    .tooltip("导出所选为 Markdown")
                                    .disabled(count == 0)
                                    .on_click(cx.listener({
                                        let ids = ids.clone();
                                        move |this, _, window, cx| {
                                            this.export_selected_markdown(ids.clone(), window, cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("batch-export-zip")
                                    .compact()
                                    .icon(IconName::Archive)
                                    .tooltip("导出所选为 ZIP（每个对话一个 Markdown 文件）")
                                    .disabled(count == 0)
                                    .on_click(cx.listener({
                                        let ids = ids.clone();
                                        move |this, _, window, cx| {
                                            this.export_selected_zip(ids.clone(), window, cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("batch-export-pdf")
                                    .compact()
                                    .icon(IconName::FileText)
                                    .tooltip("导出所选为一份 PDF")
                                    .disabled(count == 0)
                                    .on_click(cx.listener({
                                        let ids = ids.clone();
                                        move |this, _, window, cx| {
                                            this.export_selected_pdf(ids.clone(), window, cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("batch-merge")
                                    .compact()
                                    .icon(IconName::Combine)
                                    .tooltip("合并所选对话（原对话移入回收站）")
                                    .disabled(count < 2)
                                    .on_click(cx.listener({
                                        let ids = ids.clone();
                                        move |this, _, _, cx| {
                                            this.merge_selected(ids.clone(), cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("batch-delete")
                                    .danger()
                                    .compact()
                                    .icon(IconName::Trash)
                                    .tooltip("删除所选对话")
                                    .disabled(count == 0)
                                    .on_click(cx.listener({
                                        let ids = ids.clone();
                                        move |this, _, _, cx| {
                                            if ids.is_empty() {
                                                return;
                                            }
                                            this.modal = Some(Modal::ConfirmDeleteConversations {
                                                ids: ids.clone(),
                                                title: None,
                                            });
                                            cx.notify();
                                        }
                                    })),
                            )
                            .into_any_element(),
                    );
                }
                let empty = conversations.is_empty();
                let selected = self.selected_conversation.clone();
                let selecting = self.selection_mode;
                let selection = self.selection.clone();
                self.conversation_list.update(cx, |list, cx| {
                    list.show(conversations, selected, selecting, selection, cx);
                });
                if empty {
                    body.push(
                        v_flex()
                            .px_4()
                            .py_6()
                            .gap_2()
                            .items_center()
                            .child(Icon::new(IconName::Search).size(px(20.)).text_color(muted))
                            .child(div().text_xs().text_color(muted).child("没有匹配的对话"))
                            .into_any_element(),
                    );
                }
                body.push(
                    v_flex()
                        .flex_1()
                        .min_h(px(0.))
                        .w_full()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .debug_selector(|| "library-list".into())
                        .child(self.conversation_list.clone())
                        .into_any_element(),
                );
            }
            ViewMode::Discover => {
                body.push(div().flex_1().into_any_element());
            }
            ViewMode::Prompts => {
                body.push(
                    h_flex()
                        .px_4()
                        .pt_4()
                        .pb_2()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(muted)
                                .child("分类"),
                        )
                        .child(
                            Button::new("new-prompt-side")
                                .compact()
                                .icon(IconName::Plus)
                                .tooltip("新建提示词")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_prompt_editor(None, window, cx);
                                })),
                        )
                        .into_any_element(),
                );

                let categories = self.library.prompt_categories();
                let mut list: Vec<AnyElement> = Vec::new();
                list.push(self.category_row("全部提示词", None, self.library.prompt_count(), cx));
                for category in categories {
                    let count = self
                        .library
                        .prompts
                        .iter()
                        .filter(|p| p.category == category)
                        .count();
                    list.push(self.category_row(&category, Some(category.clone()), count, cx));
                }
                body.push(
                    v_flex()
                        .id("category-list")
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_y_scroll()
                        .px_2()
                        .gap_0p5()
                        .children(list)
                        .into_any_element(),
                );
            }
            ViewMode::Settings => {
                body.push(div().flex_1().into_any_element());
            }
        }

        let stats = format!(
            "{} 个对话 · {} 条提示词",
            self.library.conversations.len(),
            self.library.prompts.len()
        );
        let footer: AnyElement = if self.view == ViewMode::Conversations {
            v_flex()
                .p_3()
                .gap_2()
                .border_t_1()
                .border_color(border)
                .child(
                    Button::new("import")
                        .primary()
                        .w_full()
                        .label("导入对话")
                        .icon(IconName::Upload)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.pick_import(window, cx);
                        })),
                )
                .child(
                    Button::new("new-folder")
                        .w_full()
                        .label("新建文件夹")
                        .icon(IconName::FolderPlus)
                        .on_click(cx.listener(|this, _, window, cx| {
                            let name =
                                cx.new(|cx| InputState::new(window, cx).placeholder("文件夹名称"));
                            name.update(cx, |state, cx| state.focus(window, cx));
                            this.modal = Some(Modal::NewFolder { name });
                            cx.notify();
                        })),
                )
                .child(div().text_xs().text_color(muted).child(stats))
                .into_any_element()
        } else {
            v_flex()
                .p_3()
                .border_t_1()
                .border_color(border)
                .child(div().text_xs().text_color(muted).child(stats))
                .into_any_element()
        };

        v_flex()
            .w(px(LIBRARY_WIDTH))
            .h_full()
            .flex_shrink_0()
            .rounded(px(12.))
            .border_1()
            .border_color(border.opacity(0.7))
            .bg(background)
            .overflow_hidden()
            .text_color(foreground)
            .debug_selector(|| "library-column".into())
            .children(body)
            .child(footer)
            .into_any_element()
    }

    fn nav_item(
        &self,
        id: &'static str,
        label: &'static str,
        icon: IconName,
        active: bool,
        target: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let primary = theme.primary;
        let foreground = theme.foreground;
        let muted = theme.muted_foreground;
        let hover = theme.list_hover;
        let active_bg = theme.sidebar_accent;
        let card = theme.popover;
        let border = theme.border;

        let mut item = h_flex()
            .id(id)
            .h(px(38.))
            .px_3()
            .gap_3()
            .rounded(px(10.))
            .bg(card)
            .border_1()
            .border_color(border.opacity(0.65))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(
                Icon::new(icon)
                    .size(px(16.))
                    .text_color(if active { primary } else { muted }),
            )
            .child(
                div()
                    .text_sm()
                    .when(active, |el| el.font_semibold())
                    .text_color(if active { foreground } else { muted })
                    .child(label),
            );
        if active {
            item = item.bg(active_bg).border_color(primary.opacity(0.45));
        }
        item.on_click(cx.listener(move |this, _, _, cx| {
            this.view = match target {
                "prompts" => ViewMode::Prompts,
                "settings" => ViewMode::Settings,
                "discover" => ViewMode::Discover,
                _ => ViewMode::Conversations,
            };
            if this.view == ViewMode::Discover {
                this.ensure_discover_scan(cx);
            }
            cx.notify();
        }))
        .into_any_element()
    }

    fn folders_tabs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut tabs: Vec<AnyElement> = Vec::new();
        tabs.push(self.folder_tab(
            "folder-all",
            "全部对话",
            "🗂",
            self.library.conversations.len(),
            None,
            self.selected_folder.is_none(),
            cx,
        ));
        let folders = self.library.folders.clone();
        for folder in folders {
            let count = self.library.folder_count(&folder.id);
            let active = self.selected_folder.as_deref() == Some(folder.id.as_str());
            tabs.push(self.folder_tab(
                &format!("folder-{}", folder.id),
                &folder.name,
                &folder.icon,
                count,
                Some(folder.id.clone()),
                active,
                cx,
            ));
        }

        let active_folder = self.selected_folder.clone();
        h_flex()
            .id("folder-tabs-row")
            .mx_3()
            .mt_2()
            .gap_1()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(h_flex().flex_wrap().gap_1().children(tabs)),
            )
            .child(
                Button::new("folder-edit-tab")
                    .compact()
                    .icon(IconName::Pencil)
                    .tooltip("编辑当前文件夹")
                    .disabled(active_folder.is_none())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(id) = this.selected_folder.clone() {
                            this.open_folder_editor(id, window, cx);
                        }
                    })),
            )
            .child(
                Button::new("folder-new-tab")
                    .compact()
                    .icon(IconName::Plus)
                    .tooltip("新建文件夹")
                    .on_click(cx.listener(|this, _, window, cx| {
                        let name =
                            cx.new(|cx| InputState::new(window, cx).placeholder("文件夹名称"));
                        name.update(cx, |state, cx| state.focus(window, cx));
                        this.modal = Some(Modal::NewFolder { name });
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn folder_tab(
        &self,
        key: &str,
        label: &str,
        icon: &str,
        count: usize,
        folder_id: Option<String>,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let foreground = theme.foreground;
        let muted = theme.muted_foreground;
        let primary = theme.primary;
        let border = theme.border;
        let card = theme.popover;
        let hover = theme.list_hover;
        let active_bg = theme.sidebar_accent;

        let is_all = folder_id.is_none();
        let filter_id = folder_id.clone();
        let drop_folder = folder_id.clone();
        let drag_id = folder_id.clone();
        let label_owned = label.to_string();

        let mut tab = h_flex()
            .id(ElementId::Name(format!("ftab-{key}").into()))
            .h(px(32.))
            .px_2()
            .gap_1()
            .flex_shrink_0()
            .rounded(px(8.))
            .bg(if active { active_bg } else { card })
            .border_1()
            .border_color(if active {
                primary.opacity(0.45)
            } else {
                border.opacity(0.65)
            })
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(div().text_sm().child(icon.to_string()))
            .child(
                div()
                    .text_xs()
                    .when(active, |el| el.font_medium())
                    .text_color(if active { foreground } else { muted })
                    .child(label.to_string()),
            )
            .child(div().text_xs().text_color(muted).child(count.to_string()));

        if let Some(folder_id) = drag_id {
            tab = tab.on_drag(
                FolderDrag {
                    id: folder_id,
                    name: label_owned,
                },
                |drag, _, _, cx| {
                    cx.new(|_| DragPreview {
                        label: drag.name.clone(),
                    })
                },
            );
        }

        tab.on_drop::<ConversationDrag>(cx.listener(move |this, drag: &ConversationDrag, _, cx| {
            if let Some(folder) = drop_folder.clone() {
                this.move_ids_to_folder(std::slice::from_ref(&drag.id), &folder, cx);
            }
        }))
        .on_drop::<FolderDrag>(cx.listener({
            let target = folder_id.clone();
            move |this, drag: &FolderDrag, _, cx| {
                if let Some(target) = target.clone() {
                    this.reorder_folder(&drag.id, &target, cx);
                }
            }
        }))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.selected_folder = if is_all { None } else { filter_id.clone() };
            cx.notify();
        }))
        .into_any_element()
    }

    fn category_row(
        &self,
        label: &str,
        category: Option<String>,
        count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let active = self.prompt_category == category;
        let muted = theme.muted_foreground;
        let foreground = theme.foreground;
        let hover = theme.list_hover;
        let active_bg = theme.sidebar_accent;
        let primary = theme.primary;

        let mut row = h_flex()
            .id(ElementId::Name(format!("cat-{label}").into()))
            .h(px(30.))
            .px_2()
            .gap_2()
            .rounded(px(7.))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_sm()
                    .when(active, |el| el.font_medium())
                    .text_color(if active { foreground } else { muted })
                    .child(label.to_string()),
            )
            .child(div().text_xs().text_color(muted).child(format!("{count}")));

        if active {
            row = row.bg(active_bg).text_color(primary);
        }

        row.on_click(cx.listener(move |this, _, _, cx| {
            this.prompt_category = category.clone();
            cx.notify();
        }))
        .into_any_element()
    }

    fn main_area(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let border = cx.theme().border;
        let background = cx.theme().background;
        match self.view {
            ViewMode::Conversations => {
                let narrow = window.viewport_size().width < px(OUTLINE_AUTO_HIDE_WIDTH);
                let show_outline = !self.zen && self.library.settings.outline_visible && !narrow;
                // Remember whether scroll reporting has a visible consumer.
                self.outline_present = show_outline;

                // The reader card fills the center; the reading width setting
                // caps the message text inside it, so full-screen windows do
                // not leave wide empty gutters between the columns.
                let reader_column = self.reader(window, cx);
                let outline = if show_outline {
                    Some(self.outline(window, cx))
                } else {
                    None
                };
                h_flex()
                    .flex_1()
                    .h_full()
                    .min_w(px(0.))
                    .gap_2()
                    .child(reader_column)
                    .children(outline)
                    .into_any_element()
            }
            ViewMode::Discover => surface_card(self.discover_view(window, cx), border, background),
            ViewMode::Prompts => surface_card(self.prompts_view(window, cx), border, background),
            ViewMode::Settings => surface_card(self.settings_view(window, cx), border, background),
        }
    }

    fn tag_filter_chip(&self, tag: &Tag, cx: &mut Context<Self>) -> AnyElement {
        let color = tag_color(tag);
        let id = tag.id.clone();
        h_flex()
            .id(ElementId::Name(format!("filter-tag-{}", tag.id).into()))
            .gap_1()
            .px_2()
            .h(px(20.))
            .rounded(px(999.))
            .bg(color.opacity(0.12))
            .cursor_pointer()
            .hover(move |style| style.bg(color.opacity(0.22)))
            .child(div().size(px(5.)).rounded(px(3.)).bg(color))
            .child(div().text_xs().text_color(color).child(tag.name.clone()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected_tag = Some(id.clone());
                this.selected_folder = None;
                this.view = ViewMode::Conversations;
                cx.notify();
            }))
            .into_any_element()
    }

    // ==================== reader ====================

    fn find_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted_foreground;
        let foreground = theme.foreground;
        let primary = theme.primary;
        let danger = theme.danger;
        let popover = theme.popover;

        let query = self.find_input.read(cx).value().to_string();
        let has_query = !query.trim().is_empty();
        let total = self.find_matches.len();
        let (count, count_color) = if !has_query {
            ("0/0".to_string(), muted)
        } else if total == 0 {
            ("无匹配".to_string(), danger)
        } else {
            (
                format!("{}/{}", self.find_index.min(total - 1) + 1, total),
                foreground,
            )
        };
        let empty = total == 0;
        let chip_bg = theme.muted;
        let hover = theme.list_hover;
        let history: Vec<String> = if has_query {
            Vec::new()
        } else {
            self.find_history.clone()
        };
        let mut history_chips: Vec<AnyElement> = Vec::new();
        for (index, entry) in history.iter().enumerate() {
            let value = entry.clone();
            history_chips.push(
                div()
                    .id(ElementId::Name(format!("find-history-{index}").into()))
                    .h(px(22.))
                    .px_2()
                    .rounded(px(6.))
                    .bg(chip_bg)
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .child(div().text_xs().text_color(muted).child(entry.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_find_query(value.clone(), window, cx);
                    }))
                    .into_any_element(),
            );
        }
        if !history_chips.is_empty() {
            history_chips.push(
                div()
                    .id("find-history-clear")
                    .h(px(22.))
                    .px_1()
                    .cursor_pointer()
                    .hover(move |style| style.text_color(foreground))
                    .child(div().text_xs().text_color(muted).child("清除"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.find_history.clear();
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }

        let bar = h_flex()
            .id("find-bar")
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .rounded(px(10.))
            .border_1()
            .border_color(border.opacity(0.75))
            .bg(popover)
            .child(
                Icon::new(IconName::Search)
                    .size(px(14.))
                    .text_color(primary),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(Input::new(&self.find_input)),
            )
            .child(
                div()
                    .min_w(px(48.))
                    .text_xs()
                    .text_color(count_color)
                    .child(count),
            )
            .child(
                Button::new("find-prev")
                    .compact()
                    .icon(IconName::ChevronUp)
                    .tooltip("上一个匹配（Shift+Enter）")
                    .disabled(empty)
                    .on_click(cx.listener(|this, _, _, cx| this.find_step(-1, cx))),
            )
            .child(
                Button::new("find-next")
                    .compact()
                    .icon(IconName::ChevronDown)
                    .tooltip("下一个匹配（Enter）")
                    .disabled(empty)
                    .on_click(cx.listener(|this, _, _, cx| this.find_step(1, cx))),
            )
            .child(
                Button::new("find-close")
                    .compact()
                    .icon(IconName::X)
                    .tooltip("关闭查找")
                    .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
            );

        v_flex()
            .mx_4()
            .mt_2()
            .gap_1()
            .flex_shrink_0()
            .child(bar)
            .when(!history_chips.is_empty(), |el| {
                el.child(
                    h_flex()
                        .px_2()
                        .gap_1()
                        .items_center()
                        .child(div().text_xs().text_color(muted).child("最近"))
                        .children(history_chips),
                )
            })
            .into_any_element()
    }

    fn reader(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let background = theme.background;
        let foreground = theme.foreground;
        let muted = theme.muted_foreground;
        let border = theme.border;
        let primary = theme.primary;
        let popover = theme.popover;
        let narrow = window.viewport_size().width < px(OUTLINE_AUTO_HIDE_WIDTH);
        // Typography flows through the inherited text style of the reading
        // column only, so buttons, navigation and the settings UI keep their
        // own sizes. MessageList renders inside this subtree and inherits it.
        let font_scale = self.library.settings.font_scale.factor();
        let line_height = self.library.settings.line_height.multiplier();

        let Some(conversation) = self
            .selected_conversation
            .as_deref()
            .and_then(|id| self.library.conversation(id))
        else {
            return v_flex()
                .flex_1()
                .h_full()
                .min_w(px(0.))
                .items_center()
                .justify_center()
                .gap_4()
                .rounded(px(12.))
                .border_1()
                .border_color(border.opacity(0.7))
                .bg(background)
                .overflow_hidden()
                .child(
                    div()
                        .size(px(52.))
                        .rounded(px(14.))
                        .bg(primary.opacity(0.12))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(IconName::Library)
                                .size(px(24.))
                                .text_color(primary),
                        ),
                )
                .child(
                    v_flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .text_lg()
                                .font_semibold()
                                .text_color(foreground)
                                .child("选择或导入一个对话"),
                        )
                        .child(div().text_sm().text_color(muted).child(
                            "支持 ophel 的 Markdown / JSON 导出，以及 Claude、ChatGPT 的导出文件",
                        )),
                )
                .child(
                    Button::new("import-empty")
                        .primary()
                        .label("导入对话")
                        .icon(IconName::Upload)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.pick_import(window, cx);
                        })),
                )
                .into_any_element();
        };

        let folder_name = self
            .library
            .folder(&conversation.folder_id)
            .map(|folder| folder.name.clone())
            .unwrap_or_else(|| "收件箱".into());
        let tags = conversation
            .tag_ids
            .iter()
            .filter_map(|id| self.library.tag(id).cloned())
            .collect::<Vec<_>>();
        let word_count = conversation.word_count();
        let conversation_id = conversation.id.clone();

        let mut header_actions: Vec<AnyElement> = Vec::new();
        header_actions.push(
            Button::new("conv-rename")
                .compact()
                .icon(IconName::Pencil)
                .tooltip("重命名")
                .on_click(cx.listener({
                    let id = conversation_id.clone();
                    move |this, _, window, cx| {
                        this.open_rename_conversation(id.clone(), window, cx);
                    }
                }))
                .into_any_element(),
        );
        header_actions.push(
            Button::new("conv-pin")
                .compact()
                .icon(IconName::Pin)
                .tooltip(if conversation.pinned {
                    "取消置顶"
                } else {
                    "置顶对话"
                })
                .on_click(cx.listener({
                    let id = conversation_id.clone();
                    move |this, _, _, cx| this.toggle_pin(&id, cx)
                }))
                .into_any_element(),
        );
        header_actions.push(
            Button::new("conv-tags")
                .compact()
                .icon(IconName::Tag)
                .tooltip("编辑标签")
                .on_click(cx.listener({
                    let id = conversation_id.clone();
                    let selected = conversation.tag_ids.clone();
                    move |this, _, _, cx| {
                        this.modal = Some(Modal::Tags {
                            conversation: id.clone(),
                            selected: selected.clone(),
                        });
                        cx.notify();
                    }
                }))
                .into_any_element(),
        );
        header_actions.push(
            Button::new("conv-copy")
                .compact()
                .icon(IconName::Copy)
                .tooltip("复制 Markdown")
                .on_click(cx.listener({
                    let id = conversation_id.clone();
                    move |this, _, _, cx| {
                        if let Some(conversation) = this.library.conversation(&id) {
                            let markdown = conversation_to_markdown(conversation);
                            this.copy_text(markdown, "对话已复制为 Markdown", cx);
                        }
                    }
                }))
                .into_any_element(),
        );
        header_actions.push(
            Button::new("conv-export")
                .compact()
                .icon(IconName::Download)
                .tooltip("导出对话")
                .on_click(cx.listener({
                    let id = conversation_id.clone();
                    move |this, _, _, cx| {
                        this.modal = Some(Modal::Export {
                            conversation: id.clone(),
                        });
                        cx.notify();
                    }
                }))
                .into_any_element(),
        );
        header_actions.push(
            Button::new("conv-folder")
                .compact()
                .icon(IconName::Folder)
                .tooltip("移动到文件夹")
                .on_click(cx.listener({
                    let id = conversation_id.clone();
                    move |this, _, _, cx| {
                        this.modal = Some(Modal::MoveToFolder {
                            ids: vec![id.clone()],
                        });
                        cx.notify();
                    }
                }))
                .into_any_element(),
        );
        header_actions.push(
            Button::new("conv-outline-toggle")
                .compact()
                .icon(IconName::PanelRight)
                .tooltip(if !self.library.settings.outline_visible {
                    "显示大纲"
                } else if narrow {
                    "隐藏大纲（窗口较窄时自动隐藏）"
                } else {
                    "隐藏大纲"
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.library.settings.outline_visible = !this.library.settings.outline_visible;
                    this.persist();
                    cx.notify();
                }))
                .into_any_element(),
        );
        header_actions.push(
            Button::new("conv-delete")
                .compact()
                .icon(IconName::Trash)
                .tooltip("删除对话")
                .on_click(cx.listener({
                    let id = conversation_id.clone();
                    let title = conversation.title.clone();
                    move |this, _, _, cx| {
                        this.modal = Some(Modal::ConfirmDeleteConversations {
                            ids: vec![id.clone()],
                            title: Some(title.clone()),
                        });
                        cx.notify();
                    }
                }))
                .into_any_element(),
        );

        let mut meta_chips: Vec<AnyElement> = Vec::new();
        meta_chips.push(source_pill(
            &conversation.source,
            source_color(&conversation.source),
        ));
        meta_chips.push(meta_text(&folder_name, muted));
        meta_chips.push(meta_text(&relative_date(conversation.updated_at), muted));
        meta_chips.push(meta_text(&format!("{word_count} 字"), muted));
        for tag in tags {
            meta_chips.push(self.tag_filter_chip(&tag, cx));
        }

        let header = v_flex()
            .px_4()
            .py_3()
            .gap_2()
            .flex_shrink_0()
            .rounded(px(12.))
            .border_1()
            .border_color(border.opacity(0.75))
            .bg(popover)
            .debug_selector(|| "reader-header".into())
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_lg()
                            .font_semibold()
                            .text_color(foreground)
                            .child(conversation.title.clone()),
                    )
                    .child(h_flex().gap_1().flex_shrink_0().children(header_actions)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .children(meta_chips),
            );

        let key = (
            conversation.id.clone(),
            conversation.updated_at,
            conversation.messages.len(),
        );
        if self.shown_conversation.as_ref() != Some(&key) {
            self.shown_conversation = Some(key);
            self.message_list
                .update(cx, |list, cx| list.show(conversation, cx));
        }

        let content_width = self.library.settings.reader_width.max_width();
        self.message_list
            .update(cx, |list, cx| list.set_content_width(content_width, cx));

        let find_open = self.find_open;
        let find_bar = if find_open {
            Some(self.find_bar(cx))
        } else {
            None
        };

        v_flex()
            .flex_1()
            .h_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .gap_2()
            .debug_selector(|| "reader-root".into())
            .child(header)
            .child(
                v_flex()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .min_w(px(0.))
                    .text_size(rems(font_scale))
                    .line_height(relative(line_height))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(border.opacity(0.7))
                    .bg(background)
                    .overflow_hidden()
                    .debug_selector(|| "reader-stream".into())
                    .children(find_bar)
                    // The virtual list scrolls its rows with a negative offset
                    // while scrolled. Clip it inside its own bounded box so
                    // rows can never paint into the header card or the gap
                    // above the stream, even if a future list layout change
                    // reports content bounds larger than the viewport.
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h(px(0.))
                            .w_full()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .debug_selector(|| "reader-stream-body".into())
                            .child(self.message_list.clone()),
                    ),
            )
            .into_any_element()
    }

    // ==================== outline ====================

    fn outline(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let background = theme.sidebar;
        let border = theme.sidebar_border;
        let foreground = theme.foreground;
        let muted = theme.muted_foreground;
        let primary = theme.primary;
        let hover = theme.list_hover;
        let active_bg = theme.sidebar_accent;
        let popover = theme.popover;

        let Some(conversation) = self
            .selected_conversation
            .as_deref()
            .and_then(|id| self.library.conversation(id))
        else {
            return div().into_any_element();
        };
        // Parsing headings walks the entire conversation. Cache it per
        // conversation revision instead of doing that on every frame.
        let cache_stale = self
            .outline_cache
            .as_ref()
            .is_none_or(|(id, updated_at, _)| {
                id != &conversation.id || *updated_at != conversation.updated_at
            });
        if cache_stale {
            self.outline_cache = Some((
                conversation.id.clone(),
                conversation.updated_at,
                outline_for(conversation),
            ));
        }
        let entries = &self
            .outline_cache
            .as_ref()
            .expect("outline cache just populated")
            .2;
        let query = self.outline_search.read(cx).value().to_lowercase();
        let searching = !query.is_empty();

        let mut visible: Vec<usize> = Vec::new();
        if searching {
            for (index, entry) in entries.iter().enumerate() {
                if entry.text.to_lowercase().contains(&query) {
                    visible.push(index);
                }
            }
        } else {
            let mut hide_below: Option<u8> = None;
            for (index, entry) in entries.iter().enumerate() {
                if let Some(level) = hide_below {
                    if entry.level > level {
                        continue;
                    }
                    hide_below = None;
                }
                visible.push(index);
                if self.outline_collapsed.contains(&index) {
                    hide_below = Some(entry.level);
                }
            }
        }

        let active_message = if searching {
            None
        } else {
            self.outline_active.or(Some(self.outline_seen_top))
        };
        let active_entry = active_message.and_then(|message| {
            entries
                .iter()
                .enumerate()
                .rev()
                .find(|(_, entry)| entry.kind == OutlineKind::UserQuery && entry.message <= message)
                .map(|(index, _)| index)
        });

        let mut rows: Vec<AnyElement> = Vec::new();
        for index in &visible {
            let entry = &entries[*index];
            let has_children = !searching
                && entries
                    .get(index + 1)
                    .is_some_and(|next| next.level > entry.level);
            let collapsed = self.outline_collapsed.contains(index);
            let word_count = if entry.kind == OutlineKind::UserQuery {
                conversation.messages.get(entry.message).map(|message| {
                    message
                        .content
                        .chars()
                        .filter(|ch| !ch.is_whitespace())
                        .count()
                })
            } else {
                None
            };
            rows.push(self.outline_row(
                *index,
                entry,
                has_children,
                collapsed,
                active_entry == Some(*index),
                word_count,
                foreground,
                muted,
                primary,
                hover,
                active_bg,
                cx,
            ));
        }
        if rows.is_empty() {
            rows.push(
                v_flex()
                    .p_4()
                    .gap_1()
                    .child(div().text_xs().text_color(muted).child(if searching {
                        "没有匹配的大纲项"
                    } else {
                        "这段对话还没有可提取的标题"
                    }))
                    .when(!searching, |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child("AI 回答中的 Markdown 标题会自动出现在这里"),
                        )
                    })
                    .into_any_element(),
            );
        }

        let outline_markdown = entries
            .iter()
            .map(|entry| {
                let indent = "  ".repeat(entry.level.saturating_sub(1) as usize);
                format!("{indent}- {}", entry.text)
            })
            .collect::<Vec<_>>()
            .join("\n");

        let collapsible: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter(|(index, entry)| {
                entries
                    .get(index + 1)
                    .is_some_and(|next| next.level > entry.level)
            })
            .map(|(index, _)| index)
            .collect();
        let all_collapsed = !collapsible.is_empty()
            && collapsible
                .iter()
                .all(|index| self.outline_collapsed.contains(index));

        let user_turns = entries
            .iter()
            .filter(|entry| entry.kind == OutlineKind::UserQuery)
            .count();
        let headings = entries.len().saturating_sub(user_turns);

        v_flex()
            .w(px(OUTLINE_WIDTH))
            .h_full()
            .flex_shrink_0()
            .rounded(px(12.))
            .border_1()
            .border_color(border.opacity(0.7))
            .bg(background)
            .overflow_hidden()
            .child(
                h_flex()
                    .px_4()
                    .py_3()
                    .gap_2()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        Icon::new(IconName::ListTree)
                            .size(px(15.))
                            .text_color(primary),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .font_semibold()
                            .text_color(foreground)
                            .child("大纲"),
                    )
                    .child(
                        Button::new("copy-outline")
                            .compact()
                            .icon(IconName::Copy)
                            .tooltip("复制大纲")
                            .on_click(cx.listener({
                                let markdown = outline_markdown.clone();
                                move |this, _, _, cx| {
                                    this.copy_text(markdown.clone(), "大纲已复制", cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("collapse-outline")
                            .compact()
                            .icon(if all_collapsed {
                                IconName::ChevronsUpDown
                            } else {
                                IconName::ChevronsDownUp
                            })
                            .tooltip(if all_collapsed {
                                "展开全部"
                            } else {
                                "折叠全部"
                            })
                            .on_click(cx.listener({
                                let collapsible = collapsible.clone();
                                move |this, _, _, cx| {
                                    let all_collapsed = !collapsible.is_empty()
                                        && collapsible
                                            .iter()
                                            .all(|index| this.outline_collapsed.contains(index));
                                    if all_collapsed {
                                        this.outline_collapsed.clear();
                                    } else {
                                        for index in &collapsible {
                                            this.outline_collapsed.insert(*index);
                                        }
                                    }
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("close-outline")
                            .compact()
                            .icon(IconName::X)
                            .tooltip("隐藏大纲")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.library.settings.outline_visible = false;
                                this.persist();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .px_2()
                    .pt_2()
                    .child(Input::new(&self.outline_search).cleanable(true)),
            )
            .child(
                div()
                    .id("outline-scroll")
                    .mx_2()
                    .mb_2()
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .p_2()
                    .rounded(px(10.))
                    .bg(popover)
                    .border_1()
                    .border_color(border.opacity(0.65))
                    .child(v_flex().gap_0p5().children(rows)),
            )
            .child(
                v_flex()
                    .p_4()
                    .gap_1()
                    .border_t_1()
                    .border_color(border)
                    .child(div().text_xs().text_color(muted).child(if searching {
                        format!("{} 个匹配", visible.len())
                    } else {
                        format!("{user_turns} 轮提问 · {headings} 个标题")
                    }))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(format!("{} 条消息", conversation.messages.len())),
                            )
                            .child(div().flex_1())
                            .child(
                                Button::new("scroll-top")
                                    .compact()
                                    .icon(IconName::ArrowUp)
                                    .tooltip("回到开头")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.message_list
                                            .update(cx, |list, cx| list.scroll_to_top(cx));
                                        this.outline_seen_top = 0;
                                        this.outline_active = Some(0);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn outline_row(
        &self,
        index: usize,
        entry: &OutlineEntry,
        has_children: bool,
        collapsed: bool,
        active: bool,
        word_count: Option<usize>,
        foreground: Hsla,
        muted: Hsla,
        primary: Hsla,
        hover: Hsla,
        active_bg: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = entry.message;
        let indent = (entry.level.saturating_sub(1) as f32) * 12.;
        let is_user = entry.kind == OutlineKind::UserQuery;

        let chevron: AnyElement = if has_children {
            Button::new(ElementId::Name(format!("outline-toggle-{index}").into()))
                .compact()
                .icon(if collapsed {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.outline_collapsed.remove(&index) {
                        this.outline_collapsed.insert(index);
                    }
                    cx.notify();
                }))
                .into_any_element()
        } else {
            div().w(px(20.)).flex_shrink_0().into_any_element()
        };

        h_flex()
            .id(ElementId::Name(format!("outline-{index}").into()))
            .h(px(28.))
            .pl(px(4. + indent))
            .pr_2()
            .gap_1()
            .rounded(px(6.))
            .cursor_pointer()
            .when(active, |el| el.bg(active_bg))
            .hover(move |style| style.bg(hover))
            .child(chevron)
            .child(if is_user {
                div()
                    .size(px(16.))
                    .rounded(px(5.))
                    .bg(primary.opacity(0.14))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .child("💬")
                    .into_any_element()
            } else {
                div()
                    .w(px(3.))
                    .h(px(12.))
                    .rounded(px(2.))
                    .bg(primary.opacity(0.35))
                    .into_any_element()
            })
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_xs()
                    .when(is_user, |el| el.font_medium())
                    .text_color(if active {
                        primary
                    } else if is_user {
                        foreground
                    } else {
                        muted
                    })
                    .child(entry.text.clone()),
            )
            .when_some(word_count, |el, count| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(format_word_count(count)),
                )
            })
            .on_click(cx.listener({
                let anchor = entry.anchor.clone();
                move |this, _, _, cx| {
                    if is_user {
                        this.message_list
                            .update(cx, |list, cx| list.ensure_visible(target, cx));
                    } else {
                        this.message_list
                            .update(cx, |list, cx| list.reveal_anchor(target, &anchor, cx));
                    }
                    this.outline_seen_top = target;
                    this.outline_active = Some(target);
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    // ==================== local history discovery ====================

    fn ensure_discover_scan(&mut self, cx: &mut Context<Self>) {
        if self.discover_scanned || self.discover_scanning {
            return;
        }
        self.start_discover_scan(cx);
    }

    fn start_discover_scan(&mut self, cx: &mut Context<Self>) {
        if self.discover_scanning {
            return;
        }
        self.discover_scanning = true;
        self.discover_scanned = false;
        self.discover_cancel
            .store(false, std::sync::atomic::Ordering::Relaxed);
        cx.notify();

        let cancel = self.discover_cancel.clone();
        let executor = cx.background_executor().clone();
        let task = executor.spawn(async move { discover::scan_all_cancellable(&cancel) });
        cx.spawn(async move |this, cx| {
            let reports = task.await;
            let _ = this.update(cx, |this, cx| {
                let cancelled = this
                    .discover_cancel
                    .load(std::sync::atomic::Ordering::Relaxed);
                this.discover_reports = reports;
                this.discover_scanning = false;
                this.discover_scanned = true;
                if cancelled {
                    this.toast("已停止扫描，显示已发现的部分结果", cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel_discover_scan(&mut self, cx: &mut Context<Self>) {
        if !self.discover_scanning {
            return;
        }
        self.discover_cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        cx.notify();
    }

    fn is_imported(&self, provider: &str, external_id: &str) -> bool {
        self.library.conversations.iter().any(|conversation| {
            conversation
                .origin
                .as_ref()
                .is_some_and(|origin| origin.provider == provider && origin.id == external_id)
        })
    }

    fn existing_for<'a>(&'a self, session: &DiscoveredSession) -> Option<&'a Conversation> {
        self.library.conversations.iter().find(|conversation| {
            conversation.origin.as_ref().is_some_and(|origin| {
                origin.provider == session.provider_id && origin.id == session.external_id
            })
        })
    }

    fn session_by_ids(&self, provider: &str, id: &str) -> Option<DiscoveredSession> {
        self.discover_reports
            .iter()
            .find(|report| report.provider_id == provider)
            .and_then(|report| {
                report
                    .sessions
                    .iter()
                    .find(|session| session.external_id == id)
            })
            .cloned()
    }

    fn sync_discovered<'a>(
        &mut self,
        sessions: impl IntoIterator<Item = &'a DiscoveredSession>,
        cx: &mut Context<Self>,
    ) -> (usize, usize, Option<String>) {
        let mut added = 0usize;
        let mut updated = 0usize;
        let mut first_id = None;

        for session in sessions {
            let origin = Origin {
                provider: session.provider_id.to_string(),
                id: session.external_id.clone(),
                path: session.path.display().to_string(),
                updated_at: session.updated_at,
            };

            if let Some(existing) = self.library.conversations.iter_mut().find(|conversation| {
                conversation.origin.as_ref().is_some_and(|origin| {
                    origin.provider == session.provider_id && origin.id == session.external_id
                })
            }) {
                let unchanged = existing.origin.as_ref().map(|origin| origin.updated_at)
                    == Some(session.updated_at)
                    && existing.messages.len() == session.messages.len();
                if unchanged {
                    if first_id.is_none() {
                        first_id = Some(existing.id.clone());
                    }
                    continue;
                }
                existing.title = session.title.clone();
                existing.source = session.provider_name.to_string();
                existing.updated_at = session.updated_at;
                existing.messages = session.messages.clone();
                existing.origin = Some(origin);
                if first_id.is_none() {
                    first_id = Some(existing.id.clone());
                }
                updated += 1;
            } else {
                let conversation = Conversation {
                    id: format!("conv_{}", short_id()),
                    title: session.title.clone(),
                    source: session.provider_name.to_string(),
                    url: String::new(),
                    folder_id: INBOX_ID.to_string(),
                    tag_ids: Vec::new(),
                    pinned: false,
                    created_at: session.updated_at,
                    updated_at: session.updated_at,
                    messages: session.messages.clone(),
                    origin: Some(origin),
                };
                if first_id.is_none() {
                    first_id = Some(conversation.id.clone());
                }
                self.library.add_conversation(conversation);
                added += 1;
            }
        }

        if added > 0 || updated > 0 {
            self.persist();
        }
        cx.notify();
        (added, updated, first_id)
    }

    fn import_discovered(
        &mut self,
        provider: String,
        id: String,
        open: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session_by_ids(&provider, &id) else {
            return;
        };
        let (added, updated, first_id) = self.sync_discovered(std::iter::once(&session), cx);
        if added + updated == 0 {
            self.toast("已经是库中的最新版本", cx);
        } else {
            self.toast(
                format!(
                    "{} {} 个会话",
                    if added > 0 { "已导入" } else { "已更新" },
                    added + updated
                ),
                cx,
            );
        }
        if open && let Some(conversation_id) = first_id {
            self.selected_conversation = Some(conversation_id);
            self.outline_collapsed.clear();
            self.outline_active = Some(0);
            self.outline_seen_top = 0;
            self.view = ViewMode::Conversations;
            if self.find_open {
                self.refresh_find_matches(false, cx);
            }
        }
        cx.notify();
    }

    fn sync_provider(&mut self, provider_id: &str, cx: &mut Context<Self>) {
        let reports = std::mem::take(&mut self.discover_reports);
        let sessions = reports
            .iter()
            .filter(|report| report.provider_id == provider_id)
            .flat_map(|report| report.sessions.iter());
        let (added, updated, _) = self.sync_discovered(sessions, cx);
        self.discover_reports = reports;
        if added + updated == 0 {
            self.toast("没有需要同步的会话", cx);
        } else {
            self.toast(format!("已导入 {added} 个，更新 {updated} 个"), cx);
        }
        cx.notify();
    }

    fn sync_all_discovered(&mut self, cx: &mut Context<Self>) {
        let reports = std::mem::take(&mut self.discover_reports);
        let sessions = reports.iter().flat_map(|report| report.sessions.iter());
        let (added, updated, _) = self.sync_discovered(sessions, cx);
        self.discover_reports = reports;
        if added + updated == 0 {
            self.toast("没有需要同步的会话", cx);
        } else {
            self.toast(format!("已导入 {added} 个，更新 {updated} 个"), cx);
        }
        cx.notify();
    }

    fn discover_view(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_discover_scan(cx);

        let theme = cx.theme();
        let foreground = theme.foreground;
        let muted = theme.muted_foreground;
        let border = theme.border;
        let card = theme.popover;
        let primary = theme.primary;
        let hover = theme.list_hover;
        let scanning = self.discover_scanning;

        let query = self.discover_search.read(cx).value().to_string();
        let filter = discover::DiscoverFilter {
            query: query.clone(),
            provider: self.discover_provider.clone(),
            only_pending: self.discover_only_pending,
        };
        let filtering =
            !query.trim().is_empty() || filter.provider.is_some() || filter.only_pending;

        let total: usize = self
            .discover_reports
            .iter()
            .map(|report| report.sessions.len())
            .sum();
        let imported: usize = self
            .discover_reports
            .iter()
            .flat_map(|report| report.sessions.iter())
            .filter(|session| self.existing_for(session).is_some())
            .count();
        let available_sources = self
            .discover_reports
            .iter()
            .filter(|report| report.available)
            .count();

        let visible_total: usize = self
            .discover_reports
            .iter()
            .filter(|report| {
                filter
                    .provider
                    .as_deref()
                    .is_none_or(|provider| report.provider_id == provider)
            })
            .map(|report| {
                discover::filter_sessions(&report.sessions, &filter, |provider, id| {
                    self.is_imported(provider, id)
                })
                .len()
            })
            .sum();

        let mut cards: Vec<AnyElement> = Vec::new();
        for report in &self.discover_reports {
            if let Some(provider) = filter.provider.as_deref()
                && report.provider_id != provider
            {
                continue;
            }
            let mut sessions =
                discover::filter_sessions(&report.sessions, &filter, |provider, id| {
                    self.is_imported(provider, id)
                });
            discover::sort_sessions(&mut sessions, true);
            if filtering && sessions.is_empty() {
                continue;
            }
            cards.push(self.discover_source_card(
                report, &sessions, filtering, foreground, muted, border, card, primary, hover, cx,
            ));
        }

        let mut provider_chips: Vec<AnyElement> = Vec::new();
        {
            let active = self.discover_provider.is_none();
            let button = if active {
                Button::new("discover-provider-all").primary()
            } else {
                Button::new("discover-provider-all")
            };
            provider_chips.push(
                button
                    .compact()
                    .label("全部")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.discover_provider = None;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        for report in self
            .discover_reports
            .iter()
            .filter(|report| report.available)
        {
            let provider = report.provider_id.to_string();
            let label = report.provider_name.to_string();
            let active = self.discover_provider.as_deref() == Some(report.provider_id);
            let button = if active {
                Button::new(ElementId::Name(
                    format!("discover-provider-{}", report.provider_id).into(),
                ))
                .primary()
            } else {
                Button::new(ElementId::Name(
                    format!("discover-provider-{}", report.provider_id).into(),
                ))
            };
            provider_chips.push(
                button
                    .compact()
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.discover_provider = Some(provider.clone());
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        {
            let active = self.discover_only_pending;
            let button = if active {
                Button::new("discover-only-pending").primary()
            } else {
                Button::new("discover-only-pending")
            };
            provider_chips.push(
                button
                    .compact()
                    .label("仅未导入")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.discover_only_pending = !this.discover_only_pending;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }

        let body: AnyElement = if scanning {
            v_flex()
                .p_8()
                .gap_2()
                .items_center()
                .child(
                    Icon::new(IconName::RefreshCw)
                        .size(px(22.))
                        .text_color(primary),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child("正在扫描本地对话历史…"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("可以在上方取消，已扫描的部分结果会保留"),
                )
                .into_any_element()
        } else if self.discover_scanned && total == 0 {
            v_flex()
                .p_8()
                .gap_2()
                .items_center()
                .child(
                    Icon::new(IconName::FolderSearch)
                        .size(px(24.))
                        .text_color(muted),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(foreground)
                        .child("没有发现可导入的本地会话"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("支持 Claude Code、Codex、Gemini CLI、OpenCode、Zed、Continue、Cursor、Cline/Roo、Aider"),
                )
                .into_any_element()
        } else if !self.discover_scanned && self.discover_reports.is_empty() {
            v_flex()
                .p_8()
                .items_center()
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child("点击「重新扫描」开始发现本地会话"),
                )
                .into_any_element()
        } else if cards.is_empty() {
            v_flex()
                .p_8()
                .gap_3()
                .items_center()
                .child(Icon::new(IconName::Search).size(px(22.)).text_color(muted))
                .child(
                    div()
                        .text_sm()
                        .text_color(foreground)
                        .child("没有匹配的会话"),
                )
                .child(
                    Button::new("discover-clear-filter")
                        .label("清除筛选")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.discover_search.update(cx, |state, cx| {
                                state.set_value("", window, cx);
                            });
                            this.discover_provider = None;
                            this.discover_only_pending = false;
                            cx.notify();
                        })),
                )
                .into_any_element()
        } else {
            v_flex().gap_4().children(cards).into_any_element()
        };

        v_flex()
            .flex_1()
            .h_full()
            .min_w(px(0.))
            .child(
                v_flex()
                    .px_8()
                    .pt_7()
                    .pb_5()
                    .gap_3()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .gap_3()
                            .items_start()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_semibold()
                                            .text_color(foreground)
                                            .child("本地历史"),
                                    )
                                    .child(div().text_sm().text_color(muted).child(
                                        "发现这台机器上 code agent 保存的对话，导入后可增量更新",
                                    )),
                            )
                            .child(
                                Button::new("discover-rescan")
                                    .icon(IconName::RefreshCw)
                                    .label("重新扫描")
                                    .disabled(scanning)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.start_discover_scan(cx);
                                    })),
                            )
                            .when(scanning, |el| {
                                el.child(
                                    Button::new("discover-cancel")
                                        .icon(IconName::X)
                                        .label("取消扫描")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cancel_discover_scan(cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("discover-sync-all")
                                    .primary()
                                    .icon(IconName::CloudDownload)
                                    .label("全部同步")
                                    .disabled(total == 0 || scanning)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sync_all_discovered(cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .items_center()
                            .child(div().w(px(260.)).child(Input::new(&self.discover_search)))
                            .children(provider_chips),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(format!("{available_sources} 个可用来源")),
                            )
                            .child(div().text_xs().text_color(muted).child(if filtering {
                                format!("{visible_total}/{total} 个会话")
                            } else {
                                format!("{total} 个会话")
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(format!("{imported} 个已在库中")),
                            )
                            .when(scanning, |el| {
                                el.child(div().text_xs().text_color(primary).child("扫描中…"))
                            }),
                    ),
            )
            .child(
                div()
                    .id("discover-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .p_8()
                    .child(div().w_full().max_w(px(980.)).mx_auto().child(body)),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn discover_source_card(
        &self,
        report: &DiscoverReport,
        sessions: &[&DiscoveredSession],
        filtering: bool,
        foreground: Hsla,
        muted: Hsla,
        border: Hsla,
        card: Hsla,
        primary: Hsla,
        hover: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let provider_id = report.provider_id.to_string();
        let total = report.sessions.len();
        let imported = report
            .sessions
            .iter()
            .filter(|session| self.existing_for(session).is_some())
            .count();
        let pending = total - imported;

        let mut rows: Vec<AnyElement> = Vec::new();
        for session in sessions.iter().take(30) {
            rows.push(self.discover_session_row(
                session, foreground, muted, border, card, primary, hover, cx,
            ));
        }
        if sessions.len() > 30 {
            rows.push(
                div()
                    .pt_2()
                    .text_xs()
                    .text_color(muted)
                    .child(format!(
                        "还有 {} 个{}会话，可用「全部同步」导入",
                        sessions.len() - 30,
                        if filtering { "匹配的" } else { "更早的" }
                    ))
                    .into_any_element(),
            );
        }

        let status: AnyElement = if !report.available {
            v_flex()
                .gap_1()
                .child(div().text_xs().text_color(muted).child("未检测到"))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(report.root.display().to_string()),
                )
                .into_any_element()
        } else if let Some(error) = &report.error {
            div()
                .text_xs()
                .text_color(hex_color("#d97706"))
                .child(error.clone())
                .into_any_element()
        } else if sessions.is_empty() {
            div()
                .text_xs()
                .text_color(muted)
                .child(if filtering {
                    "没有匹配的会话"
                } else {
                    "没有找到会话"
                })
                .into_any_element()
        } else {
            v_flex().gap_0p5().children(rows).into_any_element()
        };

        v_flex()
            .p_5()
            .gap_3()
            .rounded(px(12.))
            .bg(card)
            .border_1()
            .border_color(border)
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .size(px(32.))
                            .rounded(px(9.))
                            .bg(if report.available {
                                primary.opacity(0.12)
                            } else {
                                muted.opacity(0.1)
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(IconName::SquareTerminal)
                                    .size(px(16.))
                                    .text_color(if report.available { primary } else { muted }),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(foreground)
                                            .child(report.provider_name.to_string()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(format!("{imported}/{total}")),
                                    ),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(report.root.display().to_string()),
                            ),
                    )
                    .when(total > 0, |el| {
                        let provider = provider_id.clone();
                        el.child(
                            Button::new(ElementId::Name(format!("sync-{provider}").into()))
                                .label(if pending > 0 {
                                    format!("同步 {pending}")
                                } else {
                                    "全部同步".to_string()
                                })
                                .disabled(pending == 0)
                                .on_click(cx.listener({
                                    let provider = provider_id.clone();
                                    move |this, _, _, cx| {
                                        this.sync_provider(&provider, cx);
                                    }
                                })),
                        )
                    }),
            )
            .child(status)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn discover_session_row(
        &self,
        session: &DiscoveredSession,
        foreground: Hsla,
        muted: Hsla,
        border: Hsla,
        card: Hsla,
        primary: Hsla,
        hover: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let existing = self.existing_for(session);
        let state = match existing {
            None => 0u8,
            Some(conversation) => {
                let source_updated = conversation
                    .origin
                    .as_ref()
                    .map(|origin| origin.updated_at)
                    .unwrap_or(0);
                if source_updated < session.updated_at {
                    1
                } else {
                    2
                }
            }
        };

        let provider = session.provider_id.to_string();
        let external_id = session.external_id.clone();
        let mut meta: Vec<AnyElement> = Vec::new();
        if let Some(project) = &session.project {
            meta.push(
                h_flex()
                    .gap_1()
                    .child(Icon::new(IconName::Folder).size(px(11.)).text_color(muted))
                    .child(div().text_xs().text_color(muted).child(project.clone()))
                    .into_any_element(),
            );
        }
        meta.push(
            div()
                .text_xs()
                .text_color(muted)
                .child(relative_date(session.updated_at))
                .into_any_element(),
        );
        meta.push(
            div()
                .text_xs()
                .text_color(muted)
                .child(format!("{} 条消息", session.messages.len()))
                .into_any_element(),
        );

        let action: AnyElement = match state {
            0 => Button::new(ElementId::Name(
                format!("import-{}-{}", session.provider_id, session.external_id).into(),
            ))
            .primary()
            .compact()
            .label("导入")
            .on_click(cx.listener({
                let provider = provider.clone();
                let id = external_id.clone();
                move |this, _, _, cx| {
                    this.import_discovered(provider.clone(), id.clone(), true, cx);
                }
            }))
            .into_any_element(),
            1 => Button::new(ElementId::Name(
                format!("update-{}-{}", session.provider_id, session.external_id).into(),
            ))
            .compact()
            .label("更新")
            .on_click(cx.listener({
                let provider = provider.clone();
                let id = external_id.clone();
                move |this, _, _, cx| {
                    this.import_discovered(provider.clone(), id.clone(), true, cx);
                }
            }))
            .into_any_element(),
            _ => h_flex()
                .gap_1()
                .child(Icon::new(IconName::Check).size(px(12.)).text_color(primary))
                .child(div().text_xs().text_color(muted).child("已导入"))
                .into_any_element(),
        };

        h_flex()
            .id(ElementId::Name(
                format!("disc-{}-{}", session.provider_id, session.external_id).into(),
            ))
            .px_3()
            .py_2p5()
            .mb_1()
            .gap_3()
            .rounded(px(10.))
            .bg(card)
            .border_1()
            .border_color(border.opacity(0.65))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener({
                let provider = provider.clone();
                let id = external_id.clone();
                move |this, _, _, cx| {
                    this.import_discovered(provider.clone(), id.clone(), true, cx);
                }
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap_1()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .text_color(foreground)
                            .child(session.title.clone()),
                    )
                    .child(h_flex().gap_3().flex_wrap().children(meta)),
            )
            .child(action)
            .into_any_element()
    }

    // ==================== prompts ====================

    fn prompts_view(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let foreground = theme.foreground;
        let muted = theme.muted_foreground;
        let primary = theme.primary;
        let border = theme.border;
        let card = theme.popover;

        let prompts = self.filtered_prompts(cx);
        let categories = self.library.prompt_categories();
        let total_usage: u64 = self
            .library
            .prompts
            .iter()
            .map(|prompt| prompt.usage_count)
            .sum();

        let mut chips: Vec<AnyElement> = Vec::new();
        chips.push(self.category_chip("全部", None, cx));
        for category in categories {
            chips.push(self.category_chip(&category, Some(category.clone()), cx));
        }

        let mut cards: Vec<AnyElement> = Vec::new();
        if prompts.is_empty() {
            cards.push(
                v_flex()
                    .p_8()
                    .items_center()
                    .gap_2()
                    .child(Icon::new(IconName::Quote).size(px(22.)).text_color(muted))
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child("还没有提示词，新建一条常用模板"),
                    )
                    .into_any_element(),
            );
        }
        for prompt in prompts {
            cards.push(self.prompt_card(&prompt, card, border, foreground, muted, primary, cx));
        }

        let chains = self.library.prompt_chains.clone();
        let chain_section: Option<AnyElement> = if chains.is_empty() {
            None
        } else {
            let chain_cards: Vec<AnyElement> = chains
                .iter()
                .map(|chain| self.chain_card(chain, card, border, foreground, muted, primary, cx))
                .collect();
            Some(
                v_flex()
                    .gap_3()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Icon::new(IconName::ListChecks)
                                    .size(px(14.))
                                    .text_color(primary),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(foreground)
                                    .child("提示词链"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child("按顺序复制多条提示词"),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_4()
                            .flex_wrap()
                            .items_start()
                            .children(chain_cards),
                    )
                    .into_any_element(),
            )
        };

        v_flex()
            .flex_1()
            .h_full()
            .min_w(px(0.))
            .child(
                v_flex()
                    .px_8()
                    .pt_7()
                    .pb_5()
                    .gap_4()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .gap_3()
                            .items_start()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_semibold()
                                            .text_color(foreground)
                                            .child("提示词库"),
                                    )
                                    .child(
                                        div().text_sm().text_color(muted).child(format!(
                                            "可复用的模板，支持 {{{{变量}}}} 与分类 · 累计使用 {total_usage} 次"
                                        )),
                                    ),
                            )
                            .child(
                                Button::new("new-chain")
                                    .label("新建链")
                                    .icon(IconName::ListChecks)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_chain_editor(None, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("new-prompt")
                                    .primary()
                                    .label("新建提示词")
                                    .icon(IconName::Plus)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_prompt_editor(None, window, cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                div()
                                    .w(px(280.))
                                    .child(Input::new(&self.prompt_search).cleanable(true)),
                            )
                            .child(h_flex().gap_1().flex_wrap().children(chips)),
                    ),
            )
            .child(
                div()
                    .id("prompts-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .p_8()
                    .child(
                        v_flex()
                            .w_full()
                            .gap_6()
                            .children(chain_section)
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_4()
                                    .flex_wrap()
                                    .items_start()
                                    .children(cards),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn category_chip(
        &self,
        label: &str,
        category: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let active = self.prompt_category == category;
        let primary = theme.primary;
        let muted = theme.muted_foreground;
        let border = theme.border;
        let hover = theme.list_hover;

        let mut chip = div()
            .id(ElementId::Name(format!("prompt-cat-{label}").into()))
            .h(px(26.))
            .px_3()
            .rounded(px(999.))
            .border_1()
            .border_color(border)
            .flex()
            .items_center()
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .text_xs()
            .text_color(if active { primary } else { muted })
            .child(label.to_string());

        if active {
            chip = chip
                .bg(primary.opacity(0.12))
                .border_color(primary.opacity(0.4));
        }

        chip.on_click(cx.listener(move |this, _, _, cx| {
            this.prompt_category = category.clone();
            cx.notify();
        }))
        .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn prompt_card(
        &self,
        prompt: &Prompt,
        card: Hsla,
        border: Hsla,
        foreground: Hsla,
        muted: Hsla,
        primary: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let vars = template_vars(&prompt.content);

        let mut actions: Vec<AnyElement> = Vec::new();
        actions.push(
            Button::new(ElementId::Name(format!("prompt-use-{}", prompt.id).into()))
                .compact()
                .icon(IconName::Copy)
                .tooltip(if vars.is_empty() {
                    "复制提示词"
                } else {
                    "填充变量并复制"
                })
                .on_click(cx.listener({
                    let prompt = prompt.clone();
                    move |this, _, window, cx| {
                        this.use_prompt(prompt.clone(), window, cx);
                    }
                }))
                .into_any_element(),
        );
        actions.push(
            Button::new(ElementId::Name(format!("prompt-edit-{}", prompt.id).into()))
                .compact()
                .icon(IconName::Pencil)
                .tooltip("编辑")
                .on_click(cx.listener({
                    let prompt = prompt.clone();
                    move |this, _, window, cx| {
                        this.open_prompt_editor(Some(prompt.clone()), window, cx);
                    }
                }))
                .into_any_element(),
        );
        actions.push(
            Button::new(ElementId::Name(format!("prompt-pin-{}", prompt.id).into()))
                .compact()
                .icon(IconName::Pin)
                .tooltip(if prompt.pinned {
                    "取消置顶"
                } else {
                    "置顶"
                })
                .on_click(cx.listener({
                    let id = prompt.id.clone();
                    move |this, _, _, cx| {
                        if let Some(entry) = this.library.prompts.iter_mut().find(|p| p.id == id) {
                            entry.pinned = !entry.pinned;
                        }
                        this.persist();
                        cx.notify();
                    }
                }))
                .into_any_element(),
        );
        actions.push(
            Button::new(ElementId::Name(
                format!("prompt-delete-{}", prompt.id).into(),
            ))
            .compact()
            .icon(IconName::Trash)
            .tooltip("删除")
            .on_click(cx.listener({
                let id = prompt.id.clone();
                let title = prompt.title.clone();
                move |this, _, _, cx| {
                    this.modal = Some(Modal::ConfirmDeletePrompt {
                        prompt: id.clone(),
                        title: title.clone(),
                    });
                    cx.notify();
                }
            }))
            .into_any_element(),
        );

        let mut meta: Vec<AnyElement> = Vec::new();
        if !prompt.category.is_empty() {
            meta.push(
                div()
                    .px_2()
                    .h(px(20.))
                    .rounded(px(999.))
                    .bg(primary.opacity(0.1))
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(primary)
                    .child(prompt.category.clone())
                    .into_any_element(),
            );
        }
        if !vars.is_empty() {
            meta.push(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(format!("{} 个变量", vars.len()))
                    .into_any_element(),
            );
        }
        if prompt.usage_count > 0 {
            let detail = if prompt.last_used_at > 0 {
                format!(
                    "用过 {} 次 · 最近 {}",
                    prompt.usage_count,
                    relative_date(prompt.last_used_at)
                )
            } else {
                format!("用过 {} 次", prompt.usage_count)
            };
            meta.push(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(detail)
                    .into_any_element(),
            );
        }
        if prompt.pinned {
            meta.push(
                h_flex()
                    .gap_1()
                    .child(Icon::new(IconName::Pin).size(px(11.)).text_color(primary))
                    .child(div().text_xs().text_color(primary).child("置顶"))
                    .into_any_element(),
            );
        }

        let preview: String = truncate_chars(&prompt.content, 220);
        let click_prompt = prompt.clone();

        v_flex()
            .id(ElementId::Name(format!("prompt-card-{}", prompt.id).into()))
            .w(px(368.))
            .p_4()
            .gap_3()
            .rounded(px(12.))
            .bg(card)
            .border_1()
            .border_color(border)
            .cursor_pointer()
            .hover(move |style| style.border_color(primary.opacity(0.35)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.use_prompt(click_prompt.clone(), window, cx);
            }))
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(foreground)
                                    .child(prompt.title.clone()),
                            )
                            .children(actions),
                    )
                    .child(h_flex().gap_2().children(meta)),
            )
            .child(
                div()
                    .text_xs()
                    .line_height(relative(1.6))
                    .text_color(muted)
                    .child(preview),
            )
            .child(div().text_xs().text_color(muted).child(if vars.is_empty() {
                "点击卡片复制".to_string()
            } else {
                format!(
                    "点击卡片填写 {}",
                    vars.iter()
                        .map(|v| format!("{{{{{v}}}}}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                )
            }))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn chain_card(
        &self,
        chain: &PromptChain,
        card: Hsla,
        border: Hsla,
        foreground: Hsla,
        muted: Hsla,
        primary: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let titles: Vec<String> = chain
            .prompt_ids
            .iter()
            .filter_map(|id| {
                self.library
                    .prompts
                    .iter()
                    .find(|prompt| &prompt.id == id)
                    .map(|prompt| prompt.title.clone())
            })
            .collect();
        let summary = truncate_chars(&titles.join(" → "), 90);
        let id = chain.id.clone();

        v_flex()
            .id(ElementId::Name(format!("chain-card-{}", chain.id).into()))
            .w(px(368.))
            .p_4()
            .gap_2()
            .rounded(px(12.))
            .bg(card)
            .border_1()
            .border_color(border)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Icon::new(IconName::ListChecks)
                            .size(px(14.))
                            .text_color(primary),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_sm()
                            .font_semibold()
                            .text_color(foreground)
                            .child(chain.name.clone()),
                    )
                    .child(
                        Button::new(ElementId::Name(format!("chain-use-{}", chain.id).into()))
                            .compact()
                            .icon(IconName::Copy)
                            .tooltip("按顺序复制整条链")
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |this, _, _, cx| this.use_chain(&id, cx)
                            })),
                    )
                    .child(
                        Button::new(ElementId::Name(format!("chain-edit-{}", chain.id).into()))
                            .compact()
                            .icon(IconName::Pencil)
                            .tooltip("编辑链")
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |this, _, window, cx| {
                                    this.open_chain_editor(Some(id.clone()), window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new(ElementId::Name(format!("chain-delete-{}", chain.id).into()))
                            .compact()
                            .icon(IconName::Trash)
                            .tooltip("删除链")
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |this, _, _, cx| this.delete_chain(&id, cx)
                            })),
                    ),
            )
            .child(div().text_xs().text_color(muted).child(format!(
                "{} 条提示词 · {}",
                titles.len(),
                summary
            )))
            .into_any_element()
    }

    // ==================== settings ====================

    fn settings_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let foreground = theme.foreground;
        let muted = theme.muted_foreground;
        let border = theme.border;
        let card = theme.popover;
        let dark = theme.mode.is_dark();
        let accent_index = self.library.settings.accent;
        let follow_system = self.library.settings.follow_system_theme;

        let mode_segment = h_flex()
            .gap_1()
            .p_1()
            .rounded(px(9.))
            .bg(theme.muted)
            .child(
                Button::new("mode-light")
                    .when(!follow_system && !dark, |el| el.primary())
                    .when(follow_system || dark, |el| el)
                    .label("浅色")
                    .icon(IconName::Sun)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.library.settings.follow_system_theme = false;
                        this.library.settings.dark = false;
                        theme::apply(
                            cx,
                            false,
                            this.library.settings.accent,
                            this.library.settings.surface,
                        );
                        this.persist();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("mode-dark")
                    .when(!follow_system && dark, |el| el.primary())
                    .when(follow_system || !dark, |el| el)
                    .label("深色")
                    .icon(IconName::Moon)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.library.settings.follow_system_theme = false;
                        this.library.settings.dark = true;
                        theme::apply(
                            cx,
                            true,
                            this.library.settings.accent,
                            this.library.settings.surface,
                        );
                        this.persist();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("mode-system")
                    .when(follow_system, |el| el.primary())
                    .when(!follow_system, |el| el)
                    .label("跟随系统")
                    .icon(IconName::Monitor)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.library.settings.follow_system_theme {
                            // Keep the currently visible mode as the manual one.
                            this.library.settings.follow_system_theme = false;
                            this.library.settings.dark = cx.theme().mode.is_dark();
                        } else {
                            this.library.settings.follow_system_theme = true;
                            let dark = theme::dark_for_appearance(window.appearance());
                            this.library.settings.dark = dark;
                            theme::apply(
                                cx,
                                dark,
                                this.library.settings.accent,
                                this.library.settings.surface,
                            );
                        }
                        this.persist();
                        cx.notify();
                    })),
            );

        let mut swatches: Vec<AnyElement> = Vec::new();
        for (index, _accent) in theme::ACCENTS.iter().enumerate() {
            let selected = index == accent_index;
            swatches.push(
                div()
                    .id(ElementId::Name(format!("accent-{index}").into()))
                    .size(px(30.))
                    .rounded(px(15.))
                    .bg(theme::swatch_color(index))
                    .cursor_pointer()
                    .border_2()
                    .border_color(if selected {
                        foreground
                    } else {
                        border.opacity(0.)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.library.settings.accent = index;
                        // Preserve whichever mode is currently applied, including
                        // a system-derived one.
                        theme::apply(cx, dark, index, this.library.settings.surface);
                        this.persist();
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }

        let mut surface_buttons: Vec<AnyElement> = Vec::new();
        for (index, label) in theme::SURFACES.iter().enumerate() {
            let selected = index == self.library.settings.surface;
            surface_buttons.push(
                Button::new(ElementId::Name(format!("surface-{index}").into()))
                    .compact()
                    .when(selected, |el| el.primary())
                    .when(!selected, |el| el)
                    .label(*label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.library.settings.surface = index;
                        theme::apply(cx, dark, this.library.settings.accent, index);
                        this.persist();
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }

        let data_path = store::library_path().display().to_string();

        let mut font_scale_buttons: Vec<AnyElement> = Vec::new();
        for option in FontScale::ALL {
            let selected = option == self.library.settings.font_scale;
            font_scale_buttons.push(
                Button::new(ElementId::Name(
                    format!("font-scale-{}", option.label()).into(),
                ))
                .compact()
                .when(selected, |el| el.primary())
                .when(!selected, |el| el)
                .label(option.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.library.settings.font_scale = option;
                    this.persist();
                    this.message_list.update(cx, |list, _| list.remeasure());
                    // Font size and line height reach TextView through the
                    // inherited text style, which is not a tracked dependency;
                    // refresh the window so retained reader views rebuild.
                    cx.refresh_windows();
                }))
                .into_any_element(),
            );
        }
        let mut line_height_buttons: Vec<AnyElement> = Vec::new();
        for option in LineHeight::ALL {
            let selected = option == self.library.settings.line_height;
            line_height_buttons.push(
                Button::new(ElementId::Name(
                    format!("line-height-{}", option.label()).into(),
                ))
                .compact()
                .when(selected, |el| el.primary())
                .when(!selected, |el| el)
                .label(option.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.library.settings.line_height = option;
                    this.persist();
                    this.message_list.update(cx, |list, _| list.remeasure());
                    cx.refresh_windows();
                }))
                .into_any_element(),
            );
        }
        let mut reader_width_buttons: Vec<AnyElement> = Vec::new();
        for option in ReaderWidth::ALL {
            let selected = option == self.library.settings.reader_width;
            reader_width_buttons.push(
                Button::new(ElementId::Name(
                    format!("reader-width-{}", option.label()).into(),
                ))
                .compact()
                .when(selected, |el| el.primary())
                .when(!selected, |el| el)
                .label(option.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.library.settings.reader_width = option;
                    this.persist();
                    this.message_list.update(cx, |list, _| list.remeasure());
                    // The message list owns width-dependent text layout, so
                    // rebuild retained views instead of only notifying the shell.
                    cx.refresh_windows();
                }))
                .into_any_element(),
            );
        }

        let reading_card =
            v_flex()
                .p_5()
                .gap_4()
                .rounded(px(12.))
                .bg(card)
                .border_1()
                .border_color(border)
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(foreground)
                                .child("阅读偏好"),
                        )
                        .child(div().text_xs().text_color(muted).child(
                            "只影响对话正文的排版和阅读区宽度，不改变按钮、侧栏与设置页字号",
                        )),
                )
                .child(preference_row(
                    "字号",
                    "正文文字大小",
                    segmented_control(font_scale_buttons, theme.muted),
                    foreground,
                    muted,
                ))
                .child(preference_row(
                    "行距",
                    "正文行与行之间的间距",
                    segmented_control(line_height_buttons, theme.muted),
                    foreground,
                    muted,
                ))
                .child(preference_row(
                    "阅读宽度",
                    "正文阅读列的最大宽度，宽窗口下居中显示",
                    segmented_control(reader_width_buttons, theme.muted),
                    foreground,
                    muted,
                ));

        let tag_rows_data: Vec<(Tag, usize)> = self
            .library
            .tags
            .iter()
            .map(|tag| {
                let count = self
                    .library
                    .conversations
                    .iter()
                    .filter(|conversation| conversation.tag_ids.contains(&tag.id))
                    .count();
                (tag.clone(), count)
            })
            .collect();
        let mut tag_rows: Vec<AnyElement> = Vec::new();
        for (tag, count) in &tag_rows_data {
            let color = tag_color(tag);
            let tag_id = tag.id.clone();
            tag_rows.push(
                h_flex()
                    .id(ElementId::Name(format!("settings-tag-{}", tag.id).into()))
                    .h(px(32.))
                    .px_2()
                    .gap_2()
                    .rounded(px(8.))
                    .hover(move |style| style.bg(color.opacity(0.06)))
                    .child(div().size(px(8.)).rounded(px(4.)).bg(color))
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(foreground)
                            .child(tag.name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{count} 个对话")),
                    )
                    .child(
                        Button::new(ElementId::Name(format!("tag-edit-{}", tag.id).into()))
                            .compact()
                            .icon(IconName::Pencil)
                            .tooltip("编辑标签")
                            .on_click(cx.listener({
                                let tag_id = tag_id.clone();
                                move |this, _, window, cx| {
                                    this.open_tag_editor(tag_id.clone(), window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new(ElementId::Name(format!("tag-delete-{}", tag.id).into()))
                            .compact()
                            .icon(IconName::Trash)
                            .tooltip("删除标签")
                            .on_click(cx.listener({
                                let tag_id = tag_id.clone();
                                move |this, _, _, cx| {
                                    this.delete_tag(&tag_id, cx);
                                }
                            })),
                    )
                    .into_any_element(),
            );
        }
        let mut shortcut_rows: Vec<AnyElement> = Vec::new();
        for (key, label) in shortcut_defs() {
            shortcut_rows.push(
                h_flex()
                    .h(px(26.))
                    .gap_3()
                    .child(
                        div()
                            .w(px(shortcut_key_width()))
                            .text_xs()
                            .font_family(mono_font_family())
                            .text_color(foreground)
                            .child(key),
                    )
                    .child(div().text_xs().text_color(muted).child(label))
                    .into_any_element(),
            );
        }
        let shortcuts_card = v_flex()
            .p_5()
            .gap_3()
            .rounded(px(12.))
            .bg(card)
            .border_1()
            .border_color(border)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(foreground)
                            .child("快捷键"),
                    )
                    .child(div().text_xs().text_color(muted).child(format!(
                        "输入框获得焦点时，带 {} 的组合键仍然有效",
                        mod_key_label()
                    ))),
            )
            .child(v_flex().gap_1().children(shortcut_rows));

        let sync_card = v_flex()
            .p_5()
            .gap_3()
            .rounded(px(12.))
            .bg(card)
            .border_1()
            .border_color(border)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(foreground)
                            .child("备份与同步"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("整库 JSON 备份；WebDAV 用于多设备同步，凭据保存在本地文件"),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("backup-import")
                            .label("导入备份")
                            .icon(IconName::Upload)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.pick_library_backup(window, cx);
                            })),
                    )
                    .child(
                        Button::new("backup-export")
                            .label("导出备份")
                            .icon(IconName::Download)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.export_library_backup(window, cx);
                            })),
                    )
                    .child(
                        Button::new("backup-html")
                            .label("导出整库 HTML")
                            .icon(IconName::Globe)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.export_library_html(window, cx);
                            })),
                    )
                    .child(
                        Button::new("backup-pdf")
                            .label("导出整库 PDF")
                            .icon(IconName::FileText)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.export_library_pdf(window, cx);
                            })),
                    ),
            )
            .child(Input::new(&self.webdav_url))
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.webdav_user)))
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.webdav_password).mask_toggle()),
                    ),
            )
            .child({
                let current = self.library.settings.webdav_conflict.clone();
                let chips: Vec<AnyElement> = [
                    ("newer", "以较新为准"),
                    ("local", "以本机为准"),
                    ("remote", "以远端为准"),
                ]
                .into_iter()
                .map(|(value, label)| {
                    let active = current == value;
                    let id = format!("webdav-conflict-{value}");
                    let button = if active {
                        Button::new(ElementId::Name(id.into())).primary()
                    } else {
                        Button::new(ElementId::Name(id.into()))
                    };
                    button
                        .compact()
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.library.settings.webdav_conflict = value.to_string();
                            this.persist();
                            cx.notify();
                        }))
                        .into_any_element()
                })
                .collect();
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_xs().text_color(muted).child("下载冲突时"))
                    .children(chips)
            })
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("webdav-auto-sync")
                            .compact()
                            .icon(if self.library.settings.webdav_auto_sync {
                                IconName::CircleCheck
                            } else {
                                IconName::Circle
                            })
                            .label(if self.library.settings.webdav_auto_sync {
                                "启动时自动合并：开"
                            } else {
                                "启动时自动合并：关"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.library.settings.webdav_auto_sync =
                                    !this.library.settings.webdav_auto_sync;
                                this.persist();
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("仅在填写了地址且成功保存后尝试一次"),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("webdav-upload")
                            .label("上传到 WebDAV")
                            .icon(IconName::CloudUpload)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.webdav_upload(cx);
                            })),
                    )
                    .child(
                        Button::new("webdav-download")
                            .label("从 WebDAV 下载并合并")
                            .icon(IconName::CloudDownload)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.webdav_download(cx);
                            })),
                    ),
            );

        let tag_card = v_flex()
            .p_5()
            .gap_3()
            .rounded(px(12.))
            .bg(card)
            .border_1()
            .border_color(border)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(foreground)
                            .child("标签"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("跨文件夹的筛选维度；删除标签会从所有对话中移除"),
                    ),
            )
            .child(if tag_rows.is_empty() {
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("还没有标签，可在上方「新建标签」")
                    .into_any_element()
            } else {
                v_flex().gap_1().children(tag_rows).into_any_element()
            });

        let about = v_flex()
            .p_5()
            .gap_2()
            .rounded(px(12.))
            .bg(card)
            .border_1()
            .border_color(border)
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .text_color(foreground)
                    .child("关于"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("Trove 桌面版 · Rust + GPUI Kit"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("信息架构参考 ophel 1.3.9：对话库、实时大纲、提示词库、本地优先。"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("对话通过 Markdown / JSON 导入，数据只保存在这台机器上。"),
            );

        let appearance_card = v_flex()
            .p_5()
            .gap_4()
            .rounded(px(12.))
            .bg(card)
            .border_1()
            .border_color(border)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(foreground)
                            .child("外观"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("主题模式与强调色，跟随 Ophel 的单一主题源"),
                    ),
            )
            .child(
                h_flex()
                    .gap_4()
                    .flex_wrap()
                    .items_center()
                    .child(mode_segment)
                    .child(h_flex().gap_2().flex_wrap().children(swatches)),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().text_xs().text_color(muted).child("底色"))
                    .child(segmented_control(surface_buttons, theme.muted)),
            );

        let data_card = v_flex()
            .p_5()
            .gap_3()
            .rounded(px(12.))
            .bg(card)
            .border_1()
            .border_color(border)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(foreground)
                            .child("数据"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("本地优先：对话、文件夹、标签与提示词都存在一个 JSON 文件里"),
                    ),
            )
            .child(div().text_xs().text_color(muted).child(data_path))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("settings-import")
                            .label("导入对话")
                            .icon(IconName::Upload)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.pick_import(window, cx);
                            })),
                    )
                    .child(
                        Button::new("settings-new-tag")
                            .label("新建标签")
                            .icon(IconName::Tag)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let name = cx
                                    .new(|cx| InputState::new(window, cx).placeholder("标签名称"));
                                name.update(cx, |state, cx| state.focus(window, cx));
                                this.modal = Some(Modal::NewTag { name, color: 3 });
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("settings-reveal")
                            .label("打开数据目录")
                            .icon(IconName::Folder)
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.reveal_path(&store::data_dir());
                            })),
                    )
                    .child(
                        Button::new("settings-trash")
                            .label(format!("回收站 ({})", self.library.trash.len()))
                            .icon(IconName::Trash)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.modal = Some(Modal::Trash);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("settings-backups")
                            .label("备份")
                            .icon(IconName::DatabaseBackup)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.modal = Some(Modal::Backups);
                                cx.notify();
                            })),
                    ),
            );

        let wide = window.viewport_size().width >= px(1280.);
        v_flex()
            .flex_1()
            .h_full()
            .min_w(px(0.))
            .child(
                v_flex()
                    .px_8()
                    .pt_7()
                    .pb_5()
                    .gap_1()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div()
                            .text_xl()
                            .font_semibold()
                            .text_color(foreground)
                            .child("设置"),
                    )
                    .child(div().text_sm().text_color(muted).child("外观、数据与关于")),
            )
            .child(
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .p_8()
                    .child(if wide {
                        v_flex().w_full().max_w(px(1520.)).mx_auto().child(
                            h_flex()
                                .w_full()
                                .gap_4()
                                .items_start()
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .gap_4()
                                        .child(appearance_card)
                                        .child(reading_card)
                                        .child(data_card)
                                        .child(about),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .gap_4()
                                        .child(shortcuts_card)
                                        .child(sync_card)
                                        .child(tag_card),
                                ),
                        )
                    } else {
                        v_flex()
                            .w_full()
                            .max_w(px(760.))
                            .mx_auto()
                            .gap_4()
                            .child(appearance_card)
                            .child(reading_card)
                            .child(data_card)
                            .child(shortcuts_card)
                            .child(sync_card)
                            .child(tag_card)
                            .child(about)
                    }),
            )
            .into_any_element()
    }

    // ==================== modals ====================

    fn modal_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let modal = self.modal.clone()?;
        let theme = cx.theme();
        let foreground = theme.foreground;
        let muted = theme.muted_foreground;
        let border = theme.border;
        let card = theme.popover;
        let primary = theme.primary;
        let muted_bg = theme.muted;

        let content: AnyElement = match modal {
            Modal::NewFolder { name } => {
                let confirm_input = name.clone();
                v_flex()
                    .w(px(420.))
                    .p_5()
                    .gap_4()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child(modal_title("新建文件夹", foreground))
                    .child(Input::new(&name))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(Button::new("cancel-folder").label("取消").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.modal = None;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                Button::new("confirm-folder")
                                    .primary()
                                    .label("创建")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let value =
                                            confirm_input.read(cx).value().trim().to_string();
                                        if value.is_empty() {
                                            return;
                                        }
                                        this.library.add_folder(&value, "📁");
                                        this.modal = None;
                                        this.persist();
                                        this.toast("文件夹已创建", cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            Modal::NewTag { name, color } => {
                let confirm_input = name.clone();
                let mut dots: Vec<AnyElement> = Vec::new();
                for (index, hex) in TAG_COLORS.iter().enumerate() {
                    let dot_input = confirm_input.clone();
                    dots.push(
                        div()
                            .id(ElementId::Name(format!("tagcolor-{index}").into()))
                            .size(px(22.))
                            .rounded(px(11.))
                            .bg(hex_color(hex))
                            .cursor_pointer()
                            .border_2()
                            .border_color(if index == color {
                                foreground
                            } else {
                                border.opacity(0.)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.modal = Some(Modal::NewTag {
                                    name: dot_input.clone(),
                                    color: index,
                                });
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
                let color_hex = TAG_COLORS[color.min(TAG_COLORS.len() - 1)];
                v_flex()
                    .w(px(420.))
                    .p_5()
                    .gap_4()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child(modal_title("新建标签", foreground))
                    .child(Input::new(&name))
                    .child(h_flex().gap_2().children(dots))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("cancel-tag")
                                    .label("取消")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(Button::new("confirm-tag").primary().label("创建").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let value = confirm_input.read(cx).value().trim().to_string();
                                    if value.is_empty() {
                                        return;
                                    }
                                    this.library.add_tag(&value, color_hex);
                                    this.modal = None;
                                    this.persist();
                                    this.toast("标签已创建", cx);
                                }),
                            )),
                    )
                    .into_any_element()
            }
            Modal::Tags {
                conversation,
                selected,
            } => {
                let mut tags: Vec<AnyElement> = Vec::new();
                if self.library.tags.is_empty() {
                    tags.push(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("还没有标签，可在设置里新建")
                            .into_any_element(),
                    );
                }
                for tag in &self.library.tags {
                    let tag = tag.clone();
                    let active = selected.contains(&tag.id);
                    let color = tag_color(&tag);
                    let conversation = conversation.clone();
                    let tag_id = tag.id.clone();
                    tags.push(
                        h_flex()
                            .id(ElementId::Name(format!("tagpick-{}", tag.id).into()))
                            .h(px(32.))
                            .px_3()
                            .gap_2()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .when(active, |el| el.bg(primary.opacity(0.1)))
                            .hover(move |style| style.bg(color.opacity(0.08)))
                            .child(div().size(px(8.)).rounded(px(4.)).bg(color))
                            .child(
                                div()
                                    .flex_1()
                                    .text_sm()
                                    .text_color(foreground)
                                    .child(tag.name.clone()),
                            )
                            .when(active, |el| {
                                el.child(
                                    Icon::new(IconName::Check).size(px(14.)).text_color(primary),
                                )
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_tag(&conversation, &tag_id, cx);
                                if let Some(Modal::Tags { selected, .. }) = &mut this.modal {
                                    if let Some(index) =
                                        selected.iter().position(|id| id == &tag_id)
                                    {
                                        selected.remove(index);
                                    } else {
                                        selected.push(tag_id.clone());
                                    }
                                }
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
                v_flex()
                    .w(px(420.))
                    .p_5()
                    .gap_3()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child(modal_title("标签", foreground))
                    .child(v_flex().gap_1().children(tags))
                    .child(
                        h_flex().justify_end().child(
                            Button::new("close-tags").primary().label("完成").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.modal = None;
                                    cx.notify();
                                }),
                            ),
                        ),
                    )
                    .into_any_element()
            }
            Modal::MoveToFolder { ids } => {
                let current = ids
                    .first()
                    .and_then(|id| self.library.conversation(id))
                    .map(|conversation| conversation.folder_id.clone());
                let folders = self.library.folders.clone();
                let mut rows: Vec<AnyElement> = Vec::new();
                for folder in folders {
                    let active = ids.len() == 1 && current.as_deref() == Some(folder.id.as_str());
                    let folder_id = folder.id.clone();
                    let move_ids = ids.clone();
                    rows.push(
                        h_flex()
                            .id(ElementId::Name(format!("move-folder-{}", folder.id).into()))
                            .h(px(34.))
                            .px_3()
                            .gap_2()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .when(active, |el| el.bg(primary.opacity(0.1)))
                            .hover(move |style| style.bg(primary.opacity(0.06)))
                            .child(div().text_sm().child(folder.icon.clone()))
                            .child(
                                div()
                                    .flex_1()
                                    .text_sm()
                                    .text_color(foreground)
                                    .child(folder.name.clone()),
                            )
                            .when(active, |el| {
                                el.child(
                                    Icon::new(IconName::Check).size(px(14.)).text_color(primary),
                                )
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.move_ids_to_folder(&move_ids, &folder_id, cx);
                            }))
                            .into_any_element(),
                    );
                }
                v_flex()
                    .w(px(420.))
                    .p_5()
                    .gap_3()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child({
                        let title = if ids.len() > 1 {
                            format!("移动 {} 个对话", ids.len())
                        } else {
                            "移动到文件夹".to_string()
                        };
                        modal_title(&title, foreground)
                    })
                    .child(v_flex().gap_1().children(rows))
                    .child(
                        h_flex().justify_end().child(
                            Button::new("close-folders")
                                .label("取消")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.modal = None;
                                    cx.notify();
                                })),
                        ),
                    )
                    .into_any_element()
            }
            Modal::FolderEditor { id, name, icon } => {
                let save_name = name.clone();
                let save_icon = icon.clone();
                let delete_id = id.clone();
                let is_default = self
                    .library
                    .folder(&id)
                    .map(|folder| folder.is_default)
                    .unwrap_or(false);
                v_flex()
                    .w(px(440.))
                    .p_5()
                    .gap_4()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child(modal_title("编辑文件夹", foreground))
                    .child(Input::new(&name))
                    .child(Input::new(&icon))
                    .child(
                        h_flex()
                            .justify_between()
                            .gap_2()
                            .child(
                                Button::new("delete-folder")
                                    .danger()
                                    .label("删除文件夹")
                                    .when(is_default, |el| el.disabled(true))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_folder(&delete_id, cx);
                                    })),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("cancel-folder-edit").label("取消").on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.modal = None;
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        Button::new("save-folder")
                                            .primary()
                                            .label("保存")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let name_value =
                                                    save_name.read(cx).value().trim().to_string();
                                                let icon_value =
                                                    save_icon.read(cx).value().trim().to_string();
                                                if name_value.is_empty() {
                                                    return;
                                                }
                                                if let Some(folder) = this
                                                    .library
                                                    .folders
                                                    .iter_mut()
                                                    .find(|folder| folder.id == id)
                                                {
                                                    folder.name = name_value;
                                                    folder.icon = if icon_value.is_empty() {
                                                        "📁".to_string()
                                                    } else {
                                                        icon_value
                                                    };
                                                }
                                                this.modal = None;
                                                this.persist();
                                                this.toast("文件夹已更新", cx);
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            Modal::TagEditor { id, name, color } => {
                let save_name = name.clone();
                let save_color = TAG_COLORS[color.min(TAG_COLORS.len() - 1)];
                let delete_id = id.clone();
                let mut dots: Vec<AnyElement> = Vec::new();
                for (index, hex) in TAG_COLORS.iter().enumerate() {
                    let dot_name = name.clone();
                    let dot_id = id.clone();
                    dots.push(
                        div()
                            .id(ElementId::Name(format!("tag-edit-color-{index}").into()))
                            .size(px(22.))
                            .rounded(px(11.))
                            .bg(hex_color(hex))
                            .cursor_pointer()
                            .border_2()
                            .border_color(if index == color {
                                foreground
                            } else {
                                border.opacity(0.)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.modal = Some(Modal::TagEditor {
                                    id: dot_id.clone(),
                                    name: dot_name.clone(),
                                    color: index,
                                });
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
                v_flex()
                    .w(px(440.))
                    .p_5()
                    .gap_4()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child(modal_title("编辑标签", foreground))
                    .child(Input::new(&name))
                    .child(h_flex().gap_2().children(dots))
                    .child(
                        h_flex()
                            .justify_between()
                            .gap_2()
                            .child(
                                Button::new("delete-tag")
                                    .danger()
                                    .label("删除标签")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_tag(&delete_id, cx);
                                    })),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(Button::new("cancel-tag-edit").label("取消").on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.modal = None;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(
                                        Button::new("save-tag").primary().label("保存").on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                let name_value =
                                                    save_name.read(cx).value().trim().to_string();
                                                if name_value.is_empty() {
                                                    return;
                                                }
                                                if let Some(tag) = this
                                                    .library
                                                    .tags
                                                    .iter_mut()
                                                    .find(|tag| tag.id == id)
                                                {
                                                    tag.name = name_value;
                                                    tag.color = save_color.to_string();
                                                }
                                                this.modal = None;
                                                this.persist();
                                                this.toast("标签已更新", cx);
                                            }),
                                        ),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            Modal::Export { conversation } => {
                let id = conversation.clone();
                v_flex()
                    .w(px(460.))
                    .p_5()
                    .gap_4()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child(modal_title("导出对话", foreground))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("选择导出格式，然后选择保存位置"),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .child(export_option(
                                "export-md",
                                "Markdown",
                                "保留标题层级，适合再次导入或阅读",
                                IconName::FileText,
                                foreground,
                                muted,
                                border,
                                primary,
                                cx.listener({
                                    let id = id.clone();
                                    move |this, _, window, cx| {
                                        this.export_conversation(
                                            id.clone(),
                                            ExportFormat::Markdown,
                                            window,
                                            cx,
                                        )
                                    }
                                }),
                            ))
                            .child(export_option(
                                "export-json",
                                "JSON",
                                "结构化消息，适合备份或程序处理",
                                IconName::Braces,
                                foreground,
                                muted,
                                border,
                                primary,
                                cx.listener({
                                    let id = id.clone();
                                    move |this, _, window, cx| {
                                        this.export_conversation(
                                            id.clone(),
                                            ExportFormat::Json,
                                            window,
                                            cx,
                                        )
                                    }
                                }),
                            ))
                            .child(export_option(
                                "export-txt",
                                "纯文本",
                                "去掉 Markdown 语法，适合粘贴到别处",
                                IconName::ScrollText,
                                foreground,
                                muted,
                                border,
                                primary,
                                cx.listener({
                                    let id = id.clone();
                                    move |this, _, window, cx| {
                                        this.export_conversation(
                                            id.clone(),
                                            ExportFormat::Txt,
                                            window,
                                            cx,
                                        )
                                    }
                                }),
                            ))
                            .child(export_option(
                                "export-html",
                                "HTML",
                                "带样式的单页文档，适合分享和打印",
                                IconName::Globe,
                                foreground,
                                muted,
                                border,
                                primary,
                                cx.listener({
                                    let id = id.clone();
                                    move |this, _, window, cx| {
                                        this.export_conversation(
                                            id.clone(),
                                            ExportFormat::Html,
                                            window,
                                            cx,
                                        )
                                    }
                                }),
                            ))
                            .child(export_option(
                                "export-pdf",
                                "PDF",
                                "嵌入系统中文字体，适合归档和打印",
                                IconName::FileText,
                                foreground,
                                muted,
                                border,
                                primary,
                                cx.listener({
                                    let id = id.clone();
                                    move |this, _, window, cx| {
                                        this.export_conversation(
                                            id.clone(),
                                            ExportFormat::Pdf,
                                            window,
                                            cx,
                                        )
                                    }
                                }),
                            ))
                            .child(export_option(
                                "export-long-image",
                                "长图 PNG",
                                "把整段对话渲染成一张竖版图片，适合分享",
                                IconName::Image,
                                foreground,
                                muted,
                                border,
                                primary,
                                cx.listener({
                                    let id = id.clone();
                                    move |this, _, window, cx| {
                                        this.export_conversation(
                                            id.clone(),
                                            ExportFormat::LongImage,
                                            window,
                                            cx,
                                        )
                                    }
                                }),
                            )),
                    )
                    .child(
                        h_flex().justify_end().child(
                            Button::new("close-export")
                                .label("取消")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.modal = None;
                                    cx.notify();
                                })),
                        ),
                    )
                    .into_any_element()
            }
            Modal::PromptEditor {
                id,
                title,
                category,
                content,
            } => {
                let save_title = title.clone();
                let save_category = category.clone();
                let save_content = content.clone();
                v_flex()
                    .w(px(620.))
                    .max_h(px(720.))
                    .p_5()
                    .gap_3()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child(modal_title(
                        if id.is_some() {
                            "编辑提示词"
                        } else {
                            "新建提示词"
                        },
                        foreground,
                    ))
                    .child(Input::new(&title))
                    .child(Input::new(&category))
                    .child(div().h(px(280.)).child(Textarea::new(&content).h_full()))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(Button::new("cancel-prompt").label("取消").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.modal = None;
                                    cx.notify();
                                }),
                            ))
                            .child(Button::new("save-prompt").primary().label("保存").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.save_prompt(
                                        id.clone(),
                                        save_title.clone(),
                                        save_category.clone(),
                                        save_content.clone(),
                                        cx,
                                    );
                                }),
                            )),
                    )
                    .into_any_element()
            }
            Modal::PromptFill { prompt_id, vars } => {
                let Some(prompt) = self
                    .library
                    .prompts
                    .iter()
                    .find(|p| p.id == prompt_id)
                    .cloned()
                else {
                    self.modal = None;
                    return None;
                };
                let mut inputs: Vec<AnyElement> = Vec::new();
                for (name, input) in &vars {
                    inputs.push(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(muted)
                                    .child(format!("{{{{{name}}}}}")),
                            )
                            .child(Input::new(input))
                            .into_any_element(),
                    );
                }
                let fill_vars = vars.clone();
                let id = prompt_id.clone();
                v_flex()
                    .w(px(560.))
                    .max_h(px(700.))
                    .p_5()
                    .gap_3()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child(modal_title(&prompt.title, foreground))
                    .child(
                        div()
                            .text_xs()
                            .line_height(relative(1.6))
                            .text_color(muted)
                            .child(truncate_chars(&prompt.content, 260)),
                    )
                    .child(
                        v_flex()
                            .id("fill-scroll")
                            .max_h(px(360.))
                            .overflow_y_scroll()
                            .gap_3()
                            .children(inputs),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("cancel-fill")
                                    .label("取消")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("copy-filled")
                                    .primary()
                                    .label("复制结果")
                                    .icon(IconName::Copy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.copy_filled_prompt(&id, fill_vars.clone(), cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            Modal::ConfirmDeleteConversations { ids, title } => {
                let count = ids.len();
                let detail = if let Some(title) = &title {
                    format!("「{title}」将从本地库中删除，可在提示条中撤销。")
                } else {
                    format!("将删除 {count} 个对话，可在提示条中撤销。")
                };
                let delete_ids = ids.clone();
                v_flex()
                    .w(px(420.))
                    .p_5()
                    .gap_4()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child({
                        let title = if count > 1 {
                            format!("删除 {count} 个对话")
                        } else {
                            "删除对话".to_string()
                        };
                        modal_title(&title, foreground)
                    })
                    .child(div().text_sm().text_color(muted).child(detail))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(Button::new("cancel-delete-conv").label("取消").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.modal = None;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                Button::new("confirm-delete-conv")
                                    .danger()
                                    .label("删除")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_conversations(delete_ids.clone(), cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            Modal::ConfirmDeletePrompt { prompt, title } => v_flex()
                .w(px(420.))
                .p_5()
                .gap_4()
                .rounded(px(14.))
                .bg(card)
                .border_1()
                .border_color(border)
                .shadow_lg()
                .child(modal_title("删除提示词", foreground))
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(format!("「{title}」将被永久删除。")),
                )
                .child(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .child(Button::new("cancel-delete-prompt").label("取消").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ))
                        .child(
                            Button::new("confirm-delete-prompt")
                                .danger()
                                .label("删除")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.library.prompts.retain(|p| p.id != prompt);
                                    this.modal = None;
                                    this.persist();
                                    this.toast("提示词已删除", cx);
                                })),
                        ),
                )
                .into_any_element(),
            Modal::RenameConversation { id, title } => {
                let input = title.clone();
                v_flex()
                    .w(px(440.))
                    .p_5()
                    .gap_4()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child(modal_title("重命名对话", foreground))
                    .child(Input::new(&title))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(Button::new("cancel-rename-conv").label("取消").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.modal = None;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                Button::new("confirm-rename-conv")
                                    .primary()
                                    .label("保存")
                                    .on_click(cx.listener({
                                        let id = id.clone();
                                        move |this, _, _, cx| {
                                            let value = input.read(cx).value().to_string();
                                            this.rename_conversation(&id, value, cx);
                                        }
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            Modal::ChainEditor { id, name, selected } => {
                let prompts = self.library.prompts.clone();
                let rows: Vec<AnyElement> = prompts
                    .iter()
                    .map(|prompt| {
                        let order = selected
                            .iter()
                            .position(|prompt_id| prompt_id == &prompt.id);
                        let prompt_id = prompt.id.clone();
                        h_flex()
                            .id(ElementId::Name(format!("chain-pick-{}", prompt.id).into()))
                            .w_full()
                            .px_3()
                            .py_2()
                            .gap_3()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .bg(if order.is_some() {
                                primary.opacity(0.08)
                            } else {
                                muted_bg
                            })
                            .child(
                                div()
                                    .w(px(20.))
                                    .text_xs()
                                    .text_color(if order.is_some() { primary } else { muted })
                                    .child(
                                        order
                                            .map(|index| format!("{}", index + 1))
                                            .unwrap_or_else(|| "·".to_string()),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .text_color(foreground)
                                            .child(prompt.title.clone()),
                                    )
                                    .when(!prompt.category.is_empty(), |this| {
                                        this.child(
                                            div()
                                                .text_xs()
                                                .text_color(muted)
                                                .child(prompt.category.clone()),
                                        )
                                    }),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(Modal::ChainEditor { selected, .. }) = &mut this.modal {
                                    if let Some(position) =
                                        selected.iter().position(|id| id == &prompt_id)
                                    {
                                        selected.remove(position);
                                    } else {
                                        selected.push(prompt_id.clone());
                                    }
                                }
                                cx.notify();
                            }))
                            .into_any_element()
                    })
                    .collect();
                let input = name.clone();
                let chain_id = id.clone();

                v_flex()
                    .w(px(560.))
                    .max_h(px(640.))
                    .p_5()
                    .gap_4()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child(modal_title(
                        if id.is_some() {
                            "编辑提示词链"
                        } else {
                            "新建提示词链"
                        },
                        foreground,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("按点击顺序加入链；复制时按这个顺序拼接，可用 --- 分隔。"),
                    )
                    .child(Input::new(&name))
                    .child(
                        v_flex()
                            .id("chain-prompt-list")
                            .flex_1()
                            .min_h(px(0.))
                            .gap_1()
                            .overflow_y_scroll()
                            .children(rows),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(format!("已选 {} 条", selected.len())),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(Button::new("cancel-chain").label("取消").on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.modal = None;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(
                                        Button::new("save-chain").primary().label("保存").on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                let value = input.read(cx).value().to_string();
                                                let selected = match &this.modal {
                                                    Some(Modal::ChainEditor {
                                                        selected, ..
                                                    }) => selected.clone(),
                                                    _ => Vec::new(),
                                                };
                                                this.save_chain(
                                                    chain_id.clone(),
                                                    value,
                                                    selected,
                                                    cx,
                                                );
                                            }),
                                        ),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            Modal::Trash => {
                let entries: Vec<(String, String, String, i64)> = self
                    .library
                    .trash
                    .iter()
                    .map(|entry| {
                        (
                            entry.conversation.id.clone(),
                            entry.conversation.title.clone(),
                            entry.conversation.source.clone(),
                            entry.deleted_at,
                        )
                    })
                    .collect();
                let count = entries.len();
                let rows: Vec<AnyElement> = entries
                    .iter()
                    .map(|(id, title, source, deleted_at)| {
                        let date = chrono::DateTime::from_timestamp(*deleted_at, 0)
                            .map(|time| time.format("%Y-%m-%d %H:%M").to_string())
                            .unwrap_or_default();
                        let restore_id = id.clone();
                        let purge_id = id.clone();
                        h_flex()
                            .w_full()
                            .min_w(px(0.))
                            .gap_3()
                            .p_3()
                            .rounded(px(10.))
                            .bg(muted_bg)
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_medium()
                                            .text_color(foreground)
                                            .truncate()
                                            .child(title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(format!("{source} · 删除于 {date}")),
                                    ),
                            )
                            .child(
                                Button::new(format!("trash-restore-{id}"))
                                    .compact()
                                    .icon(IconName::Undo2)
                                    .tooltip("恢复")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.restore_trash(vec![restore_id.clone()], cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("trash-purge-{id}"))
                                    .compact()
                                    .icon(IconName::Trash)
                                    .tooltip("永久删除")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.purge_trash(vec![purge_id.clone()], cx);
                                    })),
                            )
                            .into_any_element()
                    })
                    .collect();

                v_flex()
                    .w(px(560.))
                    .max_h(px(620.))
                    .p_5()
                    .gap_4()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child(modal_title("回收站", foreground))
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child("删除的对话会先放在这里，可随时恢复或永久删除。"),
                    )
                    .child(
                        v_flex()
                            .id("trash-list")
                            .flex_1()
                            .min_h(px(0.))
                            .gap_2()
                            .overflow_y_scroll()
                            .when(count == 0, |this| {
                                this.child(
                                    div()
                                        .py_10()
                                        .text_sm()
                                        .text_color(muted)
                                        .text_center()
                                        .child("回收站是空的"),
                                )
                            })
                            .children(rows),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .gap_2()
                            .child(
                                Button::new("trash-empty")
                                    .danger()
                                    .label("清空回收站")
                                    .icon(IconName::Trash)
                                    .disabled(count == 0)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.empty_trash(cx);
                                    })),
                            )
                            .child(
                                Button::new("trash-close")
                                    .label("关闭")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            Modal::Backups => {
                let backups = store::list_backups();
                let count = backups.len();
                let rows: Vec<AnyElement> = backups
                    .iter()
                    .map(|info| {
                        let date = info.date;
                        let size = file_size(info.bytes);
                        h_flex()
                            .w_full()
                            .gap_3()
                            .p_3()
                            .rounded(px(10.))
                            .bg(muted_bg)
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_medium()
                                            .text_color(foreground)
                                            .child(format!("{}", date.format("%Y-%m-%d"))),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(format!("{} · {size}", info.path.display())),
                                    ),
                            )
                            .child(
                                Button::new(format!("backup-restore-{date}"))
                                    .compact()
                                    .icon(IconName::ArchiveRestore)
                                    .tooltip("还原此备份")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.modal = Some(Modal::ConfirmRestoreBackup { date });
                                        cx.notify();
                                    })),
                            )
                            .into_any_element()
                    })
                    .collect();

                v_flex()
                    .w(px(560.))
                    .max_h(px(620.))
                    .p_5()
                    .gap_4()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child(modal_title("备份", foreground))
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child("每天首次保存时生成一份快照，默认保留最近 14 天。"),
                    )
                    .child(
                        v_flex()
                            .id("backup-list")
                            .flex_1()
                            .min_h(px(0.))
                            .gap_2()
                            .overflow_y_scroll()
                            .when(count == 0, |this| {
                                this.child(
                                    div()
                                        .py_10()
                                        .text_sm()
                                        .text_color(muted)
                                        .text_center()
                                        .child("还没有备份，保存一次后会自动生成"),
                                )
                            })
                            .children(rows),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .gap_2()
                            .child(
                                Button::new("backups-reveal")
                                    .label("打开备份目录")
                                    .icon(IconName::Folder)
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.reveal_path(&store::backups_dir());
                                    })),
                            )
                            .child(Button::new("backups-close").label("关闭").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.modal = None;
                                    cx.notify();
                                }),
                            )),
                    )
                    .into_any_element()
            }
            Modal::ConfirmRestoreBackup { date } => {
                let label = date.format("%Y-%m-%d").to_string();
                v_flex()
                    .w(px(440.))
                    .p_5()
                    .gap_4()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child(modal_title("还原备份", foreground))
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(format!(
                                "将用 {label} 的备份替换当前全部数据。当前数据会先另存为 library.json.before-restore。"
                            )),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(Button::new("cancel-restore-backup").label("取消").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.modal = Some(Modal::Backups);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                Button::new("confirm-restore-backup")
                                    .primary()
                                    .label("还原")
                                    .icon(IconName::ArchiveRestore)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.restore_backup(date, cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            Modal::SyncResult { plan } => {
                let rows: Vec<AnyElement> = plan
                    .conflicts
                    .iter()
                    .take(20)
                    .map(|conflict| {
                        h_flex()
                            .w_full()
                            .gap_3()
                            .p_3()
                            .rounded(px(10.))
                            .bg(muted_bg)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_sm()
                                    .text_color(foreground)
                                    .child(conflict.title.clone()),
                            )
                            .child(div().text_xs().text_color(muted).child(format!(
                                "本机 {} · 远端 {}",
                                relative_date(conflict.local_updated),
                                relative_date(conflict.remote_updated)
                            )))
                            .into_any_element()
                    })
                    .collect();
                let hidden = plan.conflicts.len().saturating_sub(20);

                v_flex()
                    .w(px(600.))
                    .max_h(px(620.))
                    .p_5()
                    .gap_4()
                    .rounded(px(14.))
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child(modal_title("同步完成", foreground))
                    .child(div().text_sm().text_color(muted).child(format!(
                        "新增 {} 个，更新 {} 个对话；{} 个冲突已按「{}」处理。",
                        plan.conversations_added,
                        plan.conversations_updated,
                        plan.conflicts.len(),
                        match self.library.settings.webdav_conflict.as_str() {
                            "local" => "以本机为准",
                            "remote" => "以远端为准",
                            _ => "以较新为准",
                        }
                    )))
                    .child(
                        v_flex()
                            .id("sync-conflicts")
                            .flex_1()
                            .min_h(px(0.))
                            .gap_2()
                            .overflow_y_scroll()
                            .children(rows)
                            .when(hidden > 0, |this| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(format!("还有 {hidden} 个冲突未列出")),
                                )
                            }),
                    )
                    .child(
                        h_flex().justify_end().child(
                            Button::new("sync-result-close")
                                .primary()
                                .label("完成")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.modal = None;
                                    cx.notify();
                                })),
                        ),
                    )
                    .into_any_element()
            }
        };

        let _ = window;
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .bg(gpui_kit::hsla(220. / 360., 0.2, 0.08, 0.45))
                .flex()
                .items_center()
                .justify_center()
                .child(content)
                .into_any_element(),
        )
    }

    fn undo_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let removed = self.undo_delete.as_ref()?;
        let count = removed.len();
        let theme = cx.theme();
        Some(
            div()
                .absolute()
                .bottom(px(24.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    h_flex()
                        .gap_3()
                        .px_4()
                        .py_2()
                        .rounded(px(999.))
                        .bg(theme.popover)
                        .border_1()
                        .border_color(theme.border)
                        .shadow_lg()
                        .child(
                            Icon::new(IconName::Undo2)
                                .size(px(14.))
                                .text_color(theme.muted_foreground),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.foreground)
                                .child(format!("已删除 {count} 个对话")),
                        )
                        .child(
                            Button::new("undo-delete")
                                .primary()
                                .compact()
                                .label("撤销")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.restore_deleted(cx);
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    fn notice_overlay(&self, cx: &App) -> Option<AnyElement> {
        let notice = self.notice.as_ref()?;
        let theme = cx.theme();
        Some(
            div()
                .absolute()
                .bottom(px(24.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    h_flex()
                        .gap_2()
                        .px_4()
                        .py_2()
                        .rounded(px(999.))
                        .bg(theme.popover)
                        .border_1()
                        .border_color(theme.border)
                        .shadow_lg()
                        .child(
                            Icon::new(IconName::Check)
                                .size(px(13.))
                                .text_color(theme.primary),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.foreground)
                                .child(notice.clone()),
                        ),
                )
                .into_any_element(),
        )
    }
}

impl Render for OphelApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.focused(cx).is_none() {
            window.focus(&self.focus_handle, cx);
        }
        let canvas = cx.theme().muted;
        let foreground = cx.theme().foreground;
        if self.zen && self.view != ViewMode::Conversations {
            self.zen = false;
        }
        if !self.webdav_auto_attempted {
            self.webdav_auto_attempted = true;
            if self.library.settings.webdav_auto_sync
                && !self.library.settings.webdav_url.trim().is_empty()
            {
                self.webdav_download(cx);
            }
        }
        let zen = self.zen;

        let nav = (!zen).then(|| self.nav_column(cx));
        let library = if zen {
            None
        } else {
            match self.view {
                ViewMode::Conversations | ViewMode::Prompts => {
                    Some(self.library_column(window, cx))
                }
                ViewMode::Discover | ViewMode::Settings => None,
            }
        };
        let main = self.main_area(window, cx);
        let modal = self.modal_overlay(window, cx);
        let undo = self.undo_overlay(cx);
        let notice = if undo.is_some() {
            None
        } else {
            self.notice_overlay(cx)
        };

        div()
            .size_full()
            .relative()
            .bg(canvas)
            .text_color(foreground)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &OphelSwitchLibrary, _, cx| {
                this.view = ViewMode::Conversations;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OphelSwitchDiscover, _, cx| {
                this.view = ViewMode::Discover;
                this.ensure_discover_scan(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OphelSwitchPrompts, _, cx| {
                this.view = ViewMode::Prompts;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OphelSwitchSettings, _, cx| {
                this.view = ViewMode::Settings;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OphelFocusSearch, window, cx| {
                this.view = ViewMode::Conversations;
                let handle = this.search.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OphelImportFiles, window, cx| {
                this.pick_import(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OphelNewPrompt, window, cx| {
                this.view = ViewMode::Prompts;
                this.open_prompt_editor(None, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OphelToggleTheme, _, cx| {
                // Manual toggle leaves system-following mode.
                this.library.settings.follow_system_theme = false;
                this.library.settings.dark = !cx.theme().mode.is_dark();
                theme::apply(
                    cx,
                    this.library.settings.dark,
                    this.library.settings.accent,
                    this.library.settings.surface,
                );
                this.persist();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OphelToggleOutline, _, cx| {
                this.library.settings.outline_visible = !this.library.settings.outline_visible;
                this.persist();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OphelZen, _, cx| {
                if this.zen {
                    this.zen = false;
                } else {
                    this.view = ViewMode::Conversations;
                    this.zen = true;
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OphelFind, window, cx| {
                this.open_find(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OphelCloseModal, window, cx| {
                // Escape dismisses the find bar first, then any open modal.
                if this.find_open {
                    this.close_find(window, cx);
                } else if this.modal.is_some() {
                    this.modal = None;
                    cx.notify();
                } else if this.zen {
                    this.zen = false;
                    cx.notify();
                }
            }))
            .child(
                h_flex()
                    .size_full()
                    .p_4()
                    .gap_2()
                    .items_stretch()
                    .children(nav)
                    .children(library)
                    .child(main),
            )
            .children(modal)
            .children(undo)
            .children(notice)
            .children(zen.then(|| {
                div()
                    .absolute()
                    .top(px(20.))
                    .right(px(24.))
                    .child(
                        Button::new("zen-exit")
                            .label("退出沉浸")
                            .icon(IconName::Minimize2)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.zen = false;
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            }))
    }
}

// ==================== small helpers ====================

/// A compact, pill-backed group of mutually exclusive buttons, matching the
/// appearance mode control in settings.
fn segmented_control(buttons: Vec<AnyElement>, background: Hsla) -> AnyElement {
    h_flex()
        .gap_1()
        .p_1()
        .rounded(px(9.))
        .bg(background)
        .children(buttons)
        .into_any_element()
}

fn preference_row(
    title: &'static str,
    hint: &'static str,
    control: AnyElement,
    foreground: Hsla,
    muted: Hsla,
) -> AnyElement {
    h_flex()
        .justify_between()
        .items_center()
        .gap_4()
        .child(
            v_flex()
                .gap_0p5()
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(foreground)
                        .child(title),
                )
                .child(div().text_xs().text_color(muted).child(hint)),
        )
        .child(control)
        .into_any_element()
}

fn surface_card(content: AnyElement, border: Hsla, background: Hsla) -> AnyElement {
    div()
        .flex_1()
        .h_full()
        .min_w(px(0.))
        .rounded(px(12.))
        .border_1()
        .border_color(border.opacity(0.7))
        .bg(background)
        .overflow_hidden()
        .child(content)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn export_option(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    icon: IconName,
    foreground: Hsla,
    muted: Hsla,
    border: Hsla,
    primary: Hsla,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    h_flex()
        .id(id)
        .p_3()
        .gap_3()
        .rounded(px(10.))
        .border_1()
        .border_color(border)
        .cursor_pointer()
        .hover(move |style| style.border_color(primary.opacity(0.4)))
        .child(
            div()
                .size(px(30.))
                .rounded(px(8.))
                .bg(primary.opacity(0.1))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(icon).size(px(15.)).text_color(primary)),
        )
        .child(
            v_flex()
                .flex_1()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_medium()
                        .text_color(foreground)
                        .child(title),
                )
                .child(div().text_xs().text_color(muted).child(description)),
        )
        .on_click(on_click)
        .into_any_element()
}

fn modal_title(text: &str, color: Hsla) -> AnyElement {
    div()
        .text_base()
        .font_semibold()
        .text_color(color)
        .child(text.to_string())
        .into_any_element()
}

fn file_size(bytes: u64) -> String {
    const KB: f64 = 1024.;
    const MB: f64 = KB * 1024.;
    let bytes = bytes as f64;
    if bytes >= MB {
        format!("{:.1} MB", bytes / MB)
    } else if bytes >= KB {
        format!("{:.0} KB", bytes / KB)
    } else {
        format!("{bytes:.0} B")
    }
}

fn meta_text(text: &str, color: Hsla) -> AnyElement {
    div()
        .text_xs()
        .text_color(color)
        .child(text.to_string())
        .into_any_element()
}

fn source_pill(source: &str, color: Hsla) -> AnyElement {
    h_flex()
        .gap_1()
        .px_2()
        .h(px(20.))
        .rounded(px(999.))
        .bg(color.opacity(0.12))
        .child(div().size(px(6.)).rounded(px(3.)).bg(color))
        .child(
            div()
                .text_xs()
                .text_color(color)
                .child(if source.is_empty() {
                    "未知来源".to_string()
                } else {
                    source.to_string()
                }),
        )
        .into_any_element()
}

fn tag_color(tag: &Tag) -> Hsla {
    let raw = tag.color.trim_start_matches('#');
    u32::from_str_radix(raw, 16)
        .ok()
        .map(hex_color_value)
        .unwrap_or(gpui_kit::hsla(215. / 360., 0.15, 0.5, 1.))
}

fn hex_color(hex: &str) -> Hsla {
    hex_color_value(u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0x64748b))
}

fn hex_color_value(value: u32) -> Hsla {
    gpui_kit::rgb(value).into()
}

pub(crate) fn source_color(source: &str) -> Hsla {
    const COLORS: [u32; 7] = [
        0x4285f4, 0x10b981, 0x8b5cf6, 0xf59e0b, 0xf43f5e, 0x0ea5e9, 0x84cc16,
    ];
    let hash: usize = source.bytes().map(|b| b as usize).sum();
    hex_color_value(COLORS[hash % COLORS.len()])
}

pub(crate) fn relative_date(timestamp: i64) -> String {
    let Some(datetime) = chrono::DateTime::from_timestamp(timestamp, 0) else {
        return String::new();
    };
    let local = datetime.with_timezone(&chrono::Local);
    let now = chrono::Local::now();
    let days = (now.date_naive() - local.date_naive()).num_days();
    if days <= 0 {
        local.format("今天 %H:%M").to_string()
    } else if days == 1 {
        "昨天".to_string()
    } else if days < 7 {
        format!("{days} 天前")
    } else {
        local.format("%Y-%m-%d").to_string()
    }
}

struct SearchQuery {
    terms: Vec<String>,
    folder: Option<String>,
    tag: Option<String>,
    date: Option<DateFilter>,
}

impl SearchQuery {
    fn parse(raw: &str) -> Self {
        let mut terms = Vec::new();
        let mut folder = None;
        let mut tag = None;
        let mut date = None;
        for token in raw.split_whitespace() {
            if let Some(value) = token.strip_prefix("folder:") {
                if !value.is_empty() {
                    folder = Some(value.to_string());
                }
            } else if let Some(value) = token.strip_prefix("tag:") {
                if !value.is_empty() {
                    tag = Some(value.to_string());
                }
            } else if let Some(value) = token.strip_prefix("date:") {
                if !value.is_empty() {
                    date = DateFilter::parse(value);
                }
            } else {
                terms.push(token.to_lowercase());
            }
        }
        Self {
            terms,
            folder,
            tag,
            date,
        }
    }
}

enum DateFilter {
    Today,
    Yesterday,
    Days(i64),
    On(chrono::NaiveDate),
}

impl DateFilter {
    fn parse(value: &str) -> Option<Self> {
        match value.to_lowercase().as_str() {
            "today" | "今天" => return Some(Self::Today),
            "yesterday" | "昨天" => return Some(Self::Yesterday),
            _ => {}
        }
        if let Some(days) = value
            .strip_suffix('d')
            .and_then(|days| days.parse::<i64>().ok())
        {
            return Some(Self::Days(days));
        }
        chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
            .ok()
            .map(Self::On)
    }

    fn matches(&self, timestamp: i64) -> bool {
        let Some(date) = chrono::DateTime::from_timestamp(timestamp, 0)
            .map(|datetime| datetime.with_timezone(&chrono::Local).date_naive())
        else {
            return false;
        };
        let today = chrono::Local::now().date_naive();
        match self {
            DateFilter::Today => date == today,
            DateFilter::Yesterday => date == today - chrono::Days::new(1),
            DateFilter::Days(days) => date >= today - chrono::Days::new(*days as u64),
            DateFilter::On(target) => date == *target,
        }
    }
}

fn fuzzy_contains_lower(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if haystack.contains(needle) {
        return true;
    }
    let mut chars = haystack.chars();
    needle
        .chars()
        .all(|wanted| chars.any(|candidate| candidate == wanted))
}

fn search_text(conversation: &Conversation) -> String {
    let capacity = conversation.title.len()
        + conversation.source.len()
        + conversation
            .messages
            .iter()
            .map(|message| message.content.len() + 1)
            .sum::<usize>();
    let mut text = String::with_capacity(capacity);
    text.push_str(&conversation.title.to_lowercase());
    text.push('\n');
    text.push_str(&conversation.source.to_lowercase());
    for message in &conversation.messages {
        text.push('\n');
        text.push_str(&message.content.to_lowercase());
    }
    text
}

fn format_word_count(count: usize) -> String {
    if count >= 10_000 {
        format!("{:.1}w", count as f32 / 10_000.)
    } else if count >= 1_000 {
        format!("{:.1}k", count as f32 / 1_000.)
    } else {
        count.to_string()
    }
}

fn sanitize_filename(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "ophel-conversation".to_string()
    } else {
        truncate_chars(trimmed, 80)
    }
}

fn template_vars(content: &str) -> Vec<String> {
    let mut vars = Vec::new();
    let mut rest = content;
    while let Some(start) = rest.find("{{") {
        let Some(end) = rest[start + 2..].find("}}") else {
            break;
        };
        let name = rest[start + 2..start + 2 + end].trim().to_string();
        if !name.is_empty() && !vars.contains(&name) {
            vars.push(name);
        }
        rest = &rest[start + 2 + end + 2..];
    }
    vars
}

fn render_template(content: &str, values: &[(String, String)]) -> String {
    let mut result = content.to_string();
    for (name, value) in values {
        result = result.replace(&format!("{{{{{name}}}}}"), value);
    }
    result
}

fn conversation_to_markdown(conversation: &Conversation) -> String {
    let mut lines = Vec::new();
    lines.push(format!("# {}", conversation.title));
    lines.push(String::new());
    lines.push("> **Ophel 导出**".to_string());
    lines.push(">".to_string());
    lines.push(format!("> - **来源**: {}", conversation.source));
    lines.push(format!(
        "> - **时间**: {}",
        chrono::DateTime::from_timestamp(conversation.updated_at, 0)
            .map(|dt| dt
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string())
            .unwrap_or_default()
    ));
    if !conversation.url.is_empty() {
        lines.push(format!("> - **链接**: {}", conversation.url));
    }
    lines.push(String::new());
    lines.push("---".to_string());
    lines.push(String::new());

    let mut turn = 0;
    for message in &conversation.messages {
        match message.role {
            Role::User => {
                turn += 1;
                lines.push(format!("# {turn}. 👤 你"));
            }
            Role::Assistant => {
                lines.push(format!("# {turn}. 🤖 {}", conversation.source));
            }
            Role::System => {
                lines.push("# 系统".to_string());
            }
        }
        lines.push(String::new());
        lines.push(message.content.trim().to_string());
        lines.push(String::new());
        lines.push("---".to_string());
        lines.push(String::new());
    }
    lines.join("\n")
}

fn conversation_to_json(conversation: &Conversation) -> String {
    let messages = conversation
        .messages
        .iter()
        .map(|message| {
            serde_json::json!({
                "role": match message.role {
                    Role::User => "user",
                    Role::Assistant => "assistant",
                    Role::System => "system",
                },
                "content": message.content,
            })
        })
        .collect::<Vec<_>>();
    let value = serde_json::json!({
        "metadata": {
            "title": conversation.title,
            "id": conversation.id,
            "url": conversation.url,
            "source": conversation.source,
            "exportTime": chrono::DateTime::from_timestamp(conversation.updated_at, 0)
                .map(|dt| dt.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_default(),
        },
        "messages": messages,
    });
    serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string())
}

fn conversation_to_txt(conversation: &Conversation) -> String {
    let mut lines = Vec::new();
    lines.push(format!("标题: {}", conversation.title));
    lines.push(format!(
        "时间: {}",
        chrono::DateTime::from_timestamp(conversation.updated_at, 0)
            .map(|dt| dt
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string())
            .unwrap_or_default()
    ));
    lines.push(format!("来源: {}", conversation.source));
    if !conversation.url.is_empty() {
        lines.push(format!("链接: {}", conversation.url));
    }
    lines.push(String::new());
    lines.push("=".repeat(50));
    lines.push(String::new());

    let mut turn = 0;
    for message in &conversation.messages {
        match message.role {
            Role::User => {
                turn += 1;
                lines.push(format!("[{turn}. 你]"));
            }
            Role::Assistant => {
                lines.push(format!("[{turn}. {}]", conversation.source));
            }
            Role::System => lines.push("[系统]".to_string()),
        }
        lines.push(message.content.trim().to_string());
        lines.push(String::new());
    }
    lines.join("\n")
}

fn save_queue() -> &'static std::sync::mpsc::Sender<Library> {
    use std::sync::{OnceLock, mpsc};
    static QUEUE: OnceLock<mpsc::Sender<Library>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<Library>();
        std::thread::spawn(move || {
            // Coalesce bursts of edits before touching disk, and only keep the
            // newest snapshot if several arrived while we were saving.
            while let Ok(library) = receiver.recv() {
                std::thread::sleep(Duration::from_millis(120));
                let mut latest = library;
                while let Ok(newer) = receiver.try_recv() {
                    latest = newer;
                }
                let _ = store::save(&latest);
            }
        });
        sender
    })
}

#[cfg(test)]
mod tests {
    use crate::app::{
        SearchQuery, conversation_to_markdown, fuzzy_contains_lower, render_template, template_vars,
    };
    use crate::model::Library;
    use crate::model::{Conversation, Message, Role};

    #[test]
    fn extracts_template_variables_in_order() {
        assert_eq!(
            template_vars("{{主题}} 与 {{内容}}，再来一次 {{主题}}"),
            vec!["主题".to_string(), "内容".to_string()]
        );
    }

    #[test]
    fn fills_template_variables() {
        let values = vec![
            ("主题".to_string(), "GPUI".to_string()),
            ("内容".to_string(), "布局".to_string()),
        ];
        assert_eq!(
            render_template("围绕 {{主题}} 讲 {{内容}}", &values),
            "围绕 GPUI 讲 布局"
        );
    }

    #[test]
    fn parses_search_filters_and_terms() {
        let query = SearchQuery::parse("folder:学习 tag:Rust 异步 date:7d");
        assert_eq!(query.folder.as_deref(), Some("学习"));
        assert_eq!(query.tag.as_deref(), Some("Rust"));
        assert_eq!(query.terms, vec!["异步"]);
        assert!(query.date.is_some());
    }

    #[test]
    fn fuzzy_matching_accepts_subsequences() {
        assert!(fuzzy_contains_lower("rust 异步运行时", "异步"));
        assert!(fuzzy_contains_lower("tokio runtime", "tkr"));
        assert!(!fuzzy_contains_lower("tokio runtime", "xyz"));
    }

    #[test]
    fn backup_merge_prefers_newer_and_preserves_local_metadata() {
        let mut local = Library::default();
        let mut existing = crate::model::Conversation {
            id: "c1".into(),
            title: "旧标题".into(),
            source: "Claude".into(),
            url: String::new(),
            folder_id: "folder_local".into(),
            tag_ids: vec!["tag_local".into()],
            pinned: true,
            created_at: 1,
            updated_at: 10,
            messages: vec![Message::user("旧内容")],
            origin: None,
        };
        local.conversations.push(existing.clone());
        local.folders.push(crate::model::Folder {
            id: "folder_local".into(),
            name: "本地文件夹".into(),
            icon: "📁".into(),
            is_default: false,
        });

        let mut incoming = Library::default();
        existing.title = "新标题".into();
        existing.messages = vec![Message::user("新内容")];
        existing.updated_at = 20;
        existing.folder_id = "inbox".into();
        existing.tag_ids.clear();
        existing.pinned = false;
        incoming.conversations.push(existing);
        incoming.conversations.push(crate::model::Conversation {
            id: "c2".into(),
            title: "新增".into(),
            source: "Codex".into(),
            url: String::new(),
            folder_id: "inbox".into(),
            tag_ids: Vec::new(),
            pinned: false,
            created_at: 5,
            updated_at: 5,
            messages: vec![Message::user("hello")],
            origin: None,
        });

        let plan = crate::sync::apply_merge(
            &mut local,
            incoming,
            crate::sync::ConflictStrategy::PreferNewer,
        );
        assert_eq!(
            (plan.conversations_added, plan.conversations_updated),
            (1, 1)
        );
        let merged = local.conversation("c1").unwrap();
        assert_eq!(merged.title, "新标题");
        assert_eq!(merged.folder_id, "folder_local");
        assert_eq!(merged.tag_ids, vec!["tag_local".to_string()]);
        assert!(merged.pinned);
        assert!(local.conversation("c2").is_some());
    }

    #[test]
    fn markdown_export_round_trips_through_import() {
        let conversation = Conversation {
            id: "c".into(),
            title: "往返".into(),
            source: "Claude".into(),
            url: String::new(),
            folder_id: crate::model::INBOX_ID.into(),
            tag_ids: Vec::new(),
            pinned: false,
            created_at: 0,
            updated_at: 0,
            messages: vec![Message::user("问题"), Message::assistant("## 标题\n\n回答")],
            origin: None,
        };
        let markdown = conversation_to_markdown(&conversation);
        let parsed = crate::import::import_file_contents(&markdown, "md").unwrap();
        assert_eq!(parsed[0].title, "往返");
        assert_eq!(parsed[0].messages.len(), 2);
        assert_eq!(parsed[0].messages[1].role, Role::Assistant);
    }
}

#[cfg(test)]
mod shortcut_tests {
    use crate::app::{
        OphelApp, OphelSwitchDiscover, ViewMode, shortcut_defs_for, shortcut_key_width_for,
    };
    use crate::model::{Conversation, Library, Message};
    use gpui_kit::{AppContext as _, KeyBinding, TestAppContext, WindowOptions, px, size};

    /// UI tests set the process-wide `TROVE_DATA_DIR`, so they must not run
    /// concurrently with each other.
    static UI_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn lock_ui_test() -> std::sync::MutexGuard<'static, ()> {
        UI_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn seed_layout_library() {
        let mut library = Library::default();
        library.settings.last_conversation = Some("layout-test".into());
        library.settings.reader_width = crate::model::ReaderWidth::Full;
        library.conversations.push(Conversation {
            id: "layout-test".into(),
            title: "布局裁剪回归".into(),
            source: "Claude Code".into(),
            url: String::new(),
            folder_id: crate::model::INBOX_ID.into(),
            tag_ids: Vec::new(),
            pinned: false,
            created_at: 1,
            updated_at: 1,
            messages: (0..12)
                .map(|index| {
                    if index % 2 == 0 {
                        Message::user(format!("问题 {index}\n\n{}", "长内容。".repeat(80)))
                    } else {
                        Message::assistant(format!("## 回答 {index}\n\n{}", "长内容。".repeat(120)))
                    }
                })
                .collect(),
            origin: None,
        });
        crate::store::save(&library).expect("seed layout library");
    }

    #[gpui_kit::test]
    fn reader_and_library_lists_stay_bounded(cx: &mut TestAppContext) {
        let _guard = lock_ui_test();
        unsafe {
            std::env::set_var(
                "TROVE_DATA_DIR",
                format!("/tmp/ophel-layout-test-{}", std::process::id()),
            );
        }
        let _ = std::fs::remove_dir_all(crate::store::data_dir());
        seed_layout_library();

        cx.update(gpui_kit::init);
        let (_app, vcx) = cx.add_window_view(OphelApp::new);

        for (width, height) in [(1400., 900.), (2000., 1200.), (1120., 680.)] {
            vcx.simulate_resize(size(px(width), px(height)));
            vcx.update(|window, cx| {
                let _ = window.draw(cx);
            });

            let header = vcx.debug_bounds("reader-header").expect("header bounds");
            let stream = vcx.debug_bounds("reader-stream").expect("stream bounds");
            let body = vcx
                .debug_bounds("reader-stream-body")
                .expect("stream body bounds");
            // The header owns its own card and never scrolls; the stream body
            // starts below it and stays inside the card at every width.
            assert!(
                header.bottom() <= stream.top(),
                "header overlaps stream at {width}px: {header:?} {stream:?}"
            );
            assert!(
                body.top() >= stream.top()
                    && body.bottom() <= stream.bottom()
                    && body.left() >= stream.left()
                    && body.right() <= stream.right(),
                "stream body escapes its card at {width}px: {body:?} {stream:?}"
            );

            // Scrolled rows mask at the virtual list's own bounds, so its
            // viewport must be inset from the card by the same gutter at the
            // top as on the sides. Otherwise the first visible row clips flush
            // against the card edge when the reader is scrolled.
            let message_list = vcx
                .debug_bounds("reader-message-list")
                .expect("message list bounds");
            let side_gutter = message_list.left() - stream.left();
            let top_gutter = message_list.top() - stream.top();
            assert!(
                side_gutter > px(8.),
                "message list viewport is flush with the card at {width}px \
                 (only the border inset): list={message_list:?} stream={stream:?}"
            );
            assert_eq!(
                top_gutter, side_gutter,
                "message list top gutter differs from the side gutter at {width}px: \
                 list={message_list:?} stream={stream:?}"
            );

            let column = vcx
                .debug_bounds("library-column")
                .expect("library column bounds");
            let list = vcx
                .debug_bounds("library-list")
                .expect("library list bounds");
            let card = vcx
                .debug_bounds("conv-card-layout-test")
                .expect("conversation card bounds");
            assert!(
                list.left() >= column.left()
                    && list.right() <= column.right()
                    && card.left() >= list.left()
                    && card.right() <= list.right(),
                "library card escapes the 300px column at {width}px: column={column:?} list={list:?} card={card:?}"
            );
            // Rows must fill the virtual list instead of collapsing to their
            // intrinsic text width.
            assert!(
                card.size.width >= list.size.width - px(24.),
                "library card collapsed at {width}px: card={card:?} list={list:?}"
            );
        }
    }

    #[test]
    fn shortcut_labels_match_the_platform() {
        assert_eq!(shortcut_defs_for(true)[0], ("⌘ 1", "对话"));
        assert_eq!(shortcut_defs_for(false)[0], ("Ctrl 1", "对话"));
        assert!(
            shortcut_defs_for(false)
                .iter()
                .all(|(key, _)| key.starts_with("Ctrl ") || *key == "Esc")
        );
        assert_eq!(shortcut_key_width_for(true), 72.);
        assert!(
            shortcut_key_width_for(false) >= 96.,
            "Windows modifier labels need a wider key column"
        );
    }

    #[gpui_kit::test]
    fn mod_2_switches_to_discover(cx: &mut TestAppContext) {
        let _guard = lock_ui_test();
        unsafe {
            std::env::set_var(
                "TROVE_DATA_DIR",
                format!("/tmp/ophel-ui-test-{}", std::process::id()),
            );
        }
        let chord = if cfg!(target_os = "macos") {
            "cmd-2"
        } else {
            "ctrl-2"
        };
        cx.update(gpui_kit::init);
        let (handle, app) = cx.update(|cx| {
            cx.bind_keys([KeyBinding::new(chord, OphelSwitchDiscover, None)]);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| OphelApp::new(window, cx))
            })
            .expect("open test window")
        });
        cx.simulate_keystrokes(handle, chord);
        cx.update(|cx| {
            assert_eq!(app.read(cx).view, ViewMode::Discover);
        });
    }
}
