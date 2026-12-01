use crate::{EditError, Text};

use super::Viewport;

/// Measurements from one native layout pass, outside painting or dispatch.
/// Sizes and vertical padding must be finite and nonnegative. The host
/// measures the scroller size without scrollbars, content width and padding
/// in client coordinates, and the positive scales from layout to client units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewMeasurements {
    /// The scroller's local client width and height, before scaling.
    pub scroller_size: [f64; 2],
    pub content_width: f64,
    /// Horizontal and vertical scales, in that order.
    pub scale: [f64; 2],
    /// Top and bottom padding, after scaling.
    pub vertical_padding: [f64; 2],
    /// The measured heights of blocks changed, even if their sum did not.
    pub block_heights_changed: bool,
    /// The measured text metrics or wrapping policy changed.
    pub text_metrics_changed: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct LayoutFlags {
    pub(super) geometry: bool,
    pub(super) height: bool,
}

impl LayoutFlags {
    pub(super) fn any(self) -> bool {
        self.geometry || self.height
    }
}

impl ViewMeasurements {
    pub(super) fn validate(self) -> Result<(), EditError> {
        let mut dimensions = self
            .scroller_size
            .into_iter()
            .chain([self.content_width])
            .chain(self.vertical_padding);
        if dimensions.all(|n| n.is_finite() && n >= 0.0)
            && self.scale.into_iter().all(|n| n.is_finite() && n > 0.0)
        {
            Ok(())
        } else {
            Err(EditError::InvalidRange)
        }
    }

    pub(super) fn compare(mut self, previous: Option<Self>) -> (Self, LayoutFlags) {
        let mut flags = LayoutFlags {
            geometry: self.text_metrics_changed,
            height: self.block_heights_changed,
        };
        if let Some(old) = previous {
            // Compare against the last effective scale, not the last sample.
            // If either axis passes the pinned tolerance, record both axes.
            let scale_changed = self
                .scale
                .into_iter()
                .zip(old.scale)
                .any(|(sample, current)| sample > 0.005 && (sample - current).abs() > 0.005);
            if !scale_changed {
                self.scale = old.scale;
            }
            let padding_changed = self.vertical_padding != old.vertical_padding;
            flags.height |= padding_changed;
            flags.geometry |= padding_changed
                || scale_changed
                || self.scroller_size != old.scroller_size
                || self.content_width != old.content_width;
        } else {
            flags.geometry = true;
        }
        (self, flags)
    }
}

pub(super) fn validate_viewport(text: &Text, viewport: &Viewport) -> Result<(), EditError> {
    if text.is_valid_range(viewport.interval())
        && viewport
            .visible_ranges()
            .iter()
            .all(|range| text.is_valid_range(range.clone()))
    {
        Ok(())
    } else {
        Err(EditError::InvalidRange)
    }
}
