//! Raw JavaScript Number coordinates for the string and chunk exports. These
//! records are not editor positions or transaction inputs. No index conversion
//! occurs when a callback returns or a chunk is retained or shifted.
use crate::utf16::numeric::LineQueryError;

mod chunk;
mod display;
pub use chunk::{Chunk, ChunkArray};
pub use display::presentable_diff;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    pub from_a: f64,
    pub to_a: f64,
    pub from_b: f64,
    pub to_b: f64,
}
impl Change {
    pub fn new(from_a: f64, to_a: f64, from_b: f64, to_b: f64) -> Self {
        Self {
            from_a,
            to_a,
            from_b,
            to_b,
        }
    }
    /// `None` uses the same displacement for B as for A.
    pub fn offset(self, a: f64, b: Option<f64>) -> Self {
        let b = b.unwrap_or(a);
        Self::new(
            self.from_a + a,
            self.to_a + a,
            self.from_b + b,
            self.to_b + b,
        )
    }
}

pub type DiffOptions<'a> = crate::merge::diff::raw::Options<'a, Change>;

pub fn diff(a: &[u16], b: &[u16], options: &DiffOptions<'_>) -> Vec<Change> {
    if let Some(f) = options.diff_override {
        return f(a, b);
    }
    super::diff(
        a,
        b,
        &super::DiffOptions {
            search: options.search,
            timeout: options.timeout,
            diff_override: None,
        },
    )
    .into_iter()
    .map(|c| {
        Change::new(
            c.from_a as f64,
            c.to_a as f64,
            c.from_b as f64,
            c.to_b as f64,
        )
    })
    .collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The pin rejects an absolute chunk endpoint during Text.lineAt.
    Line(LineQueryError),
    /// The pin's unit-step line-break scan cannot reach a break or its stop.
    NonTerminatingScan,
}
impl From<LineQueryError> for Error {
    fn from(e: LineQueryError) -> Self {
        Self::Line(e)
    }
}

fn truthy(n: f64) -> bool {
    n != 0. && !n.is_nan()
}

// Math.max propagates NaN and prefers positive zero on a tie.
fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0. && b == 0. {
        f64::from_bits(a.to_bits() & b.to_bits())
    } else {
        a.max(b)
    }
}
