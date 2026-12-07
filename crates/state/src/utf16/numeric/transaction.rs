//! Number transactions retain their actual source and cache each candidate separately.
use super::{ChangeDesc, ChangeSet, EditorSelection, EditorState, Error, Text, TransactionPlan};
use crate::{
    AnnotationType, EditError, TransactionCoordinates,
    utf16::{self as unit, CandidateFilterResult, ChangePermission},
};
use std::{borrow::Cow, sync::OnceLock};

#[derive(Clone, Copy, Debug)]
pub enum EffectMapping<'a> {
    Full(&'a ChangeSet),
    Description(&'a ChangeDesc),
}
impl<'a> EffectMapping<'a> {
    pub fn desc(self) -> &'a ChangeDesc {
        match self {
            Self::Full(c) => c.desc(),
            Self::Description(d) => d,
        }
    }
    pub(super) fn map(
        self,
        effects: &[unit::StateEffect],
    ) -> Result<Vec<unit::StateEffect>, Error> {
        effects
            .iter()
            .filter_map(|e| e.map_number(self).transpose())
            .collect()
    }
}
fn identity(length: f64) -> Result<ChangeSet, Error> {
    Ok(ChangeSet::replace(length, 0., 0., Text::default())?)
}
impl TransactionPlan {
    pub fn annotation<T: Send + Sync + 'static>(&self, key: &AnnotationType<T>) -> Option<&T> {
        key.first_value(&self.annotations)
    }
    pub fn is_user_event(&self, name: &str) -> bool {
        crate::transaction_meta::matches_event_name(&self.annotations, name)
    }
    fn check_length(&self, length: f64) -> Result<(), Error> {
        if self.changes.desc().length() != length {
            return Err(Error::RangeError);
        }
        Ok(())
    }
    fn check(&self, length: f64) -> Result<(), Error> {
        self.check_length(length)?;
        if let Some(s) = &self.selection {
            super::snapshot::validate(s, self.changes.desc().new_length())?;
        }
        Ok(())
    }
    pub(in crate::utf16) fn as_unit(&self) -> Result<unit::TransactionPlan, EditError> {
        if self
            .changes
            .desc()
            .sections()
            .iter()
            .flatten()
            .any(|n| n.to_bits() == (-0.0f64).to_bits())
        {
            return Err(EditError::InvalidRange);
        }
        let mut plan = unit::TransactionPlan::new(self.changes.to_checked()?);
        if let Some(s) = &self.selection {
            plan.set_numeric_selection(s.clone());
        }
        plan.effects.clone_from(&self.effects);
        plan.annotations.clone_from(&self.annotations);
        plan.scroll_into_view = self.scroll_into_view;
        Ok(plan)
    }
    fn merge(mut self, next: Self, sequential: bool) -> Result<Self, Error> {
        let (later, before) = if sequential {
            let length = next.changes.desc().length();
            (next.changes, identity(length)?)
        } else {
            (
                next.changes.map(&self.changes, false)?,
                self.changes.map_desc(next.changes.desc(), true)?,
            )
        };
        self.selection = match next.selection {
            Some(s) if sequential => Some(s),
            Some(s) => Some(s.map(before.desc(), -1.)?),
            None => self
                .selection
                .map(|s| s.map(later.desc(), -1.))
                .transpose()?,
        };
        self.effects = EffectMapping::Full(&later).map(&self.effects)?;
        self.effects
            .extend(EffectMapping::Full(&before).map(&next.effects)?);
        self.changes = self.changes.compose(&later)?;
        self.annotations.extend(next.annotations);
        self.scroll_into_view |= next.scroll_into_view;
        Ok(self)
    }
    fn filtered(mut self, allowed: ChangeSet, back: ChangeDesc) -> Result<Self, Error> {
        self.selection = self.selection.map(|s| s.map(&back, -1.)).transpose()?;
        self.effects = EffectMapping::Description(&back).map(&self.effects)?;
        self.changes = allowed;
        Ok(self)
    }
}
impl From<&unit::TransactionPlan> for TransactionPlan {
    fn from(p: &unit::TransactionPlan) -> Self {
        Self {
            changes: (&p.changes).into(),
            selection: p
                .selection
                .as_ref()
                .map(Into::into)
                .or_else(|| p.pending_selection.as_ref().map(|s| s.as_numeric().clone())),
            annotations: p.annotations.clone(),
            effects: p.effects.clone(),
            scroll_into_view: p.scroll_into_view,
        }
    }
}

