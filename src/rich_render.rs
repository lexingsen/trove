//! Markdown, Mermaid and LaTeX rendering for the reader.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex};

use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::{
    InlineElement, InlineRenderContext, MarkdownExtensions, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin, RangeHighlight, TextViewState, markdown_ast,
};
use gpui_kit::component::{h_flex, text::TextView, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

enum ContentSegment {
    Markdown(String),
    Latex(String),
    Mermaid(String),
}

/// Renders one message body, pulling Mermaid fences and display LaTeX out of
/// the Markdown so they can be drawn as real diagrams and typeset formulas.
pub(crate) type TextStateCache = Rc<RefCell<HashMap<String, Entity<TextViewState>>>>;

#[allow(clippy::too_many_arguments)]
pub(crate) fn rich_content(
    conversation_id: &str,
    message_index: usize,
    content: &str,
    foreground: Hsla,
    highlight: Option<&str>,
    highlight_bg: Hsla,
    text_states: &TextStateCache,
    cx: &mut App,
) -> AnyElement {
    let segments = split_content_segments(content);
    let mut children: Vec<AnyElement> = Vec::new();

    for (segment_index, segment) in segments.into_iter().enumerate() {
        let id = format!("content-{conversation_id}-{message_index}-{segment_index}");
        match segment {
            ContentSegment::Markdown(text) => {
                if text.trim().is_empty() {
                    continue;
                }
                // `\(...\)` is not part of CommonMark's math construct, so
                // rewrite it to the `$...$` form the parser understands before
                // the Markdown view ever sees it. Fenced code is left alone.
                let text = normalize_inline_math(&text);
                for (block_index, block) in split_scrollable_blocks(&text).into_iter().enumerate() {
                    let block_id = format!("{id}-block-{block_index}");
                    match block {
                        MarkdownBlock::Prose(prose) => {
                            if prose.trim().is_empty() {
                                continue;
                            }
                            let state = text_state(&block_id, &prose, text_states, cx);
                            apply_find_highlights(&state, &prose, highlight, highlight_bg, cx);
                            children.push(
                                TextView::new(&state)
                                    .selectable(true)
                                    .text_color(foreground)
                                    .markdown_extensions(inline_math_extensions())
                                    .into_any_element(),
                            );
                        }
                        MarkdownBlock::Scrollable(markdown) => {
                            children.push(scrollable_markdown(
                                &block_id,
                                markdown,
                                foreground,
                                highlight,
                                highlight_bg,
                                text_states,
                                cx,
                            ));
                        }
                    }
                }
            }
            ContentSegment::Latex(latex) => {
                let rendered = cached_latex(&latex, foreground);
                match rendered {
                    Some((image, width, height)) => {
                        let scale = (760.0 / width.max(1.0)).min(1.0);
                        children.push(
                            h_flex()
                                .w_full()
                                .justify_center()
                                .py_1()
                                .child(img(image).w(px(width * scale)).h(px(height * scale)))
                                .into_any_element(),
                        );
                    }
                    None => children.push(code_fallback(
                        &id,
                        "latex",
                        &latex,
                        Some("公式无法解析，已显示原始 LaTeX"),
                        foreground,
                        highlight,
                        highlight_bg,
                        text_states,
                        cx,
                    )),
                }
            }
            ContentSegment::Mermaid(code) => match render_mermaid(&code) {
                Ok(svg_text) => match cached_mermaid(&svg_text) {
                    Some((image, width, height)) => children.push(
                        h_flex()
                            .w_full()
                            .justify_center()
                            .py_2()
                            .child(img(image).w(px(width)).h(px(height)))
                            .into_any_element(),
                    ),
                    None => children.push(code_fallback(
                        &id,
                        "mermaid",
                        &code,
                        Some("Mermaid 渲染失败，已显示源码"),
                        foreground,
                        highlight,
                        highlight_bg,
                        text_states,
                        cx,
                    )),
                },
                Err(error) => children.push(code_fallback(
                    &id,
                    "mermaid",
                    &code,
                    Some(&format!("Mermaid 渲染失败：{error}")),
                    foreground,
                    highlight,
                    highlight_bg,
                    text_states,
                    cx,
                )),
            },
        }
    }

    if children.is_empty() {
        children.push(
            div()
                .text_sm()
                .text_color(foreground)
                .child(content.to_string())
                .into_any_element(),
        );
    }

    v_flex()
        .w_full()
        .min_w(px(0.))
        .gap_2()
        .children(children)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn code_fallback(
    id: &str,
    language: &str,
    code: &str,
    note: Option<&str>,
    foreground: Hsla,
    highlight: Option<&str>,
    highlight_bg: Hsla,
    text_states: &TextStateCache,
    cx: &mut App,
) -> AnyElement {
    let markdown = format!("```{language}\n{code}\n```");
    v_flex()
        .gap_1()
        .when_some(note.map(str::to_string), |el, note| {
            el.child(
                div()
                    .text_xs()
                    .text_color(foreground.opacity(0.6))
                    .child(note),
            )
        })
        .child(scrollable_markdown(
            id,
            markdown,
            foreground,
            highlight,
            highlight_bg,
            text_states,
            cx,
        ))
        .into_any_element()
}

/// Renders a Markdown fragment as its own view inside a horizontally
/// scrollable strip.
///
/// The view is laid out at its intrinsic width (`w_auto` + `flex_none`) inside
/// a container whose width is derived from the reader column. Wide code lines
/// and multi-column tables therefore keep their full width and can be scrolled
/// into view instead of being clipped at the card's right edge; the wrapper's
/// hidden overflow keeps that width from pushing the card or its siblings
/// wider. `Scrollable` needs a unique id, otherwise every block created at
/// this call site would share one scroll position.
fn scrollable_markdown(
    id: &str,
    markdown: String,
    foreground: Hsla,
    highlight: Option<&str>,
    highlight_bg: Hsla,
    text_states: &TextStateCache,
    cx: &mut App,
) -> AnyElement {
    let text_id = format!("{id}-text");
    let state = text_state(&text_id, &markdown, text_states, cx);
    apply_find_highlights(&state, &markdown, highlight, highlight_bg, cx);
    div()
        .w_full()
        .min_w(px(0.))
        .overflow_x_scrollbar()
        .id(ElementId::Name(format!("{id}-scroll").into()))
        .child(
            TextView::new(&state)
                .selectable(true)
                .text_color(foreground)
                .markdown_extensions(inline_math_extensions())
                .w_auto()
                .flex_none(),
        )
        .into_any_element()
}

/// One piece of a Markdown segment.
///
/// gpui lays Markdown out at the width it is given: prose wraps, but fenced
/// code and table columns have a content width of their own. Keeping those
/// blocks in the prose view clips them at the reader column's right edge, so
/// they are split out and rendered in a horizontally scrollable strip.
enum MarkdownBlock {
    Prose(String),
    Scrollable(String),
}

/// Splits a Markdown segment into prose and blocks that need their own
/// horizontal scroll area: fenced code blocks and GFM tables.
///
/// Tables are detected as a run of lines that start with `|` whose second
/// line is a GFM delimiter row. Every table and fence is split out regardless
/// of width; a narrow one simply renders at the column width with no overflow
/// to scroll.
fn split_scrollable_blocks(markdown: &str) -> Vec<MarkdownBlock> {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut blocks = Vec::new();
    let mut prose = String::new();
    let mut index = 0;

    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim_start();

        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence: String = trimmed
                .chars()
                .take_while(|ch| *ch == '`' || *ch == '~')
                .collect();
            let mut block = String::new();
            let mut cursor = index;
            while cursor < lines.len() {
                let current = lines[cursor];
                block.push_str(current);
                block.push('\n');
                cursor += 1;
                // The first line is the opening fence itself.
                if cursor > index + 1 && current.trim_start().starts_with(&fence) {
                    break;
                }
            }
            flush_prose_blocks(&mut blocks, &mut prose);
            blocks.push(MarkdownBlock::Scrollable(block));
            index = cursor;
            continue;
        }

        if trimmed.starts_with('|') {
            let mut run: Vec<&str> = Vec::new();
            let mut cursor = index;
            while cursor < lines.len() && lines[cursor].trim_start().starts_with('|') {
                run.push(lines[cursor]);
                cursor += 1;
            }
            // Only a GFM table gets its own scroller; a stray line that happens
            // to start with `|` stays in the surrounding paragraph.
            if run.len() > 1 && is_table_delimiter(run[1]) {
                let mut block = String::new();
                for row in &run {
                    block.push_str(row);
                    block.push('\n');
                }
                flush_prose_blocks(&mut blocks, &mut prose);
                blocks.push(MarkdownBlock::Scrollable(block));
            } else {
                for row in &run {
                    prose.push_str(row);
                    prose.push('\n');
                }
            }
            index = cursor;
            continue;
        }

        prose.push_str(line);
        prose.push('\n');
        index += 1;
    }

    flush_prose_blocks(&mut blocks, &mut prose);
    blocks
}

