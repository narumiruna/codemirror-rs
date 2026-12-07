//! Adapt the configured scanner to original-unit hook cursors. Only the byte
//! facade coalesces tokens, and only through a representable boundary.
use super::{LegacyClike, State, StringStream};
use crate::legacy_modes::{unit_document::line::Line, unit_input::projected_byte_token};
use codemirror_stream_parser::utf16;
use std::borrow::Cow;

pub(super) fn spelling<'a>(s: &StringStream<'a>) -> Option<Cow<'a, str>> {
    crate::legacy_modes::unit_input::scalar_word(s.current(), s.has_unit_scalars())
}
pub(super) fn callback<T>(
    s: &mut StringStream<'_>,
    state: &mut State,
    f: impl FnOnce(&mut utf16::StringStream<'_>, &mut State) -> T,
) -> T {
    let mut value = None;
    if s.with_unit_cursor(|raw| value = Some(f(raw, state)))
        .is_err()
    {
        state.blocked = true;
        s.set_pos(s.start()).unwrap();
    }
    value.expect("unit callback requires an encoded scanner")
}
impl LegacyClike {
    pub(super) fn byte_callback_token(
        &self,
        s: &mut StringStream<'_>,
        state: &mut State,
    ) -> Option<Cow<'static, str>> {
        projected_byte_token(s, |p| state.token_with(p, &self.0)).unwrap_or_else(|| {
            state.blocked = true;
            None
        })
    }
    /// Read one raw token, with no requirement that an endpoint be a scalar boundary.
    pub fn token_utf16(
        &self,
        s: &mut utf16::StringStream<'_>,
        state: &mut State,
    ) -> Option<Cow<'static, str>> {
        if state.blocked {
            return None;
        }
        let line = Line::new(s.string.to_vec());
        let mut projected = line
            .stream(s.tab_size(), s.indent_unit)
            .with_indentation_override(s.indentation());
        let pos = usize::try_from(s.pos).ok().filter(|&n| n <= line.len())?;
        let start = usize::try_from(s.start).ok().filter(|&n| n <= pos)?;
        projected.set_pos(line.byte(start)).unwrap();
        projected.start_token();
        projected.set_pos(line.byte(pos)).unwrap();
        let style = state.token_with(&mut projected, &self.0);
        s.pos = line.unit(projected.pos()) as isize;
        style
    }
}
