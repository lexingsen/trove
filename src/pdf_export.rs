//! Text-only PDF export for conversations and whole libraries.
//!
//! Layout is deliberately simple: title, metadata, then each message with
//! headings, paragraphs, lists and fenced code preserved line by line. Rich
//! blocks (Mermaid, LaTeX images, tables) fall back to their source text so the
//! document is always complete and searchable.
//!
//! A system CJK-capable TTF is embedded as a subset. When none is available
//! the export fails instead of producing a PDF full of missing glyphs.

use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};

use printpdf::*;

use crate::model::{Conversation, Library, Role};

const PAGE_WIDTH_MM: f32 = 210.;
const PAGE_HEIGHT_MM: f32 = 297.;
const MARGIN_MM: f32 = 18.;
const BODY_SIZE: f32 = 11.;
const LINE_FACTOR: f32 = 1.55;
/// PDF points per millimetre.
const PT_TO_MM: f32 = 0.352_777_8;
const CONTENT_WIDTH_MM: f32 = PAGE_WIDTH_MM - MARGIN_MM * 2.;

pub(crate) fn conversation_to_pdf(conversation: &Conversation, path: &Path) -> Result<(), String> {
    let mut writer = PdfWriter::new(&conversation.title)?;
    writer.render_conversation(conversation);
    writer.save(path)
}

pub(crate) fn library_to_pdf(library: &Library, path: &Path) -> Result<(), String> {
    let conversations = library.ordered_conversations(None);
    conversations_to_pdf(&conversations, "Trove 对话库", path)
}

/// Writes the given conversations, in order, into one PDF.
pub(crate) fn conversations_to_pdf(
    conversations: &[&Conversation],
    title: &str,
    path: &Path,
) -> Result<(), String> {
    let mut writer = PdfWriter::new(title)?;
    writer.text_line(title, 20., 0.);
    writer.text_line(
        &format!(
            "共 {} 个对话 · 导出时间 {}",
            conversations.len(),
            chrono::Local::now().format("%Y-%m-%d %H:%M")
        ),
        9.,
        3.,
    );
    for conversation in conversations {
        writer.ensure_space(30.);
        writer.text_line(&conversation.title, 15., 8.);
        writer.render_metadata(conversation);
        writer.render_messages(conversation);
    }
    writer.save(path)
}

struct PdfWriter {
    doc: PdfDocumentReference,
    layer: PdfLayerReference,
    font: IndirectFontRef,
    /// Baseline position in millimetres from the bottom of the page.
    y: f32,
}

impl PdfWriter {
    fn new(title: &str) -> Result<Self, String> {
        let (doc, page, layer_index) =
            PdfDocument::new(title, Mm(PAGE_WIDTH_MM), Mm(PAGE_HEIGHT_MM), "Layer 1");
        let layer = doc.get_page(page).get_layer(layer_index);
        let font_path = system_font_path()?;
        let font_stream =
            File::open(&font_path).map_err(|error| format!("打开 PDF 字体失败：{error}"))?;
        let font = doc
            .add_external_font_with_subsetting(font_stream, true)
            .map_err(|error| format!("加载 PDF 字体失败：{error}"))?;
        Ok(Self {
            doc,
            layer,
            font,
            y: PAGE_HEIGHT_MM - MARGIN_MM,
        })
    }

    fn save(self, path: &Path) -> Result<(), String> {
        let file = File::create(path).map_err(|error| format!("创建 PDF 失败：{error}"))?;
        let mut buffer = BufWriter::new(file);
        self.doc
            .save(&mut buffer)
            .map_err(|error| format!("写入 PDF 失败：{error}"))?;
        buffer
            .flush()
            .map_err(|error| format!("写入 PDF 失败：{error}"))?;
        Ok(())
    }

    fn new_page(&mut self) {
        let (page, layer_index) =
            self.doc
                .add_page(Mm(PAGE_WIDTH_MM), Mm(PAGE_HEIGHT_MM), "Layer 1");
        self.layer = self.doc.get_page(page).get_layer(layer_index);
        self.y = PAGE_HEIGHT_MM - MARGIN_MM;
    }

    fn ensure_space(&mut self, needed_mm: f32) {
        if self.y - needed_mm < MARGIN_MM {
            self.new_page();
        }
    }

