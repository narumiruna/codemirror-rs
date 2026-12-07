//! One field for the winning template configuration. Construct the typed service
//! snapshot from the completed mixed layers, never by parsing their ranges again.
use std::sync::{Arc, LazyLock};

use super::{
    LayerParser, MountedLayer, TemplateLayer, TemplateMixedParser, reuse,
    template_view_worker_utf16,
};
use crate::{
    ConfigurationError,
    language::{
        TemplateBaseOverlay,
        angular::AngularUnitSyntax,
        html::{ChildServices, HtmlLanguage, HtmlUnitMount, HtmlUnitSyntax, SparseHtml},
        lezer::{LanguageFacet, SyntaxTree},
        php::{PhpLanguage, PhpUnitSyntax},
        template_units::{self, TemplateUnitSyntax},
        unit_language::{
            self,
            viewport::{Publication, Revision},
        },
        vue::VueUnitSyntax,
    },
    language_data::NativeLanguage,
    utf16::{
        ChangeDesc, EditorState, Extension, Facet, StateContext, StateEffectType, StateField, Text,
    },
};

pub(in crate::language) struct Stage {
    pub(in crate::language) layer: TemplateLayer,
    pub(in crate::language) children: Vec<Self>,
    html_kind: Option<super::super::html::TemplateMountKind>,
    stylesheet: Option<super::UnitMountParser>,
    reused: Vec<reuse::Reused>,
}
impl Stage {
    fn root(layers: Vec<MountedLayer>) -> Self {
        let mut children: Vec<Vec<Self>> = (0..layers.len()).map(|_| Vec::new()).collect();
        for (
            i,
            MountedLayer {
                layer,
                html_kind,
                stylesheet,
                reused,
            },
        ) in layers.into_iter().enumerate().rev()
        {
            let parent = layer.parent;
            let mut nested = std::mem::take(&mut children[i]);
            nested.reverse();
            let stage = Self {
                layer,
                children: nested,
                stylesheet,
                html_kind,
                reused,
            };
            if let Some(p) = parent {
                children[p].push(stage);
            } else {
                return stage;
            }
        }
        unreachable!("mixed publication has a root")
    }

    pub(in crate::language) fn html_host(
        self,
        base: HtmlLanguage,
        text: &Text,
    ) -> (HtmlUnitSyntax, Vec<Self>) {
        let (html, regions): (Vec<_>, Vec<_>) = self
            .children
            .into_iter()
            .partition(|s| s.html_kind.is_some());
        let mounts = Self::mounts(html, self.reused, text);
        let mut regions = regions;
        let host = HtmlUnitSyntax::from_template_layers(base, text, self.layer.tree, mounts);
        regions.retain(|s| !host.covered_by_element(&s.layer.anchor));
        (host, regions)
    }
    fn mounts(layers: Vec<Self>, reused: Vec<reuse::Reused>, text: &Text) -> Vec<HtmlUnitMount> {
        let mut mounts: Vec<_> = layers.into_iter().map(|s| s.html_mount(text)).collect();
        if !reused.is_empty() || mounts.iter().any(HtmlUnitMount::is_element_body) {
            mounts.extend(reused.into_iter().map(|m| m.mount(text)));
            mounts.sort_by_key(|m| m.range().start);
        }
        mounts
    }
    fn html_mount(self, text: &Text) -> HtmlUnitMount {
        HtmlUnitMount::from_template_layer(
            self.layer,
            self.html_kind.expect("HTML child route"),
            text,
            self.stylesheet,
        )
    }

    pub(in crate::language) fn outer(
        mut self,
        text: &Text,
    ) -> (SyntaxTree, Option<TemplateBaseOverlay>) {
        let overlay = self.children.pop().map(|s| {
            let mounts = Self::mounts(s.children, s.reused, text);
            TemplateBaseOverlay {
                services: ChildServices::for_tree(&s.layer.tree),
                syntax: SparseHtml {
                    ranges: s.layer.included,
                    tree: Arc::new(s.layer.tree),
                    mounts,
                },
            }
        });
        (self.layer.tree, overlay)
    }
}

