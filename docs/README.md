# 桌面绘制 · 交接

正式程序在 `app/`。它与原型共用 `desktop_surface` 和同一份 Win32 窗口源码；`organizer/` 提供独立模型。根目录的 `src/` 是上一版产品，不参与新版构建和运行。

## 从仓库根目录开工

```powershell
cargo run -- --preview
cargo test -p organizer
cargo run -p organizer -- smoke
```

第一条打开可丢弃的样例窗口，后两条不打开窗口。**裸 `cargo run` 会尝试接管真实桌面**，不要当作例行测试。托盘选「恢复原生桌面并退出」或按 **Ctrl+Alt+Shift+D** 回退。

## 先读这三个入口

| 改动方向 | 源码入口 |
| --- | --- |
| 正式入口与托盘 | [app/src/main.rs](../app/src/main.rs)、[application.rs](../test/experiments/self_draw_desktop/window/application.rs)：在托盘就绪后才允许接管，退出沿独立守护的恢复路径。 |
| 归属、Dock 或图标覆盖 | [organizer/src/lib.rs](../organizer/src/lib.rs)：`Command` 提交模型变更，返回带版本的 `Commit`；无变化不发增量。 |
| 真实项目投影 | [live.rs](../test/experiments/self_draw_desktop/live.rs)：Explorer 提供清单、名称和位置；模型快照提供可显示项目及身份，绘制会话分配临时编号。 |
| 自绘窗口 | [window.rs](../test/experiments/self_draw_desktop/window.rs)：现有 Win32 输入、绘制、命中和窗口动作。 |

盒子只改主归属，Dock 只存引用，图标覆盖只改应用记录，不改源文件或快捷方式。正式桌面这一阶段有图标、选择、会话内重排、Shell 右键与托盘恢复；还没有窗口内的盒子、Dock 或持久保存。完整边界见[产品与架构](产品与架构.md)。

## 下一条验收闭环

只接夹具窗口里的散放区与一个盒子：鼠标拖放和键盘各完成一次往返，走同一整理命令；绘制与命中使用同一提交版本，项目始终只有一个主归属，夹具路径和内容不变。先验证这个闭环，再接真实桌面或保存。命令与复验条件见[开发与验证](开发与验证.md)。

原型的 `cargo run --example self_draw_desktop` 仍默认打开夹具；它只有在显式传入 `--takeover-desktop` 时才接管。正式程序和原型都保留 `--status-desktop`、`--restore-desktop`，恢复时选用实际启动会话的程序。