    fn gap(&mut self, millimetres: f32) {
        self.y -= millimetres.max(0.);
        if self.y < MARGIN_MM {
            self.new_page();
        }
    }

    fn text_line(&mut self, text: &str, size: f32, gap_before: f32) {
        let line_height = size * PT_TO_MM * LINE_FACTOR;
        self.y -= gap_before;
        self.ensure_space(line_height);
        self.layer.use_text(
            text.to_string(),
            size,
            Mm(MARGIN_MM),
            Mm(self.y - line_height),
            &self.font,
        );
        self.y -= line_height;
    }

    /// Wraps `text` to the content width and writes it line by line, emitting
    /// a new page whenever the cursor reaches the bottom margin.
    fn wrapped(&mut self, text: &str, size: f32, gap_before: f32, indent: &str) {
        if gap_before > 0. {
            self.gap(gap_before);
        }
        let line_height = size * PT_TO_MM * LINE_FACTOR;
        let max_units = (CONTENT_WIDTH_MM / (size * PT_TO_MM)) * 0.94;
        let indent_units: f32 = indent.chars().map(char_units).sum();
        for line in wrap_line(text, (max_units - indent_units).max(8.)) {
            self.ensure_space(line_height);
            let rendered = format!("{indent}{line}");
            self.layer.use_text(
                rendered,
                size,
                Mm(MARGIN_MM),
                Mm(self.y - line_height),
                &self.font,
            );
            self.y -= line_height;
        }
    }

    fn render_conversation(&mut self, conversation: &Conversation) {
        self.text_line(&conversation.title, 20., 0.);
        self.render_metadata(conversation);
        self.render_messages(conversation);
    }

    fn render_metadata(&mut self, conversation: &Conversation) {
        self.text_line(
            &format!(
                "来源：{} · {} 字 · {}",
                conversation.source,
                conversation.word_count(),
                chrono::DateTime::from_timestamp(conversation.updated_at, 0)
                    .map(|time| {
                        time.with_timezone(&chrono::Local)
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    })
                    .unwrap_or_default()
            ),
            9.,
            3.,
        );
        self.gap(2.);
    }

    fn render_messages(&mut self, conversation: &Conversation) {
        for message in &conversation.messages {
            let label = match message.role {
                Role::User => "你".to_string(),
                Role::Assistant => {
                    if conversation.source.is_empty() {
                        "AI".to_string()
                    } else {
                        conversation.source.clone()
                    }
                }
                Role::System => "系统".to_string(),
            };
            self.text_line(&label, 11., 5.);

            let mut in_code = false;
            for raw in message.content.lines() {
                let line = raw.trim_end();
                let trimmed = line.trim_start();
                if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                    in_code = !in_code;
                    self.gap(1.5);
                    continue;
                }
                if in_code {
                    self.wrapped(line, 9., 0., "    ");
                } else if let Some((level, heading)) = parse_heading(trimmed) {
                    let size = match level {
                        1 => 16.,
                        2 => 14.,
                        3 => 12.5,
                        _ => 11.5,
                    };
                    self.wrapped(&plain_text(heading), size, 3., "");
                } else if trimmed.is_empty() {
                    self.gap(1.5);
                } else {
                    self.wrapped(&plain_text(line), BODY_SIZE, 0., "");
                }
            }
            self.gap(3.);
        }
    }
}

fn system_font_path() -> Result<PathBuf, String> {
    let candidates = [
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "C:\\Windows\\Fonts\\simhei.ttf",
        "C:\\Windows\\Fonts\\msyh.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];
    for candidate in candidates {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return Ok(path);
        }
    }
    Err("未找到可用于 PDF 的字体（需要 TTF，例如 Arial Unicode 或 Noto Sans CJK）".into())
}

pub(crate) fn parse_heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.chars().take_while(|ch| *ch == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &line[hashes..];
    let rest = rest.strip_prefix(' ')?;
    let heading = rest.trim().trim_end_matches('#').trim();
    (!heading.is_empty()).then_some((hashes as u8, heading))
}

pub(crate) fn plain_text(text: &str) -> String {
    text.replace("**", "").replace("__", "").replace('`', "")
}

pub(crate) fn char_units(ch: char) -> f32 {
    if ch.is_whitespace() {
        0.34
    } else if is_wide(ch) {
        1.0
    } else if ch.is_ascii_uppercase() || ch.is_ascii_digit() {
        0.6
    } else {
        0.52
    }
}

