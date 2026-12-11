# Trove

用 **Rust + [GPUI Kit](https://gpui-kit.com)** 构建的本地优先 AI 对话阅读器：把 AI 对话收进一个可浏览、可检索的本地知识库。

**English** — Trove is a local-first desktop reader for AI conversations. It imports Markdown/JSON exports into a local library, renders the reader and a live outline as the main workspace, and keeps every byte on your machine. Built with Rust and GPUI; packages ship for macOS (Intel + Apple Silicon) and Windows x64. Information architecture follows [ophel](https://github.com/urzeye/ophel).

## 下载安装

从 [最新 Release](../../releases/latest) 下载对应安装包：

| 平台 | 文件 | 说明 |
| --- | --- | --- |
| macOS 13+（Intel + Apple Silicon） | `Trove-<version>.dmg` | 通用二进制，一个包同时支持两种芯片 |
| Windows 10/11 x64（预览） | `Trove-Setup-<version>.exe` | 安装向导支持自选安装目录 |

首次运行提示：

- **macOS**：安装包未做公证。首次打开请右键 App →「打开」；若仍被拦截，执行
  `xattr -dr com.apple.quarantine "/Applications/Trove.app"`。
- **Windows**：安装包未签名，SmartScreen 可能提示。点「更多信息」→「仍要运行」继续；
  安装过程中可以在向导里选择安装目录。

| 对话阅读 + 实时大纲 | 提示词库 |
| --- | --- |
| ![对话阅读器](docs/screenshots/conversations-light.png) | ![提示词库](docs/screenshots/prompts.png) |

| Mermaid 图表 | 深色模式 |
| --- | --- |
| ![Mermaid 图表](docs/screenshots/diagrams.png) | ![深色模式](docs/screenshots/conversations-dark.png) |

## 功能

| 模块 | 桌面版实现 |
| --- | --- |
| 对话库 | 文件夹、标签、置顶、搜索、按标签筛选、移动到文件夹、重命名、拖拽排序；多选批量移动/合并/导出（Markdown 或 ZIP）/删除；删除进回收站，可撤销或彻底删除 |
| 本地历史发现 | 自动发现 Claude Code、Codex、Gemini CLI、OpenCode、Zed、Continue、Cursor、Cline/Roo、Aider 的本地会话，增量导入/更新；支持标题/项目/正文搜索、来源筛选、仅看未导入、取消扫描 |
| 阅读器 | 四栏卡片布局；Markdown、代码高亮、Mermaid、$...$ 行内公式、展示公式、消息间跳转；⌘F / Ctrl+F 会话内查找（正文命中高亮、逐次出现跳转、搜索历史）；单条消息复制；宽表格和长代码行在卡片内横向滚动；消息流按可视区域虚拟渲染；沉浸阅读（⇧⌘Z / Ctrl+Shift+Z）隐藏两侧栏 |
| 实时大纲 | 折叠/展开、大纲内搜索、当前阅读位置联动、复制大纲、逐轮字数；点击标题会滚动到消息内的具体标题 |
| Prompt 词库 | 分类、搜索、置顶、新建/编辑/删除；`{{变量}}` 自动识别并弹窗填充后复制；记录使用次数与最近使用时间；提示词链按顺序复制多条模板 |
| 导入 | ophel Markdown / JSON、Claude JSON、ChatGPT `conversations.json`、通用 Markdown |
| 导出 | Markdown / JSON / TXT / HTML / PDF / 长图 PNG，使用系统保存对话框；批量导出所选（合并 Markdown、一份 PDF 或每对话一个文件的 ZIP）、整库导出 HTML 与 PDF |
| 数据 | 整库 JSON 备份导入/导出；回收站；每次保存后按天自动快照，保留最近 14 份，可一键还原；WebDAV 上传/下载合并，冲突策略可选较新/本机/远端，可开启启动时自动合并 |
| 主题 | 浅色 / 深色 / 跟随系统，12 套强调色 × 4 套底色（默认/暖纸/冷灰/高对比）；颜色只走语义 token |
| 阅读偏好 | 正文字号（小/标准/大）、行距（紧凑/标准/宽松）、阅读宽度（窄/标准/宽/满宽），只作用于对话正文 |

## 快捷键

macOS 使用 `⌘`，Windows 使用 `Ctrl`：

| 快捷键 | 动作 |
| --- | --- |
| `⌘ 1` / `Ctrl 1` | 对话 |
| `⌘ 2` / `Ctrl 2` | 本地历史 |
| `⌘ 3` / `Ctrl 3` | 提示词 |
| `⌘ 4` / `Ctrl 4` | 设置 |
| `⌘ K` / `Ctrl K` | 聚焦搜索 |
| `⌘ F` / `Ctrl F` | 会话内查找 |
| `⌘ O` / `Ctrl O` | 导入对话 |
| `⌘ N` / `Ctrl N` | 新建提示词 |
| `⇧ ⌘ T` / `Ctrl Shift T` | 切换主题 |
| `⇧ ⌘ O` / `Ctrl Shift O` | 显示/隐藏大纲 |
| `⇧ ⌘ Z` / `Ctrl Shift Z` | 沉浸阅读 |
| `Esc` | 关闭查找 / 弹窗 / 退出沉浸 |

## 从源码构建

需要 Rust 1.85+（edition 2024）；macOS 需要 13+，Windows 需要 10/11 x64。

```bash
# 开发运行
cargo run

# 用独立的数据目录试跑（不会碰真实数据）
TROVE_DATA_DIR=/tmp/trove-demo cargo run

# 直接打开某个视图（开发 / 截图用，取值 prompts、settings）
TROVE_START_VIEW=prompts cargo run

# 测试
cargo test
```

macOS 上直接运行裸二进制时，系统可能不把它当作前台应用激活；要获得 Dock 图标、菜单栏和正常的窗口激活行为，请用下面的打包脚本。

## 打包与发布

macOS（可在任意 Apple Silicon 机器上交叉构建 Intel 版本）：

```bash
# 生成 dist/Trove.app 与 dist/Trove-<version>.dmg
APP_VERSION=0.1.0 scripts/bundle-macos.sh universal

# 仅本机调试包
scripts/bundle-macos.sh debug
```

Windows（在 Windows + [Inno Setup 6.3+](https://jrsoftware.org/isinfo.php) 上）：

```powershell
cargo build --release
iscc /DAppVersion=0.1.0 scripts\windows\trove.iss
```

发布流程：打 `v*` tag 后，GitHub Actions 会分别在 macOS 与 Windows runner 上构建
DMG 与 setup.exe，并自动创建 Release。

## 导入格式

导入按钮打开系统文件选择器，一次可以选多个文件。

| 格式 | 识别方式 |
| --- | --- |
| ophel Markdown | `# 标题` + `> **导出信息**` + `# 1. 👤 你` / `# 1. 🤖 ChatGPT` 轮次结构 |
| ophel JSON | `{ "metadata": {...}, "messages": [{ "role", "content" }] }` |
| Claude JSON | 数组，元素含 `name` 与 `chat_messages` |
| ChatGPT JSON | 数组，元素含 `mapping` 与 `current_node`（沿父链还原当前分支） |
| 通用 Markdown | `## User` / `## Assistant`、`**你**`、`User:` / `你：` 等角色行 |

搜索框支持与 ophel 一致的过滤语法：

```
folder:学习 tag:Rust 异步 date:7d
```

- `folder:` 按文件夹名称或 id 过滤
- `tag:` 按标签名称或 id 过滤
- `date:today` / `date:yesterday` / `date:7d` / `date:2026-12-01`
- 其余词做模糊匹配（标题、来源、正文）

没有识别出角色时，整篇内容会作为一条 assistant 消息保存，至少可以在阅读器里打开。

## 数据

默认位置：

```
macOS:   ~/Library/Application Support/Trove/library.json
Windows: %APPDATA%\Trove\library.json
```

`TROVE_DATA_DIR` 可以覆盖数据目录（两个平台都生效）；旧的 `OPHEL_DATA_DIR` 仍可用。
首次启动会把旧版 `Ophel Atlas` 目录里的库复制到 `Trove`（旧目录保留，不会删除）。

首次启动会写入一份演示库（3 个对话、4 个文件夹、4 个标签、7 条提示词），方便直接看到界面。写入使用临时文件 + rename，避免中途崩溃损坏旧数据；读取失败时会把原文件备份成 `library.json.broken` 再回退到演示库。

成功保存后还会在 `backups/` 下生成 `library-YYYY-MM-DD.json` 的每日快照（同一天只留第一份），自动保留最近 14 份。设置页的「备份」可以查看并还原任意一份；还原前会把当前库另存为 `library.json.before-restore`。删除的对话先进入回收站，可恢复或永久删除。

## 代码结构

```
src/
├── main.rs      # 入口、窗口参数、资源加载
├── model.rs     # 领域模型、种子数据、大纲生成
├── import.rs      # 四种导入格式的解析
├── export.rs      # Markdown / HTML / ZIP 批量导出
├── pdf_export.rs  # 纯文字 PDF 排版（嵌入系统中文字体子集）
├── image_export.rs# 长图 PNG 排版（SVG → resvg）
├── discover.rs    # 本地 agent 历史扫描、搜索与筛选
├── sync.rs        # WebDAV 合并计划与冲突策略
├── find.rs        # 会话内查找（大小写不敏感、字符级偏移）
├── message_list.rs# 消息流、分批渲染、滚动定位
├── rich_render.rs # Markdown / Mermaid / LaTeX / 宽表格横向滚动
├── store.rs       # 本地 JSON 持久化（原子写入）+ 每日备份
├── theme.rs       # 浅色/深色 + 强调色，写入语义 token
└── app.rs         # 四栏主界面、导航、对话库、阅读器、大纲、提示词、设置、弹窗
```

设计取舍：

- **单一主题源**：颜色只通过 GPUI Component 的语义 token 表达，主题切换时用 `Theme::update` 统一写入。
- **大纲是派生数据**：不落库，每次从消息内容计算；用户提问是第 1 层，AI 回答里的 `#`~`######` 顺延一层，代码块中的 `#` 不计入。
- **ID 稳定**：导入生成 `conv_<uuid>`；文件夹、标签、提示词也用短 ID，便于备份合并。
- **提示词变量**：`{{名称}}` 按出现顺序去重，填充弹窗只收集变量，不改动原模板。

## 本地历史发现

「本地历史」页会扫描这台机器上各 code agent 的会话目录，只读解析，不修改源文件：

| Agent | 路径 |
| --- | --- |
| Claude Code | `~/.claude/projects/**/*.jsonl` |
| Codex | `~/.codex/sessions/**/rollout-*.jsonl` |
| Gemini CLI | `~/.gemini/tmp/*/chats/*.json` |
| OpenCode | `~/.local/share/opencode/storage/{session,message,part}` |
| Zed | `~/Library/Application Support/Zed/threads/threads.db`（zstd） |
| Continue | `~/.continue/sessions/*.json` |
| Cursor | `state.vscdb` 中的 chat/composer 数据 |
| Cline / Roo Code | VS Code `globalStorage/*/tasks/*` |
| Aider | `~/.aider.chat.history.md` |

Windows 上，Zed 使用 `%LOCALAPPDATA%\Zed\threads\threads.db`；Cursor、VS Code、
Windsurf、VSCodium 与 Cline/Roo 使用 `%APPDATA%\<app>\User\globalStorage`。

导入依据 `(provider, session id)` 去重：已存在则按源文件的更新时间更新，保留本地的文件夹、标签和置顶状态。

## 已知范围

已完成：本地历史发现、四栏卡片布局、文件夹 tab、会话内查找（正文高亮 + 逐次跳转 + 历史）、大纲折叠/搜索/联动与标题级定位、批量管理、对话拖拽排序、回收站、撤销删除、搜索语法、Mermaid/LaTeX、宽表格横向滚动、每日自动备份与还原、WebDAV 合并/冲突策略/启动自动同步、对话重命名/合并、单条消息复制、Prompt 使用统计与提示词链、批量 ZIP 导出、PDF 与长图导出、沉浸阅读、快捷键、Windows 与 macOS 打包。

仍未覆盖：

- 网页注入、站点适配器、SitePack（桌面端不适用）
- 划词引用
- 24 套完整主题（当前为 12 套强调色 × 4 套底色组合）、自定义 CSS、宽屏/Zen 之外的更多版式
- 11 种语言（当前界面为中文）
- 多窗口共享状态、自动更新、Linux 打包
- 行内公式采用保守判定：纯数字公式（如 `$1+2$`）仍按文本显示；`\(...\)` 在渲染失败时会回退成 `$...$`
- 表格需要以 `|` 开头；嵌套/引用中的复杂表格可能仍按普通文本流式排版
- PDF/长图是纯文字排版：Mermaid、公式图片会以源码文本出现，不包含原始图片
- 四栏布局在窗口宽度低于 1280px 时自动隐藏大纲列；当前最小窗口宽度为 1120px

## 许可

MIT。信息架构与设计规范参考 [ophel](https://github.com/urzeye/ophel)。

第三方组件：`mermaid-rs-renderer`（MIT）、`ratex-gpui`（MIT）、`resvg`/`usvg`（Apache-2.0 OR MIT）、
`gpui-kit`/`gpui-component`（Apache-2.0）、`zstd`（BSD-3-Clause）、`rusqlite`、`ureq`。
