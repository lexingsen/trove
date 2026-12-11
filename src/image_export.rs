//! Long-image (PNG) export.
//!
//! The conversation is laid out as a single tall SVG with consistent padding
//! and typographic hierarchy, then rasterized with resvg using system fonts.
//! Markdown syntax is flattened to readable text; fenced code keeps its line
//! structure in a smaller face. Very long conversations are cut at a fixed
//! height so rasterization cannot exhaust memory.

use std::path::Path;
use std::sync::{Arc, LazyLock};

use crate::model::{Conversation, Role};
use crate::pdf_export::{parse_heading, plain_text, wrap_line};

const WIDTH: f32 = 900.;
const PADDING: f32 = 48.;
const MAX_HEIGHT: f32 = 14_000.;
const BODY_SIZE: f32 = 16.;
const TITLE_COLOR: &str = "#0f172a";
const BODY_COLOR: &str = "#1e293b";
const MUTED_COLOR: &str = "#64748b";
const CODE_COLOR: &str = "#334155";
fn font_family() -> &'static str {
    if cfg!(target_os = "macos") {
        "PingFang SC,Hiragino Sans GB,Arial Unicode MS,sans-serif"
    } else if cfg!(target_os = "windows") {
        "Microsoft YaHei,SimHei,Segoe UI,Arial,sans-serif"
    } else {
        "Noto Sans CJK SC,DejaVu Sans,sans-serif"
    }
}

pub(crate) fn conversation_to_long_image(
    conversation: &Conversation,
    path: &Path,
) -> Result<(u32, u32), String> {
    let svg = build_svg(conversation);
    rasterize(&svg, path)
}

fn build_svg(conversation: &Conversation) -> String {
    let mut canvas = Canvas::default();
    canvas.push_wrapped(&conversation.title, 30., true, TITLE_COLOR, 0.);
    canvas.push_wrapped(
        &format!(
            "{} · {} 字 · {}",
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
        13.,
        false,
        MUTED_COLOR,
        6.,
    );

    'messages: for message in &conversation.messages {
        if canvas.truncated {
            break;
        }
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
        canvas.push_wrapped(&label, 14., true, MUTED_COLOR, 22.);

        let mut in_code = false;
        for raw in message.content.lines() {
            if canvas.truncated {
                break 'messages;
            }
            let line = raw.trim_end();
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                in_code = !in_code;
                canvas.gap(6.);
                continue;
            }
            if in_code {
                canvas.push_wrapped(line, 13.5, false, CODE_COLOR, 0.);
            } else if let Some((level, heading)) = parse_heading(trimmed) {
                let size = match level {
                    1 => 24.,
                    2 => 20.,
                    3 => 18.,
                    _ => 16.,
                };
                canvas.push_wrapped(&plain_text(heading), size, true, TITLE_COLOR, 12.);
            } else if trimmed.is_empty() {
                canvas.gap(8.);
            } else {
                canvas.push_wrapped(&plain_text(line), BODY_SIZE, false, BODY_COLOR, 0.);
            }
        }
        canvas.gap(18.);
    }

    let height = (canvas.y + PADDING).clamp(PADDING * 2., MAX_HEIGHT);
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{height}\">\
         <rect width=\"100%\" height=\"100%\" fill=\"#f7f8fa\"/>\
         {}</svg>",
        canvas.elements
    )
}

#[derive(Default)]
struct Canvas {
    y: f32,
    elements: String,
    truncated: bool,
}

impl Canvas {
    fn gap(&mut self, millimetres: f32) {
        self.y += millimetres.max(0.);
        if self.y + PADDING > MAX_HEIGHT {
            self.truncated = true;
        }
    }

