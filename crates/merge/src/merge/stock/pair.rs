use std::{
    cell::{Ref, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
    sync::{Arc, LazyLock},
};

use super::super::{
    CollapseConfig, DiffConfig, Utf16Chunk, Utf16DiffPolicy, Utf16MeasuredRevertControl,
    Utf16MergeSession, Utf16RevertControlId, revert_controls::Utf16RevertControls,
    utf16_session::PanePaintOptions,
};
use super::{
    Chunk, ChunkArray, Chunks, Side,
    pane::{COLLAPSE, FIELD, Pane},
};
use crate::{
    ConfigurationError, EditError,
    utf16::{
        ChangeSet, Compartment, EditorState, Extension, Facet, StateEffect, TransactionChanges,
        TransactionSpec,
    },
    view::utf16::{EditorView, TransactionStep},
};

mod dispatch;
mod frame;
pub use frame::MeasurementError;

struct Published {
    raw: ChunkArray,
    descriptors: Option<Arc<[Utf16Chunk]>>,
}
impl Published {
    fn new(raw: ChunkArray, old: Option<&Self>) -> Self {
        let previous = old
            .and_then(|p| Some((&*p.raw, p.descriptors.as_deref()?)))
            .unwrap_or((&[], &[]));
        Self {
            descriptors: super::descriptors(&raw, previous.0, previous.1),
            raw,
        }
    }
}

fn effect_step(state: &EditorState, effect: StateEffect) -> Result<TransactionStep, EditError> {
    TransactionStep::apply(state.prepare_transaction(&[TransactionSpec {
        effects: &[effect],
        ..Default::default()
    }])?)
}

/// A stable handle to a live UTF-16 editor view. Cloning the handle does not clone the view.
#[derive(Clone)]
pub struct Editor {
    view: Rc<LiveView>,
    pair: Option<(Side, Rc<Pair>)>,
}
// A listener can query either handle while the native view is notifying it.
// Advance the readable state for the target first and for the peer second.
struct LiveView {
    native: RefCell<EditorView>,
    state: RefCell<EditorState>,
}
// State snapshots are Send + Sync; native views are GUI-thread local. Only
// sibling queries use this weak table. It never authorizes a dispatch.
#[derive(Clone)]
struct Owner {
    key: Arc<()>,
    side: Side,
}
static OWNER: LazyLock<Facet<Owner, Option<Owner>>> =
    LazyLock::new(|| Facet::new(|v: &[&Owner]| v.first().map(|p| (*p).clone())));
static PAINT: LazyLock<Facet<PanePaintOptions, PanePaintOptions>> = LazyLock::new(|| {
    Facet::new(|v: &[&PanePaintOptions]| v.first().map(|p| **p).unwrap_or_default())
});
thread_local! { static PAIRS: RefCell<HashMap<usize,Weak<Pair>>>=RefCell::default(); }
struct Pair {
    owner: Arc<()>,
    config: Compartment,
    views: [Rc<LiveView>; 2],
    published: RefCell<Published>,
    writing: RefCell<()>,
    policy: RefCell<Utf16DiffPolicy>,
    controls: RefCell<Rc<Utf16RevertControls>>,
}

impl Drop for Pair {
    fn drop(&mut self) {
        let _ = PAIRS.try_with(|p| p.borrow_mut().remove(&(Arc::as_ptr(&self.owner) as usize)));
    }
}

impl Editor {
    pub fn new(state: EditorState) -> Self {
        Self {
            view: Rc::new(LiveView {
                native: RefCell::new(EditorView::new(state.clone())),
                state: RefCell::new(state),
            }),
            pair: None,
        }
    }
    /// Borrow the idle native view. Release the borrow before dispatching.
    /// Use `state()` in a filter or update listener while a view is reserved.
    pub fn view(&self) -> Ref<'_, EditorView> {
        self.view.native.borrow()
    }
    pub fn state(&self) -> EditorState {
        self.view.state.borrow().clone()
    }
    pub fn same_view(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.view, &other.view)
    }
}

/// Named handles to the two live editor views.
#[derive(Clone)]
pub struct Siblings {
    pub a: Editor,
    pub b: Editor,
}

pub fn merge_view_siblings(editor: &Editor) -> Option<Siblings> {
    let state = editor.state();
    let owner = state.facet(&OWNER).ok()?;
    let owner = owner.as_ref().as_ref()?;
    let id = Arc::as_ptr(&owner.key) as usize;
    let pair = PAIRS.with(|p| p.borrow().get(&id)?.upgrade())?;
    let side = owner.side;
    let other = side.other();
    let sibling = Editor {
        view: pair.views[usize::from(other == Side::B)].clone(),
        pair: Some((other, pair)),
    };
    Some(match side {
        Side::A => Siblings {
            a: editor.clone(),
            b: sibling,
        },
        Side::B => Siblings {
            a: sibling,
            b: editor.clone(),
        },
    })
}