#[derive(Clone)]
pub(in crate::language) enum Config {
    Angular(HtmlLanguage),
    Vue(HtmlLanguage),
    Template(Arc<template_units::Config>),
    Php(PhpLanguage),
}
impl Config {
    fn kind(&self) -> NativeLanguage {
        match self {
            Self::Angular(_) => NativeLanguage::Angular,
            Self::Vue(_) => NativeLanguage::Vue,
            Self::Template(c) => c.kind,
            Self::Php(_) => NativeLanguage::Php,
        }
    }
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Angular(a), Self::Angular(b)) | (Self::Vue(a), Self::Vue(b)) => {
                a.same_configuration(b)
            }
            (Self::Template(a), Self::Template(b)) => Arc::ptr_eq(a, b),
            (Self::Php(a), Self::Php(b)) => a.same_configuration(b),
            _ => false,
        }
    }
    pub(super) fn parser(&self) -> TemplateMixedParser {
        match self {
            Self::Angular(base) | Self::Vue(base) => {
                TemplateMixedParser(LayerParser::Html(base.clone(), self.kind()))
            }
            Self::Template(c) => c.mixed_parser(),
            Self::Php(c) => c.mixed_parser(),
        }
    }
    fn overlay_receipts(&self, overlay: Option<&TemplateBaseOverlay>) -> Vec<reuse::Receipt> {
        if let Some(html) = overlay
            && let LayerParser::Outer(_, Some(super::TemplateBase::Html(base))) = self.parser().0
            && base.stock_script_routes()
        {
            reuse::capture(html.root(), html.mounts(), html.ranges())
        } else {
            Vec::new()
        }
    }
    fn direct(
        &self,
        text: &Text,
        old: Option<(&Snapshot, &ChangeDesc)>,
    ) -> Result<Snapshot, ConfigurationError> {
        let previous = old.and_then(|(s, changes)| match s {
            Snapshot::Angular(s) => Some((s.host().mounts(), changes)),
            Snapshot::Vue(s) => Some((s.host().mounts(), changes)),
            _ => None,
        });
        match self {
            Self::Angular(base) => AngularUnitSyntax::build(base.clone(), text, None, previous)
                .map(|s| Snapshot::Angular(Arc::new(s))),
            Self::Vue(base) => VueUnitSyntax::build(base.clone(), text, None, previous)
                .map(|s| Snapshot::Vue(Arc::new(s))),
            Self::Template(c) => TemplateUnitSyntax::parse(
                c.clone(),
                text,
                old.and_then(|(s, changes)| match s {
                    Snapshot::Template(s) => s.base_overlay().map(|base| (base, changes)),
                    _ => None,
                }),
            )
            .map(Snapshot::Template),
            Self::Php(c) => PhpUnitSyntax::parse(
                c.clone(),
                text,
                old.and_then(|(s, changes)| match s {
                    Snapshot::Php(s) => s.base_overlay().map(|base| (base, changes)),
                    _ => None,
                }),
            )
            .map(Snapshot::Php),
        }
    }
    pub(super) fn staged(
        &self,
        text: &Text,
        layers: Vec<MountedLayer>,
        target: usize,
    ) -> Result<Arc<Ready>, ConfigurationError> {
        let stage = Stage::root(layers);
        let snapshot = match self {
            Self::Angular(base) => Snapshot::Angular(Arc::new(AngularUnitSyntax::build(
                base.clone(),
                text,
                Some(stage),
                None,
            )?)),
            Self::Vue(base) => Snapshot::Vue(Arc::new(VueUnitSyntax::build(
                base.clone(),
                text,
                Some(stage),
                None,
            )?)),
            Self::Template(c) => {
                Snapshot::Template(TemplateUnitSyntax::from_stage(c.clone(), text, stage))
            }
            Self::Php(c) => Snapshot::Php(PhpUnitSyntax::from_stage(c.clone(), text, stage)),
        };
        let receipts = if target == text.len() {
            let full_range = 0..text.len();
            let included = std::slice::from_ref(&full_range);
            match &snapshot {
                Snapshot::Angular(s) if s.host().language().stock_script_routes() => {
                    reuse::capture(s.host().tree().root(), s.host().mounts(), included)
                }
                Snapshot::Vue(s) if s.host().language().stock_script_routes() => {
                    reuse::capture(s.host().tree().root(), s.host().mounts(), included)
                }
                Snapshot::Template(s) => self.overlay_receipts(s.html_overlay()),
                Snapshot::Php(s) => self.overlay_receipts(s.html()),
                _ => Vec::new(),
            }
            .into()
        } else {
            Arc::default()
        };
        Ok(Arc::new(Ready {
            snapshot,
            receipts,
            coverage: (target, target == text.len()),
        }))
    }
}