/// Whether a line is a GFM table delimiter row, e.g. `| --- | :---: |`.
/// This is what tells a real table apart from prose that begins with `|`.
fn is_table_delimiter(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.contains('|')
        && trimmed.contains('-')
        && trimmed
            .chars()
            .all(|ch| matches!(ch, '|' | '-' | ':' | ' ' | '\t'))
}

fn flush_prose_blocks(blocks: &mut Vec<MarkdownBlock>, prose: &mut String) {
    let text = prose.trim_end().to_string();
    prose.clear();
    if !text.trim().is_empty() {
        blocks.push(MarkdownBlock::Prose(text));
    }
}

/// Stable name for inline math nodes rendered by [`InlineMathPlugin`].
const INLINE_MATH_NODE: &str = "inline-latex";

/// Inline formulas are rasterized at this multiple of the surrounding font
/// size and then displayed at the reciprocal scale. The extra resolution keeps
/// them crisp, and it shrinks the renderer's fixed logical padding, which is
/// always applied at the render size.
const INLINE_LATEX_SCALE: f32 = 2.0;
const INLINE_LATEX_DPR: f32 = 2.0;
/// Widest displayed formula accepted inline. A wider one falls back to text so
/// it cannot overflow the paragraph.
const INLINE_LATEX_MAX_WIDTH: f32 = 1024.0;
/// Display formulas keep their historical size / device-pixel ratio.
const DISPLAY_LATEX_SIZE: f32 = 17.0;
const DISPLAY_LATEX_DPR: f32 = 2.0;