/// Omitted options are unchanged. Supplying the same renderer resets its nodes.
#[derive(Default)]
pub struct Reconfigure {
    pub diff: Option<Utf16DiffPolicy>,
    pub first: Option<Side>,
    pub revert_to: Option<Option<Side>>,
    pub new_renderer: bool,
    pub highlight: Option<bool>,
    pub gutter: Option<bool>,
    pub collapse: Option<Option<CollapseConfig>>,
}

/// Read-only checked geometry for one pair of accepted pane snapshots.
#[derive(Debug)]
pub struct Presentation(Utf16MergeSession);
impl std::ops::Deref for Presentation {
    type Target = Utf16MergeSession;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Initial document, selection and user extensions for a fresh stock pane.
/// Package configuration is installed at creation, before any transaction filter.
pub struct PaneConfig<'a> {
    pub doc: crate::utf16::TextInput<'a>,
    pub selection: crate::utf16::EditorSelection,
    pub extensions: Extension,
}

enum Input<'a> {
    Fresh(PaneConfig<'a>),
    Snapshot(EditorState),
}
impl Input<'_> {
    fn prepare(self, base: Extension) -> Result<(EditorState, Option<Extension>), EditError> {
        match self {
            Self::Fresh(pane) => Ok((
                EditorState::new_with_extensions(
                    pane.doc,
                    pane.selection,
                    Extension::group([pane.extensions, base]),
                )?,
                None,
            )),
            Self::Snapshot(state) => {
                if state.field(&FIELD)?.is_some() || state.facet(&OWNER)?.is_some() {
                    return Err(ConfigurationError::InvalidFieldData.into());
                }
                Ok((state, Some(base)))
            }
        }
    }
}

