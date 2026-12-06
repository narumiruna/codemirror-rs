use std::{
    num::NonZeroUsize,
    time::{Duration, Instant},
};

use codemirror_rs::{
    Assoc, EditorState, Extension, Text, Transaction,
    lsp::{
        LspClient,
        features::{
            Documentation, FeatureError, FeatureRequest, Hover, hover_request, hover_tooltips,
        },
        rpc::{LspEvent, LspSession, RequestId, RpcMessage, RpcResolution},
    },
    setup::{SetupEditor, minimal_setup},
    theme_one_dark::{Color, one_dark, tooltip_surface_colors, view_style},
    view::{
        keymap::{KeyEvent, KeyModifiers, KeyPlatform},
        selection_layers::SelectionGeometry,
        tooltips::{
            HoverPointer, HoverRequest, HoverSession, HoverSide, HoverTarget, HoverTooltip,
        },
    },
};
use gpui::{
    Context, FocusHandle, IntoElement, KeyDownEvent, MouseMoveEvent, Render, TextRun, Window, div,
    prelude::*, px, rgba,
};
use serde_json::{Map, Value, json};

use crate::layout::{Layout, ROW_HEIGHT, TEXT_LEFT, TEXT_TOP, pixel};

const URI: &str = "file:///probe.rs";
const TEXT_OFFSET: f64 = 60.;
const DWELL: Duration = Duration::from_millis(120);

pub struct LspHoverProbe {
    setup: SetupEditor<()>,
    focus: FocusHandle,
    started: Instant,
    source: HoverTooltip,
    session: HoverSession,
    layout: Option<Layout>,
    pointer: Option<(f64, f64)>,
    timer: Option<Instant>,
    client: LspClient,
    wire: LspSession,
    pending: Vec<(RequestId, HoverRequest, FeatureRequest<Hover>)>,
    columns: Vec<u64>,
    content: Option<String>,
    sent_hit: bool,
}

impl LspHoverProbe {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let source = hover_tooltips(DWELL);
        let state = EditorState::create_from_text(
            Text::new("🦀alpha"),
            None,
            Extension::group([one_dark(), source.extension()]),
        )
        .unwrap();
        let mut setup = minimal_setup(state, KeyPlatform::Linux);
        let mut client = LspClient::default();
        client.attach(setup.view_mut(), URI, "rust").unwrap();
        let mut wire = LspSession::new(NonZeroUsize::new(4).unwrap());
        let (id, _) = wire.initialize(Map::new()).unwrap();
        let caps = json!({"hoverProvider":true,"textDocumentSync":{"openClose":true,"change":2}});
        assert!(matches!(
            wire.receive(reply(id, json!({"capabilities":caps})))
                .unwrap(),
            LspEvent::Initialized(_)
        ));
        client
            .connected(wire.server_capabilities().unwrap())
            .unwrap();
        assert_eq!(client.flush().unwrap()[0]["method"], "textDocument/didOpen");
        Self {
            setup,
            focus,
            started: Instant::now(),
            source,
            session: HoverSession::default(),
            layout: None,
            pointer: None,
            timer: None,
            client,
            wire,
            pending: Vec::new(),
            columns: Vec::new(),
            content: None,
            sent_hit: false,
        }
    }

    fn hit(&self) -> Option<HoverTarget> {
        let (x, y) = self.pointer?;
        if !(TEXT_TOP..TEXT_TOP + ROW_HEIGHT).contains(&y) {
            return None;
        }
        let layout = self.layout.as_ref()?;
        let hit = layout.hit(x, y)?;
        Some(HoverTarget {
            pos: hit.position,
            side: HoverSide::After,
        })
    }

    fn effects(&mut self, effects: Vec<codemirror_rs::StateEffect>) {
        if !effects.is_empty() {
            self.setup
                .view_mut()
                .update(Transaction::default().with_effects(effects), (), |_| {
                    (None, ())
                })
                .unwrap();
        }
    }

    fn label(&self) -> Option<&str> {
        let state = self.setup.view().state();
        (!self.source.active(state).unwrap().tooltips().is_empty())
            .then(|| self.content.as_deref().unwrap())
    }

    fn report(&self, name: &str, window: &Window) {
        let columns = self
            .columns
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let state = self.setup.view().state();
        println!(
            "lsp={name} text={} head={} requests=[{columns}] hover={} focused={}",
            state.text().as_str(),
            state.selection().main().head(),
            self.label().unwrap_or("-"),
            self.focus.is_focused(window)
        );
    }

    fn motion(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let x = f64::from(f32::from(event.position.x));
        let y = f64::from(f32::from(event.position.y)) - TEXT_OFFSET;
        self.pointer = Some((x, y));
        let hit = self.hit().map(|hit| hit.pos);
        let effects = self.session.pointer_move(
            self.setup.view().state(),
            Instant::now(),
            HoverPointer {
                position: hit,
                range_position: hit,
                over_tooltip: false,
            },
        );
        self.effects(effects);
        self.arm(window, cx);
        cx.notify();
    }

    fn arm(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(due) = self.session.next_deadline() else {
            return;
        };
        if self.timer == Some(due) {
            return;
        }
        self.timer = Some(due);
        cx.spawn_in(window, async move |entity, cx| {
            cx.background_executor()
                .timer(due.saturating_duration_since(Instant::now()))
                .await;
            let _ = entity.update_in(cx, |view, window, cx| view.poll(due, window, cx));
        })
        .detach();
    }

    fn poll(&mut self, due: Instant, window: &Window, cx: &mut Context<Self>) {
        if self.timer != Some(due) {
            return;
        }
        self.timer = None;
        let hit = self.hit();
        for request in self
            .session
            .poll(self.setup.view().state(), Instant::now(), hit)
        {
            let notifications = self.client.flush().unwrap();
            if self.columns.len() == 1 {
                assert_eq!(notifications[0]["method"], "textDocument/didChange");
                assert_eq!(
                    notifications[0]["params"]["contentChanges"][0]["text"],
                    "x🦀alpha"
                );
            }
            let feature = self
                .client
                .with_workspace(|ws| hover_request(ws, URI, request.target.pos).unwrap());
            let (id, message) = self
                .wire
                .request(feature.method(), Some(feature.params().clone()))
                .unwrap();
            let wire: Value = message.into();
            assert_eq!(wire["params"]["position"]["line"], 0);
            assert_eq!(wire["params"]["textDocument"]["uri"], URI);
            self.columns
                .push(wire["params"]["position"]["character"].as_u64().unwrap());
            self.pending.push((id, request, feature));
            assert!(self.session.defer(request));
            self.report(
                if self.columns.len() == 1 {
                    "wait"
                } else {
                    "retry"
                },
                window,
            );
        }
        self.arm(window, cx);
    }

    fn answer(&mut self, label: &str, window: &Window) {
        let (id, token, request) = self.pending.remove(0);
        // Both replies identify `alpha`, in the server snapshot for that request.
        let start = if label == "stale" { 2 } else { 3 };
        let message = reply(
            id,
            json!({"range":{"start":{"line":0,"character":start},"end":{"line":0,"character":start+5}},"contents":{"kind":"plaintext","value":"alpha <literal>"}}),
        );
        let LspEvent::Resolution(RpcResolution {
            id: received,
            outcome: Ok(result),
            ..
        }) = self.wire.receive(message).unwrap()
        else {
            panic!("bad in-memory response")
        };
        assert_eq!(id, received);
        let result = self
            .client
            .with_workspace(|ws| request.resolve(ws, &result));
        if label == "stale" {
            assert!(matches!(result, Err(FeatureError::StaleResponse { .. })));
            assert!(
                self.session
                    .complete(self.setup.view().state(), token, Vec::new())
                    .is_none()
            );
        } else {
            let hover = result.unwrap().unwrap();
            let [Documentation::PlainText(content)] = &hover.contents[..] else {
                panic!("expected literal hover text")
            };
            let effect = self
                .session
                .complete(self.setup.view().state(), token, vec![hover.tooltip()])
                .unwrap();
            self.content = Some(content.clone());
            self.effects(vec![effect]);
        }
        self.report(label, window);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let label = match key {
            "f12" => {
                cx.quit();
                return;
            }
            "f2" => {
                self.answer("stale", window);
                cx.notify();
                return;
            }
            "f3" => {
                self.answer("fresh", window);
                cx.notify();
                return;
            }
            "x" | "y" => {
                self.setup
                    .insert_text(key, self.started.elapsed(), ())
                    .unwrap();
                if key == "x" { "type" } else { "edit" }
            }
            "right" => {
                self.setup
                    .key_event_with(
                        KeyEvent::new("ArrowRight", KeyModifiers::default()),
                        self.started.elapsed(),
                        (),
                        Default::default(),
                    )
                    .unwrap();
                "caret"
            }
            _ => return,
        };
        self.session
            .view_updated(self.setup.view().state(), Instant::now());
        self.report(label, window);
        self.arm(window, cx);
        cx.notify();
    }
}