/// Data carried by a claimed `$...$` node.
struct InlineMathNode {
    latex: String,
}

/// Renders `$...$` (and normalized `\(...\)`) as a small image that participates
/// in the surrounding paragraph as one inline object.
///
/// The Markdown parser turns every `$...$` span into an `InlineMath` node. This
/// plugin claims the ones that look like real formulas and leaves currency and
/// other dollar-sign prose unclaimed; `gpui-base` then re-renders those as
/// ordinary text, delimiters included. The node's plain text is the original
/// source, so a failed raster falls back to `$...$` / the rewritten span rather
/// than dropping the formula.
struct InlineMathPlugin;

impl MarkdownPlugin for InlineMathPlugin {
    fn name(&self) -> &str {
        INLINE_MATH_NODE
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::InlineMath(_) = node else {
            return None;
        };
        let position = node.position()?;
        let source = cx.source();
        let raw = cx.node_source(node)?;
        // A digit immediately after the closing dollar is the `$5$10` case.
        let following = source
            .get(position.end.offset..)
            .and_then(|rest| rest.chars().next());
        let latex = inline_math_formula(raw, following)?;
        Some(
            MarkdownNode::new(
                INLINE_MATH_NODE,
                InlineMathNode {
                    latex: latex.to_string(),
                },
            )
            .text(raw.to_string())
            .accessibility_label(raw.to_string()),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<InlineElement> {
        let data = node.data::<InlineMathNode>()?;
        let font_size = context.font_size().as_f32().max(1.0);
        let foreground = context.text_style().color;
        let (image, width, height) = cached_inline_latex(&data.latex, foreground, font_size)?;
        let display_width = width / INLINE_LATEX_SCALE;
        if display_width > INLINE_LATEX_MAX_WIDTH {
            return None;
        }
        let display_height = height / INLINE_LATEX_SCALE;
        // The raster includes the renderer's fixed logical padding on all
        // sides, and the formula sits on a baseline `height` above its box
        // bottom. We only know the combined box, so assume the common case of
        // a shallow descender and align the glyph baseline with the text's.
        let content_height = (height - 2.0 * ratex_gpui::render::PAD).max(0.0);
        let baseline = (ratex_gpui::render::PAD + content_height * 0.9) / INLINE_LATEX_SCALE;
        Some(
            InlineElement::new(img(image).w(px(display_width)).h(px(display_height)))
                .with_baseline(px(baseline)),
        )
    }
}

/// Shared registry for the inline formula plugin, so every prose view reuses
/// the same parser configuration and revision instead of reparsing per frame.
fn inline_math_extensions() -> MarkdownExtensions {
    static EXTENSIONS: LazyLock<MarkdownExtensions> =
        LazyLock::new(|| MarkdownExtensions::default().plugin(InlineMathPlugin));
    EXTENSIONS.clone()
}

/// Decide whether an `InlineMath` node's source is a real inline formula.
///
/// `after` is the character that follows the closing dollar. The rules are
/// deliberately conservative so currency survives as plain text:
///
/// * exactly one `$` on each side (display math uses `$$` and is not claimed),
/// * non-empty content with no whitespace on either edge,
/// * no line break and no interior dollar,
/// * not followed by an ASCII digit (`$5$10`),
/// * not a bare amount or digit-led expression without a math signal.
fn inline_math_formula(raw: &str, after: Option<char>) -> Option<&str> {
    if raw.len() < 2
        || !raw.starts_with('$')
        || !raw.ends_with('$')
        || raw.starts_with("$$")
        || raw.ends_with("$$")
    {
        return None;
    }
    if after.is_some_and(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let inner = &raw[1..raw.len() - 1];
    valid_math_content(inner).then_some(inner)
}

/// Content rules shared by `$...$` and (already trimmed) `\(...\)` spans.
fn valid_math_content(inner: &str) -> bool {
    if inner.is_empty()
        || inner.contains('$')
        || inner.contains(['\n', '\r'])
        || !inner.chars().next().is_some_and(|ch| !ch.is_whitespace())
        || !inner
            .chars()
            .next_back()
            .is_some_and(|ch| !ch.is_whitespace())
    {
        return false;
    }
    !looks_like_currency(inner)
}

/// Whether a wouldn't-be formula is more likely a price than mathematics.
///
/// Content without an unmistakable math signal (a letter, command, script,
/// brace, comparison or grouping) is rejected, which covers bare amounts such
/// as `5`, `10.00`, `1,000`, `$5-$10` and `$5+$10`. A digit-led expression that
/// does carry one still renders, e.g. `$2^n$` or `$5x$`.
fn looks_like_currency(inner: &str) -> bool {
    !inner.chars().any(|ch| {
        ch.is_alphabetic()
            || matches!(
                ch,
                '\\' | '^' | '_' | '=' | '{' | '}' | '<' | '>' | '(' | ')'
            )
    })
}

/// Rewrite `\(...\)` spans outside fenced code and inline code into the
/// `$...$` form handled by the Markdown parser.
///
/// CommonMark consumes `\(` as an escaped parenthesis, so the source has to be
/// normalized before parsing. Only spans whose content passes the same rules
/// as `$...$` are rewritten; anything else keeps its original text. This runs
/// on the Markdown segment alone, and tracks fences so fenced code is never
/// touched.
fn normalize_inline_math(markdown: &str) -> String {
    let mut output = String::with_capacity(markdown.len());
    let mut fence: Option<String> = None;
    for line in markdown.split_inclusive('\n') {
        let marker = fence_marker(line);
        match fence.as_deref() {
            Some(active) => {
                output.push_str(line);
                if is_fence_close(line, active) {
                    fence = None;
                }
            }
            None => match marker {
                Some(marker) => {
                    fence = Some(marker);
                    output.push_str(line);
                }
                None => output.push_str(&normalize_inline_math_line(line)),
            },
        }
    }
    output
}

/// The backtick/tilde run that opens or closes a fenced code block.
fn fence_marker(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
        Some(
            trimmed
                .chars()
                .take_while(|ch| *ch == '`' || *ch == '~')
                .collect(),
        )
    } else {
        None
    }
}

/// Whether `line` closes the fence opened with `marker`: the marker followed by
/// whitespace only. An info string such as ```` ```rust ```` inside the block is
/// content, not a close.
fn is_fence_close(line: &str, marker: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed
        .strip_prefix(marker)
        .is_some_and(|rest| rest.trim().is_empty())
}

/// Rewrites `\(...\)` on one line, skipping inline code spans and escaped
/// backslashes. An odd run of backslashes before `(` is an opener; the last
/// backslash of an odd run before `)` is the closer.
fn normalize_inline_math_line(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut output = String::with_capacity(line.len());
    let mut index = 0;
    while index < line.len() {
        match bytes[index] {
            b'`' => {
                let run = byte_run(bytes, index, b'`');
                match closing_backtick_run(bytes, index + run, run) {
                    Some(close) => {
                        let end = close + run;
                        output.push_str(&line[index..end]);
                        index = end;
                    }
                    None => {
                        output.push_str(&line[index..index + run]);
                        index += run;
                    }
                }
            }
            b'\\' => {
                let run = byte_run(bytes, index, b'\\');
                let opens = run % 2 == 1 && bytes.get(index + run) == Some(&b'(');
                if opens {
                    let inner_start = index + run + 1;
                    if let Some(close) = closing_math_paren(line, inner_start) {
                        let inner = line[inner_start..close].trim();
                        if valid_math_content(inner) {
                            for _ in 0..run - 1 {
                                output.push('\\');
                            }
                            output.push('$');
                            output.push_str(inner);
                            output.push('$');
                            index = close + 2;
                            continue;
                        }
                    }
                }
                output.push_str(&line[index..index + run]);
                index += run;
            }
            _ => {
                let ch = line[index..].chars().next().unwrap();
                output.push(ch);
                index += ch.len_utf8();
            }
        }
    }
    output
}

/// Length of the run of `byte` characters starting at `start`.
fn byte_run(bytes: &[u8], start: usize, byte: u8) -> usize {
    bytes[start..]
        .iter()
        .take_while(|found| **found == byte)
        .count()
}

/// Start of the next run of exactly `run` backticks, as an inline code close.
fn closing_backtick_run(bytes: &[u8], from: usize, run: usize) -> Option<usize> {
    let mut index = from;
    while index < bytes.len() {
        if bytes[index] == b'`' {
            let found = byte_run(bytes, index, b'`');
            if found == run {
                return Some(index);
            }
            index += found;
        } else {
            index += 1;
        }
    }
    None
}

/// Start of the backslash of the next unescaped `\)` at or after `from`.
fn closing_math_paren(line: &str, from: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut index = from;
    while index < line.len() {
        if bytes[index] == b'\\' {
            let run = byte_run(bytes, index, b'\\');
            if run % 2 == 1 && bytes.get(index + run) == Some(&b')') {
                // The final backslash is the closer; earlier ones are content.
                return Some(index + run - 1);
            }
            index += run;
        } else {
            let ch = line[index..].chars().next().unwrap();
            index += ch.len_utf8();
        }
    }
    None
}

/// Return the persistent text state for a rendered block. Owning the state
/// lets find paint range highlights on exactly the state the TextView draws.
fn text_state(id: &str, text: &str, cache: &TextStateCache, cx: &mut App) -> Entity<TextViewState> {
    if let Some(state) = cache.borrow().get(id).cloned() {
        state.update(cx, |state, cx| state.set_text(text, cx));
        return state;
    }
    let state = cx.new(|cx| TextViewState::markdown(text, cx));
    cache.borrow_mut().insert(id.to_string(), state.clone());
    state
}

/// Paint every case-insensitive occurrence of `query` inside one rendered
/// text block.
fn apply_find_highlights(
    state: &Entity<TextViewState>,
    text: &str,
    query: Option<&str>,
    background: Hsla,
    cx: &mut App,
) {
    state.update(cx, |state, cx| {
        let source_ranges = query
            .map(|query| highlight_ranges(text, query))
            .unwrap_or_default();
        let rendered = state.rendered_text();
        let ranges = source_ranges
            .iter()
            .cloned()
            .filter_map(|range| rendered.range_for_source(range))
            .map(|range| RangeHighlight::new(range, background))
            .collect::<Vec<_>>();
        if ranges.is_empty() {
            state.clear_range_highlights(cx);
        } else {
            let _ = state.set_range_highlights(ranges, cx);
        }
    });
}

/// Byte ranges of every case-insensitive occurrence of `query` in `text`.
/// Lower-casing is tracked back to source bytes so multi-byte characters and
/// case-folding expansions cannot split a UTF-8 boundary.
pub(crate) fn highlight_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    let needle = query.to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }

    let mut lowered = String::with_capacity(text.len());
    let mut origins: Vec<usize> = Vec::with_capacity(text.len());
    for (byte_index, ch) in text.char_indices() {
        for lowered_char in ch.to_lowercase() {
            let start = lowered.len();
            lowered.push(lowered_char);
            origins.extend(std::iter::repeat_n(byte_index, lowered.len() - start));
        }
    }

    let mut ranges = Vec::new();
    let mut from = 0usize;
    while from < lowered.len() {
        let Some(relative) = lowered[from..].find(&needle) else {
            break;
        };
        let start = from + relative;
        let end = start + needle.len();
        let mut source_start = origins[start];
        let mut source_end = origins.get(end).copied().unwrap_or(text.len());
        while source_end < text.len() && !text.is_char_boundary(source_end) {
            source_end += 1;
        }
        if source_end <= source_start {
            source_end = text[source_start..]
                .chars()
                .next()
                .map(|ch| source_start + ch.len_utf8())
                .unwrap_or(source_start);
        }
        while source_start < text.len() && !text.is_char_boundary(source_start) {
            source_start += 1;
        }
        ranges.push(source_start..source_end);
        from = end.max(start + 1);
    }
    ranges
}

fn split_content_segments(content: &str) -> Vec<ContentSegment> {
    let lines: Vec<&str> = content.lines().collect();
    let mut segments = Vec::new();
    let mut buffer = String::new();
    let mut index = 0;

    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim_start();

        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence: String = trimmed
                .chars()
                .take_while(|ch| *ch == '`' || *ch == '~')
                .collect();
            let language = trimmed[fence.len()..].trim().to_lowercase();
            if matches!(language.as_str(), "mermaid" | "math" | "latex") {
                let mut code = String::new();
                let mut cursor = index + 1;
                let mut closed = false;
                while cursor < lines.len() {
                    if lines[cursor].trim_start().starts_with(&fence) {
                        closed = true;
                        break;
                    }
                    if !code.is_empty() {
                        code.push('\n');
                    }
                    code.push_str(lines[cursor]);
                    cursor += 1;
                }
                if closed {
                    flush_markdown(&mut segments, &mut buffer);
                    segments.push(if language == "mermaid" {
                        ContentSegment::Mermaid(code)
                    } else {
                        ContentSegment::Latex(code)
                    });
                    index = cursor + 1;
                    continue;
                }
            }
        }

        if let Some(rest) = trimmed.strip_prefix("$$") {
            if let Some(end) = rest.find("$$") {
                flush_markdown(&mut segments, &mut buffer);
                segments.push(ContentSegment::Latex(rest[..end].trim().to_string()));
                index += 1;
                continue;
            }
            let mut code = rest.trim().to_string();
            let mut cursor = index + 1;
            let mut closed = false;
            while cursor < lines.len() {
                if let Some(position) = lines[cursor].find("$$") {
                    let before = lines[cursor][..position].trim();
                    if !before.is_empty() {
                        if !code.is_empty() {
                            code.push('\n');
                        }
                        code.push_str(before);
                    }
                    closed = true;
                    cursor += 1;
                    break;
                }
                code.push('\n');
                code.push_str(lines[cursor]);
                cursor += 1;
            }
            if closed {
                flush_markdown(&mut segments, &mut buffer);
                segments.push(ContentSegment::Latex(code));
                index = cursor;
                continue;
            }
        }

        if let Some(rest) = trimmed.strip_prefix("\\[")
            && let Some(end) = rest.find("\\]")
        {
            flush_markdown(&mut segments, &mut buffer);
            segments.push(ContentSegment::Latex(rest[..end].trim().to_string()));
            index += 1;
            continue;
        }

        buffer.push_str(line);
        buffer.push('\n');
        index += 1;
    }

    flush_markdown(&mut segments, &mut buffer);
    segments
}