pub struct MergeView {
    panes: Siblings,
    pair: Rc<Pair>,
}
// As in the pin, the a/b handles are readable but cannot be replaced.
impl std::ops::Deref for MergeView {
    type Target = Siblings;
    fn deref(&self) -> &Self::Target {
        &self.panes
    }
}
impl MergeView {
    /// Adapt existing snapshots. Use `from_panes` for the stock constructor lifecycle.
    pub fn new(
        a: EditorState,
        b: EditorState,
        policy: Option<Utf16DiffPolicy>,
    ) -> Result<Self, EditError> {
        Self::configured(
            a,
            b,
            Reconfigure {
                diff: policy,
                ..Default::default()
            },
        )
    }
    pub fn configured(
        a: EditorState,
        b: EditorState,
        options: Reconfigure,
    ) -> Result<Self, EditError> {
        Self::build(Input::Snapshot(a), Input::Snapshot(b), options)
    }
    /// Construct both editor states, diff them, apply the filterable chunk
    /// initializer to each, then create the two native views (in A/B order).
    pub fn from_panes(
        a: PaneConfig<'_>,
        b: PaneConfig<'_>,
        options: Reconfigure,
    ) -> Result<Self, EditError> {
        Self::build(Input::Fresh(a), Input::Fresh(b), options)
    }
    fn build(a: Input<'_>, b: Input<'_>, options: Reconfigure) -> Result<Self, EditError> {
        let policy = options.diff.unwrap_or_else(|| DiffConfig::default().into());
        let mut controls = Utf16RevertControls::default();
        controls.orient(options.first.unwrap_or(Side::A));
        controls.set_destination(options.revert_to.flatten());
        let collapse = options.collapse.flatten();
        let owner = Arc::new(());
        let config = Compartment::new();
        let paint = PanePaintOptions {
            highlight: options.highlight.unwrap_or(true),
            gutter: options.gutter.unwrap_or(true),
        };
        let base = |side| {
            Extension::group([
                OWNER.of(Owner {
                    key: owner.clone(),
                    side,
                }),
                config.of(PAINT.of(paint)),
                super::pane::paint_field(),
                frame::extension(),
            ])
        };
        let (a, b) = (a.prepare(base(Side::A))?, b.prepare(base(Side::B))?);
        let public =
            policy.with_stock_options(|opts| Chunk::build(a.0.text(), b.0.text(), opts))?;
        let make =
            |(state, extra): (EditorState, Option<Extension>), side| -> Result<_, EditError> {
                let public = public.clone();
                let field = FIELD.init(move |s| {
                    Pane::new(
                        Chunks {
                            chunks: public.clone(),
                            side,
                        },
                        s.text(),
                        collapse,
                    )
                });
                let step = effect_step(
                    &state,
                    Extension::group(extra.into_iter().chain([Extension::from(field)])).append(),
                )?;
                Ok(step.transaction().state.clone())
            };
        let (a, b) = (make(a, Side::A)?, make(b, Side::B)?);
        let (mut a, mut b) = (Editor::new(a), Editor::new(b));
        let pair = Rc::new(Pair {
            owner,
            config,
            views: [a.view.clone(), b.view.clone()],
            published: RefCell::new(Published::new(public, None)),
            policy: RefCell::new(policy),
            writing: RefCell::default(),
            controls: RefCell::new(Rc::new(controls)),
        });
        PAIRS.with(|p| {
            p.borrow_mut()
                .insert(Arc::as_ptr(&pair.owner) as usize, Rc::downgrade(&pair))
        });
        a.pair = Some((Side::A, pair.clone()));
        b.pair = Some((Side::B, pair.clone()));
        Ok(Self {
            panes: Siblings { a, b },
            pair,
        })
    }
    pub fn chunks(&self) -> super::ChunkArray {
        self.pair.published.borrow().raw.clone()
    }
    /// A checked snapshot for paint, alignment and collapse. A filter can leave
    /// the panes with different arrays or records outside their accepted text.
    /// Such records remain observable via `chunks` but are not checked geometry.
    pub fn presentation(&self) -> Result<Presentation, ConfigurationError> {
        let (a, b) = (self.a.state(), self.b.state());
        let p = self.pair.published.borrow();
        let fa = a.field(&FIELD)?.ok_or(ConfigurationError::MissingField)?;
        let fb = b.field(&FIELD)?.ok_or(ConfigurationError::MissingField)?;
        let chunks = p
            .descriptors
            .as_ref()
            .filter(|chunks| {
                Arc::ptr_eq(&p.raw, &fa.field.chunks)
                    && Arc::ptr_eq(&p.raw, &fb.field.chunks)
                    && Utf16Chunk::geometry_fits(chunks, [a.text(), b.text()])
            })
            .ok_or(ConfigurationError::InvalidFieldData)?;
        let mut s =
            Utf16MergeSession::from_chunks(a, b, self.pair.policy.borrow().clone(), chunks.clone());
        s.collapsed = [fa.collapsed.clone(), fb.collapsed.clone()];
        s.paint = [
            *s.state(Side::A).facet(&PAINT)?,
            *s.state(Side::B).facet(&PAINT)?,
        ];
        Ok(Presentation(s))
    }
    pub fn reconfigure_diff(&self, policy: Utf16DiffPolicy) {
        self.pair.policy.replace(policy);
    }
    pub fn reconfigure(&self, patch: Reconfigure) -> Result<(), EditError> {
        if let Some(policy) = patch.diff {
            self.reconfigure_diff(policy);
        }
        if let Some(first) = patch.first {
            Rc::make_mut(&mut self.pair.controls.borrow_mut()).orient(first);
        }
        if let Some(dest) = patch.revert_to {
            Rc::make_mut(&mut self.pair.controls.borrow_mut()).set_destination(dest);
        }
        if patch.new_renderer {
            Rc::make_mut(&mut self.pair.controls.borrow_mut()).clear();
        }
        if patch.highlight.is_some() || patch.gutter.is_some() || patch.collapse.is_some() {
            let mut effects = Vec::new();
            if patch.highlight.is_some() || patch.gutter.is_some() {
                // The pin takes omitted defaults from A's accepted configuration.
                let current = self.a.state().facet(&PAINT)?;
                let next = PanePaintOptions {
                    highlight: patch.highlight.unwrap_or(current.highlight),
                    gutter: patch.gutter.unwrap_or(current.gutter),
                };
                effects.push(self.pair.config.reconfigure(PAINT.of(next)));
            }
            if let Some(c) = patch.collapse {
                effects.push(COLLAPSE.of(c));
            }
            let patch = TransactionSpec {
                effects: &effects,
                ..Default::default()
            };
            self.a.dispatch(std::slice::from_ref(&patch))?;
            self.b.dispatch(&[patch])?;
        }
        Ok(())
    }
    /// Hidden ranges belong to one accepted pane and remain readable even when
    /// the two chunk fields cannot supply a shared alignment plan.
    pub fn collapsed_ranges(
        &self,
        side: Side,
    ) -> Result<Vec<std::ops::Range<usize>>, ConfigurationError> {
        let state = if side == Side::A {
            self.a.state()
        } else {
            self.b.state()
        };
        Ok(state
            .field(&FIELD)?
            .ok_or(ConfigurationError::MissingField)?
            .collapsed
            .ranges()
            .collect())
    }
    /// A widget click sends an effect to each live pane. Direct effects still change only their receiver.
    pub fn expand(&self, side: Side, at: usize) -> Result<bool, EditError> {
        let (view, other) = if side == Side::A {
            (&self.a, &self.b)
        } else {
            (&self.b, &self.a)
        };
        let pane = |v: &Editor| {
            v.state()
                .field(&FIELD)?
                .ok_or(ConfigurationError::MissingField)
        };
        if !pane(view)?.collapsed.ranges().any(|r| r.start == at) {
            return Ok(false);
        }
        let expand = |v: &Editor, pos| {
            v.dispatch(&[TransactionSpec {
                effects: &[super::uncollapse_unchanged().of(pos)],
                ..Default::default()
            }])
        };
        expand(view, at)?;
        // Use the receiving pane's accepted field, which a filter may have
        // replaced. Mapping an effect position does not index either text.
        let p = pane(view)?;
        let prior = p
            .field
            .chunks
            .iter()
            .take_while(|c| c.range(side).start < at as i64)
            .last();
        let peer = prior.map_or(Some(at as i64), |c| {
            (at as i64)
                .checked_sub(c.range(side).end)?
                .checked_add(c.range(side.other()).end)
        });
        if let Some(pos) = peer.and_then(|n| usize::try_from(n).ok()) {
            expand(other, pos)?;
        }
        Ok(true)
    }
    pub fn update_revert_controls(
        &self,
        viewports: [std::ops::Range<usize>; 2],
        line_top: impl FnMut(usize) -> Option<f64>,
    ) -> Option<Vec<Utf16MeasuredRevertControl>> {
        drop(self.pair.writing.try_borrow().ok()?); // Do not mount speculative IDs from a filter.
        let raw = self.chunks();
        let states = [self.a.state(), self.b.state()];
        let previous = self.pair.controls.borrow().clone();
        let mut next = (*previous).clone();
        let starts = raw.iter().enumerate().filter_map(|(i, c)| {
            Some((
                i,
                [
                    usize::try_from(c.from_a).ok()?,
                    usize::try_from(c.from_b).ok()?,
                ],
            ))
        });
        let plan = next.update(
            states.each_ref().map(|s| s.text().len()),
            viewports,
            starts,
            line_top,
        )?;
        // A host measurement can call back into the pair. Do not remount
        // a removed control using an obsolete measurement or renderer.
        let mut live = self.pair.controls.borrow_mut();
        if !Arc::ptr_eq(&raw, &self.chunks())
            || !Rc::ptr_eq(&previous, &live)
            || !states[0].same_snapshot(&self.a.state())
            || !states[1].same_snapshot(&self.b.state())
        {
            return None;
        }
        *live = Rc::new(next);
        Some(plan)
    }
    pub fn click_revert_control(&self, id: &Utf16RevertControlId) -> Result<bool, EditError> {
        drop(
            self.pair
                .writing
                .try_borrow()
                .map_err(|_| ConfigurationError::DependencyCycle)?,
        );
        let raw = self.chunks();
        let Some((idx, dest)) = self.pair.controls.borrow().target(id, raw.len()) else {
            return Ok(false);
        };
        let c = &raw[idx];
        let (source, view) = if dest == Side::A {
            (&self.b, &self.a)
        } else {
            (&self.a, &self.b)
        };
        let (src, dst) = (source.state(), view.state());
        let (source, target) = (c.range(dest.other()), c.range(dest));
        let (from, to) = (source.start, source.end);
        let end = target.end.min(dst.text().len() as i64);
        if !(0..=end).contains(&target.start) {
            return Err(EditError::InvalidRange);
        }
        // sliceDoc clips the source. ChangeSet.of does not clip a destination start.
        let len = src.text().len() as i64;
        let mut insert = src.slice_doc(
            from.clamp(0, len) as usize..from.max(to.saturating_sub(1)).clamp(0, len) as usize,
        )?;
        if from != to && target.end <= dst.text().len() as i64 {
            insert.extend_from_slice(src.line_break());
        }
        let range = target.start as usize..end as usize;
        let changes = ChangeSet::of(
            dst.text().len(),
            [crate::utf16::Change::new(range, dst.to_text(&insert)?)],
        )?;
        view.dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&changes)),
            user_event: Some("revert"),
            ..Default::default()
        }])?;
        Ok(true)
    }
}
