# Ophel Atlas GitHub Release (MIT + Windows) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship Ophel Atlas as an MIT-licensed GitHub project with working macOS (universal) and Windows (custom-directory setup.exe) release artifacts built by CI.

**Architecture:** Remove the only GPL-only dependency (`flowmaid`) and GPL-sourced icon, replacing them with an MIT Mermaid renderer and an original icon. Make the desktop app platform-aware (data dir, shortcuts, fonts, local-history paths), then add packaging scripts and a tag-driven GitHub Actions release workflow.

**Tech Stack:** Rust 2024 / GPUI Kit 0.9, `mermaid-rs-renderer` 0.3 (MIT), Inno Setup 6, GitHub Actions, `hdiutil`/`lipo`.

**Spec:** `docs/superpowers/specs/2026-12-12-github-release-mit-windows-design.md`

## Global Constraints

- Final license is MIT. After Task 2 and Task 10, `grep -rn "GPL" Cargo.toml README.md LICENSE src scripts` must return nothing.
- No dependency may be GPL-only: `cargo metadata --format-version 1 | jq '.packages[] | select(.license != null and (.license | test("GPL"; "i")))'` must list only `r-efi`/`self_cell` (they offer MIT/Apache alternatives) and nothing owned by this repo after Task 2.
- Windows acceptance = `windows-latest` builds the installer; no runtime smoke test is required. Release notes mark the Windows build as preview.
- Public repo is created fresh from the final tree (no old git history). Local commits are fine.
- App UI stays Chinese; README is Chinese with an English intro.
- macOS deployment target stays 13.0; bundle id stays `app.ophel.atlas.desktop`.
- Keep the existing test suite green on macOS after every task.

## Review Focus

- Mermaid diagrams with Chinese labels on Windows: glyphs must not disappear because the SVG font stack lacks a CJK family. Pinned by the `svg_for_render` test in Task 1.
- A Windows user with a roaming profile or custom install directory: `library.json` must land in `%APPDATA%\Ophel Atlas`, never next to the executable or in the current directory. Pinned by the `data_dir_with` test in Task 3.
- macOS first launch after download: the unsigned app is quarantined; README must give both the right-click-open and `xattr` routes. Checked in Task 10.
- Windows SmartScreen: the unsigned installer shows a warning; README/Release notes must say how to proceed. Checked in Task 10.
- Shortcut hints must match real bindings on both platforms (`⌘`/`Ctrl`): a user pressing the hint must trigger the action. Pinned by `shortcut_labels_match_the_platform` and the `secondary-2` test in Task 4.

---

### Task 1: Replace flowmaid with the MIT Mermaid renderer

**Files:**
- Modify: `Cargo.toml`
- Modify: `src/rich_render.rs:112` (call site), `src/rich_render.rs:859-871` (`svg_for_render`), `src/rich_render.rs:1008+` (tests)
- Test: `src/rich_render.rs` tests module

**Interfaces:**
- Consumes: `mermaid_rs_renderer::render(&str) -> Result<String, E>` (E implements `Display`).
- Produces: `fn svg_for_render(svg: &str) -> String` keeps its name and signature; replaces both `font-family="Helvetica, Arial, sans-serif"` and `font-family="sans-serif"` with the platform CJK stack.

- [ ] **Step 1: Add the MIT dependency and remove the GPL one**

In `Cargo.toml`, delete `flowmaid = "0.40.2"` and add:

```toml
mermaid-rs-renderer = { version = "0.3", default-features = false }
```

- [ ] **Step 2: Write the failing tests**

Append inside `mod tests` in `src/rich_render.rs`:

