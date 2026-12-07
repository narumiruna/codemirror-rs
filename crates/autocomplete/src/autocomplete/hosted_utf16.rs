//! The source session installed in a lossless editor. The host delivers timers
//! and provider replies; the view delivers accepted transactions and IME events.

use std::{
    cmp::Ordering,
    collections::VecDeque,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

use codemirror_state::{
    ConfigurationError, EditError, Precedence,
    utf16::{EditorState, Extension, Facet, StateEffect, StateEffectType, TransactionSpec},
};
use codemirror_view::view::utf16::{
    EditorView, ViewException, ViewPlugin, ViewPluginType, ViewUpdate, events::HostEvent,
};

use super::utf16::{
    Completion, CompletionRequest, CompletionResultWithHooks, CompletionSourceConfig,
    CompletionSourceSession, completion_paint_extension,
};

static OPEN: LazyLock<StateEffectType<bool>> = LazyLock::new(StateEffectType::new);

/// Stock key, focus and timer options. Omitted fields use the defaults from
/// `autocompletion`. Disable flags combine across extensions. Distinct
/// explicit values for the same delay are a configuration error.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CompletionInteraction {
    pub default_keymap: Option<bool>,
    pub close_on_blur: Option<bool>,
    pub interaction_delay: Option<Duration>,
    pub update_sync_time: Option<Duration>,
}

impl CompletionInteraction {
    pub fn extension(self) -> Extension {
        INTERACTION.of(self)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Interaction {
    keys: bool,
    blur: bool,
    delay: Duration,
    sync: Duration,
}

static INTERACTION: LazyLock<
    Facet<CompletionInteraction, Result<Interaction, ConfigurationError>>,
> = LazyLock::new(|| {
    Facet::define(
        |inputs: &[&CompletionInteraction]| {
            let unique = |field: fn(&CompletionInteraction) -> Option<Duration>, fallback| {
                let mut values = inputs.iter().filter_map(|value| field(value));
                let first = values.next().unwrap_or(fallback);
                values
                    .all(|value| value == first)
                    .then_some(first)
                    .ok_or(ConfigurationError::InvalidFieldData)
            };
            Ok(Interaction {
                keys: inputs.iter().all(|v| v.default_keymap != Some(false)),
                blur: inputs.iter().all(|v| v.close_on_blur != Some(false)),
                delay: unique(
                    |v| v.interaction_delay,
                    super::session::DEFAULT_INTERACTION_DELAY,
                )?,
                sync: unique(|v| v.update_sync_time, Duration::from_millis(100))?,
            })
        },
        |options| {
            options.compare(PartialEq::eq);
        },
    )
});

fn interaction(state: &EditorState) -> Result<Interaction, ConfigurationError> {
    *state.facet(&INTERACTION)?
}

type Clock = Arc<dyn Fn() -> Duration + Send + Sync>;
type Compare = Arc<dyn Fn(&Completion<'_>, &Completion<'_>) -> Ordering + Send + Sync>;

pub(super) struct Options {
    clock: Clock,
    pub(super) compare: Compare,
    pub(super) source: CompletionSourceConfig,
}

pub(super) static SETTINGS: LazyLock<Facet<Arc<Options>, Vec<Arc<Options>>>> =
    LazyLock::new(Facet::collect);
use super::source_session_utf16::selectors;

static PLUGIN: LazyLock<ViewPluginType<Arc<Options>, ViewCompletions>> = LazyLock::new(|| {
    ViewPluginType::define(|context, options: &Arc<Options>| {
        let compare = options.compare.clone();
        let clock = options.clock.clone();
        let behavior = interaction(context.state).map_err(|e| exception(e.into()))?;
        let mut session = CompletionSourceSession::new_with_deferred_sync(
            context.state,
            options.source,
            move |a, b| compare(a, b),
            behavior.sync,
            move || clock(),
        )
        .map_err(exception)?;
        selectors::restore(&mut session, context.state, (options.clock)()).map_err(exception)?;
        Ok(ViewCompletions {
            session,
            clock: options.clock.clone(),
            blur: VecDeque::new(),
            behavior,
        })
    })
});

/// Install the stock view-driven source session and completion paint. Sources
/// come from language data at the main selection. No source is installed here.
/// The default tie order uses ICU root collation. For the host's locale or an
/// external event clock, use [`autocompletion_with`].
pub fn autocompletion() -> Extension {
    static DEFAULT: LazyLock<Extension> = LazyLock::new(|| {
        let origin = Instant::now();
        autocompletion_with(
            Default::default(),
            move || origin.elapsed(),
            super::utf16::compare_completions,
        )
    });
    DEFAULT.clone()
}

/// Supply a monotonic clock and tie comparator for this view plugin binding.
/// The highest-precedence binding wins. Hosts must deliver each due timer and
/// repaint after a provider reply. Do not forward view updates manually.
pub fn autocompletion_with(
    source: CompletionSourceConfig,
    clock: impl Fn() -> Duration + Send + Sync + 'static,
    compare: impl Fn(&Completion<'_>, &Completion<'_>) -> Ordering + Send + Sync + 'static,
) -> Extension {
    static KEYS: LazyLock<Extension> = LazyLock::new(|| {
        let group = Arc::new(Vec::from(super::completion_keymap()));
        codemirror_view::view::utf16::keymap::compute_optional_keymap_input(
            |deps| deps.facet(&INTERACTION),
            move |state| Ok((*state.facet(&INTERACTION)?)?.keys.then(|| group.clone())),
        )
        .with_precedence(Precedence::Highest)
    });
    let options = Arc::new(Options {
        source,
        clock: Arc::new(clock),
        compare: Arc::new(compare),
    });
    Extension::group([
        KEYS.clone(),
        (&*selectors::FIELD).into(),
        SETTINGS.of(options.clone()),
        PLUGIN.of(options),
        completion_paint_extension(),
    ])
}

/// Start or close completion through a filterable editor transaction.
pub fn completion_active_effect(open: bool) -> StateEffect {
    OPEN.of(open)
}

/// Identify an explicit start or close in a transaction filter.
pub fn completion_active_request(effect: &StateEffect) -> Option<bool> {
    effect.get(&OPEN).copied()
}

/// The related target of a native focus transition. Use this as the payload
/// of an editor `blur` event. No payload means focus left the editor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompletionFocus {
    Editor,
    Popup,
    Outside,
}

/// Completion state owned by one editor view. Removing the extension or
/// replacing the view state drops pending timers and aborts running requests.
pub struct ViewCompletions {
    pub session: CompletionSourceSession,
    clock: Clock,
    blur: VecDeque<Duration>,
    behavior: Interaction,
}

impl ViewCompletions {
    pub fn get(view: &EditorView) -> Option<&Self> {
        view.plugin(&PLUGIN)
    }
    pub fn get_mut(view: &mut EditorView) -> Option<&mut Self> {
        view.plugin_mut(&PLUGIN)
    }
    pub fn now(&self) -> Duration {
        (self.clock)()
    }
    /// The configured minimum popup age for keyboard movement and picks.
    pub fn interaction_delay(&self) -> Duration {
        self.behavior.delay
    }

