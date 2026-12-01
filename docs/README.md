# 桌面绘制 · 交接

正式程序在 `app/`。它与原型共用 `desktop_surface` 和同一份 Win32 窗口源码；`organizer/` 提供独立模型。根目录的 `src/` 是上一版产品，不参与新版构建和运行。

## 从仓库根目录开工

```powershell
cargo run -- --preview
cargo test -p organizer
cargo run -p organizer -- smoke
```

第一条打开可丢弃的样例窗口，后两条不打开窗口。**裸 `cargo run` 会尝试接管真实桌面**，不要当作例行测试。托盘选「恢复原生桌面并退出」或按 **Ctrl+Alt+Shift+D** 回退。

## 已交付：正式桌面双击打开

正式接管下，双击所选图标（或按 Enter）由 Windows Shell 执行该项目的默认操作，不再按扩展名拒绝快捷方式或文件。普通预览仍只打开受限的夹具目标。

[独立 Windows Release](../target/desktop-drawing-open-fix/release/desktop-drawing.exe)；[复现与验证](开发与验证.md#在自建样例中验证正式双击)。

## 桌面图标设置

正式桌面的通知区域图标菜单提供「设置」。左栏进入「桌面图标」，可以一起或分别调整快捷方式箭头和管理员盾牌。更改立即应用并按用户保存；关闭设置窗口不会退出桌面绘制。要退出仍选「恢复原生桌面并退出」。

[独立 Windows Release](../target/desktop-drawing-badge-settings/release/desktop-drawing.exe)；[隔离验证](开发与验证.md#在隔离桌面验证图标角标设置)。

## 已交付：正式桌面右键菜单

正式接管时，空白处的菜单由 Explorer 弹出，沿用原生桌面及其菜单扩展；菜单结束后，自绘桌面重读各屏，保留未变项目的排布。图标单选、多选、菜单键和 **Shift+F10** 的项目菜单仍由自绘窗口呈现 Windows Shell 命令；重命名保留位置和选择。预览继续使用隔离的样例菜单。

[独立 Windows Release](../target/desktop-drawing-explorer-background/release/desktop-drawing.exe) · [刷新验证方法](开发与验证.md#验证-explorer-空白菜单与刷新)

## 按任务找源码

| 改动方向 | 源码入口 |
| --- | --- |
| 正式入口与托盘 | [app/src/main.rs](../app/src/main.rs)、[application.rs](../test/experiments/self_draw_desktop/window/application.rs)：在托盘就绪后才允许接管，退出沿独立守护的恢复路径。 |
| 桌面图标设置 | [settings.rs](../test/experiments/self_draw_desktop/window/settings.rs) 的左栏与页面映射、[badge_settings.rs](../test/experiments/self_draw_desktop/badge_settings.rs) 的角标规则和用户设置；[attached.rs](../test/experiments/self_draw_desktop/window/attached.rs) 将角标应用到各屏。 |
| 归属、Dock 或图标覆盖 | [organizer/src/lib.rs](../organizer/src/lib.rs)：`Command` 提交模型变更，返回带版本的 `Commit`；无变化不发增量。 |
| 真实项目投影 | [live.rs](../test/experiments/self_draw_desktop/live.rs)：Explorer 提供清单、名称和位置；模型快照提供可显示项目及身份，绘制会话分配临时编号。 |
| 自绘窗口 | [window.rs](../test/experiments/self_draw_desktop/window.rs)：现有 Win32 输入、绘制、命中和窗口动作。 |

盒子只改主归属，Dock 只存引用，图标覆盖只改应用记录，不改源文件或快捷方式。窗口内的盒子、Dock 和持久保存尚未接入；见[产品与架构](产品与架构.md)。

原型的 `cargo run --example self_draw_desktop` 仍默认打开夹具；它只有在显式传入 `--takeover-desktop` 时才接管。正式程序和原型都保留 `--status-desktop`、`--restore-desktop`，恢复时选用实际启动会话的程序。