```rust
#[test]
fn mermaid_renders_svg_with_chinese_labels() {
    let svg = mermaid_rs_renderer::render("flowchart TD\n  A[开始] --> B[结束]\n")
        .expect("mermaid render");
    assert!(svg.starts_with("<svg"), "{svg}");
    assert!(svg.contains("开始"), "CJK label missing from SVG");
}

#[test]
fn svg_for_render_uses_platform_cjk_stack() {
    let source = "<svg><text font-family=\"sans-serif\">中文</text></svg>";
    let rendered = super::svg_for_render(source);
    let expected = if cfg!(target_os = "macos") {
        "PingFang SC"
    } else if cfg!(target_os = "windows") {
        "Microsoft YaHei UI"
    } else {
        "Noto Sans CJK SC"
    };
    assert!(rendered.contains(expected), "{rendered}");
    assert!(!rendered.contains("font-family=\"sans-serif\""), "{rendered}");
}
```

Add `svg_for_render` to the `use super::{...}` list in the tests module.

- [ ] **Step 3: Run tests to verify they fail**

Run: `cargo test svg_for_render_uses_platform_cjk_stack`
Expected: FAIL to compile (unknown crate `mermaid_rs_renderer` / not in scope).

- [ ] **Step 4: Swap the call site and font rewrite**

`src/rich_render.rs:112`: replace `flowmaid::render_svg(&code)` with `mermaid_rs_renderer::render(&code)`.

Replace `svg_for_render` with:

```rust
/// Mermaid engines emit a generic sans-serif family. usvg resolves families by
/// exact name and a Latin-only family drops CJK glyphs, so rewrite the family
/// to a platform stack that covers Chinese labels.
fn svg_for_render(svg: &str) -> String {
    let family = if cfg!(target_os = "macos") {
        "PingFang SC, Helvetica, Arial, sans-serif"
    } else if cfg!(target_os = "windows") {
        "Microsoft YaHei UI, Segoe UI, Arial, sans-serif"
    } else {
        "Noto Sans CJK SC, DejaVu Sans, sans-serif"
    };
    let replacement = format!("font-family=\"{family}\"");
    let mut out = svg.to_string();
    for source in [
        "font-family=\"Helvetica, Arial, sans-serif\"",
        "font-family=\"sans-serif\"",
    ] {
        out = out.replace(source, &replacement);
    }
    out
}
```

If `mermaid_rs_renderer`'s error type does not implement `Display`, change the `Err(error)` arm at `src/rich_render.rs:134` to `format!("Mermaid 渲染失败：{error:?}")`.

- [ ] **Step 5: Run the tests**

Run: `cargo test rich_render::tests`
Expected: PASS (all tests, including the two new ones).

- [ ] **Step 6: Run the full suite and commit**

Run: `cargo fmt --check && cargo test`
Expected: PASS.

```bash
git add Cargo.toml Cargo.lock src/rich_render.rs
git commit -m "Replace flowmaid with MIT mermaid-rs-renderer"
```

---

### Task 2: MIT license, metadata, and an original app icon

**Files:**
- Create: `LICENSE`
- Create: `assets/icon.svg`
- Modify: `assets/icon.png` (replace), create `assets/icon.ico`
- Modify: `Cargo.toml` (`license` field)
- Modify: `scripts/bundle-macos.sh` (`NSHumanReadableCopyright` value)

**Interfaces:**
- Produces: `assets/icon.png` (1024×1024 PNG), `assets/icon.ico` (multi-size), `assets/icon.svg` source. Later tasks and the bundle script consume the PNG/ICO.

- [ ] **Step 1: Write the MIT LICENSE**

Create `LICENSE` with the standard MIT text and this first line:

```
MIT License

Copyright (c) 2026 sichengli
```

- [ ] **Step 2: Update crate metadata and bundle copyright**

In `Cargo.toml`, change `license = "GPL-3.0-only"` to `license = "MIT"`.

In `scripts/bundle-macos.sh`, change the `NSHumanReadableCopyright` string to:

```
MIT License. Information architecture follows Ophel Atlas.
```

- [ ] **Step 3: Add the original icon source**

Create `assets/icon.svg` with exactly this artwork (an original compass/atlas mark, not a copy of the ophel spiral):

