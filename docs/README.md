# 桌面绘制 · 交接

正式程序在 `app/`。它与原型共用 `desktop_surface` 和同一份 Win32 窗口源码；`organizer/` 提供独立模型。根目录的 `src/` 是上一版产品，不参与新版构建和运行。

## 从仓库根目录开工

```powershell
cargo run -- --preview
cargo test -p organizer
cargo run -p organizer -- smoke
```

第一条打开可丢弃的样例窗口，后两条不打开窗口。**裸 `cargo run` 会尝试接管真实桌面**，不要当作例行测试。托盘选「恢复原生桌面并退出」或按 **Ctrl+Alt+Shift+D** 回退。

## 桌面收纳与 Dock

主显示器支持散放和多个盒子。右上角 **＋** 新建盒子，拖标题移动，拖右下角缩放，**⋯** 可改名或解散。拖入／拖出只改变归属；选中项目按 **Ctrl+M** 也可换盒或移出，**Ctrl+Z** 撤销本次会话中的整理。解散盒子保留原文件。副屏沿用原有桌面操作。

盒菜单 **⋯ → 转为 Dock**；Dock 菜单 **⋯ → 转为盒子**。两个形态共用顺序、分隔线和图标，回到盒子时恢复原矩形。**Ctrl+Shift+D** 可新建 Dock 或固定所选项目，也可以从桌面或 Explorer 拖入。Dock 只固定引用：文件留在原处，另一盒对该项目的归属不变。点文件夹浏览内容；右键可取消固定、更换图标或选择 Windows 项目操作。

[独立 M3 Release](../target/desktop-drawing-organizer-m3/release/desktop-drawing.exe) 含 Dock 和文件操作修正。安全预览请加 `--preview`；裸启动会接管真实桌面。正式预览与主屏共用命令、投影和保存。用 `--organizer-help` 查看 Agent 命令；见 [Dock 操作与隔离复测](开发与验证.md#验证正式-dock)。历史 M1/M2 构建只用于复现，不替换现驻版。

## 外来引用、实际拖放和图标外观 · M2

主屏可从 Explorer 将项目拖入散放区或盒子；添加的是引用，不会把源复制到桌面。拖到真正的文件夹图标则交给 Windows 文件操作。项目右键提供「更换图标…」「恢复默认图标」「打开所在位置」，与系统「删除」「重命名」分开。

[外观和真实 OLE 复测](开发与验证.md#外来引用与实际文件拖放)使用上面的 M3 候选。M2 EXE 保留作历史复现，不包含后续文件安全修正。

## 已交付：正式桌面双击打开

正式接管下，双击所选图标（或按 Enter）由 Windows Shell 执行该项目的默认操作，不再按扩展名拒绝快捷方式或文件。普通预览仍只打开受限的夹具目标。

[独立 Windows Release](../target/desktop-drawing-open-fix/release/desktop-drawing.exe)；[复现与验证](开发与验证.md#在自建样例中验证正式双击)。

## 桌面图标设置

正式桌面的通知区域图标菜单提供「设置」。左栏进入「桌面图标」，可以一起或分别调整快捷方式箭头和管理员盾牌。更改立即应用并按用户保存；关闭设置窗口不会退出桌面绘制。要退出仍选「恢复原生桌面并退出」。

[独立 Windows Release](../target/desktop-drawing-badge-settings/release/desktop-drawing.exe)；[隔离验证](开发与验证.md#在隔离桌面验证图标角标设置)。

## 已交付：正式桌面右键菜单

正式接管时，空白处由 Explorer 弹菜单，沿用 Explorer 已生效的扩展。图标单选、多选仍由自绘窗口呈现对应选择的 Windows Shell 菜单，预览仍用隔离样例。背景菜单收起后，自绘用完整快照重读所有屏幕，保留仍显示项目的会话位置和选区；空白右键本身仍会清除所在图层的选择。

[独立 Windows Release](../target/desktop-drawing-explorer-background-stable/release/desktop-drawing.exe) · [实机验收、证据与复测](开发与验证.md#验证-explorer-空白菜单与刷新)

2026-12-02 上次实桌交接时，机器上运行上述 Release 的主进程及同版恢复守护；两屏、托盘和恢复入口可用。M1 的隔离验收未替换它。需要切回原生时，用托盘「恢复原生桌面并退出」或按 **Ctrl+Alt+Shift+D**。

## 按任务找源码

| 改动方向 | 源码入口 |
| --- | --- |
| 正式入口与托盘 | [app/src/main.rs](../app/src/main.rs)、[application.rs](../test/experiments/self_draw_desktop/window/application.rs)：在托盘就绪后才允许接管，退出沿独立守护的恢复路径。 |
| 桌面图标设置 | [settings.rs](../test/experiments/self_draw_desktop/window/settings.rs) 的左栏与页面映射、[badge_settings.rs](../test/experiments/self_draw_desktop/badge_settings.rs) 的角标规则和用户设置；[attached.rs](../test/experiments/self_draw_desktop/window/attached.rs) 将角标应用到各屏。 |
| 归属、布局、Dock 引用、图标覆盖记录 | [organizer/src/lib.rs](../organizer/src/lib.rs)：`Command` 提交模型变更，返回带版本的 `Commit`；无变化不发增量。 |
| Dock 的顺序、边缘、动效和菜单 | [模型](../organizer/src/dock.rs)、[窗口与布局](../test/experiments/self_draw_desktop/window/dock.rs)、[绘制](../test/experiments/self_draw_desktop/render/dock.rs)。 |
| 真实项目投影 | [live.rs](../test/experiments/self_draw_desktop/live.rs)：Explorer 提供清单、名称和位置；模型快照提供可显示项目及身份，绘制会话分配临时编号。 |
| 自绘窗口 | [window.rs](../test/experiments/self_draw_desktop/window.rs)：现有 Win32 输入、绘制、命中和窗口动作。 |
| Explorer 空白右键与同步 | [explorer.rs](../test/experiments/self_draw_desktop/shell/background/explorer.rs) 绑定真实 DefView 并等待菜单会话结束；[attached.rs](../test/experiments/self_draw_desktop/window/attached.rs) 保留旧帧直至各屏准备完毕。 |

盒、Dock、散放和图标覆盖在同一主屏窗口中绘制和持久保存。副屏仍按原桌面方式处理。见[产品与架构](产品与架构.md)。

原型的 `cargo run --example self_draw_desktop` 仍默认打开夹具；它只有在显式传入 `--takeover-desktop` 时才接管。正式程序和原型都保留 `--status-desktop`、`--restore-desktop`，恢复时选用实际启动会话的程序。
