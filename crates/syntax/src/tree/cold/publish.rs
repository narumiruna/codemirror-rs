//! Publish the builder's named view in the ordinary owned Rust arena.

use std::{ops::Range, sync::Arc};

use super::{Body, Builder, ParseError, Parser, SyntaxTree, WORDS};
use crate::tree::{Arena, Node};

enum Task {
    Object(usize),
    Packed {
        object: usize,
        next: usize,
        end: usize,
    },
    Finish {
        term: u16,
        packed: bool,
        range: Range<usize>,
        base: usize,
    },
}

impl Builder<'_> {
    pub(super) fn publish(
        &self,
        root: usize,
        parser: &Parser,
    ) -> Result<Option<SyntaxTree>, ParseError> {
        if !self.exact_flat_records {
            return Ok(None);
        }
        let mut tasks = Vec::new();
        let mut ready = Vec::new();
        let mut nodes = Arena::default();
        self.push(&mut tasks, Task::Object(root))?;
        while let Some(task) = tasks.pop() {
            self.spend(1)?;
            match task {
                Task::Object(id) => {
                    if self.publish_wast_object(id, &mut nodes, &mut ready)? {
                        continue;
                    }
                    let object = &self.objects[id];
                    match &object.body {
                        Body::Tree { term, children, .. } => {
                            if *term < self.named {
                                self.push(
                                    &mut tasks,
                                    Task::Finish {
                                        term: *term as u16,
                                        packed: false,
                                        range: object.start..object.end,
                                        base: ready.len(),
                                    },
                                )?;
                            }
                            for &child in children.iter().rev() {
                                self.push(&mut tasks, Task::Object(child))?;
                            }
                        }
                        Body::Buffer(data) if !data.is_empty() => {
                            self.push(
                                &mut tasks,
                                Task::Packed {
                                    object: id,
                                    next: 0,
                                    end: data.len(),
                                },
                            )?;
                        }
                        Body::Buffer(_) => {}
                    }
                }
                Task::Packed { object, next, end } => {
                    let buffer = &self.objects[object];
                    let Body::Buffer(data) = &buffer.body else {
                        unreachable!("packed visit")
                    };
                    let [term, from, to, limit] = data[next];
                    let stop = usize::from(limit) / WORDS;
                    // Keep native output if the packed words do not form a
                    // traversable named tree.
                    // An unknown flat leaf has no named record. Its physical
                    // slot remains observable through fallible traversal.
                    if (term >= parser.eof
                        && !(self.packed_json_terms.is_some() && stop == next + 1))
                        || from > to
                        || limit % WORDS as u16 != 0
                        || stop <= next
                        || stop > end
                    {
                        return Ok(None);
                    }
                    if stop < end {
                        self.push(
                            &mut tasks,
                            Task::Packed {
                                object,
                                next: stop,
                                end,
                            },
                        )?;
                    }
                    if usize::from(term) < self.named {
                        let range =
                            buffer.start + usize::from(from)..buffer.start + usize::from(to);
                        if range.end > self.end {
                            return Ok(None);
                        }
                        self.push(
                            &mut tasks,
                            Task::Finish {
                                term,
                                packed: true,
                                range,
                                base: ready.len(),
                            },
                        )?;
                    }
                    if next + 1 < stop {
                        self.push(
                            &mut tasks,
                            Task::Packed {
                                object,
                                next: next + 1,
                                end: stop,
                            },
                        )?;
                    }
                }
                Task::Finish {
                    term,
                    packed,
                    range,
                    base,
                } => {
                    let len = ready.len() - base;
                    self.spend(2 * usize::from(len != 0) + len)?;
                    let children = ready.split_off(base);
                    let id = nodes.len();
                    nodes.push_metered(
                        Node {
                            term,
                            packed,
                            range,
                            children,
                        },
                        self.end,
                        self.work,
                    )?;
                    self.push(&mut ready, id)?;
                }
            }
        }
        debug_assert_eq!(ready, [nodes.len() - 1]);
        Ok(Some(SyntaxTree {
            names: Arc::clone(&parser.names),
            nodes,
            incremental: None,
            cold_layout: None,
            wast: None,
            json_recovery: None,
            go_byte_ranges: None,
        }))
    }
}
