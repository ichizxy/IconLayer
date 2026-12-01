# 自绘桌面预览

## 接管当前 Windows 桌面

从仓库根目录运行（此命令会保持运行）：

```powershell
cargo run --example self_draw_desktop -- --takeover-desktop
```

按 **Ctrl+Alt+Shift+D** 恢复 Explorer。也可以在另一个 PowerShell 中查看状态或恢复：

```powershell
& .\target\debug\examples\self_draw_desktop.exe --status-desktop
& .\target\debug\examples\self_draw_desktop.exe --restore-desktop
```

接管使用 Explorer 工作区中的每屏子层，显示实际桌面项目，包括公共项目和系统项目，底层仍是系统壁纸。隐藏原生图标前先完成绘制并启动独立守护。关闭或崩溃会恢复原图标窗口；原窗口已隐藏时拒绝接管。显示器配置、Explorer 宿主或守护失效会结束本次接管。不开机自启，不写实际桌面排列或系统设置。

真实模式的整理只在当前会话有效，框选和重排不跨屏。拖向空白处时按移动距离吸附，与抓住图标的哪一侧无关。自由摆放保留原有位置，包括屏边仍可见的图标；含自由图标的选区保持相对间距，撞到其它图标时整组留在原地。新增项目优先使用原生位置；与现有图标冲突时放到最近的安全空格，保留已重排的项目。无法安置全部项目时交还 Explorer。

可以明确打开单个本地普通目录、文本文档、PDF、常见图片，以及「此电脑」「回收站」「网络」系统项；离线文件、重解析点、快捷方式、脚本和可执行文件不启动。不会执行真实桌面文件的拖放、属性页或背景菜单命令。恢复后原生 Explorer 操作照常。

普通文件夹的内容变化时，自绘窗口只更新受影响的 Shell 图标，保留现有排布和选择。

真实桌面子层不固定鼠标箭头，指针由 Windows 的父窗口和系统光标路由决定；预览窗口仍使用标准箭头。

### 独立控制左下箭头和右下盾牌

预览和接管都接受 `--shortcut-arrow system|hide|show`、`--admin-shield system|hide|show`；默认遵循 Shell。箭头开关控制 `.lnk` 和 `.url` 的标准可分离箭头；盾牌的 `show` 仅用于 Shell 明确要求提升或已设置 RunAs 的快捷方式。嵌在图片中的标志和第三方 Shell 角标保持原样。

开关只影响本次启动的画面，不更改运行权限、快捷方式、UAC 或 Explorer。例：预览时隐藏箭头，对已知提升项目显示盾牌：

```powershell
cargo run --example self_draw_desktop --target-dir target/self-draw-icon-check -- --shortcut-arrow hide --admin-shield show
```

当前接管仍运行旧版时，先用旧版恢复，再选用新版和新参数：

```powershell
$new = (Resolve-Path .\target\self-draw-icon-check\debug\examples\self_draw_desktop.exe).Path
& .\target\debug\examples\self_draw_desktop.exe --restore-desktop
if ($LASTEXITCODE -eq 0) { & $new --takeover-desktop --shortcut-arrow hide --admin-shield show }
```

## 夹具预览

在 Windows 上，从仓库根目录运行：

```powershell
cargo run --example self_draw_desktop
```

窗口直接显示在主屏工作区。用鼠标或方向键选中图标；按系统设置单击或双击打开。空白处拖动框选，拖动选区到空白处只改变排布，放到目标文件夹才执行 Shell 文件操作。按住 Ctrl 复制，Shift 移动，Ctrl+Shift 或 Alt 创建快捷方式。右键、菜单键和 Shift+F10 显示 Shell 菜单。Esc 取消当前手势，Alt+F4 关闭预览。

每次默认启动都会在 `test/output/self-draw-desktop/` 生成新的可丢弃夹具。预览不嵌入 Explorer、不替换桌面，不保存项目位置；只读取实际桌面的工作区、外观和壁纸设置。

右键菜单由 Windows Shell 生成。项目菜单可打开夹具内的可打开项目；单选普通 `.txt` 样例时，也可用「属性」查看原生属性窗口。请用「取消」关闭属性窗口；它仍是系统原生窗口，且仅作用于该夹具文件。其它项目命令和实际桌面背景菜单中的命令置灰，不会执行。

## 对照和测试

```powershell
& test/fixtures/self-draw-desktop/New-Fixture.ps1 -RunName reproduce
cargo run --example self_draw_desktop -- --fixture test/output/self-draw-desktop/reproduce --matte --inspect test/output/self-draw-desktop/reproduce.json
cargo test --example self_draw_desktop
```

`--matte` 使用固定的 RGB(32,48,64)，供原生对照；不改变系统壁纸。`--inspect` 记录物理像素坐标、选择、捕获和拖放结果。检查输出只写入该实验的输出目录。已有夹具不会被重建或覆盖。

`--takeover-preflight` 验证真实工作区和隐藏子层的首帧，但不隐藏原生图标。`--takeover-recovery-check` 只用自建窗口检查恢复和异常退出。

`& test/experiments/self_draw_desktop_evidence/Test-CursorRouting.ps1` 在隔离桌面检查 Win32 类光标与默认路由，不切换当前输入桌面。

保留了真实桌面采集与配对夹具时，可运行 `cargo test --locked --offline --example self_draw_desktop replay_real_desktop_fixture_without_window -- --ignored`，在不开窗、不发送输入的情况下复放同一格点的事件。新结果写到 `test/output/self-draw-desktop/real-desktop-test/model-replay/`，不覆盖原生采集或修复前的对照。框选缩回只留 A 时，选区和范围锚点应是 A，原有键盘焦点仍是 B；复放中的键盘接续只检验自绘模型。

## 接入与维护

- `host.rs` 是夹具和 Explorer 的共同入口：提供工作区、项目、图标和允许的 Shell 操作。新宿主实现这份接口，不需要重写选择或绘制。
- `window.rs` 将项目的原生坐标和会话排布投影为同一份物理像素几何，再把 Win32 事件交给输入模型。项目、位置、DPI 或工作区变化时更新命中快照；位置冲突以绘制图像为准，不用宽松的命中边距。
- `input/drag.rs` 在起拖时缓存格点和自由坐标的占位；同一目标格内只更新跟手偏移。与其它自由图标冲突时不提交部分重排。`render.rs` 读取已解析的绘制状态，不二次命中或提取图标。
- `window/folder_icons.rs` 合并目录通知；宿主只重取被标记的文件夹图标，像素有变化时替换对应 D2D 位图。重排、选择和悬停不会重取图标。

复跑两版的 Release 对照（84/168 项、隔离 Win32 桌面，不切换当前桌面）：

```powershell
& test/experiments/self_draw_desktop_evidence/Measure-DesktopHotPath.ps1 -Baseline 827216c -Candidate 84d6b89
```

结果写入 `test/output/self-draw-desktop/perf-refactor-check/`。消息处理和整帧绘制分开计时；绘制耗时不是显示刷新率。
