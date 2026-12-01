# 新版桌面收纳工具 · 交接

接手新版从 `organizer/` 开始。`preview/` 为同一仓库的 Rust 自绘原型提供 Cargo 入口，窗口源码仍在 `test/experiments/self_draw_desktop/`。根目录的 `src/` 是上一版产品，不参与新版默认运行。

## 从仓库根目录开工

```powershell
cargo run
cargo test -p organizer
cargo run --example self_draw_desktop -- --organizer-projection
```

前两条运行无窗口演示和模型测试。最后一条在 Windows 上把可丢弃的夹具交给同一模型，不接管桌面。看输出的 `organized → after_icon_restore → after_release`：样例入盒且 Dock 引用同一项目，恢复图标不改变归属，最后回到散放区并解除固定。要打开原型夹具窗口而不是输出模型，运行 `cargo run --example self_draw_desktop`。

## 先读这三个入口

| 改动方向 | 源码入口 |
| --- | --- |
| 归属、Dock 或图标覆盖 | [organizer/src/lib.rs](../organizer/src/lib.rs)：`Command` 提交模型变更，返回带版本的 `Commit`；无变化不发增量。 |
| 将夹具项目交给新版模型 | [organizer_projection.rs](../test/experiments/self_draw_desktop/organizer_projection.rs)：将文件身份与临时绘制编号分开，输出快照与提交。 |
| 把模型接入自绘窗口 | [window.rs](../test/experiments/self_draw_desktop/window.rs)：现有 Win32 输入、绘制、命中和窗口动作。 |

盒子只改主归属，Dock 只存引用，图标覆盖只改应用记录，不改源文件或快捷方式。已实现的是内存模型及夹具清单的接线；新版还没有窗口内的盒子、Dock 或持久保存。完整边界见[产品与架构](产品与架构.md)。

## 下一条验收闭环

只接夹具窗口里的散放区与一个盒子：鼠标拖放和键盘各完成一次往返，走同一整理命令；绘制与命中使用同一提交版本，项目始终只有一个主归属，夹具路径和内容不变。先验证这个闭环，再接真实桌面或保存。命令与复验条件见[开发与验证](开发与验证.md)。

真桌面接管仅是原型的显式 `--takeover-desktop`；查询用 `--status-desktop`，恢复 Explorer 用原会话的 `--restore-desktop` 或 **Ctrl+Alt+Shift+D**。默认运行和夹具验证都不需要接管。