#[derive(Clone)]
pub(in crate::language) enum Snapshot {
    Angular(Arc<AngularUnitSyntax>),
    Vue(Arc<VueUnitSyntax>),
    Template(Arc<TemplateUnitSyntax>),
    Php(Arc<PhpUnitSyntax>),
}
pub(super) struct Ready {
    snapshot: Snapshot,
    pub(super) receipts: Arc<[reuse::Receipt]>,
    pub(super) coverage: (usize, bool),
}
impl Ready {
    pub(super) fn html_mounts(&self) -> &[HtmlUnitMount] {
        match &self.snapshot {
            Snapshot::Angular(s) => s.host().mounts(),
            Snapshot::Vue(s) => s.host().mounts(),
            _ => &[],
        }
    }
}
#[derive(Clone)]
struct Mode {
    config: Config,
    stock: bool,
}
static CONFIGURED_VIEWPORT: LazyLock<Facet<(), bool>> =
    LazyLock::new(|| Facet::new(|inputs| !inputs.is_empty()));

/// Install a configured template bundle with the stock viewport policy. Put this
/// extension in the same compartment as the parser. While installed, the winning
/// bounded template parser stages strict errors at the target that enters them.
/// Opaque synchronous callbacks keep their direct attachment contract. Without
/// this wrapper, configured attachments continue to validate edits synchronously.
/// Deliver wakes with [`template_view_worker_utf16`].
pub fn template_viewport_extension_utf16(template: Extension) -> Extension {
    template_view_worker_utf16()
        .with_syntax(Extension::group([template, CONFIGURED_VIEWPORT.of(())]))
}

static ACTIVE: LazyLock<Facet<Mode, Option<Mode>>> =
    LazyLock::new(|| Facet::new(|inputs: &[&Mode]| inputs.first().map(|v| (**v).clone())));
pub(in crate::language) fn register(
    config: Config,
    stock: bool,
    root: Option<&LanguageFacet>,
) -> Extension {
    let kind = config.kind();
    let input = ACTIVE.of(Mode {
        config: config.clone(),
        stock,
    });
    if stock {
        template_view_worker_utf16().with_syntax(unit_language::register_direct_input(
            kind,
            root,
            input,
            ACTIVE.of(Mode {
                config,
                stock: false,
            }),
        ))
    } else {
        unit_language::register(kind, root, input)
    }
}
pub(super) struct Attachment {
    pub(super) config: Config,
    pub(super) stock: bool,
    pub(super) revision: Arc<Revision>,
    pub(super) published: Option<Arc<Ready>>,
    pub(super) candidates: Option<Arc<reuse::Candidates>>,
}
pub(super) static PUBLISH: LazyLock<StateEffectType<Publication<Ready>>> =
    LazyLock::new(Publication::effect_type);