fn flush_markdown(segments: &mut Vec<ContentSegment>, buffer: &mut String) {
    let text = buffer.trim_end().to_string();
    buffer.clear();
    if !text.trim().is_empty() {
        segments.push(ContentSegment::Markdown(text));
    }
}

/// Font stack for rendered diagram text. usvg resolves families by exact name,
/// and a Latin-only stack drops CJK glyphs, so the renderer is configured with
/// a platform stack that covers Chinese labels.
fn mermaid_font_stack() -> &'static str {
    if cfg!(target_os = "macos") {
        "PingFang SC, Helvetica, Arial, sans-serif"
    } else if cfg!(target_os = "windows") {
        "Microsoft YaHei UI, Segoe UI, Arial, sans-serif"
    } else {
        "Noto Sans CJK SC, DejaVu Sans, sans-serif"
    }
}

fn render_mermaid(code: &str) -> Result<String, String> {
    let mut options = mermaid_rs_renderer::RenderOptions::default();
    options.theme.font_family = mermaid_font_stack().to_string();
    mermaid_rs_renderer::render_with_options(code, options).map_err(|error| error.to_string())
}

type CachedRender = (Arc<RenderImage>, f32, f32);

type LatexCache = Mutex<HashMap<(String, u32, u32), Option<CachedRender>>>;
type MermaidCache = Mutex<HashMap<u64, Option<CachedRender>>>;

