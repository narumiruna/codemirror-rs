//! Evaluate and cache facet providers with the shared field resolver.

use std::sync::Arc;

use crate::{
    ConfigurationError,
    field_value::{Key, Value, from_value, same_value},
};

use super::super::{
    StateConfig,
    facets::{Dependency, FacetGroup, Provider, Source, StockDependency},
};
use super::{Evaluation, FieldValues, Resolver, Values};

impl Resolver<'_> {
    fn previous_values(&self) -> Option<&FieldValues> {
        match self.evaluation {
            Evaluation::Create => None,
            Evaluation::Reconfigure(_, values) => Some(values),
            Evaluation::Update { previous, .. } | Evaluation::NumberUpdate { previous, .. } => {
                Some(previous)
            }
        }
    }

    pub(super) fn resolve_facet(&self, group: &FacetGroup) -> Result<Value, ConfigurationError> {
        let def = &group.definition;
        self.resolve_value(def.key, || {
            let inputs = group
                .providers
                .iter()
                .map(|provider| self.resolve_input(provider))
                .collect::<Result<Vec<_>, _>>()?;
            let previous = self.previous_values();
            let old_group = match self.evaluation {
                Evaluation::Create => None,
                Evaluation::Reconfigure(config, _) => config.facets.get(&def.key),
                Evaluation::Update { .. } | Evaluation::NumberUpdate { .. } => Some(group),
            };
            let old_output = previous.and_then(|values| values.lookup(def.key));
            let combined_inputs: Vec<_> = inputs
                .iter()
                .flat_map(|values| values.iter().cloned())
                .collect();
            if let (Some(previous), Some(old_group), Some(output)) =
                (previous, old_group, &old_output)
            {
                if old_group == group
                    && group
                        .providers
                        .iter()
                        .zip(&inputs)
                        .all(|(provider, value)| {
                            previous
                                .lookup(provider.key)
                                .and_then(|old| from_value::<Vec<Value>>(old).ok())
                                .is_some_and(|old| Arc::ptr_eq(&old, value))
                        })
                {
                    return Ok(output.clone());
                }
                if def.compare_inputs && def.compare_output.is_none() {
                    let old_inputs = old_group
                        .providers
                        .iter()
                        .map(|provider| {
                            previous
                                .lookup(provider.key)
                                .ok_or(ConfigurationError::InvalidFieldData)
                                .and_then(from_value::<Vec<Value>>)
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    if same_inputs(
                        combined_inputs.iter(),
                        old_inputs.iter().flat_map(|v| v.iter()),
                    ) {
                        return Ok(output.clone());
                    }
                }
            }
            if old_group.is_none()
                && matches!(self.evaluation, Evaluation::Reconfigure(..))
                && def.compare_inputs
                && def.compare_output.is_none()
                && combined_inputs.is_empty()
            {
                return Ok(def.default.clone());
            }
            let next = (def.combine)(&combined_inputs)?;
            // During reconfiguration, newly enabled facets can compare their
            // first result with the previous state's default output.
            let old_output = old_output.or_else(|| match self.evaluation {
                Evaluation::Reconfigure(..) => Some(def.default.clone()),
                _ => None,
            });
            Ok(match old_output {
                Some(old)
                    if def.compare_output.as_ref().map_or_else(
                        || same_value(&next, &old),
                        |compare| compare(&next, &old),
                    ) =>
                {
                    old
                }
                _ => next,
            })
        })
    }

    fn resolve_input(&self, provider: &Provider) -> Result<Arc<Vec<Value>>, ConfigurationError> {
        self.resolve_value(provider.key, || {
            let Source::Dynamic { deps, compute } = &provider.source else {
                let Source::Static(input) = &provider.source else {
                    unreachable!()
                };
                return Ok(input.clone());
            };
            let previous = self.previous_values();
            let cached = previous
                .and_then(|values| values.lookup(provider.key))
                .map(from_value::<Vec<Value>>)
                .transpose()?;
            if let (Some(previous), Some(cached)) = (previous, &cached)
                && !self.dependencies_changed(&deps.0, previous)?
            {
                return Ok(cached.clone());
            }
            let next = compute(&self.context())?;
            let compare = provider.definition.compare_input.as_deref();
            if let Some(cached) = cached
                && cached.len() == next.len()
                && next.iter().zip(cached.iter()).all(|(next, old)| {
                    compare.map_or_else(|| same_value(next, old), |equal| equal(next, old))
                })
            {
                return Ok(cached);
            }
            Ok(Arc::new(next))
        })
        .and_then(from_value)
    }

    fn dependencies_changed(
        &self,
        deps: &[Dependency],
        previous: &FieldValues,
    ) -> Result<bool, ConfigurationError> {
        let start_config = match self.evaluation {
            Evaluation::Reconfigure(config, _) => Some(config),
            _ => None,
        };
        let (doc, selection) = match self.evaluation {
            Evaluation::Update { plan, .. } => (
                !plan.changes.is_empty(),
                plan.selection.is_some() || plan.pending_selection.is_some(),
            ),
            Evaluation::NumberUpdate { plan, .. } => {
                (!plan.changes.desc().is_empty(), plan.selection.is_some())
            }
            _ => (false, false),
        };
        if deps.iter().any(|dep| match dep {
            Dependency::Document => doc,
            Dependency::Selection => doc || selection,
            _ => false,
        }) {
            return Ok(true);
        }
        let mut changed = false;
        for dep in deps {
            let (key, default) = match dep {
                Dependency::Field(key) if start_config.is_none() => {
                    // During an update, the comparator decides whether the slot
                    // changed. It can invalidate a dependent without replacing its Arc.
                    self.get(*key)?;
                    changed |= self.changed_fields.borrow().contains(key);
                    continue;
                }
                Dependency::Field(key) => (*key, None),
                Dependency::Facet(key, default) => {
                    // Static outputs were resolved before the transaction's
                    // update phase, not invalidated during that phase.
                    if start_config.is_none()
                        && self
                            .config
                            .facets
                            .get(key)
                            .is_none_or(FacetGroup::is_static)
                    {
                        continue;
                    }
                    (*key, Some(default))
                }
                Dependency::Stock(stock) => {
                    if start_config.is_some_and(|before| stock_changed(stock, before, self.config))
                    {
                        return Ok(true);
                    }
                    continue;
                }
                _ => continue,
            };
            changed |= self.dependency_changed(key, default, previous)?;
            if start_config.is_some() && changed {
                break;
            }
        }
        Ok(changed)
    }

    fn dependency_changed(
        &self,
        key: Key,
        default: Option<&Value>,
        previous: &FieldValues,
    ) -> Result<bool, ConfigurationError> {
        let before = previous.lookup(key).or_else(|| default.cloned());
        let after = self.get(key)?.or_else(|| default.cloned());
        Ok(match (before, after) {
            (None, None) => false,
            (Some(before), Some(after)) => !Arc::ptr_eq(&before, &after),
            _ => true,
        })
    }
}

fn stock_changed(dep: &StockDependency, before: &StateConfig, after: &StateConfig) -> bool {
    match dep {
        StockDependency::LineSeparator => {
            before.configured_line_separator() != after.configured_line_separator()
        }
        StockDependency::MultipleSelections => {
            before.allow_multiple_selections() != after.allow_multiple_selections()
        }
    }
}

fn same_inputs<'a>(
    mut left: impl Iterator<Item = &'a Value>,
    mut right: impl Iterator<Item = &'a Value>,
) -> bool {
    loop {
        match (left.next(), right.next()) {
            (Some(a), Some(b)) if same_value(a, b) => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}