```svg
<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#8B6CFF"/>
      <stop offset="1" stop-color="#4A2BC2"/>
    </linearGradient>
    <radialGradient id="glow" cx="0.35" cy="0.3" r="0.75">
      <stop offset="0" stop-color="#FFFFFF" stop-opacity="0.28"/>
      <stop offset="1" stop-color="#FFFFFF" stop-opacity="0"/>
    </radialGradient>
  </defs>
  <rect x="64" y="64" width="896" height="896" rx="208" fill="url(#bg)"/>
  <rect x="64" y="64" width="896" height="896" rx="208" fill="url(#glow)"/>
  <circle cx="512" cy="512" r="268" fill="none" stroke="#FFFFFF" stroke-opacity="0.92" stroke-width="44"/>
  <g fill="#FFFFFF" fill-opacity="0.92">
    <rect x="494" y="196" width="36" height="64" rx="18"/>
    <rect x="494" y="764" width="36" height="64" rx="18"/>
    <rect x="196" y="494" width="64" height="36" rx="18"/>
    <rect x="764" y="494" width="64" height="36" rx="18"/>
  </g>
  <path d="M512 300 L604 512 L512 724 L420 512 Z" fill="#FFFFFF"/>
  <path d="M512 300 L512 512 L420 512 Z" fill="#D9CCFF"/>
  <circle cx="512" cy="512" r="54" fill="#4A2BC2" stroke="#FFFFFF" stroke-width="26"/>
</svg>
```

- [ ] **Step 4: Rasterize PNG and ICO**

Run:

```bash
rsvg-convert -w 1024 -h 1024 assets/icon.svg -o assets/icon.png
magick assets/icon.png -define icon:auto-resize=256,128,64,48,32,16 assets/icon.ico
```

Verify: `file assets/icon.png` reports PNG 1024×1024; `magick identify assets/icon.ico` lists sizes 256…16.

- [ ] **Step 5: Verify no GPL text remains in metadata and commit**

Run: `grep -rn "GPL" Cargo.toml LICENSE scripts/bundle-macos.sh`
Expected: no output.

```bash
git add LICENSE Cargo.toml assets/icon.svg assets/icon.png assets/icon.ico scripts/bundle-macos.sh
git commit -m "Relicense as MIT and add an original icon"
```

---

### Task 3: Platform data directory and home resolution

**Files:**
- Modify: `src/store.rs:18-26`
- Modify: `src/discover.rs:242-252`
- Test: `src/store.rs` tests module

**Interfaces:**
- Produces: `pub(crate) fn home_dir() -> PathBuf` in `store.rs` (replaces `discover::home`), and `fn data_dir_with(env: impl Fn(&str) -> Option<String>) -> PathBuf` used by tests.
- `data_dir()` keeps its public signature.

- [ ] **Step 1: Write the failing test**

Add to `mod tests` in `src/store.rs`:

```rust
#[test]
fn data_dir_prefers_override_then_platform_location() {
    assert_eq!(
        data_dir_with(|key| (key == "OPHEL_DATA_DIR").then(|| "/tmp/ophel-x".into())),
        PathBuf::from("/tmp/ophel-x")
    );
    #[cfg(target_os = "macos")]
    assert_eq!(
        data_dir_with(|key| (key == "HOME").then(|| "/Users/me".into())),
        PathBuf::from("/Users/me/Library/Application Support/Ophel Atlas")
    );
    #[cfg(target_os = "windows")]
    assert_eq!(
        data_dir_with(|key| (key == "APPDATA").then(|| r"C:\Users\me\AppData\Roaming".into())),
        PathBuf::from(r"C:\Users\me\AppData\Roaming").join("Ophel Atlas")
    );
}
```

Ensure `PathBuf` is in scope in the tests module.

- [ ] **Step 2: Run the test to verify it fails**

Run: `cargo test data_dir_prefers_override_then_platform_location`
Expected: FAIL — `data_dir_with` not defined.

- [ ] **Step 3: Implement the platform-aware paths**

Replace `store::data_dir` with:

