use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_rs::{
    Assoc, EditorSelection, EditorState, Extension, Text, Transaction,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionOptionId, CompletionQuery, CompletionSession,
        CompletionStatus, SourceId, SourceResult, picked_completion,
    },
    setup::{SetupCompletion, SetupEditor, basic_setup},
    theme_one_dark::{Color, completion_selection_colors, one_dark, tooltip_surface_colors},
    view::{keymap::KeyPlatform, selection_layers::SelectionGeometry, update_listener},
};
use gpui::{Context, MouseButton, Role, WeakEntity, Window, div, prelude::*, px, rgba};

use crate::{
    PaintProbe,
    layout::{Layout, pixel},
};

const PREFIX: usize = "é ".len();
const SOURCE: &str = "é a";
const ROW: f32 = 24.;
const WIDTH: f32 = 148.;

pub struct CompletionProbe {
    session: CompletionSession,
    updates: Arc<Mutex<Vec<(EditorState, Transaction)>>>,
    armed: Option<Duration>,
    delayed: bool,
    held: Option<CompletionQuery>,
}

impl CompletionProbe {
    pub fn start(delayed: bool) -> (SetupEditor<()>, Self) {
        let updates = Arc::new(Mutex::new(Vec::new()));
        let sink = updates.clone();
        let ext = Extension::group([
            if delayed {
                Extension::default()
            } else {
                one_dark()
            },
            update_listener(move |update| {
                sink.lock().unwrap().extend(
                    update
                        .transactions
                        .iter()
                        .map(|step| (step.state.clone(), step.transaction.clone())),
                );
                Ok(())
            }),
        ]);
        let state = EditorState::create_from_text(
            Text::new(SOURCE),
            Some(EditorSelection::single(SOURCE.len(), SOURCE.len())),
            ext,
        )
        .unwrap();
        let setup = basic_setup(state, KeyPlatform::Linux).unwrap();
        let mut config = CompletionConfig {
            interaction_delay: Duration::ZERO,
            ..CompletionConfig::default()
        };
        if delayed {
            config.typing_delay = Duration::from_millis(2500);
            config.interaction_delay = Duration::from_millis(4000);
        }
        let session = CompletionSession::new(
            setup.view().state(),
            config,
            [SourceId(1)]
                .into_iter()
                .chain(delayed.then_some(SourceId(2))),
        );
        (
            setup,
            Self {
                session,
                updates,
                armed: None,
                delayed,
                held: None,
            },
        )
    }