enum Engine<'a> {
    Number,
    Unit(Box<unit::PreparedTransaction<'a>>),
    Borrowed(&'a unit::PreparedTransaction<'a>),
}
#[must_use]
pub struct PreparedTransaction<'a> {
    start: Cow<'a, EditorState>,
    plan: TransactionPlan,
    engine: Engine<'a>,
    document: OnceLock<Result<Text, Error>>,
    result: OnceLock<Result<EditorState, Error>>,
}
impl<'a> PreparedTransaction<'a> {
    pub(super) fn new(start: &'a EditorState, plan: TransactionPlan) -> Result<Self, Error> {
        plan.check(start.snapshot().text().length())?;
        let engine = match (start.to_checked(), plan.as_unit()) {
            (Ok(s), Ok(p)) => Engine::Unit(Box::new(p.prepare(s))),
            _ => Engine::Number,
        };
        Ok(Self {
            start: Cow::Borrowed(start),
            plan,
            engine,
            document: Default::default(),
            result: Default::default(),
        })
    }
    pub(in crate::utf16) fn from_unit(tr: &'a unit::PreparedTransaction<'a>) -> Self {
        Self {
            start: Cow::Owned(tr.start().into()),
            plan: tr.plan().into(),
            engine: Engine::Borrowed(tr),
            document: Default::default(),
            result: Default::default(),
        }
    }
    pub(in crate::utf16) fn unit(&self) -> Result<&unit::PreparedTransaction<'_>, Error> {
        match &self.engine {
            Engine::Unit(tr) => Ok(tr),
            Engine::Borrowed(tr) => Ok(tr),
            Engine::Number => Err(Error::Configuration(
                crate::ConfigurationError::InvalidFieldData,
            )),
        }
    }
    pub fn plan(&self) -> &TransactionPlan {
        &self.plan
    }
    pub fn start(&self) -> &EditorState {
        &self.start
    }
    pub fn reconfigured(&self) -> Result<bool, Error> {
        self.state()?;
        Ok(unit::Configuration::has_changes(&self.plan.effects))
    }
    pub fn new_doc(&self) -> Result<&Text, Error> {
        self.document
            .get_or_init(|| match &self.engine {
                Engine::Number => Ok(self.plan.changes.apply(self.start.snapshot().text())?),
                _ => Ok(self.unit()?.new_doc()?.clone().into()),
            })
            .as_ref()
            .map_err(|e| *e)
    }
    pub fn new_selection(&self) -> Result<EditorSelection, Error> {
        match &self.plan.selection {
            Some(s) => Ok(s.clone()),
            None => Ok(self
                .start
                .snapshot()
                .selection()
                .map(self.plan.changes.desc(), -1.)?),
        }
    }
    pub fn state(&self) -> Result<&EditorState, Error> {
        self.result
            .get_or_init(|| match &self.engine {
                Engine::Number => self.start.evaluate(&self.plan, self.new_doc()?.clone()),
                _ => Ok(self.unit()?.number_state()?),
            })
            .as_ref()
            .map_err(|e| *e)
    }
    pub fn apply(self) -> Result<EditorState, Error> {
        self.state()?;
        let result = self.result.into_inner().unwrap()?;
        if let Engine::Unit(tr) = self.engine
            && let Ok(s) = tr.state()
        {
            s.0.fields.notify_update(tr.start(), s)?;
        } else if result
            .configuration
            .settings
            .fields
            .iter()
            .any(unit::FieldRegistration::requires_checked_observer)
        {
            return Err(Error::Configuration(
                crate::ConfigurationError::InvalidFieldData,
            ));
        }
        Ok(result)
    }
}
impl EditorState {
    fn candidate(&self, mut p: TransactionPlan) -> Result<PreparedTransaction<'_>, Error> {
        unit::spec::stamp(&mut p.annotations);
        PreparedTransaction::new(self, p)
    }
    /// Merge plans in spec order, then run the starting configuration's hooks.
    /// Filtering can be disabled; extenders always run.
    pub fn prepare_transaction(
        &self,
        specs: impl IntoIterator<Item = (TransactionCoordinates, TransactionPlan)>,
        filter: bool,
    ) -> Result<PreparedTransaction<'_>, Error> {
        let length = self.snapshot().text().length();
        let mut specs = specs.into_iter();
        let mut p = match specs.next() {
            Some((_, p)) => p,
            None => TransactionPlan::new(identity(length)?),
        };
        p.check_length(length)?;
        for (coords, next) in specs {
            let sequential = coords == TransactionCoordinates::Sequential;
            next.check_length(if sequential {
                p.changes.desc().new_length()
            } else {
                length
            })?;
            p = p.merge(next, sequential)?;
        }
        let mut tr = self.candidate(p)?;
        if filter {
            let mut protected = vec![];
            for hook in self.facet(&unit::CHANGE_FILTER)?.iter() {
                match hook.number(&tr)? {
                    ChangePermission::Allow => {}
                    ChangePermission::Protect(r) => protected.push(r),
                    ChangePermission::Reject => {
                        let back = tr.plan.changes.desc().inverted();
                        tr = self.candidate(tr.plan.filtered(identity(length)?, back)?)?;
                        protected.clear();
                        break;
                    }
                }
            }
            if !protected.is_empty() {
                let ranges = if protected.len() == 1 {
                    protected.pop().unwrap()
                } else {
                    let mut ranges = protected.into_iter().flatten().collect::<Vec<_>>();
                    ranges.sort_by(|a, b| a.start.total_cmp(&b.start));
                    let mut joined: Vec<std::ops::Range<f64>> = vec![];
                    for r in ranges {
                        if let Some(last) = joined.last_mut()
                            && last.end >= r.start
                        {
                            last.end = last.end.max(r.end);
                        } else {
                            joined.push(r);
                        }
                    }
                    joined
                };
                let (allowed, denied) = tr.plan.changes.filter_protected(&ranges)?;
                let back = denied.map(allowed.desc(), false)?.inverted();
                tr = self.candidate(tr.plan.filtered(allowed, back)?)?;
            }
            for hook in self.facet(&unit::TRANSACTION_FILTER)?.iter().rev() {
                tr = match hook.number(&tr)? {
                    CandidateFilterResult::Keep => tr,
                    CandidateFilterResult::Replace(p) => self.candidate(p)?,
                    CandidateFilterResult::Specs(specs) => {
                        self.prepare_transaction(specs, false)?
                    }
                };
            }
        }
        let mut plan = None;
        for hook in self.facet(&unit::TRANSACTION_EXTENDER)?.iter().rev() {
            if let Some(extra) = hook.number(&tr)? {
                let p = plan.get_or_insert_with(|| tr.plan.clone());
                let change = identity(p.changes.desc().new_length())?;
                let mapping = EffectMapping::Full(&change);
                p.effects = mapping.map(&p.effects)?;
                p.effects.extend(mapping.map(&extra.effects)?);
                p.annotations.extend(extra.annotations);
                p.scroll_into_view |= extra.scroll_into_view;
            }
        }
        match plan {
            Some(p) => self.candidate(p),
            None => Ok(tr),
        }
    }
}