```rust
fn data_dir_with(env: impl Fn(&str) -> Option<String>) -> PathBuf {
    if let Some(dir) = env("OPHEL_DATA_DIR") {
        return PathBuf::from(dir);
    }
    if cfg!(target_os = "windows") {
        if let Some(appdata) = env("APPDATA") {
            return PathBuf::from(appdata).join("Ophel Atlas");
        }
    }
    let home = env("HOME")
        .or_else(|| env("USERPROFILE"))
        .unwrap_or_else(|| ".".into());
    PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("Ophel Atlas")
}

pub fn data_dir() -> PathBuf {
    data_dir_with(|key| std::env::var(key).ok())
}

/// Cross-platform user home. Windows sets `USERPROFILE`; Unix uses `HOME`.
pub(crate) fn home_dir() -> PathBuf {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    PathBuf::from(home)
}
```

On Windows the `HOME`/`USERPROFILE` fallback is unreachable when `APPDATA` exists; that is intended.

In `src/discover.rs`, delete `fn home()` and make `home_join` use `crate::store::home_dir()`.

- [ ] **Step 4: Run tests**

Run: `cargo test data_dir_prefers_override_then_platform_location && cargo test`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/store.rs src/discover.rs
git commit -m "Resolve data and home directories per platform"
```

---

### Task 4: Platform shortcuts, labels, and monospace font

**Files:**
- Modify: `src/main.rs:29-44`
- Modify: `src/app.rs:5221-5275` (shortcut help), `src/app.rs:8081-8087` (test)
- Test: `src/app.rs` `cmd_2_switches_to_discover`

**Interfaces:**
- Produces: `fn shortcut_defs() -> [(&'static str, &'static str); 12]`, `fn mod_key_label() -> &'static str`, `fn mono_font_family() -> &'static str` in `app.rs`.
- Bindings use GPUI's `secondary-` prefix (Cmd on macOS, Ctrl elsewhere).

- [ ] **Step 1: Write the failing label test and update the binding test**

In `src/app.rs` tests, add:

```rust
#[test]
fn shortcut_labels_match_the_platform() {
    let first = if cfg!(target_os = "macos") { "⌘ 1" } else { "Ctrl 1" };
    assert_eq!(super::shortcut_defs()[0], (first, "对话"));
}
```

Also change the existing test's binding and keystroke:

```rust
cx.bind_keys([KeyBinding::new("secondary-2", OphelSwitchDiscover, None)]);
...
cx.simulate_keystrokes(handle, "secondary-2");
```

Rename that test function to `secondary_2_switches_to_discover`.

- [ ] **Step 2: Run the label test to verify it fails**

Run: `cargo test shortcut_labels_match_the_platform`
Expected: FAIL — `shortcut_defs` not defined.

- [ ] **Step 3: Switch bindings and labels**

In `src/main.rs`, replace every `"cmd-` prefix with `"secondary-` (13 bindings; keep `"escape"` unchanged).

In `src/app.rs`, replace the inline `shortcut_defs` array with a helper and use it:

```rust
fn mod_key_label() -> &'static str {
    if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" }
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

