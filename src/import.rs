//! Importers for conversations produced elsewhere.
//!
//! The desktop app replaces page scraping with file import. Three formats are
//! supported out of the box:
//!
//! * Ophel's own Markdown export (turns are H1 headings with 👤/🤖 markers)
//! * Ophel's JSON export, Claude's JSON export and ChatGPT's `conversations.json`
//! * Generic Markdown with `## User` / `## Assistant` style markers
//!
//! Anything else is stored as a single assistant message so the file still
//! opens in the reader.

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::model::{Conversation, Message, Role, short_id};

pub fn import_file(path: &Path) -> Result<Vec<Conversation>, String> {
    let raw = fs::read_to_string(path).map_err(|error| format!("读取失败：{error}"))?;
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "未命名对话".into());
    let extension = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    let mut conversations = import_file_contents(&raw, &extension)?;

    let stamp = file_timestamp(path);
    for conversation in &mut conversations {
        if conversation.title.trim().is_empty() {
            conversation.title = file_name.clone();
        }
        if conversation.created_at == 0 {
            conversation.created_at = stamp;
        }
        if conversation.updated_at == 0 {
            conversation.updated_at = stamp;
        }
    }

    Ok(conversations)
}

/// Parses an in-memory export. `extension` decides between JSON and Markdown.
pub fn import_file_contents(raw: &str, extension: &str) -> Result<Vec<Conversation>, String> {
    let mut conversations = if extension.eq_ignore_ascii_case("json") {
        parse_json(raw)?
    } else {
        parse_markdown(raw)
    };

    if conversations.is_empty() {
        return Err("没有解析出对话".into());
    }
    for conversation in &mut conversations {
        if conversation.source.trim().is_empty() {
            conversation.source = "导入".into();
        }
    }
    Ok(conversations)
}

fn file_timestamp(path: &Path) -> i64 {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_else(|| chrono::Utc::now().timestamp())
}

// ==================== JSON ====================

fn parse_json(raw: &str) -> Result<Vec<Conversation>, String> {
    let value: Value =
        serde_json::from_str(raw).map_err(|error| format!("JSON 解析失败：{error}"))?;

    match &value {
        Value::Array(items) => {
            let mut result = Vec::new();
            for item in items {
                if item.get("chat_messages").is_some() {
                    if let Some(conversation) = parse_claude_conversation(item) {
                        result.push(conversation);
                    }
                } else if item.get("mapping").is_some() {
                    if let Some(conversation) = parse_chatgpt_conversation(item) {
                        result.push(conversation);
                    }
                } else if let Some(conversation) = parse_ophel_json(item) {
                    result.push(conversation);
                }
            }
            if result.is_empty() {
                return Err("JSON 数组里没有可识别的对话".into());
            }
            Ok(result)
        }
        Value::Object(_) => parse_ophel_json(&value)
            .map(|conversation| vec![conversation])
            .ok_or_else(|| "JSON 对象缺少 messages 字段".into()),
        _ => Err("不支持的 JSON 结构".into()),
    }
}

