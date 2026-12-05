//! Position tooltip boxes using geometry measured by the host.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock},
};

use super::{
    ActiveTooltip, SHOW_TOOLTIP, Tooltip, TooltipConfig, TooltipId, TooltipParentId,
    TooltipPosition, active_tooltips, tooltip_settings,
};
use crate::{EditorState, StateField, StateFieldOptions};

pub(super) static INSTALLATION: LazyLock<StateField<Installation>> = LazyLock::new(|| {
    StateField::define_shared(
        |state| Ok(Installation::new(state.facet(&SHOW_TOOLTIP)?, None)),
        |previous, update| {
            Ok(Installation::update(
                previous,
                update.state().facet(&SHOW_TOOLTIP)?,
            ))
        },
        StateFieldOptions::default(),
    )
});

pub(in crate::view) struct Installation {
    lifetime: Arc<()>,
    inputs: Arc<Vec<Option<Tooltip>>>,
    boxes: HashMap<TooltipId, Arc<InstalledBox>>,
}

struct InstalledBox {
    stock_arrow: bool,
}

impl Installation {
    pub(in crate::view) fn update(
        previous: &Arc<Self>,
        inputs: Arc<Vec<Option<Tooltip>>>,
    ) -> Arc<Self> {
        if Arc::ptr_eq(&inputs, &previous.inputs) {
            previous.clone()
        } else {
            Self::new(inputs, Some(previous))
        }
    }

