//! HTML / batch export helpers.
//!
//! The UI hands a [`Library`] or a single [`Conversation`] to these helpers and
//! writes the returned string to a file. Everything is produced locally: the
//! documents are self-contained (inline CSS, no scripts, no external assets),
//! and conversation text is escaped before it reaches the output, so raw HTML
//! in a message is always shown as text.

// These helpers are wired into the UI in a follow-up change; until then the
// module is an intentionally unused API surface inside the binary.
#![allow(dead_code)]

use crate::model::{Conversation, Library, Message, Role};

/// Minimal, light, readable stylesheet shared by every exported document.
const EXPORT_CSS: &str = r#"
:root { color-scheme: light; }
* { box-sizing: border-box; }
body {
  margin: 0;
  padding: 40px 20px;
  background: #f6f7f9;
  color: #1f2328;
  font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC",
    "Hiragino Sans GB", "Microsoft YaHei", sans-serif;
  font-size: 16px;
  line-height: 1.65;
}
main { max-width: 820px; margin: 0 auto; }
h1, h2, h3, h4, h5, h6 { margin: 1.4em 0 0.6em; line-height: 1.3; }
h1 { margin-top: 0; font-size: 1.9em; }
h2 { font-size: 1.45em; }
h3 { font-size: 1.2em; }
p { margin: 0.8em 0; }
a { color: #0969da; text-decoration: none; }
a:hover { text-decoration: underline; }
ul, ol { margin: 0.8em 0; padding-left: 1.6em; }
li { margin: 0.25em 0; }
blockquote {
  margin: 1em 0;
  padding: 0.2em 1em;
  border-left: 4px solid #d0d7de;
  background: #ffffff;
  color: #59636e;
}
pre {
  margin: 1em 0;
  padding: 14px 16px;
  overflow-x: auto;
  background: #1f2328;
  color: #e6edf3;
  border-radius: 8px;
}
pre code {
  padding: 0;
  background: none;
  color: inherit;
  font-size: 0.9em;
}
code {
  padding: 0.15em 0.35em;
  background: #eceff3;
  border-radius: 4px;
  font-family: "SFMono-Regular", Consolas, "Liberation Mono", Menlo, monospace;
  font-size: 0.92em;
}
.conversation-header {
  margin-bottom: 28px;
  padding-bottom: 18px;
  border-bottom: 1px solid #d8dee4;
}
.meta { margin: 0.35em 0; color: #59636e; font-size: 0.9em; }
.sep { margin: 0 0.5em; }
.message {
  margin: 0 0 22px;
  padding: 18px 20px;
  background: #ffffff;
  border: 1px solid #e2e6ea;
  border-radius: 10px;
}
.message.user { border-left: 4px solid #0969da; }
.message.assistant { border-left: 4px solid #2da44e; }
.message.system { border-left: 4px solid #bf8700; }
.message .role {
  margin: 0 0 8px;
  color: #59636e;
  font-size: 0.85em;
  font-weight: 600;
}
.message .content > :first-child { margin-top: 0; }
.message .content > :last-child { margin-bottom: 0; }
.library-header { margin-bottom: 28px; }
.toc {
  margin: 0 0 36px;
  padding: 18px 24px;
  background: #ffffff;
  border: 1px solid #e2e6ea;
  border-radius: 10px;
}
.toc h2 { margin-top: 0; }
.toc ol { margin-bottom: 0; }
.library .conversation { margin-bottom: 48px; }
.library .conversation + .conversation {
  padding-top: 28px;
  border-top: 1px solid #d8dee4;
}
@media (max-width: 640px) {
  body { padding: 24px 14px; }
  .message { padding: 14px; }
}
"#;

// ==================== Public API ====================

/// Renders one conversation as a standalone HTML5 document.
pub(crate) fn conversation_to_html(conversation: &Conversation) -> String {
    let mut body = String::new();
    body.push_str("<main>\n");
    body.push_str(&conversation_article_html(conversation, None));
    body.push_str("</main>\n");
    html_document(&conversation.title, &body)
}

/// Renders a whole library as one document: a table of contents followed by
/// every conversation. Conversations share the page, so their anchors are
/// positional (`conversation-0`, `conversation-1`, ...) and always unique.
pub(crate) fn library_to_html(library: &Library) -> String {
    let count = library.conversations.len();
    let mut body = String::new();
    body.push_str("<main class=\"library\">\n");
    body.push_str("<header class=\"library-header\">\n<h1>对话库</h1>\n");
    body.push_str(&format!("<p class=\"meta\">共 {count} 个对话</p>\n"));
    body.push_str("</header>\n");

    body.push_str("<nav class=\"toc\">\n<h2>目录</h2>\n<ol>\n");
    for (index, conversation) in library.conversations.iter().enumerate() {
        let anchor = conversation_anchor(index);
        let title = escape_html(&conversation.title);
        body.push_str(&format!("<li><a href=\"#{anchor}\">{title}</a></li>\n"));
    }
    body.push_str("</ol>\n</nav>\n");

    for (index, conversation) in library.conversations.iter().enumerate() {
        let anchor = conversation_anchor(index);
        body.push_str(&conversation_article_html(conversation, Some(&anchor)));
    }
    body.push_str("</main>\n");

    html_document("对话库", &body)
}

/// Concatenates selected conversations as Markdown, in library order.
///
/// Every fragment starts with `# {title}` plus the same metadata block the
/// app's single-conversation export uses; fragments are separated by
/// `\n\n---\n\n`. Ids that are not present in the library are ignored.
pub(crate) fn batch_markdown(library: &Library, ids: &[String]) -> String {
    let fragments: Vec<String> = library
        .conversations
        .iter()
        .filter(|conversation| ids.contains(&conversation.id))
        .map(conversation_markdown)
        .collect();
    fragments.join("\n\n---\n\n")
}

/// Writes one Markdown file per selected conversation into a zip archive.
///
/// File names come from conversation titles; duplicate or empty names get a
/// numeric suffix, and unsafe path characters are replaced. Returns how many
/// files were written.
pub(crate) fn batch_zip(
    library: &Library,
    ids: &[String],
    path: &std::path::Path,
) -> Result<usize, String> {
    use std::io::Write as _;

    let file = std::fs::File::create(path).map_err(|error| format!("创建压缩包失败：{error}"))?;
    let mut archive = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o644);

    let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut written = 0usize;
    for conversation in library
        .conversations
        .iter()
        .filter(|conversation| ids.contains(&conversation.id))
    {
        let base = file_stem(&conversation.title);
        let mut name = format!("{base}.md");
        let mut suffix = 2usize;
        while !used.insert(name.clone()) {
            name = format!("{base} ({suffix}).md");
            suffix += 1;
        }
        archive
            .start_file(name, options)
            .map_err(|error| format!("写入压缩包失败：{error}"))?;
        archive
            .write_all(conversation_markdown(conversation).as_bytes())
            .map_err(|error| format!("写入压缩包失败：{error}"))?;
        written += 1;
    }
    archive
        .finish()
        .map_err(|error| format!("完成压缩包失败：{error}"))?;
    Ok(written)
}

fn file_stem(title: &str) -> String {
    let cleaned: String = title
        .trim()
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' | '\t' => '-',
            _ => ch,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    let truncated: String = trimmed.chars().take(80).collect();
    if truncated.is_empty() {
        "conversation".to_string()
    } else {
        truncated
    }
}

// ==================== Document assembly ====================

fn html_document(title: &str, body: &str) -> String {
    let title = escape_html(title);
    format!(
        "<!DOCTYPE html>\n\
         <html lang=\"zh-CN\">\n\
         <head>\n\
         <meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{title}</title>\n\
         <style>{EXPORT_CSS}</style>\n\
         </head>\n\
         <body>\n\
         {body}\
         </body>\n\
         </html>\n"
    )
}

fn conversation_anchor(index: usize) -> String {
    format!("conversation-{index}")
}

fn conversation_article_html(conversation: &Conversation, anchor: Option<&str>) -> String {
    let mut html = String::new();
    match anchor {
        Some(anchor) => {
            html.push_str("<article class=\"conversation\" id=\"");
            html.push_str(&escape_html(anchor));
            html.push_str("\">\n");
        }
        None => html.push_str("<article class=\"conversation\">\n"),
    }
    html.push_str(&conversation_header_html(conversation));
    for message in &conversation.messages {
        html.push_str(&message_html(message, &conversation.source));
    }
    html.push_str("</article>\n");
    html
}

fn conversation_header_html(conversation: &Conversation) -> String {
    let title = escape_html(&conversation.title);
    let source = escape_html(role_source(&conversation.source));
    let date = escape_html(&export_time(conversation.updated_at));
    let mut html = format!(
        "<header class=\"conversation-header\">\n\
         <h1>{title}</h1>\n\
         <p class=\"meta\"><span>来源：{source}</span><span class=\"sep\">·</span><span>时间：{date}</span></p>\n"
    );
    if !conversation.url.trim().is_empty() {
        let url = escape_html(conversation.url.trim());
        html.push_str(&format!("<p class=\"meta\">链接：{url}</p>\n"));
    }
    html.push_str("</header>\n");
    html
}

fn message_html(message: &Message, source: &str) -> String {
    let (class, label) = match message.role {
        Role::User => ("user", "你"),
        Role::Assistant => ("assistant", role_source(source)),
        Role::System => ("system", "系统"),
    };
    let label = escape_html(label);
    let content = markdown_to_html(&message.content);
    format!(
        "<section class=\"message {class}\">\n\
         <p class=\"role\">{label}</p>\n\
         <div class=\"content\">\n\
         {content}\
         </div>\n\
         </section>\n"
    )
}

/// Label shown for assistant turns: the conversation source, falling back to
/// "AI" when the imported conversation did not record one.
fn role_source(source: &str) -> &str {
    let trimmed = source.trim();
    if trimmed.is_empty() { "AI" } else { trimmed }
}

fn export_time(timestamp: i64) -> String {
    if timestamp <= 0 {
        return "未知".to_string();
    }
    chrono::DateTime::from_timestamp(timestamp, 0).map_or_else(
        || "未知".to_string(),
        |datetime| {
            datetime
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        },
    )
}

// ==================== HTML escaping ====================

fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

// ==================== Markdown -> HTML ====================

/// A deliberately small Markdown renderer covering the constructs that show up
/// in conversation bodies: fenced code, headings, lists, blockquotes and
/// paragraphs with hard line breaks. Input is escaped first, so HTML written in
/// a message is displayed, never interpreted.
fn markdown_to_html(markdown: &str) -> String {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut html = String::new();
    let mut index = 0;

    while index < lines.len() {
        let line = lines[index].trim_start();
        if line.is_empty() {
            index += 1;
            continue;
        }

        if let Some((fence_char, fence_len)) = fence_marker(line) {
            index += 1;
            let mut code = String::new();
            while index < lines.len() {
                let candidate = lines[index].trim_start();
                if is_fence_close(candidate, fence_char, fence_len) {
                    index += 1;
                    break;
                }
                if !code.is_empty() {
                    code.push('\n');
                }
                code.push_str(lines[index]);
                index += 1;
            }
            let code = escape_html(&code);
            html.push_str("<pre><code>");
            html.push_str(&code);
            html.push_str("</code></pre>\n");
            continue;
        }

        if let Some((level, text)) = heading(line) {
            let text = escape_html(text);
            html.push_str(&format!("<h{level}>{text}</h{level}>\n"));
            index += 1;
            continue;
        }

        if unordered_item(line).is_some() {
            html.push_str("<ul>\n");
            while index < lines.len() {
                let Some(item) = unordered_item(lines[index].trim_start()) else {
                    break;
                };
                let item = escape_html(item.trim());
                html.push_str(&format!("<li>{item}</li>\n"));
                index += 1;
            }
            html.push_str("</ul>\n");
            continue;
        }

        if ordered_item(line).is_some() {
            html.push_str("<ol>\n");
            while index < lines.len() {
                let Some(item) = ordered_item(lines[index].trim_start()) else {
                    break;
                };
                let item = escape_html(item.trim());
                html.push_str(&format!("<li>{item}</li>\n"));
                index += 1;
            }
            html.push_str("</ol>\n");
            continue;
        }

        if line.starts_with('>') {
            let mut inner = String::new();
            while index < lines.len() {
                let Some(text) = blockquote_line(lines[index].trim_start()) else {
                    break;
                };
                if !inner.is_empty() {
                    inner.push('\n');
                }
                inner.push_str(text);
                index += 1;
            }
            let inner = markdown_to_html(&inner);
            html.push_str("<blockquote>\n");
            html.push_str(&inner);
            html.push_str("</blockquote>\n");
            continue;
        }

        let mut paragraph = String::new();
        while index < lines.len() {
            let candidate = lines[index].trim_start();
            if candidate.is_empty() || is_block_start(candidate) {
                break;
            }
            if !paragraph.is_empty() {
                paragraph.push_str("<br>");
            }
            let text = escape_html(lines[index].trim_end());
            paragraph.push_str(&text);
            index += 1;
        }
        if paragraph.is_empty() {
            // Safety net: never stall on a line the block checks missed.
            index += 1;
            continue;
        }
        html.push_str("<p>");
        html.push_str(&paragraph);
        html.push_str("</p>\n");
    }

    html
}

fn is_block_start(line: &str) -> bool {
    fence_marker(line).is_some()
        || heading(line).is_some()
        || unordered_item(line).is_some()
        || ordered_item(line).is_some()
        || line.starts_with('>')
}

fn fence_marker(line: &str) -> Option<(char, usize)> {
    let fence_char = line.chars().next()?;
    if fence_char != '`' && fence_char != '~' {
        return None;
    }
    let fence_len = line
        .chars()
        .take_while(|&character| character == fence_char)
        .count();
    (fence_len >= 3).then_some((fence_char, fence_len))
}

fn is_fence_close(line: &str, fence_char: char, fence_len: usize) -> bool {
    let count = line
        .chars()
        .take_while(|&character| character == fence_char)
        .count();
    count >= fence_len && line[count..].trim().is_empty()
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line
        .chars()
        .take_while(|&character| character == '#')
        .count();
    if level == 0 || level > 6 {
        return None;
    }
    let rest = line.get(level..)?;
    if rest.is_empty() {
        return Some((level, ""));
    }
    let text = rest.strip_prefix(' ')?;
    Some((level, text.trim()))
}

fn unordered_item(line: &str) -> Option<&str> {
    line.strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .or_else(|| line.strip_prefix("+ "))
}

fn ordered_item(line: &str) -> Option<&str> {
    let digits = line
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits == 0 {
        return None;
    }
    line[digits..].strip_prefix(". ")
}

fn blockquote_line(line: &str) -> Option<&str> {
    let rest = line.strip_prefix('>')?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

// ==================== Markdown export ====================

/// Single-conversation Markdown, matching the format the app already produces
/// so files exported here can be imported back.
fn conversation_markdown(conversation: &Conversation) -> String {
    let title = single_line(&conversation.title);
    let source = single_line(role_source(&conversation.source));
    let mut lines = vec![
        format!("# {title}"),
        String::new(),
        "> **Ophel 导出**".to_string(),
        ">".to_string(),
        format!("> - **来源**: {source}"),
        format!("> - **时间**: {}", export_time(conversation.updated_at)),
    ];
    if !conversation.url.trim().is_empty() {
        let url = single_line(conversation.url.trim());
        lines.push(format!("> - **链接**: {url}"));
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
            Role::Assistant => lines.push(format!("# {turn}. 🤖 {source}")),
            Role::System => lines.push("# 系统".to_string()),
        }
        lines.push(String::new());
        lines.push(message.content.trim().to_string());
        lines.push(String::new());
        lines.push("---".to_string());
        lines.push(String::new());
    }

    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

/// Collapses embedded newlines so a title or source cannot break the Markdown
/// heading or blockquote it is rendered into.
fn single_line(text: &str) -> String {
    text.replace(['\n', '\r'], " ").trim().to_string()
}

// ==================== Tests ====================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Message;

    fn sample_conversation(id: &str, title: &str) -> Conversation {
        Conversation {
            id: id.to_string(),
            title: title.to_string(),
            source: "Claude".to_string(),
            url: String::new(),
            folder_id: crate::model::INBOX_ID.to_string(),
            tag_ids: Vec::new(),
            pinned: false,
            created_at: 0,
            updated_at: 1_700_000_000,
            messages: Vec::new(),
            origin: None,
        }
    }

    #[test]
    fn escapes_html_in_title_and_content() {
        let mut conversation = sample_conversation("c1", "<script>alert(\"x\")</script> & 'quote'");
        conversation
            .messages
            .push(Message::user("<script>alert('pwn')</script> & <b>bold</b>"));

        let html = conversation_to_html(&conversation);

        assert!(!html.contains("<script>"));
        assert!(!html.contains("<b>bold</b>"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("&lt;b&gt;bold&lt;/b&gt;"));
        assert!(html.contains("&amp;"));
        assert!(html.contains("&quot;x&quot;"));
        assert!(html.contains("&#39;quote&#39;"));
    }

    #[test]
    fn keeps_fenced_code_verbatim_and_escaped() {
        let mut conversation = sample_conversation("c2", "代码");
        conversation.messages.push(Message::assistant(
            "```rust\nfn main() { println!(\"<hello>\"); }\n```",
        ));

        let html = conversation_to_html(&conversation);

        assert!(html.contains("<pre><code>"));
        assert!(html.contains("fn main() { println!(&quot;&lt;hello&gt;&quot;); }"));
        assert!(!html.contains("<hello>"));
    }

    #[test]
    fn renders_headings_lists_and_blockquotes() {
        let mut conversation = sample_conversation("c3", "格式");
        conversation.messages.push(Message::user(
            "# 标题\n\n- 一\n- 二\n\n1. 甲\n2. 乙\n\n> 引用",
        ));

        let html = conversation_to_html(&conversation);

        assert!(html.contains("<h1>标题</h1>"));
        assert!(html.contains("<ul>\n<li>一</li>\n<li>二</li>\n</ul>"));
        assert!(html.contains("<ol>\n<li>甲</li>\n<li>乙</li>\n</ol>"));
        assert!(html.contains("<blockquote>\n<p>引用</p>\n</blockquote>"));
    }

    #[test]
    fn batch_markdown_uses_library_order() {
        let mut first = sample_conversation("c1", "第一个");
        first.messages.push(Message::user("一"));
        let mut second = sample_conversation("c2", "第二个");
        second.messages.push(Message::user("二"));
        let mut third = sample_conversation("c3", "第三个");
        third.messages.push(Message::user("三"));
        let library = Library {
            conversations: vec![first, second, third],
            ..Library::default()
        };

        let markdown = batch_markdown(&library, &["c3".to_string(), "c1".to_string()]);

        let first_index = markdown.find("# 第一个").expect("first conversation");
        let third_index = markdown.find("# 第三个").expect("third conversation");
        assert!(first_index < third_index);
        assert!(!markdown.contains("# 第二个"));
        assert!(markdown.contains("\n\n---\n\n"));
        assert!(markdown.contains("> - **来源**: Claude"));
    }

    #[test]
    fn batch_zip_writes_one_file_per_conversation_with_unique_names() {
        let mut first = sample_conversation("c1", "同名");
        first.messages.push(Message::user("一"));
        let mut second = sample_conversation("c2", "同名");
        second.messages.push(Message::user("二"));
        let mut third = sample_conversation("c3", "第三个/标题");
        third.messages.push(Message::user("三"));
        let library = Library {
            conversations: vec![first, second, third],
            ..Library::default()
        };

        let path = std::env::temp_dir().join(format!(
            "ophel-export-test-{}-{}.zip",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let written = batch_zip(
            &library,
            &["c1".to_string(), "c2".to_string(), "c3".to_string()],
            &path,
        )
        .expect("zip export should succeed");
        assert_eq!(written, 3);

        let file = std::fs::File::open(&path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut names: Vec<String> = (0..archive.len())
            .map(|index| archive.by_index(index).unwrap().name().to_string())
            .collect();
        names.sort();
        assert_eq!(names, vec!["同名 (2).md", "同名.md", "第三个-标题.md"]);

        use std::io::Read as _;
        let mut content = String::new();
        archive
            .by_name("同名.md")
            .unwrap()
            .read_to_string(&mut content)
            .unwrap();
        assert!(content.contains("# 同名"));
        assert!(content.contains("一"));

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn batch_markdown_ignores_unknown_ids() {
        let mut library = Library::default();
        library
            .conversations
            .push(sample_conversation("c1", "唯一"));

        let markdown = batch_markdown(&library, &["missing".to_string()]);

        assert!(markdown.is_empty());
    }

    #[test]
    fn library_toc_links_to_positional_anchors() {
        let library = Library {
            conversations: vec![
                sample_conversation("a", "甲"),
                sample_conversation("b", "乙"),
            ],
            ..Library::default()
        };

        let html = library_to_html(&library);

        assert!(html.contains("<nav class=\"toc\">"));
        assert!(html.contains("<a href=\"#conversation-0\">甲</a>"));
        assert!(html.contains("<a href=\"#conversation-1\">乙</a>"));
        assert!(html.contains("id=\"conversation-0\""));
        assert!(html.contains("id=\"conversation-1\""));
        assert_eq!(html.matches("<!DOCTYPE html>").count(), 1);
        assert_eq!(html.matches("<html").count(), 1);
    }
}
