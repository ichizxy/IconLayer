//! Project measured icon titles onto the current physical work areas.
use crate::{
    AppResult,
    model::{Desktop, IconMetrics, MeasuredLabels, Rect, ReflowError, Screen},
    text::LabelFont,
};

const SCALE_STEPS: u32 = 10;
const MIN_GRID_DPI: u32 = 36;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monitor {
    pub id: String,
    pub work: Rect,
    pub dpi: u32,
}

pub(crate) fn compact_height(labels: &[Vec<String>], line_px: i32) -> i32 {
    let rows = labels.iter().map(Vec::len).max().unwrap_or(1).min(2);
    rows as i32 * line_px
}

impl Desktop {
    /// Measure each distinct DPI once per scale. The callback receives the
    /// effective DPI, chosen font and optional native title width in pixels.
    pub fn reflow_monitors(
        &mut self,
        monitors: &[Monitor],
        item_count: usize,
        checkboxes: bool,
        mut measure: impl FnMut(u32, &LabelFont, Option<i32>) -> AppResult<MeasuredLabels>,
    ) -> Result<(), ReflowError> {
        // Native images can share a label area or straddle canonical slots.
        // Only the model knows whether the unpositioned subset fits. Scaling
        // down to a generic capacity estimate would silently alter their pixels.
        let title_width = self.native_title_width();
        let native = title_width.is_some();
        // Keep the natural scale whenever possible. A removed screen can leave
        // too few cells: shrink in tandem, remeasuring rather than clipping.
        // Above 360 physical DPI even the tenth-size grid can exceed the
        // minimum. Always test the real floor, but measure it only once.
        for step in (0..=SCALE_STEPS).rev() {
            let scale = |m: &Monitor| {
                if native {
                    m.dpi
                } else {
                    ((m.dpi * step + SCALE_STEPS / 2) / SCALE_STEPS).max(MIN_GRID_DPI)
                }
            };
            let minimum = native || monitors.iter().all(|m| scale(m) == MIN_GRID_DPI);
            let size = self.view().size;
            if !minimum
                && self.grid_spacing().is_none()
                && monitors
                    .iter()
                    .map(|m| size.capacity_ceiling(m.work, scale(m)))
                    .sum::<usize>()
                    < item_count
            {
                continue;
            }
            let mut screens: Vec<Screen> = Vec::new();
            let mut titles = std::collections::BTreeMap::new();
            let mut slot_heights = std::collections::BTreeMap::new();
            for m in monitors {
                let dpi = scale(m);
                let mut screen = if let Some(previous) = screens.iter().find(|s| s.dpi == dpi) {
                    // Font, line breaks and checkbox metrics are per DPI;
                    // physical identity and work area belong to each panel.
                    let mut copy = previous.clone();
                    copy.id.clone_from(&m.id);
                    copy.work = m.work;
                    copy
                } else {
                    let font = self.label_font();
                    if !native && *font != LabelFont::default() {
                        // The generated grid reserves the same compact slot
                        // as before customization, including at the last row.
                        let base = measure(dpi, &LabelFont::default(), None)?;
                        slot_heights.insert(dpi, compact_height(&base.labels, base.line_px));
                    }
                    let measured = measure(dpi, font, title_width)?;
                    titles.insert(dpi, measured.titles);
                    Screen {
                        id: m.id.clone(),
                        work: m.work,
                        dpi,
                        physical_dpi: m.dpi,
                        checkboxes,
                        labels: measured.labels,
                        line_px: measured.line_px,
                    }
                };
                screen.physical_dpi = m.dpi;
                screens.push(screen);
            }
            match self.reflow_measured(screens, &titles, &slot_heights) {
                Ok(()) => return Ok(()),
                Err(ReflowError::Capacity { .. }) if !minimum => continue,
                Err(e) => return Err(e),
            }
        }
        unreachable!()
    }
}

#[test]
fn reflow_shares_measurements_and_commits_only_complete_monitor_sets() {
    let mut desktop = Desktop::default();
    let mut monitors = [0, 1].map(|index| Monitor {
        id: index.to_string(),
        dpi: 144,
        work: Rect {
            left: index * 160,
            top: 0,
            right: (index + 1) * 160,
            bottom: 160,
        },
    });
    let labels = || MeasuredLabels {
        line_px: 20,
        labels: vec![vec!["a".into()], vec!["b".into()]],
        titles: vec![],
    };
    let mut measured = Vec::new();
    desktop
        .reflow_monitors(&monitors, 2, false, |dpi, font, width| {
            measured.push(dpi);
            assert_eq!(font, &LabelFont::default());
            assert_eq!(width, None);
            Ok(labels())
        })
        .unwrap();
    assert_eq!(measured, [144]);
    assert_eq!(desktop.screen(1).id, monitors[1].id);
    let before = desktop.frames();
    monitors[1].dpi = 96;
    let result = desktop.reflow_monitors(&monitors, 2, true, |dpi, _, _| {
        if dpi == 96 {
            Err("missing metrics".into())
        } else {
            Ok(labels())
        }
    });
    assert_eq!(result, Err(ReflowError::Invalid("missing metrics".into())));
    assert_eq!(desktop.frames(), before);
}
