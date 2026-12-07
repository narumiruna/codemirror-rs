use crate::{EditError, utf16::EditorState};
use codemirror_view::view::utf16::TransactionStep;

/// Measurements for one pane at a fixed width, font and decoration layout.
/// Create a fresh cache when those change. Keep it when a text row unmounts.
pub struct Utf16WrapMeasurements {
    state: EditorState,
    rows: Vec<Option<f64>>,
}
impl Utf16WrapMeasurements {
    pub fn new(state: &EditorState) -> Self {
        Self {
            state: state.clone(),
            rows: vec![None; state.text().line_count()],
        }
    }
    pub fn rows(&self) -> &[Option<f64>] {
        &self.rows
    }
    /// Record an asynchronous measurement against its original snapshot.
    /// Return whether the zero-based row changed. A stale reply changes nothing.
    pub fn record(
        &mut self,
        state: &EditorState,
        row: usize,
        height: f64,
    ) -> Result<bool, EditError> {
        if !self.state.same_snapshot(state) {
            return Err(EditError::MismatchedSnapshot);
        }
        if height < 0. || !height.is_finite() {
            return Err(EditError::InvalidRange);
        }
        let slot = self.rows.get_mut(row).ok_or(EditError::InvalidRange)?;
        Ok(slot.replace(height) != Some(height))
    }
    /// Retain only complete measured lines that map to complete unchanged
    /// lines. New, split, joined and edited rows must be measured again.
    pub fn map(&mut self, step: &TransactionStep) -> Result<(), EditError> {
        if !self.state.same_snapshot(step.start()) {
            return Err(EditError::MismatchedSnapshot);
        }
        let next = &step.transaction().state;
        if !step.changes().is_empty() {
            let mut rows = vec![None; next.text().line_count()];
            let mut gaps = step.changes().desc().gaps().peekable();
            for (i, &h) in self.rows.iter().enumerate() {
                if h.is_none() {
                    continue;
                }
                let line = self.state.text().line(i + 1).unwrap().range;
                while gaps.next_if(|(old, _)| old.end < line.end).is_some() {}
                let Some((old, new)) = gaps.peek() else { break };
                if old.start > line.start {
                    continue;
                }
                let start = new.start + (line.start - old.start);
                if let Some(mapped) = next.text().line_at(start)
                    && mapped.range == (start..start + line.len())
                {
                    rows[mapped.number - 1] = h;
                }
            }
            self.rows = rows;
        }
        self.state = next.clone();
        Ok(())
    }
}
