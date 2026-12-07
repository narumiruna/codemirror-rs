use crate::{Action, ActionKind, GotoGroup, Parser, action};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum Actions {
    #[default]
    Missing,
    Single(Action),
    Split(Action),
}

/// Direct lookups for a small grammar with exact terminal rows. Keep split
/// actions on the ordinary ordered scan; a probe needs only the first action.
#[derive(Debug)]
pub(crate) struct Transitions {
    width: usize,
    actions: Vec<Actions>,
    gotos: Vec<Option<u16>>,
    repairs: Vec<RepairRow>,
    specialized: Vec<bool>,
}

#[derive(Debug, Default)]
pub(crate) struct RepairRow {
    pub ordinary_force: bool,
    pub insertions: Vec<(u16, u16)>,
}

impl Transitions {
    pub(super) fn build(parser: &Parser) -> Option<Self> {
        let tables = &parser.tables;
        let width = usize::from(parser.max_term) + 1;
        let cells = width.checked_mul(tables.state_count())?;
        if cells > 64 * 1024 {
            return None;
        }
        // Shared packed suffixes can expand many times. Bound construction
        // as well as storage; the packed paths remain available on refusal.
        let mut visits = cells.saturating_add(tables.state_data.len());
        let mut actions = vec![Actions::Missing; cells];
        for (state, row) in actions.chunks_mut(width).enumerate() {
            for (term, action) in tables.action_entries(tables.state(state as u16)?) {
                visits = visits.checked_sub(1)?;
                // Other and wildcard rows have different probe and scan rules.
                let term = term.filter(|&term| term != 0)?;
                let slot = &mut row[usize::from(term)];
                match *slot {
                    Actions::Missing => *slot = Actions::Single(action),
                    Actions::Single(first) if first != action => *slot = Actions::Split(first),
                    _ => (),
                }
            }
        }
        // Recovery uses regular rows only, not skip actions. Cache the
        // first token for each target in packed order before depth filtering.
        let mut repairs = Vec::with_capacity(tables.state_count());
        let mut seen = vec![usize::MAX; tables.state_count()];
        let mut visits = cells.saturating_add(tables.state_data.len());
        for state in 0..tables.state_count() {
            let row = tables.state(state as u16)?;
            let mut repair = RepairRow::default();
            for (term, candidate) in
                action::entries(&tables.state_data, row.actions_offset as usize)
            {
                visits = visits.checked_sub(1)?;
                let Some(term) = term else { continue };
                repair.ordinary_force |= row.forced_reduce == Some(candidate);
                if parser.is_token_term(term)
                    && let ActionKind::Shift(target) | ActionKind::Goto(target) = candidate.kind()
                    && seen[usize::from(target)] != state
                {
                    seen[usize::from(target)] = state;
                    repair.insertions.push((term, target));
                }
            }
            repairs.push(repair);
        }
        let mut visits = cells.saturating_add(tables.goto.len());
        let mut gotos = vec![None; cells];
        for term in 0..usize::from(tables.goto[0]) {
            let mut offset = usize::from(tables.goto[term + 1]);
            if offset == 1 {
                continue;
            }
            loop {
                let group = GotoGroup::read(&tables.goto, offset)?;
                visits = visits.checked_sub(group.words())?;
                for &source in group.sources {
                    gotos[usize::from(source) * width + term].get_or_insert(group.target);
                }
                if group.last {
                    break;
                }
                offset += group.words();
            }
        }
        let mut specialized = vec![false; width];
        for hook in &parser.specializers {
            specialized[usize::from(hook.term)] = true;
        }
        Some(Self {
            specialized,
            width,
            actions,
            gotos,
            repairs,
        })
    }

    pub(crate) fn actions(&self, state: u16, term: u16) -> Actions {
        self.actions[usize::from(state) * self.width + usize::from(term)]
    }

    pub(crate) fn specializes(&self, term: u16) -> bool {
        self.specialized[usize::from(term)]
    }

    pub(crate) fn repair(&self, state: u16) -> &RepairRow {
        &self.repairs[usize::from(state)]
    }

    pub(crate) fn goto(&self, state: u16, term: u16) -> Option<u16> {
        self.gotos[usize::from(state) * self.width + usize::from(term)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grammar::STOCK_JSON_GRAMMAR;

    #[test]
    fn index_matches_the_packed_rows_including_splits_and_misses() {
        let mut parser = Parser::deserialize(STOCK_JSON_GRAMMAR).unwrap();
        let offset = parser.tables.state_data.len();
        parser.tables.states[1] = offset as u32;
        parser
            .tables
            .state_data
            .extend([2, 1, 0, 2, 2, 0, u16::MAX, 0]);
        let index = Transitions::build(&parser).unwrap();
        for state in 0..parser.tables.state_count() as u16 {
            let row = parser.tables.state(state).unwrap();
            let entries =
                || action::entries(&parser.tables.state_data, row.actions_offset as usize);
            let mut seen = std::collections::HashSet::new();
            let expected: Vec<_> = entries()
                .filter_map(|(term, action)| {
                    let term = term.filter(|&t| parser.is_token_term(t))?;
                    let (ActionKind::Shift(target) | ActionKind::Goto(target)) = action.kind()
                    else {
                        return None;
                    };
                    seen.insert(target).then_some((term, target))
                })
                .collect();
            assert_eq!(index.repair(state).insertions, expected);
            assert_eq!(
                index.repair(state).ordinary_force,
                entries().any(|(term, action)| term.is_some() && Some(action) == row.forced_reduce)
            );
            for term in 0..=parser.max_term {
                assert_eq!(
                    index.goto(state, term),
                    parser.tables.goto(state, term, false)
                );
                let actions = parser.tables.actions_for(state, term);
                match index.actions(state, term) {
                    Actions::Missing => assert!(actions.is_empty()),
                    Actions::Single(action) => assert_eq!(actions, [action]),
                    Actions::Split(first) => {
                        assert!(actions.len() > 1);
                        assert_eq!(first, actions[0]);
                    }
                }
            }
        }
        parser.tables.state_data[offset] = 0;
        assert!(Transitions::build(&parser).is_none());
    }
}
