# Shell 菜单验证

2026-10-31，共享项目交互增量。SD-06/08/15 未完整通过。

## 实现与范围

自绘文件项目右键、菜单键和 Shift+F10 优先显示系统 IContextMenu，追加“整理与布局…”进入原项目管理菜单；空白区仍直接打开管理菜单，虚拟节点沿用原节点菜单。支持文件或 Shell 身份的单选及同原目录多选。多选先校验所有 Shell 父项，整体绑定；混合父目录明确提示后退回管理菜单，不取部分选择，也不连续启动多个菜单。此限制依据 [IShellItemArray::BindToHandler](https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nf-shobjidl_core-ishellitemarray-bindtohandler) 对 BHID_SFUIObject 的 flat array 要求。

使用 UI 线程已有 OLE apartment。作用域内持有菜单、PIDL、COM 接口及窗口子类，转发 IContextMenu3/2 的菜单初始化、测量、绘制与菜单字符消息；不持有应用 State 借用进入菜单消息循环。窗口销毁时解除子类，退出菜单后释放原生资源。Shell 命令 ID 与管理入口分区；使用 Unicode CMINVOKECOMMANDINFOEX、命令偏移与调用位置，将用户选择交回 Shell。命令执行后请求目录刷新，取消没有命令或刷新动作。

不使用 CMF_CANRENAME 冒充已经实现视图内重命名。F2/中文编辑、跨目录统一 Shell 菜单、第三方扩展兼容和调用耗时仍待完成/验证。第三方处理器运行在当前 UI STA，不具备故障进程隔离；当前不能保证异常扩展不会影响应用响应。

## 自动证据

独立中文文件夹夹具分别绑定单选和同目录多选，真实 QueryContextMenu 取得标准 copy/properties verbs；跨目录、空集及相对路径拒绝，文件字节保持原值。只构建菜单，不调用文件修改命令。

完整工作区检查通过真实 HWND 分发菜单键与 Shift+F10，实际弹出 Shell 菜单，由同线程计时器取消，核对菜单状态和跨盒选择保持。预先验证整组选项可绑定且未落入 Shell 错误回退，避免仅弹出管理菜单也算通过。没有全局输入注入，没有实际启动默认应用、复制、删除或重命名文件；这些不能据此宣布通过。

## 启动与最短人工步骤（待验）

```powershell
.\target\shell-context-menu\release\desktop-organizer.exe --self-draw-grid-preview test/fixtures/sample-desktop --config test/output/shell-context-menu/manual.json
```

对测试文件右键，应显示系统文件菜单；Esc 应取消并保持选择。再次打开，点“整理与布局…”应能使用原管理功能。同目录多选后菜单应针对全部选中项；跨目录多选应明确提示当前限制。使用可丢弃测试文件检查打开、属性、复制等真实结果；第三方菜单子项与混合 DPI 视觉单独记录。真实目录移动/冲突/取消/部分失败验收仍未完成。
## 最终版本结果

249 项测试（57 单元 + 192 集成）、fmt/check、Clippy -D warnings 与 Release 构建通过，日志 test/output/shell-context-menu/verify.log。Debug 和最终 Release 完整工作区检查均退出 0；real_shell_popup_cancel、fixture_integrity、suite_passed 通过，错误日志空。原生日志位于 test/output/shell-context-menu/。

可运行版本 target/shell-context-menu/release/desktop-organizer.exe，SHA256：330AA28E2F54887555BFD601EBD2629193EDC6BC24CF98FF3BA23C2DB99E9677。已恢复原 0A549B2A 网格预览及原配置，人工问题对应版本不变。未重启 Explorer/壁纸或修改系统设置。此结果不覆盖实际菜单命令的文件修改、第三方扩展全部子菜单，也不代表 M0～M3 或 SD 全项通过。