    pub(in crate::view) fn new(
        inputs: Arc<Vec<Option<Tooltip>>>,
        previous: Option<&Self>,
    ) -> Arc<Self> {
        // The manager persists while a registration is installed. Each box
        // only persists while its ID is present in every accepted state.
        let mut boxes = HashMap::new();
        for tip in inputs.iter().flatten() {
            let id = tip.id();
            let stock_arrow = tip.arrow;
            boxes.entry(id).or_insert_with(|| {
                previous
                    .and_then(|previous| previous.boxes.get(&id))
                    .cloned()
                    .unwrap_or_else(|| Arc::new(InstalledBox { stock_arrow }))
            });
        }
        Arc::new(Self {
            lifetime: previous
                .map(|previous| previous.lifetime.clone())
                .unwrap_or_default(),
            inputs,
            boxes,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TooltipPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TooltipRect {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

/// Geometry in viewport coordinates. Supply finite values, ordered rectangles,
/// positive scales and line height, and nonnegative box sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TooltipGeometry {
    pub viewport: TooltipRect,
    /// The scroll rectangle with covered margins removed.
    pub visible: TooltipRect,
    pub parent_origin: TooltipPoint,
    pub scale: TooltipPoint,
    pub fixed_left: f64,
    pub line_height: f64,
    pub right_to_left: bool,
    pub in_view: bool,
    /// The host detects conditions that prevent fixed positioning.
    pub force_absolute: bool,
}

/// Measurements for a single positioned box, including the shared hover host.
/// Measure the current box, including any height assigned by a previous pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TooltipMeasurement {
    /// The host can override the text anchor rectangle. `None` hides the box.
    pub anchor: Option<TooltipRect>,
    pub width: f64,
    pub height: f64,
    pub offset: TooltipPoint,
    pub overlap: bool,
    pub resize: bool,
}

impl TooltipMeasurement {
    pub fn new(anchor: Option<TooltipRect>, width: f64, height: f64) -> Self {
        Self {
            anchor,
            width,
            height,
            offset: TooltipPoint::default(),
            overlap: false,
            resize: true,
        }
    }
}

/// Coordinates and height in the selected positioning space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TooltipPlacement {
    /// The horizontal coordinate can retain its previous value to avoid jitter.
    pub origin: TooltipPoint,
    pub above: bool,
    /// Height to assign to the visible box. `None` clears an assigned height.
    pub height_limit: Option<f64>,
    /// The stock arrow's last assigned coordinate, in the box's layout units.
    /// `None` means the box has not positioned a stock arrow. Turning off
    /// [`Tooltip::arrow`] on a live box keeps the last assigned coordinate.
    pub arrow_left: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TooltipPositions {
    pub position: TooltipPosition,
    pub parent: Option<TooltipParentId>,
    /// Use static space or the viewport when no measurement runs.
    pub space: TooltipRect,
    /// Facet order. A placement of `None` hides the box.
    pub placements: Vec<(TooltipId, Option<TooltipPlacement>)>,
}

struct PlacementState {
    lifetime: Arc<InstalledBox>,
    above: bool,
    left: f64,
    arrow_left: Option<f64>,
    known_height: Option<f64>,
}

/// Keep one layout per view to retain side flips, horizontal coordinates, and
/// the fallback to absolute positioning across measure passes. A new tooltip
/// starts at horizontal coordinate zero. The coordinate changes only if the
/// proposed value differs from the integer part of the retained value by more
/// than one pixel in the selected positioning space. If the tooltip stays
/// active but is hidden, keep its coordinates and side. After the first
/// successful height restriction, use the pre-restriction height for later
/// placements of that box, even after the restriction clears. A stock arrow
/// is created only if requested when the box first becomes active. It affects
/// placement only while the active tooltip requests it. Reset the box when
/// it is absent in an accepted state, even without a measure pass. In a batch
/// of separate transactions, this includes intermediate states.
///
/// The fallback lasts while at least one [`SHOW_TOOLTIP`](super::SHOW_TOOLTIP)
/// input is installed, even if there are no active boxes. Removing all inputs
/// resets the layout, even if the host skips the pass while they are absent.
/// Use a fresh layout when replacing the view or its state.
#[derive(Default)]
pub struct TooltipLayout {
    installation: Option<Arc<()>>,
    boxes: HashMap<TooltipId, PlacementState>,
    made_absolute: bool,
}

impl TooltipLayout {
    pub fn position(
        &mut self,
        state: &EditorState,
        geometry: TooltipGeometry,
        measure: impl FnMut(&ActiveTooltip) -> TooltipMeasurement,
    ) -> TooltipPositions {
        let installation = state
            .context()
            .field(&INSTALLATION)
            .expect("valid tooltip installation");
        let settings = tooltip_settings(state);
        self.position_from(
            installation.as_deref(),
            active_tooltips(state),
            settings.config,
            geometry,
            |geometry| {
                settings
                    .measure_space
                    .as_ref()
                    .map(|measure| measure(state, geometry))
            },
            measure,
        )
    }

    pub(in crate::view) fn position_from(
        &mut self,
        installation: Option<&Installation>,
        active: Vec<ActiveTooltip>,
        config: TooltipConfig,
        geometry: TooltipGeometry,
        measure_space: impl FnOnce(&TooltipGeometry) -> Option<TooltipRect>,
        mut measure: impl FnMut(&ActiveTooltip) -> TooltipMeasurement,
    ) -> TooltipPositions {
        let lifetime = installation.map(|installed| &installed.lifetime);
        if self
            .installation
            .as_ref()
            .zip(lifetime)
            .is_none_or(|(previous, current)| !Arc::ptr_eq(previous, current))
        {
            *self = Self {
                installation: lifetime.cloned(),
                ..Self::default()
            };
        }
        if let Some(installed) = installation {
            self.boxes.retain(|id, previous| {
                installed
                    .boxes
                    .get(id)
                    .is_some_and(|current| Arc::ptr_eq(&previous.lifetime, current))
            });
        }
        let should_measure = geometry.in_view && !active.is_empty();
        let mut position = config.position.unwrap_or_default();
        if position == TooltipPosition::Fixed && should_measure {
            self.made_absolute |= geometry.force_absolute;
        }
        let (origin, scale) = if self.made_absolute || position == TooltipPosition::Absolute {
            position = TooltipPosition::Absolute;
            (geometry.parent_origin, geometry.scale)
        } else {
            (
                TooltipPoint {
                    x: geometry.fixed_left,
                    y: 0.0,
                },
                TooltipPoint { x: 1.0, y: 1.0 },
            )
        };
        let space = should_measure
            .then(|| measure_space(&geometry))
            .flatten()
            .or(config.tooltip_space)
            .unwrap_or(geometry.viewport);
        let mut others = Vec::new();
        let placements = active
            .iter()
            .map(|tip| {
                let id = tip.tooltip.id();
                let previous = self.boxes.entry(id).or_insert_with(|| PlacementState {
                    lifetime: installation.expect("installed tooltip").boxes[&id].clone(),
                    above: tip.tooltip.above,
                    left: 0.0,
                    arrow_left: None,
                    known_height: None,
                });
                if !geometry.in_view {
                    return (id, None);
                }
                let placement = place(
                    &tip.tooltip,
                    previous.lifetime.stock_arrow && tip.tooltip.arrow,
                    measure(tip),
                    &geometry,
                    space,
                    previous,
                    &mut others,
                )
                .map(|placement| {
                    // The pin compares to parseInt(style.left, 10). Arrow and
                    // overlap geometry still use the proposed left edge.
                    let left = (placement.origin.x - origin.x) / scale.x;
                    if (left - previous.left.trunc()).abs() > 1.0 {
                        previous.left = left;
                    }
                    if let Some(left) = placement.arrow_left {
                        previous.arrow_left = Some(left / scale.x);
                    }
                    TooltipPlacement {
                        origin: TooltipPoint {
                            x: previous.left,
                            y: (placement.origin.y - origin.y) / scale.y,
                        },
                        height_limit: placement.height_limit.map(|height| height / scale.y),
                        arrow_left: previous.arrow_left,
                        ..placement
                    }
                });
                (id, placement)
            })
            .collect();
        TooltipPositions {
            position,
            parent: config.parent,
            space,
            placements,
        }
    }
}

fn place(
    tip: &Tooltip,
    place_arrow: bool,
    size: TooltipMeasurement,
    geometry: &TooltipGeometry,
    space: TooltipRect,
    previous: &mut PlacementState,
    others: &mut Vec<TooltipRect>,
) -> Option<TooltipPlacement> {
    const ARROW_SIZE: f64 = 7.0;
    const ARROW_OFFSET: f64 = 14.0;
    let pos = size.anchor?;
    let visible = geometry.visible;
    if tip.clip
        && (pos.bottom <= visible.top.max(space.top)
            || pos.top >= visible.bottom.min(space.bottom)
            || pos.right < visible.left.max(space.left) - 0.1
            || pos.left > visible.right.min(space.right) + 0.1)
    {
        return None;
    }
    let arrow_height = if place_arrow { ARROW_SIZE } else { 0.0 };
    let arrow_offset = if place_arrow { ARROW_OFFSET } else { 0.0 };
    let left = if size.width > space.right - space.left {
        if geometry.right_to_left {
            space.right - size.width
        } else {
            space.left
        }
    } else if geometry.right_to_left {
        (pos.left - size.width + arrow_offset - size.offset.x)
            .max(space.left)
            .min(space.right - size.width)
    } else {
        (pos.left - arrow_offset + size.offset.x)
            .min(space.right - size.width)
            .max(space.left)
    };
    let natural_height = previous.known_height.unwrap_or(size.height);
    let room_above = pos.top - space.top;
    let room_below = space.bottom - pos.bottom;
    let room = if previous.above {
        room_above
    } else {
        room_below
    };
    if !tip.strict_side
        && room < natural_height + arrow_height + size.offset.y
        && previous.above == (room_below > room_above)
    {
        previous.above = !previous.above;
    }
    let above = previous.above;
    let room = (if above { room_above } else { room_below }) - arrow_height;
    let height_limit = if size.resize && room < natural_height {
        if room < geometry.line_height {
            return None;
        }
        previous.known_height = Some(natural_height);
        Some(room)
    } else {
        None
    };
    let height = height_limit.unwrap_or(natural_height);
    let mut top = if above {
        pos.top - height - arrow_height - size.offset.y
    } else {
        pos.bottom + arrow_height + size.offset.y
    };
    let right = left + size.width;
    if !size.overlap {
        for rect in others.iter() {
            if rect.left < right
                && rect.right > left
                && rect.top < top + height
                && rect.bottom > top
            {
                top = if above {
                    rect.top - height - 2.0 - arrow_height
                } else {
                    rect.bottom + arrow_height + 2.0
                };
            }
        }
        others.push(TooltipRect {
            left,
            top,
            right,
            bottom: top + height,
        });
    }
    let arrow_left = place_arrow.then(|| {
        let x = if geometry.right_to_left {
            -size.offset.x
        } else {
            size.offset.x
        };
        pos.left + x - (left + ARROW_OFFSET - ARROW_SIZE)
    });
    Some(TooltipPlacement {
        origin: TooltipPoint { x: left, y: top },
        above,
        height_limit,
        arrow_left,
    })
}