static LATEX_CACHE: LazyLock<LatexCache> = LazyLock::new(|| Mutex::new(HashMap::new()));
static MERMAID_CACHE: LazyLock<MermaidCache> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn color_key(color: Hsla) -> u32 {
    ((color.h * 255.0) as u32) << 24
        | ((color.s * 255.0) as u32) << 16
        | ((color.l * 255.0) as u32) << 8
        | (color.a * 255.0) as u32
}

fn cached_latex(latex: &str, foreground: Hsla) -> Option<CachedRender> {
    cached_latex_at(latex, foreground, DISPLAY_LATEX_SIZE, DISPLAY_LATEX_DPR)
}

fn cached_inline_latex(latex: &str, foreground: Hsla, font_size: f32) -> Option<CachedRender> {
    cached_latex_at(
        latex,
        foreground,
        font_size * INLINE_LATEX_SCALE,
        INLINE_LATEX_DPR,
    )
}

/// Render and cache one formula. The render size participates in the key so a
/// display formula and an inline formula with the same source (and color) do
/// not share a raster that is the wrong size.
fn cached_latex_at(
    latex: &str,
    foreground: Hsla,
    font_size: f32,
    dpr: f32,
) -> Option<CachedRender> {
    let key = (
        latex.trim().to_string(),
        color_key(foreground),
        font_size.to_bits(),
    );
    if let Some(cached) = LATEX_CACHE.lock().unwrap().get(&key) {
        return cached.clone();
    }
    let rendered = ratex_gpui::render::render_latex(latex.trim(), font_size, dpr, foreground)
        .map(|rendered| (rendered.image, rendered.width, rendered.height));
    let mut cache = LATEX_CACHE.lock().unwrap();
    if cache.len() > 512 {
        cache.clear();
    }
    cache.insert(key, rendered.clone());
    rendered
}

fn cached_mermaid(svg_text: &str) -> Option<CachedRender> {
    let mut hasher = DefaultHasher::new();
    svg_text.hash(&mut hasher);
    let key = hasher.finish();
    if let Some(cached) = MERMAID_CACHE.lock().unwrap().get(&key) {
        return cached.clone();
    }
    let rendered = rasterize_mermaid(svg_text);
    let mut cache = MERMAID_CACHE.lock().unwrap();
    if cache.len() > 256 {
        cache.clear();
    }
    cache.insert(key, rendered.clone());
    rendered
}