const INITIAL: usize = 3000;
// Charge live rounds across all layers, including work on edits after a full
// publication. An exhausted quota cannot expose a half-built set of mounts.
const SYNC_ROUNDS: usize = INITIAL * 4;
fn active(state: &StateContext<'_>) -> Result<Option<Mode>, ConfigurationError> {
    let mode = state.facet(&ACTIVE)?;
    match mode.as_ref() {
        Some(m) if unit_language::is_active(state, m.config.kind())? => {
            let mut mode = m.clone();
            if !mode.stock
                && *state.facet(&CONFIGURED_VIEWPORT)?
                && mode.config.parser().0.bounded()
            {
                mode.stock = true;
            }
            Ok(Some(mode))
        }
        _ => Ok(None),
    }
}
impl Attachment {
    fn new(
        mode: Mode,
        text: &Text,
        old: Option<(&Self, &ChangeDesc)>,
    ) -> Result<Arc<Self>, ConfigurationError> {
        let revision = old.map_or_else(
            || Arc::new(Revision::default()),
            |(old, changes)| old.revision.changed(changes),
        );
        let candidates =
            old.and_then(|(old, changes)| reuse::Candidates::new(old.published.as_ref()?, changes));
        let published = if mode.stock {
            let target = old
                .map_or(INITIAL, |(old, changes)| {
                    old.revision
                        .edit_target(changes, old.published.as_ref().map_or(0, |p| p.coverage.0))
                })
                .min(text.len());
            let mut job = mode.config.parser().start_utf16(text.to_units(), target);
            job.reuse = candidates.clone();
            match job.advance_budget(SYNC_ROUNDS) {
                Ok((_, Some(layers))) => Some(mode.config.staged(text, layers, target)?),
                Err(super::TemplateMixedError::Parse(
                    error @ super::ParseError::UnexpectedToken { .. },
                )) => return Err(ConfigurationError::StrictSyntax(error)),
                Ok((_, None)) | Err(_) => None,
            }
        } else {
            let previous = old
                .and_then(|(old, changes)| old.published.as_ref().map(|p| (&p.snapshot, changes)));
            Some(Arc::new(Ready {
                snapshot: mode.config.direct(text, previous)?,
                receipts: Arc::default(),
                coverage: (text.len(), true),
            }))
        };
        Ok(Arc::new(Self {
            config: mode.config,
            stock: mode.stock,
            revision,
            candidates: if published.as_ref().is_some_and(|r| r.coverage.1) {
                None
            } else {
                candidates
            },
            published,
        }))
    }
}
static FIELD: LazyLock<StateField<Option<Arc<Attachment>>>> = LazyLock::new(|| {
    StateField::new(
        |s| {
            active(s)?
                .map(|m| Attachment::new(m, s.text(), None))
                .transpose()
        },
        |previous: &Option<Arc<Attachment>>, update| {
            let s = update.state();
            let Some(m) = active(s)? else { return Ok(None) };
            let Some(old) = previous
                .as_ref()
                .filter(|a| a.stock == m.stock && a.config.same(&m.config))
            else {
                return Attachment::new(m, s.text(), None).map(Some);
            };
            if !update.changes().is_empty() {
                return Attachment::new(m, s.text(), Some((old, update.changes()))).map(Some);
            }
            if let Some(next) = Publication::newest(
                &PUBLISH,
                &old.revision,
                old.published.as_ref(),
                update,
                |r| r.coverage,
            ) {
                return Ok(Some(Arc::new(Attachment {
                    config: m.config,
                    stock: m.stock,
                    revision: old.revision.clone(),
                    published: Some(next.clone()),
                    candidates: if next.coverage.1 {
                        None
                    } else {
                        old.candidates.clone()
                    },
                })));
            }
            Ok(Some(old.clone()))
        },
    )
});
pub(in crate::language) fn field() -> Extension {
    (&*FIELD).into()
}
pub(super) fn installed(
    state: &EditorState,
) -> Result<Option<Arc<Attachment>>, ConfigurationError> {
    Ok(state.field(&FIELD)?.and_then(|v| v.as_ref().clone()))
}
pub(in crate::language) fn snapshot(
    state: &StateContext<'_>,
) -> Result<Option<Snapshot>, ConfigurationError> {
    Ok(state.field(&FIELD)?.and_then(|v| {
        v.as_ref()
            .as_ref()?
            .published
            .as_ref()
            .map(|p| p.snapshot.clone())
    }))
}
