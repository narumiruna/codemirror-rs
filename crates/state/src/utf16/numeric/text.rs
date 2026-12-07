use crate::{
    EditError,
    utf16::{Line, Text},
};

/// Error class from `Text.line` or `Text.lineAt` on a numeric argument.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineQueryError {
    RangeError,
    TypeError,
}

fn target(n: f64, min: usize, max: usize) -> Result<usize, LineQueryError> {
    if n < min as f64 || n > max as f64 {
        return Err(LineQueryError::RangeError);
    }
    // NaN passes the bounds check, but no line end compares >= NaN.
    if n.is_nan() {
        return Err(LineQueryError::TypeError);
    }
    Ok(n.ceil() as usize)
}

/// Select the first line whose one-based number is at least `n`.
pub fn line(text: &Text, n: f64) -> Result<Line, LineQueryError> {
    text.line(target(n, 1, text.line_count())?)
        .ok_or(LineQueryError::RangeError)
}

/// Select the first line whose end offset is at least `pos`.
pub fn line_at(text: &Text, pos: f64) -> Result<Line, LineQueryError> {
    text.line_at(target(pos, 0, text.len())?)
        .ok_or(LineQueryError::RangeError)
}

/// Read `Text.sliceString` from a native document. Clip before converting to
/// code-unit indices. A NaN bound makes the pin's traversal return no units.
pub fn slice_string(
    text: &Text,
    from: f64,
    to: Option<f64>,
    separator: &[u16],
) -> Result<Vec<u16>, EditError> {
    let to = to.unwrap_or(text.len() as f64);
    if from.is_nan() || to.is_nan() {
        return Ok(Vec::new());
    }
    let start = (from as usize).min(text.len());
    let end = (to as usize).clamp(start, text.len());
    text.slice_units(start..end, separator)
}
