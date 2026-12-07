use crate::{
    legacy_modes::{js_space, unit_input::coalesce},
    stream_parser::StringStream,
};

#[derive(Clone, Debug, Default)]
pub(super) struct State {
    quote: Option<u16>,
    blocked: bool,
}

impl State {
    pub(super) fn token(&mut self, stream: &mut StringStream<'_>) -> Option<&'static str> {
        if self.blocked {
            return None;
        }
        let tail = &stream.line()[stream.pos()..];
        if stream.has_unit_scalars() {
            let mut input = Cursor {
                units: tail
                    .chars()
                    .map(crate::legacy_modes::unit_document::line::decode),
                pos: 0,
            };
            let style = self.step(&mut input);
            let end = tail
                .char_indices()
                .map(|(i, _)| i)
                .chain([tail.len()])
                .nth(input.pos)
                .unwrap();
            stream.set_pos(stream.pos() + end).unwrap();
            return style;
        }
        let mut input = Cursor {
            units: tail.encode_utf16(),
            pos: 0,
        };
        let Some((bytes, style)) = coalesce(
            tail,
            |_| true,
            |start| {
                let style = self.step(&mut input);
                (input.pos - start, style)
            },
        ) else {
            // read_token reports NoProgress rather than publishing a false boundary.
            self.blocked = true;
            return None;
        };
        stream.set_pos(stream.pos() + bytes).unwrap();
        style
    }

    fn step(
        &mut self,
        input: &mut Cursor<impl Iterator<Item = u16> + Clone>,
    ) -> Option<&'static str> {
        if input.skip(space) {
            return None;
        }
        // Variables take precedence even in a continued quoted string.
        if input.eat(b'$') {
            let mut rest = input.clone();
            rest.eat(b'{');
            return if rest.skip(word) {
                rest.eat(b'}');
                *input = rest;
                Some("variableName.special")
            } else {
                Some("variable")
            };
        }
        if self.quote.is_none() {
            let first = input.next()?;
            // The command regexp starts *after* the first unit. The '(' is
            // lookahead; the optional space before it belongs to the name.
            let mut name = input.clone();
            name.skip(space);
            if name.skip(word) {
                name.eat(b' ');
                if name.peek() == Some(u16::from(b'(')) {
                    *input = name;
                    return Some("def");
                }
            }
            match u8::try_from(first).ok() {
                Some(b'#') => {
                    input.pos += input.units.by_ref().count();
                    return Some("comment");
                }
                Some(b'(' | b')') => return Some("bracket"),
                Some(b'0'..=b'9') => return Some("number"),
                Some(b'\'' | b'"') => self.quote = Some(first),
                _ => {
                    input.skip(|u| word(u) || u == u16::from(b'-'));
                    return None;
                }
            }
        }
        let mut previous = None;
        while let Some(unit) = input.peek() {
            if self.quote == Some(u16::from(b'"'))
                && unit == u16::from(b'$')
                && previous != Some(u16::from(b'\\'))
            {
                break;
            }
            input.next();
            if self.quote == Some(unit) {
                self.quote = None;
                break;
            }
            previous = Some(unit);
        }
        Some("string")
    }
}

// Look ahead in units without allocating or encoding the unread end of a long line.
#[derive(Clone)]
struct Cursor<I> {
    units: I,
    pos: usize,
}

impl<I: Iterator<Item = u16> + Clone> Cursor<I> {
    fn peek(&self) -> Option<u16> {
        self.units.clone().next()
    }
    fn next(&mut self) -> Option<u16> {
        let u = self.units.next()?;
        self.pos += 1;
        Some(u)
    }
    fn eat(&mut self, byte: u8) -> bool {
        if self.peek() != Some(u16::from(byte)) {
            return false;
        }
        self.next();
        true
    }
    fn skip(&mut self, test: impl Fn(u16) -> bool) -> bool {
        let start = self.pos;
        while self.peek().is_some_and(&test) {
            self.next();
        }
        self.pos != start
    }
}

fn word(u: u16) -> bool {
    u8::try_from(u).is_ok_and(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn space(u: u16) -> bool {
    char::from_u32(u32::from(u)).is_some_and(js_space)
}