fn shortcut_defs() -> [(&'static str, &'static str); 12] {
    if cfg!(target_os = "macos") {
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
```

In the settings render function, change `for (key, label) in shortcut_defs {` to `for (key, label) in shortcut_defs() {`, change `.font_family("Menlo")` to `.font_family(mono_font_family())`, and change the note to:

```rust
.child(format!(
    "输入框获得焦点时，带 {} 的组合键仍然有效",
    mod_key_label()
))
```

- [ ] **Step 4: Run tests and verify labels**

Run: `cargo test shortcut_labels_match_the_platform && cargo test secondary_2_switches_to_discover && cargo test`
Expected: PASS.

On macOS also run `cargo run`, open 设置, and confirm the shortcut card still shows `⌘`.

- [ ] **Step 5: Commit**

```bash
git add src/main.rs src/app.rs
git commit -m "Use platform-native shortcuts and labels"
```

---

### Task 5: Windows local-history discovery paths

**Files:**
- Modify: `src/discover.rs:832-844` (Zed), `1029-1041` (Cursor), `1240-1296` (VS Code/Cline)

**Interfaces:**
- Produces: `fn vscode_bases() -> Vec<PathBuf>` (all candidate `User` directories, existing or not) and `fn vscode_global_storage_roots() -> Vec<PathBuf>` (existing roots plus `.vscode-server`).

- [ ] **Step 1: Add Windows branches for Zed and Cursor**

`zed_threads_db`:

```rust
fn zed_threads_db() -> PathBuf {
    if cfg!(target_os = "windows") {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("Zed").join("threads").join("threads.db");
        }
    }
    if cfg!(target_os = "macos") {
        home_join(&["Library", "Application Support", "Zed", "threads", "threads.db"])
    } else {
        home_join(&[".local", "share", "zed", "threads", "threads.db"])
    }
}
```

`cursor_roots`:

```rust
fn cursor_roots() -> Vec<PathBuf> {
    if cfg!(target_os = "windows") {
        if let Ok(roaming) = std::env::var("APPDATA") {
            return vec![PathBuf::from(roaming).join("Cursor").join("User")];
        }
    }
    if cfg!(target_os = "macos") {
        vec![home_join(&["Library", "Application Support", "Cursor", "User"])]
    } else {
        vec![home_join(&[".config", "Cursor", "User"])]
    }
}
```

- [ ] **Step 2: Split VS Code base directories from existing roots**

Replace `vscode_global_storage_roots` with:

```rust
fn vscode_bases() -> Vec<PathBuf> {
    let apps = ["Code", "Cursor", "Windsurf", "VSCodium"];
    let windows_root = if cfg!(target_os = "windows") {
        std::env::var("APPDATA").ok().map(PathBuf::from)
    } else {
        None
    };
    let mac = cfg!(target_os = "macos");
    apps.into_iter()
        .map(|app| {
            if let Some(base) = &windows_root {
                base.join(app).join("User")
            } else if mac {
                home_join(&["Library", "Application Support", app, "User"])
            } else {
                home_join(&[".config", app, "User"])
            }
        })
        .collect()
}

fn vscode_global_storage_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = vscode_bases()
        .into_iter()
        .map(|base| base.join("globalStorage"))
        .filter(|base| base.is_dir())
        .collect();
    roots.push(home_join(&[".vscode-server", "data", "User", "globalStorage"]));
    roots
}
```

- [ ] **Step 3: Fix the Cline "missing" report root**

In `scan_cline`, replace the hardcoded `home_join(&["Library", ...])` root with:

```rust
let mut root = vscode_bases()
    .into_iter()
    .next()
    .map(|base| base.join("globalStorage").join("saoudrizwan.claude-dev").join("tasks"))
    .unwrap_or_else(|| home_join(&["globalStorage"]));
```

Remove the now-unused `".vscode-server"` duplicate handling if it moved into `vscode_global_storage_roots`.

- [ ] **Step 4: Run the suite**

Run: `cargo fmt --check && cargo test discover`
Expected: PASS (macOS behavior unchanged).

- [ ] **Step 5: Commit**

```bash
git add src/discover.rs
git commit -m "Discover local agent history on Windows"
```

---

### Task 6: Cross-platform export fonts

**Files:**
- Modify: `src/image_export.rs:23` and the `format!` at `:135`

**Interfaces:**
- Produces: `fn font_family() -> &'static str` replacing the `FONT_FAMILY` constant.

- [ ] **Step 1: Replace the constant with a platform helper**

```rust
fn font_family() -> &'static str {
    if cfg!(target_os = "macos") {
        "PingFang SC,Hiragino Sans GB,Arial Unicode MS,sans-serif"
    } else if cfg!(target_os = "windows") {
        "Microsoft YaHei,SimHei,Segoe UI,Arial,sans-serif"
    } else {
        "Noto Sans CJK SC,DejaVu Sans,sans-serif"
    }
}
```

At the SVG `format!` call, bind `let font = font_family();` before the format string and replace `{FONT_FAMILY}` with `{font}`.

- [ ] **Step 2: Verify the existing image export still renders**

Run: `cargo test renders_a_png_with_expected_width`
Expected: PASS.

- [ ] **Step 3: Commit**

```bash
git add src/image_export.rs
git commit -m "Use a platform CJK font stack for long-image export"
```

---

### Task 7: macOS universal bundle and DMG script

**Files:**
- Modify: `scripts/bundle-macos.sh`

**Interfaces:**
- Produces: `scripts/bundle-macos.sh universal` builds `dist/Ophel Atlas.app` from a lipo-merged binary and writes `dist/Ophel-Atlas-<version>.dmg`.

- [ ] **Step 1: Add the universal profile and version injection**

Change the usage comment to `[debug|release|universal]`. Replace the build block with:

```bash
VERSION="${APP_VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)}"

if [[ "$PROFILE" == "universal" ]]; then
  rustup target add x86_64-apple-darwin aarch64-apple-darwin
  cargo build --release --target x86_64-apple-darwin
  cargo build --release --target aarch64-apple-darwin
  mkdir -p "$ROOT/target/universal"
  lipo -create \
    "$ROOT/target/x86_64-apple-darwin/release/ophel-atlas" \
    "$ROOT/target/aarch64-apple-darwin/release/ophel-atlas" \
    -output "$ROOT/target/universal/ophel-atlas"
  BIN="$ROOT/target/universal/ophel-atlas"
elif [[ "$PROFILE" == "release" ]]; then
  cargo build --release
  BIN="$ROOT/target/release/ophel-atlas"
else
  cargo build
  BIN="$ROOT/target/debug/ophel-atlas"
fi
```

- [ ] **Step 2: Inject the version into Info.plist**

Change the heredoc opening from `<<'PLIST'` to `<<PLIST`, and replace the version values:

```xml
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
```

No other `$` appears in the plist body, so expansion is safe.

- [ ] **Step 3: Ad-hoc sign and build the DMG**

After `echo "Bundled $APP"`, append:

```bash
codesign --force --deep --sign - "$APP"

if [[ "$PROFILE" == "universal" ]]; then
  DMG="$ROOT/dist/Ophel-Atlas-$VERSION.dmg"
  rm -f "$DMG"
  hdiutil create -volname "Ophel Atlas" -srcfolder "$APP" -ov -format UDZO "$DMG"
  echo "DMG $DMG"
fi
```

Also update the `NSHumanReadableCopyright` value if Task 2 has not already done so.

- [ ] **Step 4: Verify the debug path locally**

Run: `APP_VERSION=0.1.0 scripts/bundle-macos.sh debug && plutil -p "dist/Ophel Atlas.app/Contents/Info.plist" | grep -E 'ShortVersion|Copyright'`
Expected: app rebuilt; version `0.1.0`; copyright mentions MIT.

Run: `bash -n scripts/bundle-macos.sh`
Expected: no syntax errors.

- [ ] **Step 5: Commit**

```bash
git add scripts/bundle-macos.sh
git commit -m "Package a universal macOS app and DMG"
```

---

### Task 8: Windows Inno Setup installer

**Files:**
- Create: `scripts/windows/ophel-atlas.iss`

**Interfaces:**
- Consumes: `target\release\ophel-atlas.exe`, `assets\icon.ico`, `LICENSE`.
- Produces: `dist\Ophel-Atlas-Setup-<version>.exe`; accepts `iscc /DAppVersion=<version>`.

- [ ] **Step 1: Write the installer script**

```ini
#define AppName "Ophel Atlas"
#define AppPublisher "Ophel Atlas"
#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

[Setup]
AppId={{6F0F0F3E-2C4A-4C21-9A7B-2B5E1F7C9A11}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher={#AppPublisher}
DefaultDirName={autopf}\Ophel Atlas
DisableDirPage=no
DefaultGroupName=Ophel Atlas
OutputDir=..\..\dist
OutputBaseFilename=Ophel-Atlas-Setup-{#AppVersion}
SetupIconFile=..\..\assets\icon.ico
UninstallDisplayIcon={app}\ophel-atlas.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile=..\..\LICENSE

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\..\target\release\ophel-atlas.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Ophel Atlas"; Filename: "{app}\ophel-atlas.exe"
Name: "{autodesktop}\Ophel Atlas"; Filename: "{app}\ophel-atlas.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\ophel-atlas.exe"; Description: "{cm:LaunchProgram,Ophel Atlas}"; Flags: nowait postinstall skipifsilent
```

- [ ] **Step 2: Verify the script is syntactically plausible**

Run: `grep -n "DefaultDirName\|DisableDirPage" scripts/windows/ophel-atlas.iss`
Expected: `DefaultDirName={autopf}\Ophel Atlas` and `DisableDirPage=no` (the directory page is shown).

The real compile check happens in CI (Task 9); no local Inno Setup exists on macOS.

- [ ] **Step 3: Commit**

```bash
git add scripts/windows/ophel-atlas.iss
git commit -m "Add a Windows installer with a selectable install directory"
```

---

### Task 9: GitHub Actions release workflow

**Files:**
- Create: `.github/workflows/release.yml`

**Interfaces:**
- Consumes: `scripts/bundle-macos.sh universal`, `scripts/windows/ophel-atlas.iss`.
- Produces: a GitHub Release for tag `v*` with `Ophel-Atlas-<v>.dmg` and `Ophel-Atlas-Setup-<v>.exe`.

- [ ] **Step 1: Write the workflow**

```yaml
name: Release

on:
  push:
    tags: ["v*"]

permissions:
  contents: write

jobs:
  macos:
    runs-on: macos-14
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
        with:
          targets: x86_64-apple-darwin,aarch64-apple-darwin
      - uses: Swatinem/rust-cache@v2
      - name: Resolve version
        id: version
        run: echo "value=${GITHUB_REF_NAME#v}" >> "$GITHUB_OUTPUT"
      - name: Build universal app and DMG
        run: APP_VERSION="${{ steps.version.outputs.value }}" scripts/bundle-macos.sh universal
      - uses: actions/upload-artifact@v4
        with:
          name: macos-dmg
          path: dist/*.dmg

  windows:
    runs-on: windows-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - uses: Swatinem/rust-cache@v2
      - name: Resolve version
        id: version
        shell: bash
        run: echo "value=${GITHUB_REF_NAME#v}" >> "$GITHUB_OUTPUT"
      - name: Build release binary
        run: cargo build --release
      - name: Install Inno Setup
        run: choco install innosetup --no-progress -y
      - name: Build installer
        shell: cmd
        run: iscc /DAppVersion=${{ steps.version.outputs.value }} scripts\windows\ophel-atlas.iss
      - uses: actions/upload-artifact@v4
        with:
          name: windows-setup
          path: dist/*.exe

  release:
    needs: [macos, windows]
    runs-on: ubuntu-latest
    steps:
      - uses: actions/download-artifact@v4
        with:
          path: artifacts
      - uses: softprops/action-gh-release@v2
        with:
          files: |
            artifacts/macos-dmg/*.dmg
            artifacts/windows-setup/*.exe
          generate_release_notes: true
          body: |
            macOS: universal (Intel + Apple Silicon), unsigned — right-click → Open on first launch.
            Windows: preview build, unsigned — choose the install directory in the wizard; SmartScreen may warn.
```

- [ ] **Step 2: Validate YAML**

Run: `ruby -ryaml -e 'YAML.load_file(".github/workflows/release.yml"); puts "ok"'`
Expected: `ok`. (If Ruby lacks Psych, use `python3 -c "import yaml,sys; yaml.safe_load(open(sys.argv[1])); print('ok')" .github/workflows/release.yml`.)

- [ ] **Step 3: Commit**

```bash
git add .github/workflows/release.yml
git commit -m "Build and publish release artifacts on tags"
```

---

### Task 10: README rewrite

**Files:**
- Modify: `README.md`
- Read: `docs/screenshots/*.png` (existing images only)

**Interfaces:**
- Produces: public-facing README; all download links are repo-relative.

- [ ] **Step 1: Restructure the README**

Replace the current header and add, in this order:

1. `# Ophel Atlas` + one-line Chinese positioning.
2. English intro (3–4 sentences): "A local-first desktop reader for AI conversations… Rust + GPUI… data stays on your machine."
3. Download table:
   - macOS (Intel + Apple Silicon): `Ophel-Atlas-<version>.dmg` → link `../../releases/latest`
   - Windows (x64, preview): `Ophel-Atlas-Setup-<version>.exe` → same link
4. First-run notes:
   - macOS unsigned build: right-click the app → 打开, or `xattr -dr com.apple.quarantine "/Applications/Ophel Atlas.app"`.
   - Windows unsigned preview: SmartScreen → 更多信息 → 仍要运行; installer lets you pick the directory.
5. Keep 功能 / 导入格式 / 本地历史发现 / 代码结构 / 已知范围, updating:
   - Data locations: macOS `~/Library/Application Support/Ophel Atlas/library.json`; Windows `%APPDATA%\Ophel Atlas\library.json`; `OPHEL_DATA_DIR` overrides both.
   - Shortcuts: show `⌘` on macOS and `Ctrl` on Windows.
   - Remove "Windows/Linux 打包" from the not-covered list (keep Linux).
6. New sections: 从源码构建 (`cargo run`, tests), 打包与发布 (`scripts/bundle-macos.sh universal`, `iscc /DAppVersion=… scripts/windows/ophel-atlas.iss`, tag flow).
7. 许可: MIT, with "信息架构与设计规范参考 ophel" and a third-party list: `mermaid-rs-renderer` (MIT), `ratex-gpui` (MIT), `resvg`/`usvg` (MPL-2.0), `gpui-kit`/`gpui-component` (Apache-2.0), `rusqlite`, `zstd`, `ureq`.

- [ ] **Step 2: Verify no GPL claims remain**

Run: `grep -n "GPL\|flowmaid" README.md`
Expected: no output.

Run: `grep -n "MIT\|APPDATA\|Setup-" README.md`
Expected: matches for all three.

- [ ] **Step 3: Commit**

```bash
git add README.md
git commit -m "Document downloads, platforms, and the MIT license"
```

---

### Task 11: Final verification

**Files:** none (verification only).

- [ ] **Step 1: Format, test, build**

Run: `cargo fmt --check && cargo test && cargo build`
Expected: all PASS.

- [ ] **Step 2: Verify the license graph**

Run:

```bash
cargo metadata --format-version 1 \
  | jq -r '.packages[] | select(.license != null and (.license | test("GPL"; "i"))) | "\(.name) \(.version) \(.license)"'
```

Expected: only `r-efi` and `self_cell` lines (both offer MIT/Apache); no `flowmaid`, no `ophel-atlas` GPL line.

- [ ] **Step 3: Verify no GPL leftovers**

Run: `grep -rn "GPL\|flowmaid" Cargo.toml Cargo.lock README.md LICENSE src scripts assets`
Expected: no output (Cargo.lock is regenerated by Task 1).

- [ ] **Step 4: Smoke-test Mermaid rendering**

Run the app against a throwaway data dir: `OPHEL_DATA_DIR=/tmp/ophel-mermaid-smoke cargo run`.
Open the seeded demo conversation that contains a Mermaid block (`src/model.rs:1037`), confirm the diagram renders and Chinese labels are visible. Close the app.

- [ ] **Step 5: Verify the macOS bundle**

Run: `APP_VERSION=0.1.0 scripts/bundle-macos.sh debug && open "dist/Ophel Atlas.app"`
Confirm the window opens with the new icon in the Dock. Quit.

- [ ] **Step 6: Confirm the tree is clean**

Run: `git status --short`
Expected: only the plan/spec files untracked if they were not committed by the tasks.