    /// Delay until the next timer. Check again after host events, updates,
    /// provider replies, and timer deliveries.
    pub fn next_wake(&self) -> Option<Duration> {
        self.session
            .deadline()
            .into_iter()
            .chain(self.blur.front().copied())
            .min()
            .map(|at| at.saturating_sub(self.now()))
    }

    /// Deliver one due timer. A blur timer dismisses through a filterable
    /// transaction. Returns false after the plugin is removed.
    pub fn poll(view: &mut EditorView) -> Result<bool, EditError> {
        let Some(driver) = Self::get_mut(view) else {
            return Ok(false);
        };
        let now = driver.now();
        if driver.blur.front().is_some_and(|&due| {
            due <= now && driver.session.deadline().is_none_or(|source| due < source)
        }) {
            driver.blur.pop_front();
            close(view)?;
            Ok(true)
        } else {
            let ran = driver.session.poll(now)?;
            publish(view)?;
            Ok(ran)
        }
    }

    /// Settle a provider on the view that issued the request. Successful
    /// stale replies cannot publish rows. A rejected Promise in the pinned
    /// plugin instead dispatches a filterable close even after cancellation,
    /// then reports the error. This can close a newer publication.
    pub fn settle(
        view: &mut EditorView,
        request: &CompletionRequest,
        reply: Result<Option<Arc<CompletionResultWithHooks>>, ViewException>,
    ) -> Result<bool, EditError> {
        let Some(driver) = Self::get_mut(view) else {
            return Ok(false);
        };
        if !request.claim(&driver.session.owner) {
            return Ok(false);
        }
        match reply {
            Ok(value) => {
                let ran = driver.session.resolve_with_hooks(request, Ok(value))?;
                if ran {
                    publish(view)?;
                }
                Ok(ran)
            }
            Err(error) => {
                close(view)?;
                codemirror_view::view::utf16::log_exception(view.state(), &error);
                Ok(true)
            }
        }
    }

    /// Route focusout from the mounted popup. Focus returning to the editor
    /// keeps the list open. Other destinations close it synchronously.
    pub fn popup_focusout(
        view: &mut EditorView,
        to: CompletionFocus,
    ) -> Result<Option<ViewUpdate>, EditError> {
        if to != CompletionFocus::Editor
            && Self::get(view)
                .is_some_and(|d| d.behavior.blur && !d.session.displayed_rows().is_empty())
        {
            close(view).map(Some)
        } else {
            Ok(None)
        }
    }
}

impl ViewPlugin for ViewCompletions {
    fn update(&mut self, update: &ViewUpdate) -> Result<(), ViewException> {
        for step in update.transactions() {
            let now = self.now();
            self.behavior =
                interaction(&step.transaction().state).map_err(|e| exception(e.into()))?;
            self.session.set_sync_interval(self.behavior.sync);
            selectors::observe(&mut self.session, step, now).map_err(exception)?;
        }
        Ok(())
    }
    fn observe_host_event(
        &mut self,
        _: &EditorState,
        event: &HostEvent<'_>,
    ) -> Result<(), ViewException> {
        match event.name() {
            "blur"
                if self.behavior.blur
                    && event.data::<CompletionFocus>() != Some(&CompletionFocus::Popup)
                    && !self.session.displayed_rows().is_empty() =>
            {
                self.blur
                    .push_back(self.now().saturating_add(Duration::from_millis(10)));
            }
            "compositionstart" => self.session.composition_start(),
            "compositionend" => self.session.composition_end(self.now()),
            _ => {}
        }
        Ok(())
    }
}

fn publish(view: &mut EditorView) -> Result<(), EditError> {
    if let Some(effect) = selectors::publication(
        &ViewCompletions::get(view)
            .expect("installed worker")
            .session,
    )? {
        view.dispatch(&[TransactionSpec {
            effects: &[effect],
            ..Default::default()
        }])?;
    }
    Ok(())
}

fn close(view: &mut EditorView) -> Result<ViewUpdate, EditError> {
    view.dispatch(&[TransactionSpec {
        effects: &[completion_active_effect(false)],
        ..Default::default()
    }])
}

fn exception(error: EditError) -> ViewException {
    ViewException::new(format!("completion: {error:?}"))
}