fn reply(id: RequestId, result: Value) -> RpcMessage {
    RpcMessage::Response {
        id: Some(id.into()),
        outcome: Ok(result),
    }
}

impl Render for LspHoverProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.setup.view().state();
        let style = view_style(state).unwrap().editor;
        let font = gpui::font("DejaVu Sans Mono");
        if self
            .layout
            .as_ref()
            .is_none_or(|layout| !layout.matches(state.text()))
        {
            self.layout = Some(Layout::new(
                window,
                state.text(),
                &[TextRun {
                    len: state.text().len(),
                    font: font.clone(),
                    color: rgba(style.foreground.rgba32()).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                false,
            ));
        }
        let layout = self.layout.as_mut().unwrap();
        if !self.sent_hit {
            let rect = layout.caret_rect(6, Assoc::After).unwrap();
            println!("shape-lsp {}", rect.left.round() as i32);
            self.sent_hit = true;
            self.report("initial", window);
        }
        let state = self.setup.view().state();
        let tip = self.source.active(state).unwrap();
        let anchor = tip.tooltips().first().and_then(|tip| {
            self.layout
                .as_mut()
                .unwrap()
                .caret_rect(tip.pos, Assoc::After)
        });
        let colors = tooltip_surface_colors(state, Color::from_rgba32(0x0000_00ff));
        div()
            .relative()
            .size_full()
            .bg(rgba(style.background.rgba32()))
            .text_color(rgba(style.foreground.rgba32()))
            .font_family("DejaVu Sans Mono")
            .text_size(px(18.))
            .track_focus(&self.focus)
            .on_mouse_move(cx.listener(Self::motion))
            .on_key_down(cx.listener(Self::key))
            .child(super::scene_marker())
            .child(
                div()
                    .absolute()
                    .left(pixel(TEXT_LEFT))
                    .top(pixel(TEXT_OFFSET + TEXT_TOP))
                    .child(state.text().as_str().to_owned()),
            )
            .children(anchor.zip(self.label()).map(|(at, label)| {
                div()
                    .absolute()
                    .left(pixel(at.left))
                    .top(px(36.))
                    .w(px(220.))
                    .h(px(30.))
                    .bg(rgba(colors.background.rgba32()))
                    .text_color(rgba(colors.foreground.rgba32()))
                    .child(label.to_owned())
            }))
    }
}
