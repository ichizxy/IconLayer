# B · 私有窗口与录制提供者

**结论：普通项通过；动态页在自绘中折叠再展开会沿用旧内容，暂保留完整原生入口。** 普通项、匿名项及根初始化后启用的粘贴，无须弹出原始菜单即可得到相同的执行绑定。只在原生分支验证了独立弹出，不放行真实扩展或自绘窗口与系统弹窗的焦点交接。正式路径不变。

## 复现及证据

2026-12-18，Windows 10.0.19045，144 DPI，rustc 1.95.0，基线 66b8816 加本批探针。仓库根目录 PowerShell：

```powershell
cargo run --manifest-path src/Cargo.toml --bin icon-layer -- --check-menu-session 2>&1 |
  Tee-Object "$env:TEMP\menu-session-b.log"
if ($LASTEXITCODE) { throw 'B failed' }
Get-Content "$env:TEMP\menu-session-b.log" | Where-Object { $_ -like '{"session"*' } |
  ConvertFrom-Json | Group-Object host
```

本轮退出 0，末行 `--check-menu-session: pass`。日志见上述路径，本机截图目录 `%LOCALAPPDATA%\IconLayer\runtime\0.2.0\target\menu-session-23268-1797595918402`（新运行按日志 target/ 相对路径查找）。已查看 New-Native-1.first、New-Native-1.2、New-Painted-1.child-0、New-Painted-1.child-1 四张 PNG。原生通过本线程 #32768 的 WM_PRINT 取证，自绘通过可见窗口 WM_PRINTCLIENT 与 MSAA 取证。每行 session 对应一次打开，offset_mask 列出替身收到的所有 [偏移, 掩码]，空数组即未调用。

同一个可丢弃空目录作为背景，独立截图目录。每次新建 IContextMenu2 替身、HMENU 和 Selection；原生走 TrackPopupMenuEx，自绘走 Builtin exercise_lazy，均在非输入桌面操作自己的窗口。键盘驱动预设路径，实际动态页由展开回调填充。查询带 Shift，选择时 Shift/Ctrl 均释放；替身核对目录、所有者、坐标 (58,40) 和双偏移，实收掩码 536887296。无真实 Shell 派发、剪贴板读写或个人文件操作；没有 Explorer 选区或图标位置可比较。

## 实测矩阵

原生 17、自绘 14、独立系统分支 6，共 37 个独立会话、20 次替身调用。检查通过表示派发或拒绝符合安全约束，不代表动态页刷新成功。

| 场景 | 原生与自绘 | 独立分支 | 判定 |
|---|---|---|---|
| Plain、Anonymous | ID 5 → 偏移 4 各一次 | — | 通过；无动词也可保留原绑定 |
| Paste | 根初始化前禁用，之后可选，偏移 4 一次 | — | 通过；不以初始状态判死 |
| Duplicate | 返回 5，解析拒绝，零次 | — | 通过；同 ID 不猜 |
| Withdraw、Ancestor | 选中 8，关闭子级时提供者分别禁用叶或祖先，解析拒绝，零次 | — | 通过；撤权停止 |
| Cancel | Esc 返回 0，零次 | — | 通过 |
| Reenter | 调用内再次解析被拒，偏移 4 仅一次 | — | 通过；所有非零返回另试迟到选择均未再次解析成功 |
| New、Send、OpenWith | 首次展开各选中 8，关闭时正常移除叶，偏移 7 一次；同会话重开见下 | 各先 Esc 零次，再新开选中，偏移 7 一次 | 替身通过；真实同名分支待实机验证 |

无子级时通知顺序 root+、root-；展开时 root+、child+、child-、root-。独立分支手动通知原根，仅把仍挂在该根的子菜单交给系统；退出后检查焦点回到所有者、路由清空，释放根后两柄均无效。未模拟自绘父窗保持打开时的并行捕获。

## 同一根窗口折叠再展开：原生刷新，自绘失败但未误派发

New、Send、OpenWith 各有以下三次独立试验，每次只查询一次，根 HWND、提供者、Selection 不变。按右键展开、左键折叠、右键再展开并回车，检查每次回调与最终焦点、路由及父子句柄释放。按日志 reopen=true 筛选这 9 个会话。

| 操作 | 提供者通知与实际选择 | 判定 |
|---|---|---|
| Native-1 | root+、child+、child-、child+、child-、root-；动态 ID 8→9，选择 9，偏移 8 一次 | 通过 |
| Native-2 | 同上，系统返回 9，探针故意用第一次的 8 作为 candidate 解析，拒绝、零次 | 通过 |
| Painted-1 | root+、child+、child-、root-；左键折叠时检查驱动通知提供者移除旧项，再展开显示缓存 ID 8，无第二次加载；回车后解析拒绝、零次 | 动态刷新失败，旧偏移未派发 |

实际截图中原生从“测试目标”变为“新目标”，自绘两次均显示“测试目标”。[现有加载器](../src/src/menu/presenter/input.rs) 按 lazy 键缓存页面，检查驱动没有修改该行为。这三个名称使用相同的替身行为，不能推断真实扩展的生命周期。

**下一步：** 需要重新初始化的分支保留完整原生路线。后续阶段单独验证按分支失效的加载策略；专用环境再测真实扩展的关闭撤项、同会话重开及与自绘父窗交接。不能证明身份或撤权语义时停止派发，不在失败后自动重放。