    fn push_line(&mut self, text: &str, size: f32, bold: bool, color: &str) -> bool {
        let baseline = self.y + size;
        if baseline + PADDING > MAX_HEIGHT {
            self.truncated = true;
            return false;
        }
        let weight = if bold { " font-weight=\"600\"" } else { "" };
        let font = font_family();
        self.elements.push_str(&format!(
            "<text x=\"{PADDING}\" y=\"{baseline:.1}\" font-family=\"{font}\" \
             font-size=\"{size:.1}\" fill=\"{color}\" xml:space=\"preserve\"{weight}>{}</text>",
            escape_xml(text)
        ));
        self.y += size * 1.55;
        true
    }

    fn push_wrapped(&mut self, text: &str, size: f32, bold: bool, color: &str, gap_before: f32) {
        self.gap(gap_before);
        let max_units = ((WIDTH - PADDING * 2.) / size) * 0.94;
        for line in wrap_line(text, max_units.max(8.)) {
            if !self.push_line(&line, size, bold, color) {
                break;
            }
        }
    }
}

fn escape_xml(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn rasterize(svg: &str, path: &Path) -> Result<(u32, u32), String> {
    static FONT_DB: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut database = usvg::fontdb::Database::new();
        database.load_system_fonts();
        Arc::new(database)
    });

    let options = usvg::Options {
        fontdb: FONT_DB.clone(),
        ..Default::default()
    };
    let tree =
        usvg::Tree::from_str(svg, &options).map_err(|error| format!("生成长图失败：{error}"))?;
    let size = tree.size();
    let width = size.width().ceil().max(1.) as u32;
    let height = size.height().ceil().max(1.) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| "生成长图失败：图片尺寸无效".to_string())?;
    pixmap.fill(resvg::tiny_skia::Color::from_rgba8(247, 248, 250, 255));
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );

    let bytes = pixmap.take();
    image::save_buffer(path, &bytes, width, height, image::ColorType::Rgba8)
        .map_err(|error| format!("保存长图失败：{error}"))?;
    Ok((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Message;

    #[test]
    fn font_family_covers_platform_cjk() {
        let expected = if cfg!(target_os = "macos") {
            "PingFang SC"
        } else if cfg!(target_os = "windows") {
            "Microsoft YaHei"
        } else {
            "Noto Sans CJK SC"
        };
        assert!(font_family().contains(expected), "{}", font_family());
    }

    fn sample() -> Conversation {
        Conversation {
            id: "image".into(),
            title: "长图导出测试".into(),
            source: "Claude".into(),
            url: String::new(),
            folder_id: crate::model::INBOX_ID.into(),
            tag_ids: Vec::new(),
            pinned: false,
            created_at: 0,
            updated_at: 1_700_000_000,
            messages: vec![
                Message::user("请总结。"),
                Message::assistant(
                    "# 总结\n\n这是一段较长中文正文，用来检查长图里的自动换行、行距和标题层级是否正常。Mixed English words should wrap at spaces.\n\n## 第二层标题\n\n- 列表第一项\n- 列表第二项\n\n```rust\nfn main() {\n    println!(\"hello\");\n}\n```",
                ),
            ],
            origin: None,
        }
    }

    #[test]
    fn escapes_xml_metacharacters() {
        assert_eq!(
            escape_xml("<tag> & \"quoted\""),
            "&lt;tag&gt; &amp; &quot;quoted&quot;"
        );
    }

    #[test]
    #[ignore = "manual visual check of the generated image"]
    fn writes_sample_long_image_for_visual_check() {
        let path = std::env::temp_dir().join("ophel-long-image-sample.png");
        let (width, height) = conversation_to_long_image(&sample(), &path).expect("sample image");
        println!("{}x{} {}", width, height, path.display());
    }

    #[test]
    fn renders_a_png_with_expected_width() {
        let path =
            std::env::temp_dir().join(format!("ophel-long-image-test-{}.png", std::process::id()));
        let (width, height) = conversation_to_long_image(&sample(), &path).expect("long image");
        assert_eq!(width, WIDTH as u32);
        assert!(height > 200);

        let image = image::open(&path).expect("open png");
        assert_eq!(image.width(), width);
        assert_eq!(image.height(), height);
        let _ = std::fs::remove_file(path);
    }
}
