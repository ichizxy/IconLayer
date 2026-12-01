# 桌面绘制 · 交接

正式程序在 `app/`。它与原型共用 `desktop_surface` 和同一份 Win32 窗口源码；`organizer/` 提供独立模型。根目录的 `src/` 是上一版产品，不参与新版构建和运行。

## 从仓库根目录开工

```powershell
cargo run -- --preview
cargo test -p organizer
cargo run -p organizer -- smoke
```

第一条打开可丢弃的样例窗口，后两条不打开窗口。**裸 `cargo run` 会尝试接管真实桌面**，不要当作例行测试。托盘选「恢复原生桌面并退出」或按 **Ctrl+Alt+Shift+D** 回退。

## 已交付：正式桌面右键菜单

已验证的 [Windows Release](../target/desktop-drawing-5ec7c60/release/desktop-drawing.exe) 来自 `5ec7c60`；`0ef9bba` 只调整测试模块的位置。图标和多选的右键、菜单键、**Shift+F10** 共用 Windows Shell 菜单；重命名保留位置和选择，空白「刷新」重读各屏。本机 Windows 10 的背景菜单没有 Explorer 视图的「查看／排序」。见[构建和验证记录](../test/output/desktop-drawing/context-menu-check/release-5ec7c60/README.md)。

## 按任务找源码

| 改动方向 | 源码入口 |
| --- | --- |
| 正式入口与托盘 | [app/src/main.rs](../app/src/main.rs)、[application.rs](../test/experiments/self_draw_desktop/window/application.rs)：在托盘就绪后才允许接管，退出沿独立守护的恢复路径。 |
| 归属、Dock 或图标覆盖 | [organizer/src/lib.rs](../organizer/src/lib.rs)：`Command` 提交模型变更，返回带版本的 `Commit`；无变化不发增量。 |
| 真实项目投影 | [live.rs](../test/experiments/self_draw_desktop/live.rs)：Explorer 提供清单、名称和位置；模型快照提供可显示项目及身份，绘制会话分配临时编号。 |
| 自绘窗口 | [window.rs](../test/experiments/self_draw_desktop/window.rs)：现有 Win32 输入、绘制、命中和窗口动作。 |

盒子只改主归属，Dock 只存引用，图标覆盖只改应用记录，不改源文件或快捷方式。窗口内的盒子、Dock 和持久保存尚未接入；见[产品与架构](产品与架构.md)。

## 下一步：双击图标打不开

用户报告正式接管中双击图标打不开；尚未确认具体目标类型，未复现也未修复。先分清是没有生成打开动作，还是动作到了宿主却被拒绝：

1. [窗口消息](../test/experiments/self_draw_desktop/window.rs) `procedure` 把左键按下／弹起交给 [输入状态机](../test/experiments/self_draw_desktop/input.rs) `Input::left_up`。它按系统单／双击设置、命中、时间和位移决定是否发出 `Action::Open`。`Window::execute` 再调用宿主；Enter 也使用这条动作路径。
2. 优先查 [真实宿主](../test/experiments/self_draw_desktop/live.rs) `LiveHost::open` / `safe_open`：现有白名单会在调用 Shell 之前拒绝 `.lnk`、`.url` 和 `.exe`。允许的真实文件用 `ShellExecuteW` 的 `open` 动词，受支持的虚拟项用 PIDL。正式右键的「打开」另走同一 `IContextMenu` 的 `InvokeCommand`，所以右键能打开并不能验证双击。
3. [普通预览](../test/experiments/self_draw_desktop/fixture.rs)走 `Fixture::open_target`：快捷方式只能解析到夹具内的目录或 TXT，不会执行原快捷方式及其参数。请用自建、可丢弃的快捷方式、普通文件和目录验证正式打开路径；保留普通预览的限制。常用快捷方式应在明确的用户手势后交给 Windows 正常打开，不自动执行用户文件。

```powershell
cargo test --locked --offline --example self_draw_desktop double_click_emits_one_open
cargo test --locked --offline --example self_draw_desktop native_menus_keep_commands
```

第一条验证手势发出一次打开动作，第二条验证原生菜单选择；都不证明真实宿主已成功打开目标。先用隔离样例验证从手势到 Shell 执行的结果，再考虑切换当前桌面。更多命令见[开发与验证](开发与验证.md)。

原型的 `cargo run --example self_draw_desktop` 仍默认打开夹具；它只有在显式传入 `--takeover-desktop` 时才接管。正式程序和原型都保留 `--status-desktop`、`--restore-desktop`，恢复时选用实际启动会话的程序。
