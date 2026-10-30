use crate::domain::layout::Rect;

/// Keep original logical coordinates; smaller screens scroll the viewport.
#[derive(Clone)]
pub struct DialogLayout {
    pub dpi: u32,
    pub client: [i32; 2],
    pub offset: [i32; 2],
    logical: [i32; 2],
}
impl DialogLayout {
    pub fn new(logical: [i32; 2], dpi: u32) -> Self {
        Self {
            dpi: dpi.max(1),
            client: [0; 2],
            offset: [0; 2],
            logical,
        }
    }
    pub fn px(&self, value: i32) -> i32 {
        ((i64::from(value) * i64::from(self.dpi) + 48) / 96)
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }
    pub fn extent(&self) -> [i32; 2] {
        self.logical.map(|v| self.px(v).max(1))
    }
    pub fn maximum(&self, axis: usize) -> i32 {
        (self.extent()[axis] - self.client[axis]).max(0)
    }
    pub fn resize(&mut self, client: [i32; 2]) {
        self.client = client.map(|v| v.max(0));
        for axis in 0..2 {
            self.scroll_to(axis, self.offset[axis]);
        }
    }
    pub fn change_dpi(&mut self, dpi: u32) {
        let old = self.dpi;
        self.dpi = dpi.max(1);
        for axis in 0..2 {
            self.offset[axis] = (i64::from(self.offset[axis]) * i64::from(self.dpi)
                / i64::from(old))
            .min(i64::from(i32::MAX)) as i32;
        }
    }
    pub fn scroll_to(&mut self, axis: usize, position: i32) -> bool {
        let position = position.clamp(0, self.maximum(axis));
        let changed = self.offset[axis] != position;
        self.offset[axis] = position;
        changed
    }
    pub fn control(&self, logical: [i32; 4]) -> Rect {
        Rect {
            x: self.px(logical[0]) - self.offset[0],
            y: self.px(logical[1]) - self.offset[1],
            width: self.px(logical[2]),
            height: self.px(logical[3]),
        }
    }
    /// Bounds use content pixels, including scroll offset, not screen pixels.
    pub fn reveal(&mut self, bounds: Rect) -> bool {
        let mut changed = false;
        for (axis, start, length) in [(0, bounds.x, bounds.width), (1, bounds.y, bounds.height)] {
            let end = start.saturating_add(length);
            let offset = if start < self.offset[axis] {
                start
            } else if end > self.offset[axis] + self.client[axis] {
                end - self.client[axis]
            } else {
                self.offset[axis]
            };
            changed |= self.scroll_to(axis, offset);
        }
        changed
    }
}
