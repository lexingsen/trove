//! Message stream rendering, isolated from the app shell so long
//! conversations re-render independently from the rest of the window.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::text::TextViewState;
use gpui_kit::component::{ActiveTheme as _, Icon, StyledExt as _, button::Button, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::app::OphelApp;
use crate::model::{Conversation, Message, Role};
use crate::rich_render::{TextStateCache, highlight_ranges, rich_content};

/// Extra pixels rendered above/below the viewport so flings do not expose
/// blank rows while the next batch of items is measured.
const LIST_OVERDRAW: f32 = 1200.;

/// Renders the message stream as a virtualized list: only the messages in and
/// near the viewport are built, so conversations with hundreds of long tool
/// outputs can be scrolled without laying out every message on each change.
pub(crate) struct MessageList {
    parent: WeakEntity<OphelApp>,
    conversation_id: String,
    source: String,
    revision: i64,
    messages: Arc<Vec<Message>>,
    content_width: f32,
    highlight: Option<String>,
    text_states: TextStateCache,
    list_state: ListState,
    handler_ready: bool,
    last_top: usize,
    /// Whether a trailing scroll report is already scheduled. Keeping one
    /// pending task (instead of spawning one per wheel event) avoids waking the
    /// app dozens of times during a fling.
    scroll_report_pending: bool,
    /// Bumped whenever the list is reset, so a report scheduled for the
    /// previous conversation cannot move the new conversation's outline.
    scroll_generation: u64,
}

impl MessageList {
    pub(crate) fn new(parent: WeakEntity<OphelApp>) -> Self {
        Self {
            parent,
            conversation_id: String::new(),
            source: String::new(),
            revision: i64::MIN,
            messages: Arc::new(Vec::new()),
            content_width: 820.0,
            highlight: None,
            text_states: Rc::new(RefCell::new(HashMap::new())),
            list_state: ListState::new(0, ListAlignment::Top, px(LIST_OVERDRAW)),
            handler_ready: false,
            last_top: 0,
            scroll_report_pending: false,
            scroll_generation: 0,
        }
    }

    fn install_scroll_handler(&mut self, cx: &mut Context<Self>) {
        if self.handler_ready {
            return;
        }
        self.handler_ready = true;
        let weak = cx.entity().downgrade();
        self.list_state.set_scroll_handler(move |event, _, cx| {
            let top = event.visible_range.start;
            let _ = weak.update(cx, |this, cx| this.on_scroll(top, cx));
        });
    }

    fn on_scroll(&mut self, top: usize, cx: &mut Context<Self>) {
        if top == self.last_top {
            return;
        }
        self.last_top = top;
        if self.scroll_report_pending {
            // A trailing report is already scheduled; it will read the latest
            // `last_top` when it fires.
            return;
        }
        self.scroll_report_pending = true;
        let generation = self.scroll_generation;
        let parent = self.parent.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(220))
                .await;
            let top = this.update(cx, |this, _| {
                this.scroll_report_pending = false;
                (this.scroll_generation == generation).then_some(this.last_top)
            });
            if let Ok(Some(top)) = top {
                let _ = parent.update(cx, |app, cx| app.apply_reader_top(top, cx));
            }
        })
        .detach();
    }

    pub(crate) fn show(&mut self, conversation: &Conversation, cx: &mut Context<Self>) {
        self.install_scroll_handler(cx);
        // Comparing ids/revision/count is O(1); comparing every message body
        // here would walk the whole conversation on every parent frame.
        let changed = self.conversation_id != conversation.id
            || self.revision != conversation.updated_at
            || self.messages.len() != conversation.messages.len();
        if !changed {
            return;
        }
        self.conversation_id = conversation.id.clone();
        self.source = conversation.source.clone();
        self.revision = conversation.updated_at;
        self.messages = Arc::new(conversation.messages.clone());
        self.text_states.borrow_mut().clear();
        self.list_state.reset(self.messages.len());
        self.last_top = 0;
        self.scroll_generation += 1;
        self.scroll_report_pending = false;
        cx.notify();
    }

    /// Put `index` at the top of the viewport, e.g. when jumping from find or
    /// the outline. Using an explicit anchor is reliable even for items the
    /// virtual list has not measured yet.
    pub(crate) fn ensure_visible(&mut self, index: usize, cx: &mut Context<Self>) {
        self.list_state.scroll_to(ListOffset {
            item_ix: index,
            offset_in_item: px(0.),
        });
        cx.notify();
    }

    /// Cap the message text width inside the reader card. Width changes
    /// reflow item heights, so the virtual list must remeasure them.
    pub(crate) fn set_content_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if (self.content_width - width).abs() < 0.5 {
            return;
        }
        self.content_width = width;
        self.list_state.remeasure();
        cx.notify();
    }

    /// Set the active find query (or clear it) so rendered prose can paint
    /// matching ranges.
    pub(crate) fn set_highlight(&mut self, query: Option<String>, cx: &mut Context<Self>) {
        if self.highlight == query {
            return;
        }
        self.highlight = query;
        cx.notify();
        // Markdown parsing can finish a frame after the state is created.
        // Re-apply the highlights shortly after so the first search paints
        // immediately instead of waiting for the next unrelated repaint.
        cx.spawn(async move |this, cx| {
            for delay in [60u64, 180] {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let _ = this.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    /// Scroll to the exact occurrence inside a message. The row is brought
    /// into view first, then its text state reveals the matching line once
    /// the virtual list has laid the row out.
    pub(crate) fn reveal_occurrence(
        &mut self,
        message_index: usize,
        occurrence_index: usize,
        cx: &mut Context<Self>,
    ) {
        self.list_state.scroll_to(ListOffset {
            item_ix: message_index,
            offset_in_item: px(0.),
        });
        cx.notify();

        let query = self.highlight.clone().unwrap_or_default();
        if query.is_empty() {
            return;
        }
        let conversation_id = self.conversation_id.clone();
        cx.spawn(async move |this, cx| {
            for delay in [140u64, 320] {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let done = this
                    .update(cx, |this, cx| {
                        this.try_reveal(
                            &conversation_id,
                            message_index,
                            occurrence_index,
                            &query,
                            cx,
                        )
                    })
                    .ok()
                    .unwrap_or(false);
                if done {
                    break;
                }
            }
        })
        .detach();
    }

    /// Scroll to a heading anchor inside a message. The outline knows the
    /// message index and the heading text; the heading is located in the
    /// rendered Markdown source once the row has been laid out.
    pub(crate) fn reveal_anchor(
        &mut self,
        message_index: usize,
        anchor: &str,
        cx: &mut Context<Self>,
    ) {
        self.list_state.scroll_to(ListOffset {
            item_ix: message_index,
            offset_in_item: px(0.),
        });
        cx.notify();

        if anchor.is_empty() {
            return;
        }
        let conversation_id = self.conversation_id.clone();
        let anchor = anchor.to_string();
        cx.spawn(async move |this, cx| {
            for delay in [140u64, 320] {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let done = this
                    .update(cx, |this, cx| {
                        this.try_reveal_anchor(&conversation_id, message_index, &anchor, cx)
                    })
                    .ok()
                    .unwrap_or(false);
                if done {
                    break;
                }
            }
        })
        .detach();
    }

    fn try_reveal_anchor(
        &mut self,
        conversation_id: &str,
        message_index: usize,
        anchor: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let prefix = format!("content-{conversation_id}-{message_index}-");
        let mut states: Vec<(Vec<u64>, Entity<TextViewState>)> = self
            .text_states
            .borrow()
            .iter()
            .filter(|(id, _)| id.starts_with(&prefix))
            .map(|(id, state)| (block_order(id, &prefix), state.clone()))
            .collect();
        states.sort_by(|a, b| a.0.cmp(&b.0));

        for (_, state) in states {
            let rendered = state.read(cx).rendered_text();
            if let Some(start) = rendered.source().find(anchor)
                && let Some(range) = rendered.range_for_source(start..start + anchor.len())
            {
                state.update(cx, |state, cx| {
                    let _ = state.reveal_range(range, cx);
                });
                return true;
            }
        }
        false
    }

    fn try_reveal(
        &mut self,
        conversation_id: &str,
        message_index: usize,
        occurrence_index: usize,
        query: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let prefix = format!("content-{conversation_id}-{message_index}-");
        let mut states: Vec<(Vec<u64>, Entity<TextViewState>)> = self
            .text_states
            .borrow()
            .iter()
            .filter(|(id, _)| id.starts_with(&prefix))
            .map(|(id, state)| (block_order(id, &prefix), state.clone()))
            .collect();
        if states.is_empty() {
            return false;
        }
        states.sort_by(|a, b| a.0.cmp(&b.0));

        let mut remaining = occurrence_index;
        for (_, state) in states {
            let rendered = state.read(cx).rendered_text();
            let ranges = highlight_ranges(rendered.source(), query);
            if remaining < ranges.len()
                && let Some(range) = rendered.range_for_source(ranges[remaining].clone())
            {
                state.update(cx, |state, cx| {
                    let _ = state.reveal_range(range, cx);
                });
                return true;
            }
            remaining = remaining.saturating_sub(ranges.len());
        }
        false
    }

    pub(crate) fn scroll_to_top(&mut self, cx: &mut Context<Self>) {
        self.list_state.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        cx.notify();
    }

    /// Re-measure item heights after typography or reader width changes.
    pub(crate) fn remeasure(&mut self) {
        self.list_state.remeasure();
    }
}

impl Render for MessageList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let foreground = theme.foreground;
        let muted = theme.muted_foreground;
        let border = theme.border;
        let muted_bg = theme.muted;
        let primary = theme.primary;
        let popover = theme.popover;
        let highlight_bg = theme.warning.opacity(0.35);

        let messages = self.messages.clone();
        let highlight = self.highlight.clone();
        let content_width = self.content_width;
        let text_states = self.text_states.clone();
        let conversation_id = self.conversation_id.clone();
        let source = self.source.clone();
        let state = self.list_state.clone();

        v_flex()
            .w_full()
            .min_w(px(0.))
            .flex_1()
            .min_h(px(0.))
            // Symmetric content gutters. The inset lives on this wrapper rather
            // than on the list: the virtual list masks rows at its own bounds,
            // so padding inside it lets scrolled rows clip flush against the
            // card's top edge instead of holding the side gutter.
            .px_6()
            .py_6()
            .child(
                v_flex()
                    .w_full()
                    .min_w(px(0.))
                    .flex_1()
                    .min_h(px(0.))
                    .debug_selector(|| "reader-message-list".into())
                    .child(
                        list(state, move |index, _window, app| {
                            let Some(message) = messages.get(index) else {
                                return div().into_any_element();
                            };
                            div()
                                .w_full()
                                .pb_5()
                                .child(message_block(
                                    &conversation_id,
                                    &source,
                                    index,
                                    message,
                                    foreground,
                                    muted,
                                    border,
                                    muted_bg,
                                    primary,
                                    popover,
                                    content_width,
                                    highlight.as_deref(),
                                    highlight_bg,
                                    &text_states,
                                    app,
                                ))
                                .into_any_element()
                        })
                        .w_full()
                        .min_w(px(0.))
                        .flex_1()
                        .min_h(px(0.)),
                    ),
            )
    }
}

fn message_copy_button(index: usize, content: &str) -> AnyElement {
    let text = content.to_string();
    Button::new(ElementId::Name(format!("copy-message-{index}").into()))
        .compact()
        .icon(IconName::Copy)
        .tooltip("复制这条消息")
        .on_click(move |_, _, app| {
            app.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        })
        .into_any_element()
}

fn block_order(id: &str, prefix: &str) -> Vec<u64> {
    id.trim_start_matches(prefix)
        .split(|ch: char| !ch.is_ascii_digit())
        .filter_map(|part| part.parse::<u64>().ok())
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn message_block(
    conversation_id: &str,
    source: &str,
    index: usize,
    message: &Message,
    foreground: Hsla,
    muted: Hsla,
    border: Hsla,
    muted_bg: Hsla,
    primary: Hsla,
    popover: Hsla,
    content_width: f32,
    highlight: Option<&str>,
    highlight_bg: Hsla,
    text_states: &TextStateCache,
    cx: &mut App,
) -> AnyElement {
    let label = match message.role {
        Role::User => "你".to_string(),
        Role::Assistant => {
            if source.is_empty() {
                "AI".to_string()
            } else {
                source.to_string()
            }
        }
        Role::System => "系统".to_string(),
    };

    let bubble_width = (content_width * 680.0 / 820.0).max(320.0);

    match message.role {
        Role::User => v_flex()
            .id(ElementId::Name(format!("message-{index}").into()))
            .w_full()
            .min_w(px(0.))
            .max_w(px(content_width))
            .mx_auto()
            .items_end()
            .child(
                div()
                    .w_full()
                    .min_w(px(0.))
                    .max_w(px(bubble_width))
                    .p_4()
                    .rounded(px(12.))
                    .bg(muted_bg)
                    .border_1()
                    .border_color(border.opacity(0.6))
                    .text_color(foreground)
                    .child(rich_content(
                        conversation_id,
                        index,
                        &message.content,
                        foreground,
                        highlight,
                        highlight_bg,
                        text_states,
                        cx,
                    )),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_1()
                    .child(div().pt_1().text_xs().text_color(muted).child("你 · 提问"))
                    .child(message_copy_button(index, &message.content)),
            )
            .into_any_element(),
        Role::Assistant => v_flex()
            .id(ElementId::Name(format!("message-{index}").into()))
            .w_full()
            .min_w(px(0.))
            .max_w(px(content_width))
            .mx_auto()
            .p_5()
            .gap_3()
            .rounded(px(12.))
            .bg(popover)
            .border_1()
            .border_color(border.opacity(0.7))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .size(px(18.))
                            .rounded(px(5.))
                            .bg(primary.opacity(0.14))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(IconName::Sparkles)
                                    .size(px(11.))
                                    .text_color(primary),
                            ),
                    )
                    .child(div().text_xs().font_medium().text_color(muted).child(label))
                    .child(div().flex_1())
                    .child(message_copy_button(index, &message.content)),
            )
            .child(rich_content(
                conversation_id,
                index,
                &message.content,
                foreground,
                highlight,
                highlight_bg,
                text_states,
                cx,
            ))
            .into_any_element(),
        Role::System => v_flex()
            .id(ElementId::Name(format!("message-{index}").into()))
            .w_full()
            .min_w(px(0.))
            .max_w(px(content_width))
            .mx_auto()
            .p_4()
            .rounded(px(10.))
            .bg(popover)
            .border_1()
            .border_color(border.opacity(0.7))
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(message.content.clone()),
            )
            .into_any_element(),
    }
}
