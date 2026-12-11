//! Virtualized conversation list for the library column.
//!
//! The library can hold thousands of conversations; building every card on
//! each parent render made selection and search feel sluggish. Rows are now
//! rendered through `gpui_kit::list`, so only the visible window is laid out.
//! The parent `OphelApp` keeps owning the data; this entity only renders the
//! snapshot it is handed and forwards clicks back through a weak handle.

use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::app::{ConversationDrag, DragPreview, OphelApp, relative_date, source_color};

const LIST_OVERDRAW: f32 = 900.;

/// One card in the library list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConversationCard {
    pub id: String,
    pub title: String,
    pub preview: String,
    pub source: String,
    pub pinned: bool,
    pub updated_at: i64,
}

pub(crate) struct ConversationList {
    parent: WeakEntity<OphelApp>,
    cards: Arc<Vec<ConversationCard>>,
    selected: Option<String>,
    selection_mode: bool,
    selection: HashSet<String>,
    list_state: ListState,
}

impl ConversationList {
    pub(crate) fn new(parent: WeakEntity<OphelApp>) -> Self {
        Self {
            parent,
            cards: Arc::new(Vec::new()),
            selected: None,
            selection_mode: false,
            selection: HashSet::new(),
            list_state: ListState::new(0, ListAlignment::Top, px(LIST_OVERDRAW)),
        }
    }

    /// Hands the latest snapshot to the list. Only identity changes reset the
    /// virtual list; selection/rename changes keep the scroll position.
    pub(crate) fn show(
        &mut self,
        cards: Vec<ConversationCard>,
        selected: Option<String>,
        selection_mode: bool,
        selection: HashSet<String>,
        cx: &mut Context<Self>,
    ) {
        let count_changed = self.cards.len() != cards.len();
        let selected_changed = self.selected != selected;
        let same_content = self.cards.as_ref() == &cards;
        let same_state = self.selected == selected
            && self.selection_mode == selection_mode
            && self.selection == selection;
        if same_content && same_state {
            return;
        }

        self.cards = Arc::new(cards);
        self.selected = selected;
        self.selection_mode = selection_mode;
        self.selection = selection;

        if count_changed {
            self.list_state.reset(self.cards.len());
        } else if !same_content {
            // Reordering or editing keeps the current scroll offset instead of
            // jumping back to the top.
            self.list_state.remeasure();
        }
        if selected_changed && !selection_mode {
            // Opening a conversation from discovery/import (or restoring from
            // trash) may select a card far outside the viewport.
            if let Some(index) = self
                .cards
                .iter()
                .position(|card| Some(card.id.as_str()) == self.selected.as_deref())
            {
                self.list_state.scroll_to_reveal_item(index);
            }
        }
        cx.notify();
    }
}

impl Render for ConversationList {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let cards = self.cards.clone();
        let parent = self.parent.clone();
        let selected = self.selected.clone();
        let selection_mode = self.selection_mode;
        let selection = self.selection.clone();
        let state = self.list_state.clone();

        list(state, move |index, _window, app| {
            let Some(card) = cards.get(index) else {
                return div().into_any_element();
            };
            conversation_row(
                card,
                selected.as_deref() == Some(card.id.as_str()),
                selection_mode,
                selection.contains(&card.id),
                parent.clone(),
                app,
            )
        })
        .w_full()
        .min_w(px(0.))
        .flex_1()
        .min_h(px(0.))
        .px_2()
    }
}

fn conversation_row(
    conversation: &ConversationCard,
    active: bool,
    selecting: bool,
    selected: bool,
    parent: WeakEntity<OphelApp>,
    app: &mut App,
) -> AnyElement {
    let theme = app.theme();
    let foreground = theme.foreground;
    let muted = theme.muted_foreground;
    let hover = theme.list_hover;
    let active_bg = theme.sidebar_accent;
    let primary = theme.primary;
    let border = theme.border;
    let card_bg = theme.popover;

    let pinned = conversation.pinned;
    let source = conversation.source.clone();
    let source_color = source_color(&source);

    let mut row = v_flex()
        .id(ElementId::Name(format!("conv-{}", conversation.id).into()))
        .w_full()
        .min_w(px(0.))
        .p_3()
        .mb_0p5()
        .gap_1()
        .rounded(px(10.))
        .overflow_hidden()
        .bg(card_bg)
        .border_1()
        .border_color(border.opacity(0.65))
        .cursor_pointer()
        .debug_selector({
            let id = conversation.id.clone();
            move || format!("conv-card-{id}")
        })
        .hover(move |style| style.bg(hover))
        .when(selecting, |el| {
            el.child(
                h_flex()
                    .gap_2()
                    .min_w(px(0.))
                    .child(
                        Icon::new(if selected {
                            IconName::CircleCheck
                        } else {
                            IconName::Circle
                        })
                        .size(px(14.))
                        .flex_shrink_0()
                        .text_color(if selected {
                            primary
                        } else {
                            muted
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_sm()
                            .text_color(foreground)
                            .child(conversation.title.clone()),
                    ),
            )
        })
        .when(!selecting, |el| {
            el.child(
                h_flex()
                    .gap_2()
                    .min_w(px(0.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_sm()
                            .when(active, |el| el.font_semibold())
                            .text_color(foreground)
                            .child(conversation.title.clone()),
                    )
                    .when(pinned, |el| {
                        el.child(
                            Icon::new(IconName::Pin)
                                .size(px(12.))
                                .flex_shrink_0()
                                .text_color(primary),
                        )
                    }),
            )
        })
        .child(
            div()
                .w_full()
                .min_w(px(0.))
                .truncate()
                .text_xs()
                .text_color(muted)
                .child(conversation.preview.clone()),
        )
        .child(
            h_flex()
                .gap_2()
                .min_w(px(0.))
                .child(
                    h_flex()
                        .gap_1()
                        .min_w(px(0.))
                        .child(
                            div()
                                .size(px(6.))
                                .flex_shrink_0()
                                .rounded(px(3.))
                                .bg(source_color),
                        )
                        .child(
                            div()
                                .min_w(px(0.))
                                .truncate()
                                .text_xs()
                                .text_color(muted)
                                .child(source),
                        ),
                )
                .child(div().flex_1().min_w(px(0.)))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(muted)
                        .child(relative_date(conversation.updated_at)),
                ),
        );

    if selected && selecting {
        row = row
            .bg(primary.opacity(0.08))
            .border_color(primary.opacity(0.4));
    } else if active {
        row = row.bg(active_bg).border_color(primary.opacity(0.45));
    }

    row.on_drag(
        ConversationDrag {
            id: conversation.id.clone(),
            title: conversation.title.clone(),
        },
        |drag, _, _, cx| {
            cx.new(|_| DragPreview {
                label: drag.title.clone(),
            })
        },
    )
    .on_drop::<ConversationDrag>({
        let parent = parent.clone();
        let target = conversation.id.clone();
        move |drag: &ConversationDrag, _, app| {
            let _ = parent.update(app, |app, cx| {
                app.reorder_conversations(&drag.id, &target, cx);
            });
        }
    })
    .on_click({
        let parent = parent.clone();
        let id = conversation.id.clone();
        move |_, _, app| {
            let _ = parent.update(app, |app, cx| {
                if app.selection_mode_active() {
                    app.toggle_conversation_selection(&id, cx);
                } else {
                    app.select_conversation(id.clone(), cx);
                }
            });
        }
    })
    .into_any_element()
}
