use super::*;

pub(super) struct Source {
    fixture: Option<Fixture>,
    pub expected: BTreeSet<String>,
    pub read_only: bool,
}
impl Source {
    pub fn new(system_namespace: bool, state: &State) -> AppResult<Self> {
        if system_namespace {
            let mut shell = crate::platform::windows::shell::WindowsShell::create()?;
            let allowed: BTreeSet<_> = shell
                .desktop_items()?
                .into_iter()
                .filter_map(|item| match item.target {
                    crate::domain::catalog::ItemTarget::Shell(id) => Some(id.to_lowercase()),
                    _ => None,
                })
                .collect();
            if allowed.is_empty() {
                return Err("原生桌面没有系统项目，未启动只读试验".into());
            }
            *state.included.lock().map_err(|_| "过滤状态不可用")? = Some(allowed.clone());
            Ok(Self {
                fixture: None,
                expected: allowed,
                read_only: true,
            })
        } else {
            let fixture = Fixture::create()?;
            state.excluded.lock().map_err(|_| "过滤状态不可用")?.insert(
                fixture
                    .root
                    .join("已入盒试验.txt")
                    .to_string_lossy()
                    .to_lowercase(),
            );
            let expected = ["散放文件.tmp", "散放目录"]
                .map(|name| fixture.root.join(name).to_string_lossy().to_lowercase())
                .into_iter()
                .collect();
            Ok(Self {
                fixture: Some(fixture),
                expected,
                read_only: false,
            })
        }
    }
    pub fn browse(&self, host: &Host) -> AppResult<()> {
        unsafe {
            if let Some(fixture) = &self.fixture {
                let path = crate::platform::windows::wide(&fixture.root.to_string_lossy());
                let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None)?;
                host.browser.BrowseToObject(&item, 0)?;
            } else {
                let root = Pidl(SHGetSpecialFolderLocation(None, CSIDL_DESKTOP as i32)?);
                host.browser.BrowseToIDList(root.0, 0)?;
            }
            Ok(())
        }
    }
    pub fn unchanged(&self, smoke: bool) -> AppResult<Option<bool>> {
        if let Some(fixture) = self.fixture.as_ref().filter(|_| smoke) {
            Ok(Some(
                std::fs::read(fixture.root.join("散放文件.tmp"))?
                    == b"disposable native desktop preview"
                    && std::fs::read(fixture.root.join("已入盒试验.txt"))?
                        == b"excluded only in the native view",
            ))
        } else {
            Ok(None)
        }
    }
}
