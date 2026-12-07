//! Own the bytecode and bound all compiler and matcher scratch. The engine
//! uses indices into the original UTF-16 input, including in lookbehind.

use std::{cell::Cell, convert::Infallible, fmt};

use perex::{
    Budget,
    binding::{BoundProgram, ImmutableProgram},
    compiler::{CompileError, Node, Range, prepare_ordered},
    executor::{ExecError, Frame, Scratch, Undo, find_with_reference_eq},
    input::Input,
    span::Span,
};

use super::{NamedCapture, RegExpError};

const MAX_SLOTS: usize = 1 << 18;
pub(super) const WORK: usize = 16_000_000;

struct Words(Vec<u32>);

impl ImmutableProgram for Words {
    type Error = Infallible;

    fn with_words<T>(&self, f: impl FnOnce(&[u32]) -> T) -> Result<T, Self::Error> {
        Ok(f(&self.0))
    }
}

// V8 has a distinct one-byte matcher. A slice of at least 13 units
// shares its parent's backing string; shorter proper slices are compacted.
pub(super) struct ReferenceSubject<'a> {
    backing: &'a [u16],
    wide: Cell<Option<bool>>,
}

impl<'a> ReferenceSubject<'a> {
    pub(super) fn new(backing: &'a [u16]) -> Self {
        Self {
            backing,
            wide: Cell::new(None),
        }
    }

    pub(super) fn with_width(backing: &'a [u16], wide: bool) -> Self {
        Self {
            backing,
            wide: Cell::new(Some(wide)),
        }
    }

    pub(super) fn folded_copy(a: &[u16], b: &[u16]) -> Option<bool> {
        if a.len() != b.len() || !super::super::unicode::full_fold_eq(a, b) {
            return Some(false);
        }
        // Sharp s is the only Latin-1 expansion. Only this case needs the
        // representation of the backing string, not just the compared units.
        (!a.iter().zip(b).any(|(&x, &y)| (x == 0xdf) != (y == 0xdf))
            || a.iter().chain(b).any(|&u| u > 255))
        .then_some(true)
    }

    fn equal(&self, a: &[u16], b: &[u16], budget: &mut Budget) -> Result<bool, ExecError> {
        if let Some(equal) = Self::folded_copy(a, b) {
            return Ok(equal);
        }
        if let Some(wide) = self.wide.get() {
            return Ok(wide);
        }
        let remaining = budget.remaining();
        let first = self.backing.iter().take(remaining).position(|&u| u > 255);
        let used = first.map_or(self.backing.len(), |i| i + 1);
        *budget = Budget::new(remaining.checked_sub(used).ok_or(ExecError::WorkLimit)?);
        self.wide.set(Some(first.is_some()));
        Ok(first.is_some())
    }
}

pub(super) struct Engine(BoundProgram<Words>);

impl fmt::Debug for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Engine")
    }
}

impl Engine {
    pub(super) fn compile(
        input: Input<'_>,
        flags: &str,
    ) -> Result<(Self, Vec<NamedCapture>), RegExpError> {
        let mut budget = Budget::new(WORK);
        let mut nodes = vec![Node::default(); 32];
        let mut ranges = vec![Range::default(); 16];
        loop {
            match prepare_ordered(
                input,
                flags,
                &mut nodes,
                &mut ranges,
                &mut budget,
                super::super::unicode::folded_sort_key,
            ) {
                Ok(plan) => {
                    if plan.required_words() > MAX_SLOTS * 8 {
                        return Err(RegExpError::ResourceLimit);
                    }
                    let mut words = vec![0; plan.required_words()];
                    let program = plan.emit(&mut words).map_err(compile_error)?;
                    let names = program
                        .named_groups()
                        .map(|group| NamedCapture {
                            name: String::from_utf16(&group.name_units().collect::<Vec<_>>())
                                .expect("identifier"),
                            numbers: group
                                .capture_indices()
                                .iter()
                                .map(|&i| i as usize)
                                .collect(),
                        })
                        .collect();
                    let bound = BoundProgram::new(Words(words), &mut budget)
                        .map_err(|_| RegExpError::ResourceLimit)?;
                    return Ok((Self(bound), names));
                }
                Err(CompileError::Nodes) => grow(&mut nodes)?,
                Err(CompileError::Ranges) => grow(&mut ranges)?,
                Err(e) => return Err(compile_error(e)),
            }
        }
    }

    pub(super) fn search(
        &self,
        input: &[u16],
        subject: &ReferenceSubject<'_>,
        start: usize,
        budget: &mut Budget,
    ) -> Result<Option<Vec<Option<Span>>>, RegExpError> {
        self.0
            .with_view(|program| {
                if program.register_count() > MAX_SLOTS {
                    return Err(RegExpError::ResourceLimit);
                }
                let mut registers = vec![0; program.register_count()];
                let mut captures = vec![None; program.capture_count()];
                let mut frames = vec![Frame::default(); 8];
                let mut undo = vec![Undo::default(); 16];
                loop {
                    let scratch = Scratch {
                        registers: &mut registers,
                        frames: &mut frames,
                        undo: &mut undo,
                    };
                    match find_with_reference_eq(
                        program,
                        input,
                        start,
                        scratch,
                        &mut captures,
                        budget,
                        &|a, b, budget| subject.equal(a, b, budget),
                    ) {
                        Ok(found) => return Ok(found.then_some(captures)),
                        Err(ExecError::Frames) => grow(&mut frames)?,
                        Err(ExecError::Undo) => grow(&mut undo)?,
                        Err(ExecError::WorkLimit) => return Err(RegExpError::ResourceLimit),
                        Err(e) => return Err(RegExpError::Engine(format!("{e:?}"))),
                    }
                }
            })
            .expect("immutable program")
    }
}

fn grow<T: Default + Clone>(buffer: &mut Vec<T>) -> Result<(), RegExpError> {
    if buffer.len() == MAX_SLOTS {
        return Err(RegExpError::ResourceLimit);
    }
    buffer.resize(buffer.len() * 2, T::default());
    Ok(())
}

fn compile_error(error: CompileError) -> RegExpError {
    match error {
        CompileError::Syntax { utf16_offset } => RegExpError::Pattern(utf16_offset),
        CompileError::Unsupported { .. } | CompileError::InvalidProgram => {
            RegExpError::Engine(format!("{error:?}"))
        }
        _ => RegExpError::ResourceLimit,
    }
}
