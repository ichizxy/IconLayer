# 桌面绘制

桌面绘制替换 Windows 桌面的图标层，保留壁纸、任务栏和原生 Shell。此目录可以独立构建和运行。

## 先试预览

在 Windows 上使用 Rust 1.88 或更新版本（MSVC 工具链）。从仓库根目录运行：

```powershell
cargo run --locked --manifest-path src/Cargo.toml --target-dir target/desktop-only-check -- --preview
```

预览窗口只显示临时样例，不接管桌面，不读取真实桌面的项目清单或布局。可在这里试用拖动、框选和临时隐藏图标；按 **Alt+F4** 退出。

## 接管与恢复

```powershell
cargo build --release --locked --manifest-path src/Cargo.toml --target-dir target/desktop-only-check
```

正式程序在 `target\desktop-only-check\release\desktop-drawing.exe`。不带参数启动会尝试接管真实桌面；如果已有接管会话，先用原会话的托盘恢复，再启动新版。不要覆盖正在运行的 EXE。

恢复原生桌面：点击托盘的 **恢复原生桌面并退出**，或按 **Ctrl+Alt+Shift+D**。守护进程也会在主进程异常退出时恢复 Explorer 图标。命令行提供 `--takeover-preflight`、`--status-desktop` 和 `--restore-desktop`；状态与恢复面向当前桌面接管，包括仍在运行的旧版；状态里的 `desktop_api` 表示该会话支持新版 Agent 命令。

### 摆放与 Shell

- 在托盘 **桌面摆放** 中选 **任意位置** 或 **对齐网格**；切换不会立即重排。拖动保持抓取点，**Ctrl+Z** 撤销布局动作。项目太多时，点左下角数字或按 **Ctrl+Shift+M** 找到暂未排入桌面的项目。
- 双击空白壁纸临时隐藏图标，再双击恢复。双击图标打开；**F2** 在原位重命名；右键打开 Windows 菜单。
- 正式桌面的复制、剪切、粘贴、拖入文件夹和回收站由 Windows 执行。拖到空白桌面的外部文件进入实际桌面目录；拖动现有图标重新摆放不会移动源文件，布局撤销也不会撤销 Shell 文件操作。
- 把现有图标拖到另一屏的桌面空白处，只更改图标位置。途经普通窗口也能跨屏摆放。
- **Ctrl+滚轮** 调整 Windows 桌面图标大小。单独更换图标用项目右键；快捷方式箭头和管理员盾牌在托盘 **设置 → 桌面图标**。

新版写入 `%LOCALAPPDATA%\DesktopDrawing` 下独立的布局、跨屏位置和角标设置文件。首次使用可读取旧版对应设置，原文件留给旧版继续使用。

## 用 Agent 读写预览

```powershell
cargo build --locked --manifest-path src/Cargo.toml --target-dir target/desktop-only-check
$exe = (Resolve-Path 'target\desktop-only-check\debug\desktop-drawing.exe').Path
$fixture = (& $exe --new-fixture | Select-Object -Last 1).Trim()
$state = "$fixture.layout.json"
$preview = Start-Process -FilePath $exe -ArgumentList "--preview --fixture `"$fixture`" --layout-state `"$state`"" -PassThru
'{"version":1,"op":"snapshot"}' | & $exe --desktop - --preview-pid $preview.Id | ConvertFrom-Json
```

等预览窗口出现后再读快照。复用相同夹具和布局文件即可继续上一次预览；不要在两个进程中同时使用同一布局。可另加 `--inspect "$fixture.inspect.json"` 保存预览报告。

用 `--desktop-help` 查看命令、字段和单位。修改布局时用 `snapshot.items[].id` 中的稳定 ID 和 `if_revision`，避免覆盖刚刚发生的变化。预览必须显式指定 `--preview-pid`；省略时只连接新版正式会话。带 `--desktop` 的调用不会启动接管或直接修改布局文件。

## 开发与验证

```powershell
cargo test --workspace --locked --manifest-path src/Cargo.toml --target-dir target/desktop-only-check
& target\desktop-only-check\debug\desktop-drawing.exe --takeover-recovery-check | Out-Host
```

守护检查使用隔离窗口，不切换到真实桌面接管。日常开发始终使用 `--preview` 或隔离测试。

- **入口与夹具**：[cli/main.rs](cli/main.rs) · [engine/engine.rs](engine/engine.rs) · [engine/fixture.rs](engine/fixture.rs)
- **桌面布局与 Agent 协议**：[model/src/lib.rs](model/src/lib.rs) · [engine/window/desktop_layout.rs](engine/window/desktop_layout.rs) · [engine/window/desktop_ipc.rs](engine/window/desktop_ipc.rs)
- **输入与绘制**：[engine/input.rs](engine/input.rs) · [engine/render.rs](engine/render.rs)
- **Shell 与恢复**：[engine/live.rs](engine/live.rs) · [engine/shell.rs](engine/shell.rs) · [engine/takeover_recovery.rs](engine/takeover_recovery.rs)
