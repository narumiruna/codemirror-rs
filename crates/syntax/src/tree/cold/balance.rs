//! Iterative anonymous repeat balancing. The scans share existing child lists.

use super::{Body, Builder, ParseError};

#[derive(Clone, Copy)]
struct Scan {
    source: Option<usize>, // None selects the unbalanced repeat's original list.
    next: usize,
    end: usize,
}

struct Level {
    scans: Vec<Scan>,
    children: Vec<usize>,
    max_child: usize,
    start: usize,
    end: usize,
}

impl Builder<'_> {
    pub(super) fn balance(
        &mut self,
        term: usize,
        start: usize,
        end: usize,
        roots: Vec<usize>,
    ) -> Result<usize, ParseError> {
        let mut levels = Vec::new();
        let scan = Scan {
            source: None,
            next: 0,
            end: roots.len(),
        };
        self.push(&mut levels, self.level(term, &roots, scan, start, end)?)?;
        loop {
            let level = levels.last_mut().expect("balance root");
            let Some(scan) = level.scans.last_mut() else {
                let level = levels.pop().expect("balance root");
                let object = self.balanced_tree(term, level)?;
                if let Some(parent) = levels.last_mut() {
                    self.push(&mut parent.children, object)?;
                    continue;
                }
                return Ok(object);
            };
            if scan.next == scan.end {
                level.scans.pop();
                continue;
            }
            let list = self.balance_children(scan.source, &roots);
            let start = scan.next;
            let first = list[start];
            self.spend(1)?;
            let mut weight = self.balance_weight(term, first);
            scan.next += 1;
            while scan.next < scan.end {
                self.spend(1)?;
                let combined = weight + self.balance_weight(term, list[scan.next]);
                if combined >= level.max_child {
                    break;
                }
                weight = combined;
                scan.next += 1;
            }
            if scan.next - start > 1 {
                let sub = Scan {
                    source: scan.source,
                    next: start,
                    end: scan.next,
                };
                let child = self.level(
                    term,
                    &roots,
                    sub,
                    self.objects[first].start,
                    self.objects[list[scan.next - 1]].end,
                )?;
                self.push(&mut levels, child)?;
            } else if weight > level.max_child {
                let source = Some(first);
                let end = self.balance_children(source, &roots).len();
                self.push(
                    &mut level.scans,
                    Scan {
                        source,
                        next: 0,
                        end,
                    },
                )?;
            } else {
                self.push(&mut level.children, first)?;
            }
        }
    }

    fn balance_children<'a>(&'a self, source: Option<usize>, roots: &'a [usize]) -> &'a [usize] {
        if let Some(id) = source {
            match &self.objects[id].body {
                Body::Tree { children, .. } => children,
                Body::Buffer(_) => unreachable!("buffer weight is 1"),
            }
        } else {
            roots
        }
    }

    fn balance_weight(&self, term: usize, node: usize) -> usize {
        if self.tree_term(node) == Some(term) {
            self.objects[node].weight
        } else {
            1
        }
    }

    fn level(
        &self,
        term: usize,
        roots: &[usize],
        scan: Scan,
        start: usize,
        end: usize,
    ) -> Result<Level, ParseError> {
        self.spend(scan.end - scan.next)?;
        let total: usize = self.balance_children(scan.source, roots)[scan.next..scan.end]
            .iter()
            .map(|&node| self.balance_weight(term, node))
            .sum();
        let mut scans = Vec::new();
        self.push(&mut scans, scan)?;
        Ok(Level {
            scans,
            children: Vec::new(),
            max_child: (total * 3).div_ceil(16),
            start,
            end,
        })
    }

    fn balanced_tree(&mut self, term: usize, level: Level) -> Result<usize, ParseError> {
        let mut last_ahead = 0;
        if let Some(&last) = level.children.last() {
            let node = &self.objects[last];
            if let Body::Tree {
                term: last_term,
                ahead,
                ..
            } = node.body
            {
                if level.children.len() == 1
                    && last_term == term
                    && node.end - node.start == level.end - level.start
                {
                    return Ok(last);
                }
                last_ahead = ahead;
            }
        }
        let hash = if self.sql_hashes.is_empty() {
            None
        } else {
            level
                .children
                .iter()
                .find(|&&id| self.tree_term(id).is_some())
                .and_then(|i| self.sql_hashes.source(*i))
        };
        let id = self.tree(term, level.start, level.end, level.children, last_ahead)?;
        if let Some(hash) = hash {
            self.sql_hashes.insert(id, hash);
        }
        Ok(id)
    }
}
