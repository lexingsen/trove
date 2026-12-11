# Ophel Atlas：GitHub 开源发布（MIT + Windows）设计

日期：2026-12-12
状态：待确认

## 意图

把 Ophel Atlas 桌面版开源到 GitHub，采用 MIT 协议，并提供 macOS（Intel + Apple Silicon）
与 Windows（可选安装目录的 setup.exe）的正式安装包。维护者希望能持续打 tag 自动出包。

## 目标

1. **MIT 合规**：移除全部 GPL-only 依赖与 GPL 来源资源；`Cargo.toml`、`LICENSE`、README 统一为 MIT。
2. **Windows 可用**：数据目录、快捷键、字体、本地历史扫描路径、PDF 字体按平台适配。
3. **发布产物**：
   - macOS：一个通用 `.dmg`（x86_64 + aarch64，lipo 合并）。
   - Windows：`Ophel-Atlas-Setup-<version>.exe`，安装向导允许用户选择安装目录。
4. **自动化**：GitHub Actions 在 `v*` tag 上构建并发布 Release，附上上述两个产物。
5. **README**：面向下载用户（下载、安装、Gatekeeper/SmartScreen 提示）与开发者（构建、打包、目录结构）重写。

## 非目标

- Linux 打包、Windows ARM、自动更新、代码签名/公证（没有证书）。
- 不改 UI 布局、不加新功能。
- 不保留 Mermaid 的 GPL 实现。

## 已确认的决定（用户）

- 协议：MIT（前置条件：先移除 GPL 依赖与资源）。代码为独立重写，非 ophel 代码移植，
  因此可以合法重许可；信息架构与设计规范参考不受版权约束。
- Windows：完整适配后出安装包；发布验收标准为 CI 构建通过，首个版本在 README/Release
  标注「Windows 预览版」。
- macOS：通用 dmg。
- 发布：GitHub Actions 自动发布。
- 仓库：上传时新建干净仓库，不携带现有 git 历史（历史中的 GPL 图标不会外泄）。
- README：中文为主，顶部附英文简介与下载说明。

## 现状证据

- `Cargo.toml`：`license = "GPL-3.0-only"`；`flowmaid = "0.40.2"`（GPL-3.0-or-later，唯一 GPL-only 依赖）。
- `src/rich_render.rs:112`：唯一 Mermaid 调用点 `flowmaid::render_svg(&code)`。
- `assets/icon.png`：来自 ophel 仓库（GPL-3.0-only）。
- `src/store.rs:18-26`：数据目录写死 `~/Library/Application Support`。
- `src/main.rs:29-44`：全部快捷键用 `cmd-*`。
- `src/app.rs:5222-5232`：快捷键帮助文案写死 `⌘`。
- `src/discover.rs`：Zed、Cursor、VS Code/Cline 的路径只有 macOS/Linux 分支。
- `src/rich_render.rs:862`：Mermaid SVG 字体替换只处理 macOS。
- `src/pdf_export.rs:233-245`：PDF 字体候选已包含 Windows 路径。
- `scripts/bundle-macos.sh`：只生成 `.app`，无 universal/dmg。
- 无 `.github/`，无 Windows 安装脚本，无 `.ico`。

## 实现方案（以下为 builder 决定）

### 1. MIT 合规

- 删除 `flowmaid`，改用 `mermaid-rs-renderer = "0.3"`（MIT，`default-features = false`），
  调用 `mermaid_rs_renderer::render(&code)`，返回 SVG 字符串；其余管线（usvg 栅格化、缓存）不变。
  - 先做一次性 spike：编译、中文标签、flowchart/sequence/class/ER 各渲染一次。
  - 若不可接受，fallback 到 `mermaid-svg = "0.8"`（MIT）。
  - 两者都不可用时，Mermaid 代码块降级为源码展示（不引入 Node/浏览器依赖）。
- 新原创应用图标（不沿用 ophel 图形）：紫渐变底 + 指南针/图谱意象，输出
  `assets/icon.png`(1024)、`assets/icon.ico`（多尺寸）、bundle 时生成 `.icns`。
- `Cargo.toml` 改为 `license = "MIT"`；新增标准 MIT `LICENSE`（版权人：sichengli，可改）。
- README 删除 GPL 叙述，第三方组件改为 MIT/Apache/MPL 列表。

### 2. Windows 适配

