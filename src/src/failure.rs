//! Host failures keep the decision separate from the local, path-bearing
//! message. Only the owner of a recovery session can report its outcome.
use crate::{AppResult, model::ReflowError};
use std::{fmt, path::Path};
use windows::core::HRESULT;

pub(crate) type HostResult<T> = Result<T, HostError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostError {
    Other(String),
    Capacity(String),
    StaleItem(&'static str),
    UnavailableLink {
        message: String,
        code: Option<HRESULT>,
    },
}

impl HostError {
    pub(crate) fn unavailable_link(path: &Path, code: HRESULT) -> Self {
        Self::UnavailableLink {
            message: format!("快捷方式目标不可用：{} ({code:?})", path.display()),
            code: Some(code),
        }
    }

    // No dialog text, paths or unverified Shell suffixes on stderr.
    pub(crate) fn diagnostic_code(&self) -> String {
        match self {
            Self::Capacity(_) => "capacity_exhausted".into(),
            Self::StaleItem(_) => "stale_item".into(),
            Self::UnavailableLink {
                code: Some(code), ..
            } => code.to_string(),
            Self::UnavailableLink { code: None, .. } => "unavailable_link".into(),
            Self::Other(message) => shell_status(message).unwrap_or("operation_failed").into(),
        }
    }

    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Other(message)
            | Self::Capacity(message)
            | Self::UnavailableLink { message, .. } => message,
            Self::StaleItem(message) => message,
        }
    }
}

// Older Shell adapters return a formatted message, not a native HRESULT.
// Accept only the two existing, fixed-width hexadecimal status formats.
fn shell_status(message: &str) -> Option<&str> {
    for (prefix, suffix) in [(" (HRESULT(", "))"), (" (", ")")] {
        if let Some((_, tail)) = message.rsplit_once(prefix)
            && let Some(code) = tail.strip_suffix(suffix)
            && code.len() == 10
            && code.starts_with("0x")
            && code.as_bytes()[2..].iter().all(u8::is_ascii_hexdigit)
        {
            return Some(code);
        }
    }
    None
}

impl From<ReflowError> for HostError {
    fn from(error: ReflowError) -> Self {
        match error {
            ReflowError::Capacity { .. } => Self::Capacity(error.into()),
            ReflowError::Invalid(message) => Self::Other(message),
        }
    }
}

impl From<String> for HostError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

impl From<&str> for HostError {
    fn from(message: &str) -> Self {
        Self::Other(message.into())
    }
}

impl From<HostError> for String {
    fn from(error: HostError) -> Self {
        match error {
            HostError::Other(message)
            | HostError::Capacity(message)
            | HostError::UnavailableLink { message, .. } => message,
            HostError::StaleItem(message) => message.into(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    Refused(HostError),
    Restored(HostError),
    Unconfirmed {
        recovery: String,
        cause: Option<HostError>,
    },
}

impl Stop {
    pub(crate) fn after_cutover(reason: String, recovery: AppResult<()>) -> Self {
        match recovery {
            Ok(()) => Self::Restored(reason.into()),
            Err(recovery) => Self::Unconfirmed {
                recovery,
                cause: Some(reason.into()),
            },
        }
    }

    pub(crate) fn after_shutdown(
        result: HostResult<()>,
        recovery: AppResult<()>,
    ) -> Result<(), Self> {
        match (result, recovery) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(reason), Ok(())) => Err(Self::Restored(reason)),
            // Only capacity gets a combined runtime report. Otherwise a
            // shutdown failure takes precedence over any loop failure.
            (result, Err(recovery)) => Err(Self::Unconfirmed {
                recovery,
                cause: result.err().filter(|e| matches!(e, HostError::Capacity(_))),
            }),
        }
    }

    pub(crate) fn dialog(&self, graphical: bool) -> Option<String> {
        match self {
            Self::Unconfirmed { cause: Some(_), .. } => {
                Some(format!("{self}。请先核实系统图标状态。"))
            }
            Self::Refused(HostError::Capacity(_)) | Self::Restored(HostError::Capacity(_)) => {
                Some(format!("{self}。请扩大工作区或减少项目后重新启动。"))
            }
            _ => graphical.then(|| self.to_string()),
        }
    }
}

impl fmt::Display for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(reason) => f.write_str(reason.message()),
            Self::Restored(HostError::Capacity(message)) => write!(f, "{message}；原图标层已恢复"),
            Self::Restored(reason) => f.write_str(reason.message()),
            Self::Unconfirmed {
                recovery,
                cause: Some(reason),
            } => write!(f, "未能确认原图标层恢复：{recovery}。{}", reason.message()),
            Self::Unconfirmed {
                recovery,
                cause: None,
            } => f.write_str(recovery),
        }
    }
}

impl<T: Into<HostError>> From<T> for Stop {
    fn from(reason: T) -> Self {
        Self::Refused(reason.into())
    }
}

impl From<Stop> for String {
    fn from(stop: Stop) -> Self {
        stop.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_text_never_grants_a_special_branch() {
        for message in [
            "图标空间不足（2 项，1 格）",
            "未能确认原图标层恢复：超时",
            "项目已改变，请重新选择",
            r"快捷方式目标不可用：C:\private\item.lnk",
        ] {
            let error = HostError::from(ReflowError::Invalid(message.into()));
            assert_eq!(error.diagnostic_code(), "operation_failed");
            for stop in [
                Stop::from(message),
                Stop::after_shutdown(Err(error), Ok(())).unwrap_err(),
            ] {
                assert_eq!(stop.dialog(false), None);
                assert_eq!(stop.dialog(true).as_deref(), Some(message));
                assert_eq!(stop.to_string(), message);
            }
        }
    }

    #[test]
    fn recovery_requires_a_confirmed_shutdown_not_a_recognizable_message() {
        let capacity = HostError::Capacity("insufficient cells".into());
        assert_eq!(capacity.diagnostic_code(), "capacity_exhausted");
        let restored = Stop::after_shutdown(Err(capacity.clone()), Ok(())).unwrap_err();
        assert!(matches!(restored, Stop::Restored(HostError::Capacity(_))));
        assert_eq!(
            restored.dialog(false).as_deref(),
            Some("insufficient cells；原图标层已恢复。请扩大工作区或减少项目后重新启动。")
        );
        for failure in [
            Stop::after_shutdown(Err(capacity), Err("timeout".into())).unwrap_err(),
            Stop::after_cutover("insufficient cells".into(), Err("timeout".into())),
        ] {
            assert!(matches!(failure, Stop::Unconfirmed { cause: Some(_), .. }));
            assert_eq!(
                failure.dialog(false).as_deref(),
                Some("未能确认原图标层恢复：timeout。insufficient cells。请先核实系统图标状态。")
            );
        }
        let cutover = Stop::after_cutover("frame failed".into(), Ok(()));
        assert_eq!(cutover.to_string(), "frame failed");
        assert_eq!(cutover.dialog(false), None);
    }

    #[test]
    fn operation_codes_survive_localization_and_prefer_native_link_status() {
        assert_eq!(
            HostError::StaleItem("replaced").diagnostic_code(),
            "stale_item"
        );
        for (code, expected) in [
            (None, "unavailable_link"),
            (Some(HRESULT(1)), "0x00000001"),
            (Some(HRESULT(0x8007000Eu32 as i32)), "0x8007000E"),
        ] {
            let error = HostError::UnavailableLink {
                message: r"unavailable C:\private\item.lnk (0xdeadbeef)".into(),
                code,
            };
            assert_eq!(error.diagnostic_code(), expected);
        }
    }
}