    pub fn context(&mut self) -> SetupCompletion<'_> {
        SetupCompletion {
            session: &mut self.session,
            visible_options: 3,
        }
    }

    fn observe(&mut self, now: Duration) {
        for (state, transaction) in std::mem::take(&mut *self.updates.lock().unwrap()) {
            if transaction.annotation(picked_completion()).is_some()
                && self.session.state().text() == state.text()
                && self
                    .session
                    .state()
                    .selection()
                    .eq_with_assoc(state.selection())
            {
                // Preset commit-character dispatch can forward the accepted pick itself.
                continue;
            }
            // This scene installs no transaction filters. The accepted pick is also the proposal.
            self.session
                .update_after_apply(&state, &transaction, &transaction, now)
                .unwrap();
        }
    }

    pub fn is_delayed(&self) -> bool {
        self.delayed
    }

    pub fn release(&mut self, now: Duration) {
        let query = self.held.take().expect("the second provider has started");
        let result = SourceResult::new(PREFIX, vec![CompletionItem::new("atom")]);
        assert!(
            self.session
                .finish_query(&query, Some(result), now)
                .unwrap()
        );
    }

    fn tick(&mut self, now: Duration) -> bool {
        let before = self.status();
        for query in self.session.take_queries(now) {
            if query.source() == SourceId(2) {
                self.held = Some(query);
                continue;
            }
            let labels: &[&str] = if self.delayed {
                &["alpha", "alpine"]
            } else {
                &["alpha", "alpine", "atom"]
            };
            let mut result = SourceResult::new(
                PREFIX,
                labels
                    .iter()
                    .copied()
                    .map(CompletionItem::new)
                    .collect::<Vec<_>>(),
            )
            .with_valid_for(|value, _, _| value.bytes().all(|byte| byte.is_ascii_lowercase()));
            result.commit_characters = vec!['.'];
            self.session
                .finish_query(&query, Some(result), now)
                .unwrap();
        }
        before != self.status()
    }

    pub fn status(&self) -> String {
        let phase = match self.session.status() {
            CompletionStatus::Inactive => "inactive",
            CompletionStatus::Pending => "pending",
            CompletionStatus::Active => "active",
        };
        let popup = self.session.popup();
        let labels = popup
            .iter()
            .flat_map(|popup| &popup.rows)
            .map(|row| {
                let mark = if row.selected { "*" } else { "" };
                format!("{}{mark}", row.item.label)
            })
            .collect::<Vec<_>>()
            .join(",");
        if self.delayed {
            let region = popup
                .as_ref()
                .map_or("-", |popup| if popup.disabled { "stale" } else { "live" });
            let anchor = popup.map_or_else(|| "-".into(), |popup| popup.anchor.to_string());
            format!(" pointer status={phase} popup={region} at={anchor} options=[{labels}]")
        } else {
            format!(" completion status={phase} options=[{labels}]")
        }
    }

    pub fn list(
        &self,
        state: &EditorState,
        layout: &mut Layout,
        entity: WeakEntity<PaintProbe>,
    ) -> Option<impl IntoElement + use<>> {
        let popup = self.session.popup()?;
        let rect = layout.caret_rect(popup.anchor, Assoc::After)?;
        let regular = tooltip_surface_colors(state, Color::from_rgba32(0x0000_00ff));
        let active = completion_selection_colors(state, popup.disabled);
        let items = popup.rows.iter().map(|option| {
            let color = if option.selected { active } else { regular };
            let id = option.id;
            let entity = entity.clone();
            div()
                .h(px(ROW))
                .w_full()
                .pl(px(6.))
                .bg(rgba(color.background.rgba32()))
                .text_color(rgba(color.foreground.rgba32()))
                .child(option.item.label.clone())
                .id(option.item.label.clone())
                .role(Role::ListBoxOption)
                .aria_selected(option.selected)
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    let _ = entity.update(cx, |view, cx| view.pick_completion(id, window, cx));
                })
        });
        let list = div()
            .absolute()
            .top(pixel(rect.bottom))
            .left(pixel(rect.left))
            .w(px(WIDTH))
            .children(items)
            .id("completion-list")
            .role(Role::ListBox)
            .aria_label("Completions");
        Some(list)
    }
}

impl PaintProbe {
    fn pick_completion(&mut self, id: CompletionOptionId, window: &Window, cx: &mut Context<Self>) {
        assert!(self.focus.is_focused(window));
        let now = self.started.elapsed();
        let Some(probe) = &self.completion else {
            return;
        };
        if let Some(transaction) = probe.session.accept_pointer(id).unwrap() {
            let millis = u64::try_from(now.as_millis()).unwrap();
            self.setup
                .view_mut()
                .update(transaction.with_time(millis), (), |_| (None, ()))
                .unwrap();
        }
        self.completion_after_event(cx);
        self.report("click", &self.completion.as_ref().unwrap().status());
        cx.notify();
    }

    pub fn completion_after_event(&mut self, cx: &mut Context<Self>) {
        let now = self.started.elapsed();
        let Some(probe) = &mut self.completion else {
            return;
        };
        probe.observe(now);
        let deadline = probe.session.deadline();
        if deadline == probe.armed {
            return;
        }
        probe.armed = deadline;
        if let Some(deadline) = deadline {
            cx.spawn(async move |entity, cx| {
                cx.background_executor()
                    .timer(deadline.saturating_sub(now))
                    .await;
                let _ = entity.update(cx, |view, cx| view.completion_timer(deadline, cx));
            })
            .detach();
        }
    }

    fn completion_timer(&mut self, due: Duration, cx: &mut Context<Self>) {
        let Some(probe) = self
            .completion
            .as_mut()
            .filter(|probe| probe.armed == Some(due))
        else {
            return;
        };
        probe.armed = None;
        if probe.tick(self.started.elapsed()) {
            let status = probe.status();
            self.report("ready", &status);
            cx.notify();
        }
        self.completion_after_event(cx);
    }
}