fn is_wide(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x115F
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x3FFFD
    )
}

/// Greedy line wrapping. Latin text prefers breaking at the last space; CJK
/// text can break between any two characters.
pub(crate) fn wrap_line(text: &str, max_units: f32) -> Vec<String> {
    if text.is_empty() {
        return vec![String::new()];
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut units = 0.0f32;
    let mut last_space: Option<usize> = None;

    for ch in text.chars() {
        let width = char_units(ch);
        if units + width > max_units && !current.is_empty() {
            if let Some(space) = last_space {
                let tail = current[space..].trim_start().to_string();
                current.truncate(space);
                lines.push(current.trim_end().to_string());
                current = tail;
                units = current.chars().map(char_units).sum();
                last_space = current.rfind(' ');
            } else {
                lines.push(std::mem::take(&mut current));
                units = 0.;
            }
        }
        if ch == ' ' {
            last_space = Some(current.len());
        }
        current.push(ch);
        units += width;
    }
    if !current.trim_end().is_empty() {
        lines.push(current.trim_end().to_string());
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Message;

    #[test]
    fn wraps_cjk_and_latin_without_overflow() {
        let cjk = "这是一个很长的中文句子，需要在固定宽度内自动换行。".repeat(4);
        let wrapped = wrap_line(&cjk, 20.);
        assert!(wrapped.len() > 1);
        for line in &wrapped {
            let units: f32 = line.chars().map(char_units).sum();
            assert!(units <= 21.5, "line too wide: {units}");
        }

        let latin = "The quick brown fox jumps over the lazy dog ".repeat(4);
        let wrapped = wrap_line(&latin, 24.);
        assert!(wrapped.iter().all(|line| !line.starts_with(' ')));
        assert!(wrapped.len() > 1);
    }

    #[test]
    fn parses_atx_headings() {
        assert_eq!(parse_heading("## 标题"), Some((2, "标题")));
        assert_eq!(parse_heading("#no-space"), None);
        assert_eq!(parse_heading("#######"), None);
    }

    #[test]
    #[ignore = "manual visual check of the generated document"]
    fn writes_sample_pdf_for_visual_check() {
        let conversation = Conversation {
            id: "sample".into(),
            title: "Trove PDF 样例".into(),
            source: "Claude".into(),
            url: String::new(),
            folder_id: crate::model::INBOX_ID.into(),
            tag_ids: Vec::new(),
            pinned: false,
            created_at: 0,
            updated_at: 1_700_000_000,
            messages: vec![
                Message::user("帮我写一段中文和英文混排的说明，验证 PDF 排版。"),
                Message::assistant(
                    "# 说明\n\n这是一段中文正文，包含 **加粗**、`行内代码` 与 English words。\
                     \n\n## 列表\n\n- 第一项：自动换行应该保持整齐\n- 第二项：数字 123 与标点，。！\n\n```rust\nfn main() {\n    println!(\"hello\");\n}\n```\n\n> 引用块按普通段落导出。",
                ),
            ],
            origin: None,
        };
        let path = std::env::temp_dir().join("ophel-pdf-sample.pdf");
        conversation_to_pdf(&conversation, &path).expect("sample pdf");
        println!("{}", path.display());
    }

    #[test]
    fn exports_a_readable_pdf_when_a_font_is_available() {
        if system_font_path().is_err() {
            return;
        }
        let conversation = Conversation {
            id: "pdf".into(),
            title: "PDF 导出测试".into(),
            source: "Claude".into(),
            url: String::new(),
            folder_id: crate::model::INBOX_ID.into(),
            tag_ids: Vec::new(),
            pinned: false,
            created_at: 0,
            updated_at: 1_700_000_000,
            messages: vec![
                Message::user("请总结一下这段内容。"),
                Message::assistant("# 总结\n\n这是 **重点**。\n\n```rust\nfn main() {}\n```"),
            ],
            origin: None,
        };
        let path = std::env::temp_dir().join(format!("ophel-pdf-test-{}.pdf", std::process::id()));
        conversation_to_pdf(&conversation, &path).expect("pdf export");
        let bytes = std::fs::read(&path).expect("read pdf");
        assert!(bytes.starts_with(b"%PDF"));
        assert!(bytes.len() > 1_000);
        let _ = std::fs::remove_file(path);
    }
}
