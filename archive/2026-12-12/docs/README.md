# 桌面绘制 · 使用指南

## 从这里开始

先在[独立样例](开发与验证.md#安全预览与复测)里试用；它不会接管桌面，也不读个人布局。正式 EXE 不带参数时默认尝试接管；已有接管时不抢占。

恢复原生桌面：托盘 → **恢复原生桌面并退出**，或按 **Ctrl+Alt+Shift+D**。也可以在 PowerShell 里输入启动该会话的 EXE 路径（例如默认构建的 `target\release\desktop-drawing.exe`）：

```powershell
$liveExe = Read-Host '启动该会话的 EXE 路径'
& $liveExe --status-desktop
```

需要结束接管时才执行：

```powershell
& $liveExe --restore-desktop
```

装着旧版时，先恢复并确认原生图标可见、旧主进程和守护均已退出，再运行新版；不要覆盖运行中的 EXE。[换版、布局兼容与实机记录](开发与验证.md#真桌面试验和回退)。

## 桌面图标摆放

按住散放图标或选区，可以在两块屏幕间来回拖动。最终在空白桌面松手时，任意位置模式保留抓取点；网格模式优先使用鼠标所在的格子。按 **Esc** 取消。跨屏摆放在重启后保留，不移动磁盘上的文件。

托盘 **桌面摆放 → 任意位置／对齐网格**。两种模式都保留鼠标抓取偏移；**任意位置**可叠放，**对齐网格**只亮一个落格细框，松手后挡路项才让位。切换模式不重排；**Ctrl+Z** 撤销一次摆放。满桌面时点击左下数字或按 **Ctrl+Shift+M**，可访问被挡住的项目。[摆放复测与 Agent 坐标](开发与验证.md#验证桌面摆放与原位回拖)。

## 桌面收纳与 Dock

- **盒子**：托盘 **新建盒子…** 或 **Ctrl+Shift+B**。拖标题移动、拖右下角缩放，**⋯ → 背景…** 切换三档透明度。盒体留在前景，不会把投放转给下层文件夹。
- **移动项目**：拖入时看插入短线，滚轮可在拖动中翻页；拖回桌面按当前模式落位，原盒补格。也可用 **Ctrl+M** 换盒或移出，**Ctrl+Z** 撤销。框选只选本盒当前页；移动纯引用不改变其源项目归属。解散盒子不删文件。[拖动](开发与验证.md#在盒内盒间和桌面移动) · [框选](开发与验证.md#验证盒内框选与光标)。
- **Dock**：盒菜单 **⋯ → 转为 Dock**，也可用 **Ctrl+Shift+D** 新建或固定所选。Dock 只固定引用；点文件夹可浏览。**⋯ → 转为盒子** 保留顺序和分隔线，恢复原盒矩形。[Dock 验证](开发与验证.md#验证正式-dock)。
- **临时隐藏**：在任一屏双击空白壁纸，再双击恢复布局、选区和 Dock 展开状态。盒内空处、图标和 Dock 唤起边不算壁纸。[显隐验证](开发与验证.md#验证桌面显隐)。

## Shell 操作与外观

单击文件，长名称会在图标下方按原列宽展开；扩展名跟随 Windows 的显示设置。选中单个文件后按 **F2**，或在双击打开模式下稍停再点文件名，可直接在图标名称处编辑。输入新名称后按 **Enter** 保存，**Esc** 取消；默认只选中主文件名，保留扩展名。

正式接管下，双击图标或按 **Enter** 执行 Shell 默认动作；项目右键用 Windows 菜单，壁纸右键由 Explorer 弹出。跨目录批量删除须能验证所有选定的源文件。预览只对隔离样例开放有限操作。[默认动作](开发与验证.md#在自建样例中验证正式双击) · [项目菜单](开发与验证.md#在自建样例中验证正式项目菜单) · [Explorer 菜单与刷新](开发与验证.md#验证-explorer-空白菜单与刷新)。

散放区支持 **Ctrl+A** 全选本屏散放图标、**Ctrl+空格** 切换焦点项的选中状态、**Home/End** 移到首尾（可配合 Shift 选范围）、键入名称前缀定位、**Ctrl+C/X/V** 复制／剪切／粘贴、**Delete** 删除、**Alt+Enter** 属性和 **Ctrl+Shift+N** 新建真实文件夹。**Ctrl+滚轮** 调整系统桌面图标大小；不会新增一套应用缩放设置。盒内和 Dock 的滚轮仍用于翻页。**Ctrl+Z** 仍撤销整理布局，不撤销 Windows 文件操作。

从散放图标按住**右键拖到文件夹**，松开后由 Windows 显示投放菜单，可选择操作或取消。跨目录混选沿用来源验证，不能用 Shift+Delete 永久删除。

把主屏上的文件、文件夹或快捷方式直接拖到**回收站图标或名称**，等它高亮后松手，无需按键。支持多选；回收的是快捷方式本身，不是它指向的文件。按 **Esc** 可取消，拖回收站本身则只改变它的位置。

从 Explorer 拖到散放区空白处，Windows 把文件投放到实际桌面目录（包括重定向的桌面）。**任意位置**以松手点为图标中心，**对齐网格**使用鼠标所在格。空白处右键 → **新建**用打开菜单的位置，**Ctrl+Shift+N** 用按键时的指针位置。落点被占或一次拖入多个文件时，优先用附近空位，不挤走现有图标。若菜单扩展没有选中新项目，或无法区分同时出现的文件，自绘保留 Windows 给出的位置，不把其他文件拉到鼠标旁。拖到盒内空处只添加引用，拖入 Dock 只固定。

拖到主屏文件夹或文件夹快捷方式，无需按键：通常同盘移动、跨盘复制；**Ctrl** 请求复制，**Shift** 请求移动，**Ctrl+Shift** 创建快捷方式。拖到程序图标或其快捷方式，由程序接收文件。反过来，拖走 `.lnk` 时移动的是快捷方式本身。从资源管理器拖入桌面空白处的同盘移动，已在真实桌面验证自由与网格落点。文件夹和程序图标的投放另用私有窗口验证。[外来引用与真实拖放](开发与验证.md#外来引用与实际文件拖放)。

项目菜单提供 **更换图标…／恢复默认图标／打开所在位置**。托盘 **设置 → 桌面图标** 单独控制快捷方式箭头和管理员盾牌，按用户保存，不改源文件或权限。[图标覆盖](开发与验证.md#自定义图标和原文件操作) · [角标设置](开发与验证.md#在隔离桌面验证图标角标设置)。

要显示或隐藏**此电脑、用户的文件、网络、回收站、控制面板**，打开 **设置 → 桌面图标 → Windows 桌面图标设置…**，勾选后点 **确定**。这是 Windows 自身的设置，退出应用后仍然有效。回收站随内容在空和非空图标间切换；若曾在本应用为它单独更换图标，先右键选 **恢复默认图标**。

## 按任务找源码

正式 [app/src/main.rs](../app/src/main.rs) 和原型通过 [preview/Cargo.toml](../preview/Cargo.toml) 共用 [engine.rs](../test/experiments/self_draw_desktop/engine.rs) 中的 `desktop_surface`。`test/experiments/self_draw_desktop/` 包含正在使用的新版引擎；根目录的旧 `src/` 不在这条调用链上。

| 改动方向 | 从这里读 |
| --- | --- |
| 主屏拖动 | [window.rs](../test/experiments/self_draw_desktop/window.rs) 接收指针；[organization.rs](../test/experiments/self_draw_desktop/window/organization.rs) 保存抓取锚点、分发落点；[desktop_arrangement.rs](../test/experiments/self_draw_desktop/window/organization/desktop_arrangement.rs) 计算桌面落格与让位，供预览和提交共用。 |
| 归属、布局与图标覆盖 | [organizer/src/lib.rs](../organizer/src/lib.rs) 的 `Command`、`Commit`，以及 [organizer_ipc.rs](../test/experiments/self_draw_desktop/window/organizer_ipc.rs) 的 Agent 入口。用 `--organizer-help` 查看调用协议，按[独立预览示例](开发与验证.md#agent-读取和提交)试写。 |
| Dock 与显隐 | [Dock 模型](../organizer/src/dock.rs)、[窗口](../test/experiments/self_draw_desktop/window/dock.rs)、[绘制](../test/experiments/self_draw_desktop/render/dock.rs)；[visibility.rs](../test/experiments/self_draw_desktop/window/visibility.rs) 同步各屏显隐。 |
| 接管、恢复与真实清单 | [application.rs](../test/experiments/self_draw_desktop/window/application.rs) 管托盘，[attached.rs](../test/experiments/self_draw_desktop/window/attached.rs) 挂接各屏，[takeover_recovery.rs](../test/experiments/self_draw_desktop/takeover_recovery.rs) 管恢复，[live.rs](../test/experiments/self_draw_desktop/live.rs) 读 Shell 对象。 |
| Shell 菜单与设置 | [Explorer 空白菜单](../test/experiments/self_draw_desktop/shell/background/explorer.rs)、[跨目录选区](../test/experiments/self_draw_desktop/shell/selection.rs)、[设置窗口](../test/experiments/self_draw_desktop/window/settings.rs) 和[角标规则](../test/experiments/self_draw_desktop/badge_settings.rs)。 |

副屏保留原桌面操作，不读写主屏收纳布局。[产品与架构](产品与架构.md) · [本机验证记录](验证记录.md)。