/// Rasterizes a Mermaid SVG into a GPUI image.
///
/// GPUI's `svg()` element paints a tinted alpha mask and did not render these
/// multi-element documents reliably, so Mermaid goes through resvg directly.
fn rasterize_mermaid(svg_text: &str) -> Option<(std::sync::Arc<RenderImage>, f32, f32)> {
    use std::sync::{Arc, LazyLock};

    static FONT_DB: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut database = usvg::fontdb::Database::new();
        database.load_system_fonts();
        Arc::new(database)
    });

    let options = usvg::Options {
        fontdb: FONT_DB.clone(),
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(svg_text, &options).ok()?;
    let size = tree.size();
    let logical_width = size.width();
    let logical_height = size.height();
    if logical_width <= 0.0 || logical_height <= 0.0 {
        return None;
    }

    let display_scale = (760.0 / logical_width).min(1.0);
    let raster_scale = display_scale * 2.0;
    let width = (logical_width * raster_scale).ceil() as u32;
    let height = (logical_height * raster_scale).ceil() as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(raster_scale, raster_scale),
        &mut pixmap.as_mut(),
    );

    // tiny-skia gives premultiplied RGBA; RenderImage wants straight BGRA.
    let mut bytes = pixmap.take();
    for pixel in bytes.as_chunks_mut::<4>().0 {
        let alpha = pixel[3];
        let (red, green, blue) = if alpha == 0 {
            (0, 0, 0)
        } else {
            let alpha = alpha as u32;
            (
                ((pixel[0] as u32 * 255) / alpha).min(255) as u8,
                ((pixel[1] as u32 * 255) / alpha).min(255) as u8,
                ((pixel[2] as u32 * 255) / alpha).min(255) as u8,
            )
        };
        pixel[0] = blue;
        pixel[1] = green;
        pixel[2] = red;
    }

    let buffer = image::RgbaImage::from_raw(width, height, bytes)?;
    let frame = image::Frame::new(buffer);
    Some((
        Arc::new(RenderImage::new(vec![frame])),
        logical_width * display_scale,
        logical_height * display_scale,
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        ContentSegment, MarkdownBlock, inline_math_formula, normalize_inline_math, render_mermaid,
        split_content_segments, split_scrollable_blocks,
    };

    #[test]
    fn mermaid_renders_svg_with_chinese_labels() {
        let svg = render_mermaid("flowchart TD\n  A[开始] --> B[结束]\n").expect("mermaid render");
        assert!(svg.starts_with("<svg"), "{svg}");
        assert!(svg.contains("开始"), "CJK label missing from SVG");
    }

    #[test]
    fn mermaid_svg_uses_platform_cjk_stack() {
        let svg = render_mermaid("flowchart TD\n  A[开始] --> B[结束]\n").expect("mermaid render");
        let expected = if cfg!(target_os = "macos") {
            "PingFang SC"
        } else if cfg!(target_os = "windows") {
            "Microsoft YaHei UI"
        } else {
            "Noto Sans CJK SC"
        };
        assert!(svg.contains(expected), "{svg}");
    }

    fn kinds(markdown: &str) -> Vec<(&'static str, String)> {
        split_scrollable_blocks(markdown)
            .into_iter()
            .map(|block| match block {
                MarkdownBlock::Prose(text) => ("prose", text),
                MarkdownBlock::Scrollable(text) => ("scroll", text),
            })
            .collect()
    }

    fn segment_kinds(content: &str) -> Vec<(&'static str, String)> {
        split_content_segments(content)
            .into_iter()
            .map(|segment| match segment {
                ContentSegment::Markdown(text) => ("markdown", text),
                ContentSegment::Latex(text) => ("latex", text),
                ContentSegment::Mermaid(text) => ("mermaid", text),
            })
            .collect()
    }

    #[test]
    fn prose_only_is_one_block() {
        let blocks = kinds("hello\n\nworld");
        assert_eq!(blocks, vec![("prose", "hello\n\nworld".to_string())]);
    }

    #[test]
    fn fenced_code_is_split_out() {
        let blocks = kinds("before\n```rust\nlet x = 1;\n```\nafter");
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0], ("prose", "before".to_string()));
        assert_eq!(
            blocks[1],
            ("scroll", "```rust\nlet x = 1;\n```\n".to_string())
        );
        assert_eq!(blocks[2], ("prose", "after".to_string()));
    }

    #[test]
    fn empty_fence_is_split_out() {
        let blocks = kinds("```\n```");
        assert_eq!(blocks, vec![("scroll", "```\n```\n".to_string())]);
    }

    #[test]
    fn unclosed_fence_swallows_the_rest() {
        let blocks = kinds("```\nlet x = 1;");
        assert_eq!(blocks, vec![("scroll", "```\nlet x = 1;\n".to_string())]);
    }

    #[test]
    fn table_is_split_out() {
        let blocks = kinds("text\n| a | b |\n| - | - |\n| 1 | 2 |\nend");
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0], ("prose", "text".to_string()));
        assert_eq!(
            blocks[1],
            ("scroll", "| a | b |\n| - | - |\n| 1 | 2 |\n".to_string())
        );
        assert_eq!(blocks[2], ("prose", "end".to_string()));
    }

    #[test]
    fn pipes_inside_a_fence_do_not_start_a_table() {
        let blocks = kinds("```\n| a | b |\n| c | d |\n```");
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].0, "scroll");
    }

    #[test]
    fn a_stray_pipe_line_stays_in_prose() {
        let blocks = kinds("line one\n| not a table\nline three");
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].0, "prose");
        assert!(blocks[0].1.contains("| not a table"));
        assert!(blocks[0].1.contains("line three"));
    }

    #[test]
    fn basic_dollar_math_is_claimed() {
        assert_eq!(inline_math_formula("$x$", None), Some("x"));
        assert_eq!(inline_math_formula("$x^2 + y_1$", None), Some("x^2 + y_1"));
        assert_eq!(
            inline_math_formula("$\\frac{a}{b}$", None),
            Some("\\frac{a}{b}")
        );
        // A following letter or punctuation does not block a formula.
        assert_eq!(inline_math_formula("$x$", Some(' ')), Some("x"));
        assert_eq!(inline_math_formula("$x$", Some('.')), Some("x"));
    }

    #[test]
    fn paren_math_is_normalized_to_dollars() {
        assert_eq!(normalize_inline_math("a \\(x\\) b"), "a $x$ b");
        assert_eq!(
            normalize_inline_math("\\(\\frac{a}{b}\\)"),
            "$\\frac{a}{b}$"
        );
        assert_eq!(normalize_inline_math("中文\\(x\\)中文"), "中文$x$中文");
    }

    #[test]
    fn currency_is_not_math() {
        // No closing dollar at all.
        assert_eq!(inline_math_formula("$5", None), None);
        assert_eq!(inline_math_formula("$10.00", None), None);
        assert_eq!(inline_math_formula("US$5", None), None);
        assert_eq!(inline_math_formula("$ 5", None), None);
        // A second dollar within the line is not a matching pair.
        assert_eq!(inline_math_formula("$5 and $", None), None);
        assert_eq!(inline_math_formula("$5-$", None), None);
        assert_eq!(inline_math_formula("$5+$", None), None);
        // Both delimiters present, but the content is a bare amount.
        assert_eq!(inline_math_formula("$5$", None), None);
        assert_eq!(inline_math_formula("$10.00$", None), None);
        // A digit immediately after the close (`$5$10`).
        assert_eq!(inline_math_formula("$5$", Some('1')), None);
    }

    #[test]
    fn display_math_is_not_claimed_inline() {
        assert_eq!(inline_math_formula("$$x$$", None), None);
        assert_eq!(inline_math_formula("$$\\frac{a}{b}$$", None), None);
    }

    #[test]
    fn unmatched_or_multiline_delimiters_stay_text() {
        assert_eq!(inline_math_formula("$x", None), None);
        assert_eq!(inline_math_formula("x$", None), None);
        assert_eq!(inline_math_formula("$x\ny$", None), None);
        assert_eq!(normalize_inline_math("a \\(x b"), "a \\(x b");
        assert_eq!(normalize_inline_math("a \\(x$ b"), "a \\(x$ b");
    }

    #[test]
    fn paren_math_respects_escapes_and_inline_code() {
        // An escaped backslash makes `\(` literal, not a math opener.
        assert_eq!(normalize_inline_math("a \\\\(x\\\\) b"), "a \\\\(x\\\\) b");
        // Inline code is left byte-for-byte alone.
        assert_eq!(normalize_inline_math("`\\(x\\)`"), "`\\(x\\)`");
    }

    #[test]
    fn paren_math_inside_fenced_code_is_untouched() {
        let fenced = "```\n\\(x\\)\n```";
        assert_eq!(normalize_inline_math(fenced), fenced);
        let tildes = "~~~text\n\\(x\\)\n~~~";
        assert_eq!(normalize_inline_math(tildes), tildes);
    }

    #[test]
    fn a_bare_numeric_paren_formula_is_not_rewritten() {
        // `\(5\)` would become `$5$`, which the dollar rules reject as
        // currency, so it keeps its literal source instead of half-rendering.
        assert_eq!(normalize_inline_math("cost \\(5\\)"), "cost \\(5\\)");
    }

    #[test]
    fn dollar_math_inside_a_code_fence_stays_in_markdown() {
        let segments = segment_kinds("```\n$x$\n```");
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].0, "markdown");
        assert!(segments[0].1.contains("$x$"));
    }

    #[test]
    fn display_math_still_becomes_a_latex_segment() {
        let segments = segment_kinds("before\n$$x$$\nafter");
        assert_eq!(segments.len(), 3);
        assert_eq!(segments[0], ("markdown", "before".to_string()));
        assert_eq!(segments[1], ("latex", "x".to_string()));
        assert_eq!(segments[2], ("markdown", "after".to_string()));
    }

    #[test]
    fn display_math_can_span_lines() {
        let segments = segment_kinds("$$\na + b\n$$");
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].0, "latex");
        assert!(segments[0].1.contains("a + b"));
    }
}

#[cfg(test)]
mod highlight_tests {
    use super::highlight_ranges;

    #[test]
    fn highlights_are_case_insensitive() {
        assert_eq!(highlight_ranges("Hello HELLO", "hello"), vec![0..5, 6..11]);
    }

    #[test]
    fn highlights_use_byte_ranges_for_cjk() {
        assert_eq!(
            highlight_ranges("你好，世界，世界", "世界"),
            vec![9..15, 18..24]
        );
    }

    #[test]
    fn highlights_count_emoji_bytes() {
        assert_eq!(highlight_ranges("😀你好😀", "你好"), vec![4..10]);
    }

    #[test]
    fn empty_query_has_no_ranges() {
        assert!(highlight_ranges("anything", "").is_empty());
    }
}
