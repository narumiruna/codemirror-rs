use super::{super::js_space, word};
use crate::stream_parser::StringStream;

#[derive(Clone, Debug, Default)]
pub(super) struct State {
    quote: Option<char>,
    pending: Option<(usize, Option<&'static str>)>,
}

impl State {
    pub(super) fn token(&mut self, stream: &mut StringStream<'_>) -> Option<&'static str> {
        if let Some((bytes, style)) = self.pending.take() {
            stream.set_pos(stream.pos() + bytes).unwrap();
            return style;
        }
        if stream.eat_space() {
            return None;
        }

        let pos = stream.pos();
        let ch = stream.next()?;
        if ch == '$' {
            return Some(variable(stream));
        }
        if self.quote.is_some() {
            stream.set_pos(pos).unwrap();
            return Some(self.string(stream));
        }

        let tail = &stream.line()[stream.pos()..];
        let definition = definition_length(tail);
        if ch.len_utf16() == 2 {
            // Upstream consumes the leading surrogate as a plain token. The
            // trailing surrogate can then join a command or an unstyled word.
            // Keep the whole scalar in the first token and queue any suffix.
            let (bytes, style) = match definition {
                Some(bytes) => (bytes, Some("def")),
                None => (
                    tail.find(|ch| !word(ch) && ch != '-').unwrap_or(tail.len()),
                    None,
                ),
            };
            self.pending = (bytes != 0).then_some((bytes, style));
            return None;
        }
        if let Some(bytes) = definition {
            stream.set_pos(stream.pos() + bytes).unwrap();
            return Some("def");
        }

        match ch {
            '#' => {
                stream.skip_to_end();
                Some("comment")
            }
            '\'' | '"' => {
                self.quote = Some(ch);
                Some(self.string(stream))
            }
            '(' | ')' => Some("bracket"),
            ch if ch.is_ascii_digit() => Some("number"),
            _ => {
                stream.eat_while(|ch| word(ch) || ch == '-');
                None
            }
        }
    }

    fn string(&mut self, stream: &mut StringStream<'_>) -> &'static str {
        let quote = self.quote.unwrap();
        let mut previous = None;
        while let Some(ch) = stream.next() {
            if ch == quote {
                self.quote = None;
                break;
            }
            if ch == '$' && previous != Some('\\') && quote == '"' {
                stream.back_up(1).unwrap();
                break;
            }
            previous = Some(ch);
        }
        "string"
    }
}

// The upstream command pattern starts after the first code unit.
fn definition_length(tail: &str) -> Option<usize> {
    let name = tail.trim_start_matches(js_space);
    let end = name.find(|ch| !word(ch))?;
    let suffix = &name[end..];
    (end > 0 && (suffix.starts_with('(') || suffix.starts_with(" (")))
        .then(|| tail.len() - name.len() + end + usize::from(suffix.starts_with(' ')))
}

fn variable(stream: &mut StringStream<'_>) -> &'static str {
    let start = stream.pos();
    stream.eat('{');
    if stream.eat_while(word) {
        stream.eat('}');
        "variableName.special"
    } else {
        stream.set_pos(start).unwrap();
        "variable"
    }
}
