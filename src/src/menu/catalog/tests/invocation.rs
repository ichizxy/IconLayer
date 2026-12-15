//! COM-boundary regression, independent of the private UI selection tests.
use super::*;

pub(super) const PROPERTIES: usize = 11;

#[derive(Debug, PartialEq)]
pub(super) struct Call {
    owner: HWND,
    offsets: (usize, usize),
    directory: Option<Vec<u16>>,
    mask: u32,
    at: POINT,
}

impl Call {
    // SAFETY: the provider may only copy borrowed data during InvokeCommand.
    pub(super) unsafe fn capture(info: *const CMINVOKECOMMANDINFO) -> Option<Self> {
        if info.is_null()
            || unsafe { (*info).cbSize } as usize != size_of::<CMINVOKECOMMANDINFOEX>()
        {
            return None;
        }
        let info = unsafe { &*info.cast::<CMINVOKECOMMANDINFOEX>() };
        Some(Self {
            owner: info.hwnd,
            offsets: (info.lpVerb.0 as usize, info.lpVerbW.0 as usize),
            directory: (!info.lpDirectoryW.is_null())
                .then(|| unsafe { info.lpDirectoryW.as_wide() }.to_vec()),
            mask: info.fMask,
            at: info.ptInvoke,
        })
    }
}

fn record(command: Verb<'_>, counts: &Counts) -> Call {
    // The fake deliberately fails: no retry, even on a failed COM call.
    let mut report = Report::default();
    assert_eq!(counts.calls.get(), 0);
    assert!(report.invoke(|| command.invoke()).is_err());
    assert_eq!((report.count, counts.calls.get()), (1, 1));
    counts.last.take().unwrap()
}

#[test]
fn popup_and_properties_pass_the_original_target_to_inert_provider() -> AppResult<()> {
    crate::check::menus::private(|| {
        let path = crate::fixture::fresh_dir("菜单 目录")?;
        let dir = Bound::directory(&path)?;
        let selected = std::slice::from_ref(&dir);
        let at = POINT { x: -41, y: 23 };
        // Distinct opaque dialog owner, never used to create a window.
        let owner = HWND_MESSAGE;
        for (items, key, flag) in [
            (&[][..], VK_CONTROL, CMIC_MASK_CONTROL_DOWN),
            (selected, VK_SHIFT, CMIC_MASK_SHIFT_DOWN),
        ] {
            let req = Request {
                items,
                at,
                keys: Mods {
                    shift: key != VK_SHIFT,
                    ctrl: key != VK_CONTROL,
                },
                ..request(&dir)
            };
            let policy = policy(&req)?;
            let (mut shell, counts) = menu()?;
            if items.is_empty() {
                shell.layout = Some(Rc::new(layout::Layout::attach(&shell, false, req.layer)?));
            }
            let mut list = Catalog::new(&req, &shell, &policy)?;
            let (id, expected) = if items.is_empty() {
                let id = list
                    .choices
                    .iter()
                    .position(|c| matches!(c, Choice::Native { offset: 1, .. }))
                    .unwrap();
                (id, 1)
            } else {
                let branch = list.rows.iter().find_map(|r| r.lazy).unwrap();
                let rows = list.load(branch, &req, &shell, &policy)?;
                (rows[0].command.unwrap(), 2)
            };
            let choice = list.resolve(&shell, id)?;
            let Choice::Native { offset, .. } = choice else {
                return Err("预期原生扩展命令".into());
            };
            assert!(probe::permit(choice).is_err());
            // Only this non-input STA's local queue changes. Restore it
            // before revalidation so late reads cannot pass the assertion.
            let mut saved = [0; 256];
            let mut keys = [0; 256];
            keys[key.0 as usize] = 0x80;
            unsafe { GetKeyboardState(&mut saved) }.map_err(error)?;
            unsafe { SetKeyboardState(&keys) }.map_err(error)?;
            let command = req.popup_verb(&shell, owner, offset);
            unsafe { SetKeyboardState(&saved) }.map_err(error)?;
            files::guard(&shell, offset, &policy)?;
            assert_eq!(list.resolve(&shell, id)?, choice);
            assert_eq!(
                record(command, &counts),
                Call {
                    owner,
                    offsets: (expected, expected),
                    directory: items
                        .is_empty()
                        .then(|| HSTRING::from(path.as_os_str()).to_vec()),
                    mask: SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE | flag,
                    at,
                }
            );
        }
        let (mut shell, counts) = menu()?;
        shell.count = PROPERTIES as u32 + 1;
        unsafe {
            AppendMenuW(
                shell.popup.0,
                MF_STRING,
                FIRST as usize + PROPERTIES,
                w!("属性"),
            )
        }
        .map_err(error)?;
        assert_eq!(
            record(shell.property_verb(owner)?, &counts),
            Call {
                owner,
                offsets: (PROPERTIES, PROPERTIES),
                directory: None,
                mask: SEE_MASK_UNICODE,
                at: POINT::default(),
            }
        );
        Ok(())
    })
}
