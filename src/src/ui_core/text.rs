//! Label preferences and grapheme-safe layout. The host measures whole runs
//! in physical pixels with the font that will paint them.
use unicode_segmentation::UnicodeSegmentation;

#[cfg(test)]
mod tests;

pub const MIN_LABEL_PT: u8 = 6;
pub const MAX_LABEL_PT: u8 = 24;

/// Each unset attribute follows the corresponding icon-title default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct LabelFont {
    pub family: Option<String>,
    pub points: Option<u8>,
}

impl LabelFont {
    pub fn validate(&self) -> Result<(), String> {
        if self.family.as_deref().is_some_and(|name| {
            name.is_empty()
                || name.trim() != name
                || name.starts_with('@')
                || name.chars().any(char::is_control)
                || name.encode_utf16().count() >= 32
        }) {
            return Err("无效的桌面字体名称".into());
        }
        if self
            .points
            .is_some_and(|pt| !(MIN_LABEL_PT..=MAX_LABEL_PT).contains(&pt))
        {
            return Err(format!("桌面字号应为 {MIN_LABEL_PT}–{MAX_LABEL_PT} 磅"));
        }
        Ok(())
    }
}

/// Wrap preview labels at graphemes. If a dot would begin a line, carry
/// the preceding cluster with it unless that would empty the previous line.
pub fn wrap<E>(
    mut measure: impl FnMut(&str) -> Result<i32, E>,
    text: &str,
    width: i32,
) -> Result<Vec<String>, E> {
    let mut lines = vec![];
    let mut line = String::new();
    for cluster in text.graphemes(true) {
        let before = line.len();
        line.push_str(cluster);
        if before > 0 && measure(&line)? > width {
            line.truncate(before);
            if cluster == "."
                && let Some((i, _)) = line.grapheme_indices(true).next_back()
                && i > 0
            {
                let tail = line.split_off(i);
                lines.push(line);
                line = tail + cluster;
                continue;
            }
            lines.push(line);
            line = cluster.to_owned();
        }
    }
    lines.push(line);
    Ok(lines)
}

/// Follow host line breaks. Given a UTF-16 offset, the host returns the
/// number of units drawn from there. Round down to whole graphemes but
/// always consume at least one, even if the first cannot fit.
pub fn wrap_utf16(mut line_units: impl FnMut(usize) -> usize, text: &str) -> Vec<String> {
    let mut lines = vec![];
    let mut start = 0;
    let mut rest = text;
    while !rest.is_empty() {
        let drawn = line_units(start);
        let mut bytes = 0;
        let mut units = 0;
        for cluster in rest.graphemes(true) {
            let next = units + cluster.encode_utf16().count();
            if bytes != 0 && next > drawn {
                break;
            }
            bytes += cluster.len();
            units = next;
        }
        lines.push(rest[..bytes].to_owned());
        rest = &rest[bytes..];
        start += units;
    }
    lines
}

/// Append the compact title marker only when later rows are hidden.
pub fn fit<E>(
    mut measure: impl FnMut(&str) -> Result<i32, E>,
    line: &str,
    width: i32,
    clipped: bool,
) -> Result<String, E> {
    if !clipped {
        return Ok(line.into());
    }
    const MARKER: &str = "...";
    let mut fitted = format!("{line}{MARKER}");
    for (index, _) in line.grapheme_indices(true).rev() {
        if measure(&fitted)? <= width {
            break;
        }
        fitted.truncate(index);
        fitted.push_str(MARKER);
    }
    Ok(fitted)
}

/// Keep both ends of a caption. Prefer the suffix (including the file
/// extension) when an odd number of graphemes fits around the gap.
pub fn middle_fit<E>(
    mut measure: impl FnMut(&str) -> Result<i32, E>,
    name: &str,
    width: i32,
) -> Result<String, E> {
    if measure(name)? <= width {
        return Ok(name.into());
    }
    let clusters = name
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .chain([name.len()])
        .collect::<Vec<_>>();
    let cut = |n: usize| {
        let end = clusters[clusters.len() - 1 - n.div_ceil(2)];
        format!("{}…{}", &name[..clusters[n / 2]], &name[end..])
    };
    let (mut low, mut high) = (0, clusters.len() - 1);
    while high > low + 1 {
        let mid = (low + high) / 2;
        if measure(&cut(mid))? <= width {
            low = mid;
        } else {
            high = mid;
        }
    }
    Ok(cut(low))
}
