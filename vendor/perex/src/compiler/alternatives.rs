//! V8 orders consecutive text alternatives by their first UTF-16 unit. It
//! then factors a common atom prefix in groups of at least three. The order
//! is observable in lookbehind. The chosen spelling of a shared prefix can
//! also matter when ICU and the reference site's legacy folding disagree.

use super::*;
use crate::casefold;

type Key = [u16; 3];

struct Unit {
    key: Key,
    raw: u16,
    node: usize,
    begins_atom: bool,
}

impl Parser<'_, '_> {
    pub(super) fn order_literals(
        &mut self,
        nodes: &mut [u32],
        fold: fn(u16) -> Key,
    ) -> Result<(), CompileError> {
        let mut branches: Vec<_> = nodes
            .iter()
            .map(|&id| self.text_prefix(id, fold).map(|prefix| (id, prefix)))
            .collect::<Result<_, _>>()?;
        let mut pending = vec![(0, nodes.len(), 0)];
        while let Some((start, end, at)) = pending.pop() {
            let mut pos = start;
            for run in branches[start..end].split_mut(|(_, text)| text.len() <= at) {
                if run.len() > 1 {
                    let work = run.len() * run.len().next_power_of_two().ilog2() as usize;
                    self.budget
                        .charge(work)
                        .map_err(|_| CompileError::WorkLimit)?;
                    run.sort_by_key(|(_, text)| text[at].key);
                }
                for group in run.chunk_by_mut(|a, b| a.1[at].key == b.1[at].key) {
                    if group.len() >= 3 {
                        let (first, rest) = group.split_first().unwrap();
                        let first = &first.1;
                        let mut n = first.len();
                        for (_, other) in rest {
                            n = n.min(other.len());
                            for j in at + 1..n {
                                self.step()?;
                                if first[j].begins_atom
                                    || other[j].begins_atom
                                    || first[j].key != other[j].key
                                {
                                    n = j;
                                    break;
                                }
                            }
                        }
                        // Retain the first spelling. No capture can be in a
                        // text alternative, so copying the shared atom into
                        // each branch is equivalent to factoring it out.
                        for (_, other) in rest {
                            for (a, b) in first[at..n].iter().zip(&other[at..n]) {
                                self.step()?;
                                if a.raw != b.raw {
                                    self.nodes[b.node].a = a.raw.into();
                                }
                            }
                        }
                        pending.push((pos, pos + group.len(), n));
                    }
                    pos += group.len();
                }
                pos += 1;
            }
        }
        for (dst, (id, _)) in nodes.iter_mut().zip(branches) {
            *dst = id;
        }
        Ok(())
    }

    fn text_prefix(&mut self, id: u32, fold: fn(u16) -> Key) -> Result<Vec<Unit>, CompileError> {
        let unicode = self.flags & U != 0;
        let icase = self.flags & I != 0;
        let mut stack = vec![id];
        let mut prefix = Vec::new();
        let mut literal = true;
        let mut new_atom = true;
        while let Some(id) = stack.pop() {
            self.step()?;
            let node = self.nodes[id as usize];
            match node.kind {
                SEQ => stack.extend([node.b, node.a]),
                CHAR => {
                    let cp = node.a;
                    if unicode
                        && ((0xd800..=0xdfff).contains(&cp)
                            || (cp > 0xffff
                                && icase
                                && casefold::equivalents(cp, true).iter().any(|&v| v != cp)))
                    {
                        return Ok(Vec::new());
                    }
                    if literal {
                        let mut push = |raw, begins_atom| {
                            prefix.push(Unit {
                                key: if icase { fold(raw) } else { [raw, 0, 0] },
                                raw,
                                node: id as usize,
                                begins_atom,
                            })
                        };
                        if cp <= 0xffff {
                            push(cp as u16, new_atom);
                        } else {
                            let pair = char::from_u32(cp).unwrap();
                            let mut buf = [0; 2];
                            pair.encode_utf16(&mut buf);
                            push(buf[0], true);
                            push(buf[1], false);
                        }
                        new_atom = cp > 0xffff;
                    }
                }
                CLASS if !unicode || (!icase && self.bmp_only(node)?) => literal = false,
                ANY if !unicode => literal = false,
                _ => return Ok(Vec::new()),
            }
        }
        Ok(prefix)
    }

    fn bmp_only(&mut self, node: Node) -> Result<bool, CompileError> {
        let ranges = &self.ranges[node.a as usize..(node.a + (node.b & !NEGATED)) as usize];
        let negative = node.b & NEGATED != 0;
        for (mut cp, end) in [(0xd800, 0xe000), (0x10000, 0x110000)] {
            while cp < end {
                let mut next = end;
                let mut inside = false;
                for &Range { lo, hi } in ranges {
                    self.budget.charge(1).map_err(|_| CompileError::WorkLimit)?;
                    if lo & PROPERTY != 0 {
                        let id = lo & !PROPERTY;
                        inside |= self.membership.get().contains(id, cp) != (hi != 0);
                        next = next.min(properties::next_boundary(id, cp));
                    } else if cp < lo {
                        next = next.min(lo);
                    } else if cp <= hi {
                        inside = true;
                        next = next.min(hi + 1);
                    }
                }
                if inside != negative {
                    return Ok(false);
                }
                cp = next;
            }
        }
        Ok(true)
    }
}
