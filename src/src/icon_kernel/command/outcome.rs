#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    pub completed: usize,
    pub renamed: usize,
    pub failed: usize,
    // Failed moves with a verified copy are still disk mutations.
    pub copied_only: usize,
    pub uncertain: usize,
    pub skipped: usize,
    pub unattempted: usize,
    // A provider cancelled an attempted item without a side effect.
    // The batch can also be cancelled before dispatch or after a mutation.
    pub interrupted: usize,
    pub cancelled: bool,
}

// Errors before a commit are retryable by the user. Once a side effect
// might have happened, never replay it or guess a compensating operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultItem {
    Complete,
    Renamed,
    Aborted,
    Cancelled,
    Failed,
    Uncertain,
    Skipped,
    Unattempted,
}

impl Outcome {
    pub fn changed(&self) -> bool {
        self.completed + self.uncertain + self.copied_only > 0
    }

    pub fn needs_report(&self) -> bool {
        self.failed + self.uncertain + self.skipped > 0 || (self.cancelled && self.completed > 0)
    }

    // Start with an untouched batch. A stopped loop need not reconstruct
    // the suffix, which is distinct from the subset safe to retry.
    pub fn batch(count: usize) -> Self {
        Self {
            unattempted: count,
            ..Self::default()
        }
    }

    pub fn cancelled(count: usize) -> Self {
        Self {
            cancelled: true,
            ..Self::batch(count)
        }
    }

    pub fn done(n: usize) -> Self {
        Self {
            completed: n,
            ..Self::default()
        }
    }
    pub fn add(&mut self, result: ResultItem) {
        match result {
            ResultItem::Unattempted => return,
            ResultItem::Skipped => self.skipped += 1,
            ResultItem::Complete => self.completed += 1,
            ResultItem::Renamed => {
                self.completed += 1;
                self.renamed += 1;
            }
            ResultItem::Cancelled => {
                self.cancelled = true;
                self.interrupted += 1;
            }
            ResultItem::Aborted => {
                // Cancel can arrive after some descendants were created.
                self.cancelled = true;
                self.uncertain += 1;
            }
            ResultItem::Failed => self.failed += 1,
            ResultItem::Uncertain => self.uncertain += 1,
        }
        self.unattempted -= 1;
    }
}