- 数据目录：`OPHEL_DATA_DIR` 优先；否则 Windows 用 `%APPDATA%\Ophel Atlas`，macOS 保持现状。
- 快捷键：绑定从 `cmd-*` 改为 `secondary-*`（GPUI 按平台解析为 Cmd/Ctrl）；
  帮助文案按 `cfg!(target_os = "macos")` 显示 `⌘` 或 `Ctrl`。
- 本地历史：新增 Windows 分支——
  - Zed：`%LOCALAPPDATA%\Zed\threads\threads.db`
  - Cursor：`%APPDATA%\Cursor\User`
  - VS Code/Windsurf/VSCodium：`%APPDATA%\<app>\User\globalStorage`
  - Claude Code / Codex / Gemini / OpenCode / Aider 的 `~` 路径用跨平台 home 解析。
- `home_join` 改为 `HOME` → `USERPROFILE` 回退。
- Mermaid SVG 字体：Windows 追加 `Microsoft YaHei UI`；其余平台保持。
- 长图导出字体（`src/image_export.rs`）与界面等宽字体（`src/app.rs`）同样按平台给出
  CJK/等宽字体栈，避免 Windows 缺字。
- 测试里的快捷键用例从 `cmd-2` 改为 `secondary-2`，保证两平台语义一致。
- 已知风险：无法在 macOS 上运行 Windows 版验证，只保证 CI 构建通过；首版标注预览。

### 3. 打包

- macOS：
  - 构建两个 target，`lipo -create` 成通用二进制；
  - 复用 `scripts/bundle-macos.sh` 生成 `.app`（更新脚本或接受预构建二进制）；
  - `hdiutil create` 生成 `Ophel-Atlas-<version>.dmg`；ad-hoc `codesign -s -`；
  - README 写明未公证：首次右键「打开」或 `xattr -dr com.apple.quarantine`。
- Windows：
  - `scripts/windows/ophel-atlas.iss`（Inno Setup 6）：
    - `PrivilegesRequired=admin`、`DefaultDirName={autopf}\Ophel Atlas`、`DisableDirPage=no`；
    - 开始菜单快捷方式、可选桌面图标、卸载项、`AppId` 固定；
    - `SetupIconFile=assets\icon.ico`；版本由 CI 传入。
  - 产物：`Ophel-Atlas-Setup-<version>.exe`。

### 4. CI

- `.github/workflows/release.yml`：
  - 触发：`push: tags: v*` + `workflow_dispatch`。
  - `macos-14`：安装两个 rust target，构建，lipo，打 dmg，上传 artifact。
  - `windows-latest`：构建 release，`choco install innosetup`，`iscc` 出 setup.exe，上传 artifact。
  - `release` job：`softprops/action-gh-release` 上传 dmg 与 setup.exe。
  - 版本号来自 tag（去掉 `v`），注入 Info.plist 与 iss。
- 不配置签名/公证；Release notes 写明首次运行提示。

### 5. README

- 顶部：一句话定位 + 截图 + 下载 badge（Latest Release）。
- 「下载安装」：macOS 通用 dmg / Windows setup.exe 表格与首次运行提示。
- 「功能」「导入格式」「数据位置」（三平台）、「快捷键」（⌘/Ctrl）、「从源码构建」、
  「打包与发布」、「许可」（MIT）与第三方组件。
- 删除「仍未覆盖：Windows/Linux 打包」中的 Windows。

## 验证

- `cargo fmt --check`、`cargo test`、`cargo build` 通过。
- `cargo metadata` 中不再有 GPL-only 依赖。
- 本地启动应用，打开含 Mermaid 的对话，确认中文标签正常。
- 本机构建 universal dmg 并挂载启动一次（若 x86_64 target 不可用则至少本机 arm 验证）。
- Actions 在测试 tag 上跑通（需要仓库凭据后由维护者触发）。

## builder 决定的小项

- LICENSE 版权署名：`sichengli`（与 git 配置一致，可在提交前改）。
- Windows 安装向导：英文界面（Inno Setup 官方语言包；中文 isl 非官方分发，避免额外许可问题）。
- README 的下载链接使用仓库相对地址（`../../releases/latest`），不依赖 owner/repo，
  新建仓库后无需改文案；版本 badge 待仓库地址确定后再加。
- 首个版本号跟随 `v0.1.0`，由 tag 驱动。

## 发布流程（实现完成后）

1. 在 GitHub 新建空仓库（不带历史），推送当前工作树的干净快照。
2. `git tag v0.1.0 && git push origin v0.1.0` 触发 release workflow。
3. 在 Release 中检查两个产物与首次运行说明（macOS Gatekeeper、Windows SmartScreen）。