fn parse_ophel_json(value: &Value) -> Option<Conversation> {
    let messages = value.get("messages")?.as_array()?;
    let metadata = value.get("metadata");
    let title = metadata
        .and_then(|m| m.get("title"))
        .and_then(Value::as_str)
        .unwrap_or("导入的对话")
        .to_string();
    let source = metadata
        .and_then(|m| m.get("source"))
        .and_then(Value::as_str)
        .unwrap_or("导入")
        .to_string();
    let url = metadata
        .and_then(|m| m.get("url"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    let parsed = messages
        .iter()
        .filter_map(|message| {
            let role = match message.get("role").and_then(Value::as_str)? {
                "user" => Role::User,
                "assistant" => Role::Assistant,
                _ => Role::System,
            };
            let content = message.get("content").and_then(Value::as_str)?;
            Some(Message {
                role,
                content: content.to_string(),
            })
        })
        .collect::<Vec<_>>();

    if parsed.is_empty() {
        return None;
    }

    Some(new_conversation(title, source, url, parsed))
}

fn parse_claude_conversation(value: &Value) -> Option<Conversation> {
    let title = value
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Claude 对话")
        .to_string();
    let messages = value.get("chat_messages")?.as_array()?;
    let parsed = messages
        .iter()
        .filter_map(|message| {
            let sender = message.get("sender").and_then(Value::as_str)?;
            let role = match sender {
                "human" | "user" => Role::User,
                "assistant" => Role::Assistant,
                _ => return None,
            };
            let content = message
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    message
                        .get("content")
                        .and_then(Value::as_array)
                        .map(|parts| {
                            parts
                                .iter()
                                .filter_map(|part| part.get("text").and_then(Value::as_str))
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                })?;
            if content.trim().is_empty() {
                return None;
            }
            Some(Message { role, content })
        })
        .collect::<Vec<_>>();

    if parsed.is_empty() {
        return None;
    }
    Some(new_conversation(
        title,
        "Claude".into(),
        String::new(),
        parsed,
    ))
}

fn parse_chatgpt_conversation(value: &Value) -> Option<Conversation> {
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("ChatGPT 对话")
        .to_string();
    let mapping = value.get("mapping")?.as_object()?;

    // Walk the parent chain from current_node so side branches are ignored.
    let mut ordered = Vec::new();
    let mut cursor = value
        .get("current_node")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut guard = 0;
    while let Some(node_id) = cursor {
        guard += 1;
        if guard > 10_000 {
            break;
        }
        let Some(node) = mapping.get(&node_id) else {
            break;
        };
        if let Some(message) = node.get("message") {
            let role = message
                .get("author")
                .and_then(|author| author.get("role"))
                .and_then(Value::as_str)
                .unwrap_or("system");
            let content = message
                .get("content")
                .and_then(|content| content.get("parts"))
                .and_then(Value::as_array)
                .map(|parts| {
                    parts
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .or_else(|| {
                    message
                        .get("content")
                        .and_then(|content| content.get("text"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_default();
            let role = match role {
                "user" => Some(Role::User),
                "assistant" => Some(Role::Assistant),
                _ => None,
            };
            if let Some(role) = role
                && !content.trim().is_empty()
            {
                ordered.push(Message { role, content });
            }
        }
        cursor = node
            .get("parent")
            .and_then(Value::as_str)
            .map(str::to_string);
    }
    ordered.reverse();

    if ordered.is_empty() {
        return None;
    }
    Some(new_conversation(
        title,
        "ChatGPT".into(),
        String::new(),
        ordered,
    ))
}

// ==================== Markdown ====================

fn parse_markdown(raw: &str) -> Vec<Conversation> {
    let title = raw
        .lines()
        .find_map(|line| {
            let rest = line.strip_prefix("# ")?;
            match role_from_heading(rest) {
                Some(_) => None,
                None => Some(rest.trim().to_string()),
            }
        })
        .unwrap_or_default();

    let source = extract_meta(raw, &["来源", "Source", "source"]).unwrap_or_else(|| "导入".into());
    let url = extract_meta(raw, &["链接", "网址", "URL", "Url", "url"]).unwrap_or_default();

    let mut messages: Vec<Message> = Vec::new();
    let mut current_role: Option<Role> = None;
    let mut buffer = String::new();

    let flush = |role: Option<Role>, buffer: &mut String, messages: &mut Vec<Message>| {
        let content = buffer.trim().to_string();
        buffer.clear();
        if let Some(role) = role
            && !content.is_empty()
        {
            messages.push(Message { role, content });
        }
    };

    let mut in_fence = false;
    for line in raw.lines() {
        let trimmed_start = line.trim_start();
        let is_fence = trimmed_start.starts_with("```") || trimmed_start.starts_with("~~~");

        // Fenced code keeps its content verbatim, including `#` and `---`.
        if in_fence || is_fence {
            if current_role.is_some() {
                buffer.push_str(line);
                buffer.push('\n');
            }
            if is_fence {
                in_fence = !in_fence;
            }
            continue;
        }

        if let Some((role, inline)) = match_role_line(line) {
            flush(current_role, &mut buffer, &mut messages);
            current_role = Some(role);
            if let Some(inline) = inline {
                buffer.push_str(&inline);
                buffer.push('\n');
            }
            continue;
        }

        // Before the first turn, everything is document header: the title H1,
        // the metadata blockquote and the divider that follows it.
        if current_role.is_none() {
            continue;
        }

        // Turn dividers from the Ophel export are not message content.
        if line.trim() == "---" {
            continue;
        }

        buffer.push_str(line);
        buffer.push('\n');
    }
    flush(current_role, &mut buffer, &mut messages);

    if messages.is_empty() {
        let body = raw.trim();
        if body.is_empty() {
            return Vec::new();
        }
        messages.push(Message {
            role: Role::Assistant,
            content: body.to_string(),
        });
    }

    let title = if title.trim().is_empty() {
        first_heading(raw).unwrap_or_else(|| "导入的对话".into())
    } else {
        title
    };

    vec![new_conversation(title, source, url, messages)]
}

fn first_heading(raw: &str) -> Option<String> {
    raw.lines()
        .find_map(|line| line.strip_prefix("# ").map(|rest| rest.trim().to_string()))
}

fn extract_meta(raw: &str, keys: &[&str]) -> Option<String> {
    for line in raw.lines() {
        let line = line.trim_start_matches(['>', ' ', '-', '*']).trim();
        for key in keys {
            let needle = format!("{key}**");
            if let Some(index) = line.find(&needle) {
                let rest = &line[index + needle.len()..];
                let value = rest.trim_start_matches([':', '：', ' ']).trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
            let needle = format!("{key}:");
            if let Some(index) = line.find(&needle) {
                let value = line[index + needle.len()..].trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

fn match_role_line(line: &str) -> Option<(Role, Option<String>)> {
    let trimmed = line.trim();

    if let Some(rest) = trimmed.strip_prefix('#') {
        let rest = rest.trim_start_matches('#').trim();
        if let Some(role) = role_from_heading(rest) {
            return Some((role, None));
        }
        return None;
    }

    // **你** / **User**
    let bold = trimmed
        .strip_prefix("**")
        .and_then(|rest| rest.strip_suffix("**"));
    if let Some(inner) = bold
        && let Some(role) = role_from_label(inner.trim().trim_end_matches([':', '：']))
    {
        return Some((role, None));
    }

    // User: text / 你：text
    if let Some((head, tail)) = trimmed.split_once([':', '：'])
        && let Some(role) = role_from_label(head.trim())
    {
        let tail = tail.trim();
        return Some((role, (!tail.is_empty()).then(|| tail.to_string())));
    }

    None
}

fn role_from_heading(rest: &str) -> Option<Role> {
    let mut text = rest.trim();
    // Strip a leading "1. " turn number.
    let digits = text.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let after = &text[digits..];
        if let Some(stripped) = after.strip_prefix(". ") {
            text = stripped.trim();
        }
    }
    role_from_label(text)
}

fn role_from_label(label: &str) -> Option<Role> {
    let label = label.trim();
    if label.is_empty() {
        return None;
    }
    if label.contains('👤') || label.contains('🙋') {
        return Some(Role::User);
    }
    if label.contains('🤖') || label.contains('🦾') {
        return Some(Role::Assistant);
    }

    let normalized = label.trim_matches(|c: char| !c.is_alphanumeric() && !is_cjk(c));
    let normalized = normalized.trim_end_matches([':', '：']).trim();
    let lower = normalized.to_lowercase();

    const USER: &[&str] = &[
        "你",
        "您",
        "我",
        "用户",
        "提问",
        "user",
        "you",
        "human",
        "me",
        "ich",
        "tu",
        "tú",
        "vous",
        "du",
        "あなた",
        "사용자",
        "أنت",
        "você",
    ];
    const ASSISTANT: &[&str] = &[
        "助手",
        "ai",
        "assistant",
        "chatgpt",
        "gpt",
        "claude",
        "gemini",
        "grok",
        "deepseek",
        "doubao",
        "豆包",
        "kimi",
        "qwen",
        "千问",
        "通义",
        "yuanbao",
        "元宝",
        "chatglm",
        "glm",
        "z.ai",
        "模型",
        "model",
        "bot",
        "机器人",
    ];

    if USER.contains(&lower.as_str()) {
        return Some(Role::User);
    }
    if ASSISTANT.contains(&lower.as_str()) {
        return Some(Role::Assistant);
    }
    None
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3040..=0x30FF | 0xAC00..=0xD7AF)
}

// ==================== helpers ====================

fn new_conversation(
    title: String,
    source: String,
    url: String,
    messages: Vec<Message>,
) -> Conversation {
    let now = chrono::Utc::now().timestamp();
    Conversation {
        id: format!("conv_{}", short_id()),
        title: title.trim().to_string(),
        source,
        url,
        folder_id: crate::model::INBOX_ID.to_string(),
        tag_ids: Vec::new(),
        pinned: false,
        created_at: now,
        updated_at: now,
        messages,
        origin: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ophel_markdown() {
        let raw = r#"# 测试对话

> **导出信息**
>
> - **来源**: Claude

---

# 1. 👤 你

第一个问题。

---

# 1. 🤖 Claude

## 回答标题

正文内容。

```rust
# 这不是标题
fn main() {}
```
"#;
        let conversations = parse_markdown(raw);
        assert_eq!(conversations.len(), 1);
        let conversation = &conversations[0];
        assert_eq!(conversation.title, "测试对话");
        assert_eq!(conversation.source, "Claude");
        assert_eq!(conversation.messages.len(), 2);
        assert_eq!(conversation.messages[0].role, Role::User);
        assert_eq!(conversation.messages[0].content, "第一个问题。");
        assert_eq!(conversation.messages[1].role, Role::Assistant);
        assert!(conversation.messages[1].content.contains("## 回答标题"));
        assert!(!conversation.messages[1].content.contains("---"));
    }

    #[test]
    fn parses_generic_markdown() {
        let raw = "## User\n问题\n\n## Assistant\n回答\n";
        let conversations = parse_markdown(raw);
        assert_eq!(conversations[0].messages.len(), 2);
        assert_eq!(conversations[0].messages[0].role, Role::User);
    }

    #[test]
    fn parses_ophel_json() {
        let raw = r#"{"metadata":{"title":"J","source":"Gemini"},"messages":[{"role":"user","content":"q"},{"role":"assistant","content":"a"}]}"#;
        let conversations = parse_json(raw).unwrap();
        assert_eq!(conversations[0].title, "J");
        assert_eq!(conversations[0].messages.len(), 2);
    }
}
