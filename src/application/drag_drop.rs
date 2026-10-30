//! File transfer intent is independent of the Windows OLE transport.
use crate::domain::organizer::GroupKind;

#[derive(Clone, Copy, Debug, Default)]
pub struct OfferedEffects {
    pub copy: bool,
    pub move_files: bool,
    pub link: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropIntent {
    Reject,
    Map,
    Copy,
    Move,
}
impl DropIntent {
    pub fn label(self) -> &'static str {
        match self {
            Self::Reject => "此处不能接收；目录盒子请按 Ctrl 复制或 Shift 移动",
            Self::Map => "添加映射／调整分组，原文件位置不变",
            Self::Copy => "复制真实文件到此目录",
            Self::Move => "移动真实文件到此目录",
        }
    }
}

/// Classification never negotiates a physical move, including when Shift is held.
/// A directory requires an explicit modifier and never creates outside references.
pub fn intent(kind: &GroupKind, offered: OfferedEffects, control: bool, shift: bool) -> DropIntent {
    match kind {
        GroupKind::Classification if offered.link => DropIntent::Map,
        GroupKind::Directory { .. } if control && !shift && offered.copy => DropIntent::Copy,
        GroupKind::Directory { .. } if shift && !control && offered.move_files => DropIntent::Move,
        _ => DropIntent::Reject,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification_only_returns_mapping_when_link_is_offered() {
        for control in [false, true] {
            for shift in [false, true] {
                for link in [false, true] {
                    assert_eq!(
                        intent(
                            &GroupKind::Classification,
                            OfferedEffects {
                                copy: true,
                                move_files: true,
                                link
                            },
                            control,
                            shift
                        ),
                        if link {
                            DropIntent::Map
                        } else {
                            DropIntent::Reject
                        }
                    );
                }
            }
        }
    }

    #[test]
    fn directory_requires_explicit_supported_operation() {
        let kind = GroupKind::Directory {
            root: "C:/test".into(),
        };
        let all = OfferedEffects {
            copy: true,
            move_files: true,
            link: true,
        };
        assert_eq!(intent(&kind, all, false, false), DropIntent::Reject);
        assert_eq!(intent(&kind, all, true, true), DropIntent::Reject);
        assert_eq!(intent(&kind, all, true, false), DropIntent::Copy);
        assert_eq!(intent(&kind, all, false, true), DropIntent::Move);
        assert_eq!(
            intent(&kind, OfferedEffects::default(), true, false),
            DropIntent::Reject
        );
        assert_eq!(
            intent(&kind, OfferedEffects::default(), false, true),
            DropIntent::Reject
        );
    }
}
