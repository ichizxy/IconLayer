//! Pin the user-visible contract independently of the production tables.
use super::*;
use crate::model::{IconSize, LayoutAction as L, Sort};

#[test]
fn layout_rows_match_in_both_presentations_and_recheck_the_live_tree() -> AppResult<()> {
    crate::check::menus::private(|| {
        let dir = Bound::item("mock".into(), None);
        let req = Request {
            items: &[],
            ..request(&dir)
        };
        let mut policy = history(&req)?;
        // Exercise every binding, independent of the empty fixture's geometry.
        for row in &mut policy.view.entries {
            row.enabled = true;
        }
        let (mut shell, verbs) = background(&req, &policy)?;
        let list = Catalog::new(&req, &shell, &policy)?;
        let manage = &list.rows.last().unwrap().children;
        let group = manager::Group::attach(&shell, &req, Some(&policy), false)?;
        let native = level(group.menu, &shell.context, 0)?;
        assert_eq!(native[0].name, "显示与排列(&V)");
        assert_eq!(manage[0].label, native[0].name);
        assert_eq!(native[1].id, 0x8200);
        assert_eq!(native[1].name, "刷新(&F)\tF5");
        assert_eq!(manage[1].label, native[1].name);
        assert_eq!(manage[1].accelerator, "F5");
        let refresh = Choice::Application(Action::Refresh);
        assert_eq!(list.resolve(&shell, manage[1].command.unwrap())?, refresh);
        assert_eq!(shell.selected(0x8200, None, Some(group))?, Some(refresh));
        assert!(!native.iter().any(|row| row.name == "快速新建(&W)"));

        use Action::Layout;
        use IconSize::*;
        let expected = [
            (0x8201, "按名称(&N)", Action::ByName),
            (0x8202, "按类型(&T)", Action::ByType),
            (0x8210, "按大小(&S)", Layout(L::Sort(Sort::Size))),
            (0x8211, "按修改日期(&D)", Layout(L::Sort(Sort::Modified))),
            (0x8212, "大图标(&L)", Layout(L::Size(Large))),
            (0x8213, "中等图标(&M)", Layout(L::Size(Medium))),
            (0x8214, "小图标(&I)", Layout(L::Size(Small))),
            (0x8215, "自动排列图标(&A)", Layout(L::Auto)),
            (0x8216, "将图标与网格对齐(&G)", Layout(L::Grid)),
            (0x8217, "显示桌面图标(&V)", Layout(L::Visible)),
            (0x8218, "恢复默认布局(&R)", Layout(L::Reset)),
        ];
        let arrange = native[0].child;
        let entries = level(arrange, &shell.context, 0)?;
        let options = &manage[0].children;
        assert_eq!(entries.len(), expected.len() + 3);
        assert_eq!(options.len(), entries.len());
        let mut expected = expected.into_iter();
        for (pos, (row, item)) in entries.iter().zip(options).enumerate() {
            if matches!(pos, 4 | 8 | 12) {
                assert!(row.separator && item.label.is_empty() && item.command.is_none());
                continue;
            }
            let (id, name, action) = expected.next().unwrap();
            assert_eq!((row.id, row.name.as_str()), (id, name));
            assert_eq!(item.label, name);
            assert!(row.enabled && item.enabled);
            assert_eq!(row.checked, matches!(id, 0x8213 | 0x8216 | 0x8217));
            assert_eq!(item.checked, row.checked);
            let choice = Choice::Application(action);
            assert_eq!(list.resolve(&shell, item.command.unwrap())?, choice);
            assert_eq!(shell.selected(id, None, Some(group))?, Some(choice));
        }
        // Even an enabled HMENU cannot override the source's sort policy.
        let layout = Rc::get_mut(shell.layout.as_mut().unwrap()).unwrap();
        assert_eq!(
            layout.actions(),
            &[
                (0x8200, Action::Refresh),
                (0x8201, Action::ByName),
                (0x8202, Action::ByType),
                (0x8217, Layout(L::Visible)),
            ]
        );
        layout.sort = false;
        for (i, row) in policy.view.entries.iter().enumerate() {
            assert_eq!(row.enabled_for(layout), i >= 4);
        }
        let select = |id| shell.selected(id, None, Some(group));
        for id in [0x8201, 0x8202, 0x8210, 0x8211] {
            assert!(select(id).is_err());
        }
        assert_eq!(
            select(0x8217)?,
            Some(Choice::Application(Layout(L::Visible)))
        );
        unsafe { AppendMenuW(group.menu, MF_STRING, 0x8217, w!("重复")) }.map_err(error)?;
        assert!(select(0x8217).is_err());
        unsafe { RemoveMenu(arrange, 0x8217, MF_BYCOMMAND) }.map_err(error)?;
        assert!(select(0x8217).is_err()); // unique again, but under the wrong parent
        assert_eq!(verbs.calls.get(), 0);
        Ok(())
    })
}

#[test]
fn quick_create_writes_each_projected_format_in_order() -> AppResult<()> {
    let dir = crate::fixture::fresh_dir("menu-text-formats")?;
    let root = Bound::directory(&dir)?;
    let mut list = Catalog::default();
    let quick = list.new_items();
    assert_eq!(quick.label, "快速新建(&W)");
    assert_eq!(quick.children[0].label, "文件夹(&F)");
    let texts = &quick.children[1];
    assert_eq!(texts.label, "纯文本(&T)");
    let expected: [(&str, &str, &[u8]); 7] = [
        ("txt", "&TXT", b""),
        ("md", "&Markdown", b""),
        ("csv", "&CSV", b""),
        ("json", "&JSON", b"{}\r\n"),
        ("yaml", "&YAML", b""),
        (
            "xml",
            "&XML",
            b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<root/>\r\n",
        ),
        ("log", "&LOG", b""),
    ];
    assert_eq!(texts.children.len(), expected.len());
    for (row, (ext, label, initial)) in texts.children.iter().zip(expected) {
        assert_eq!(row.label, label);
        let choice = list.choices[row.command.unwrap()];
        assert_eq!(choice.tag(), ext);
        let Choice::Application(Action::New(kind)) = choice else {
            panic!()
        };
        assert_eq!(kind, create::Kind::Text(ext));
        let file = create::in_directory(kind, &root)?;
        assert_eq!(
            std::path::Path::new(&file.source),
            dir.join(format!("新建文本文档.{ext}"))
        );
        assert_eq!(std::fs::read(file.source).unwrap(), initial);
    }
    assert!(create::in_directory(create::Kind::Office("json"), &root).is_err());
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 7);
    Ok(())
}
