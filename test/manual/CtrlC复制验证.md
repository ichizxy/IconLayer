# Ctrl+C 文件路径复制

日期：2026-11-02。共享视图支持有焦点时 Ctrl+C，使用现有跨盒选择，仅复制绝对文件路径；不执行文件内容传输。剪贴板使用 CF_HDROP 和 Preferred DropEffect COPY，写入前完成全部验证，虚拟项/相对路径/超限批次拒绝。OleFlushClipboard 仅物化内存路径数据，使退出程序后仍可粘贴。刷新、无选择或其他视图事件不写剪贴板。

纯数据对象测试覆盖中文、空格、emoji、重复路径去重及 COPY 效果；混合虚拟项、相对路径、空批次拒绝。测试未调用 OleSetClipboard，没有读取或修改用户剪贴板。真正键盘复制、Explorer 粘贴、退出后粘贴和剪贴板占用错误仍待人工验证。Ctrl+X/Ctrl+V、Delete、虚拟项复制和文件操作撤销尚未实现。

用户反馈另记录：正式工作区盒子后原生图标消失而动态壁纸可见。2026-11-02 只读进程核查为 target/frame-reuse/release/desktop-organizer.exe 无参数运行。尚不能据此认定独立 M0 预览通过或已确定根因；继续检查窗口层级/输入表面合成。

本节点及后续分层输入修复候选合并版本为 target/layered-workspace/release/desktop-organizer.exe；286 项测试、格式/静态检查/Release 构建通过，见 test/output/layered-workspace/verify.log。SHA256：3422AEDB5DC6E9A1B18609EBCC9EF96691CD3B98D988034FC41A9A28F6BCDCB0。实际 Explorer 粘贴仍待验。
