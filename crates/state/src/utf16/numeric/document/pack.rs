use super::Text;

// Repacking may return the sole child instead of using the requested root
// length. A group of fewer than 32 lines keeps the requested length instead.
impl Text {
    pub(super) fn pack(parts: Vec<Self>, length: f64) -> Self {
        let lines: usize = parts.iter().map(Self::line_count).sum();
        if lines < 32 {
            return Self::leaf(parts.iter().flat_map(Self::to_lines).collect(), length);
        }
        let mut p = Pack {
            chunk: (lines / 32).max(32),
            output: vec![],
            group: vec![],
            lines: 0,
            length: -1.,
        };
        for part in parts {
            p.add(part);
        }
        p.flush();
        if p.output.len() == 1 {
            p.output.pop().unwrap()
        } else {
            Self::branch(p.output, length)
        }
    }
}
struct Pack {
    chunk: usize,
    output: Vec<Text>,
    group: Vec<Text>,
    lines: usize,
    length: f64,
}
impl Pack {
    fn add(&mut self, part: Text) {
        let lines = part.line_count();
        if lines > self.chunk * 2
            && let Some(children) = part.children()
        {
            for c in children {
                self.add(c);
            }
        } else if lines > self.chunk / 2 && (self.lines > self.chunk / 2 || self.lines == 0) {
            self.flush();
            self.output.push(part);
        } else if part.is_leaf()
            && let Some(prev) = self.group.last_mut()
            && prev.is_leaf()
            && prev.line_count() + lines <= 32
        {
            self.lines += lines;
            self.length += part.length() + 1.;
            let mut joined = prev.to_lines();
            joined.extend(part.to_lines());
            *prev = Text::leaf(joined, prev.length() + 1. + part.length());
        } else {
            if self.lines + lines > self.chunk {
                self.flush();
            }
            self.lines += lines;
            self.length += part.length() + 1.;
            self.group.push(part);
        }
    }
    fn flush(&mut self) {
        if self.lines != 0 {
            let mut g = std::mem::take(&mut self.group);
            self.output.push(if g.len() == 1 {
                g.pop().unwrap()
            } else {
                Text::pack(g, self.length)
            });
            self.lines = 0;
            self.length = -1.;
        }
    }
}
