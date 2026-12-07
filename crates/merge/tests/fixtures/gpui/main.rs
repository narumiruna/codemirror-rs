//! Compile with replay.sh, outside the cargo workspace.
#[path = "../frame_copy.rs"]
mod frame_copy;
mod frames;
#[path = "../paired_control.rs"]
mod paired_control;
use codemirror_merge::{Side, Utf16RevertControlId, Utf16UnifiedMergeConfig, stock as cm};
use codemirror_state::utf16::{EditorSelection, EditorState, Text, TextInput};
use gpui::{
    App, Context, Entity, Render, WeakEntity, Window, WindowOptions, div, prelude::*, px, rgb,
};
use paired_control::FilteredPair;
use std::rc::Rc;

fn view(original: &str, draft: &str) -> cm::Editor {
    let t = |s: &str| Text::from_units(&s.encode_utf16().collect::<Vec<_>>()).unwrap();
    cm::Editor::new(
        EditorState::new_with_extensions(
            TextInput::Text(&t(draft)),
            EditorSelection::single(0, 0),
            cm::unified_merge_view(t(original), Utf16UnifiedMergeConfig::default()),
        )
        .unwrap(),
    )
}
fn row(v: &cm::Editor, i: usize) -> String {
    String::from_utf16(&v.state().text().to_lines()[i]).unwrap()
}

struct Controls {
    actions: Vec<cm::DeletionCallback>,
    scene: WeakEntity<Scene>,
}
impl Render for Controls {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div().flex().flex_row();
        for (i, label) in ["Accept", "Reject"].into_iter().enumerate() {
            body = body.child(
                div()
                    .id(label)
                    .w(px(72.))
                    .h(px(32.))
                    .bg(rgb(0xb8d2ea))
                    .child(label)
                    .on_click(cx.listener(move |ctrl, _, _, cx| {
                        ctrl.scene
                            .update(cx, |s, cx| {
                                assert_eq!(s.phase, 1);
                                let handled = s.second.click(&ctrl.actions[i]).unwrap();
                                println!(
                                    "shared-callback\t{handled}\t{}\t{}",
                                    row(&s.owner, 0),
                                    row(&s.clone, 0)
                                );
                                s.phase = 2;
                                cx.notify();
                            })
                            .unwrap();
                    })),
            );
        }
        body
    }
}
type Host = cm::DeletionHost<Entity<Controls>>;
struct Scene {
    owner: cm::Editor,
    clone: cm::Editor,
    first: Host,
    second: Host,
    body: Rc<Entity<Controls>>,
    calls: usize,
    edge: cm::Editor,
    edge_host: Host,
    edge_body: Rc<Entity<Controls>>,
    filtered: FilteredPair,
    first_revert: Utf16RevertControlId,
    revert: Option<Utf16RevertControlId>,
    phase: usize,
    frames: Option<Entity<frames::Frames>>,
}
impl Scene {
    fn new(cx: &mut Context<Self>) -> Self {
        let surface = cm::DeletionSurface::default();
        let owner = view("A", "B");
        let clone = cm::Editor::new(owner.state());
        let mut first = surface.host(owner.clone());
        let second = surface.host(clone.clone());
        let scene = cx.weak_entity();
        let mut calls = 0;
        let body = first
            .update(0..0, |_, buttons| {
                calls += buttons.len();
                cx.new(|_| Controls {
                    actions: buttons.to_vec(),
                    scene: scene.clone(),
                })
            })
            .unwrap()
            .pop()
            .unwrap()
            .1;
        let mut lines: Vec<_> = (0..260).map(|n| format!("common line {n}")).collect();
        lines[0] = "HEAD-A".into();
        lines[180] = "OLD-180".into();
        lines[259] = "TAIL-A".into();
        let orig = lines.join("\n");
        lines[0] = "HEAD-B".into();
        lines[180] = "NEW-180".into();
        lines[259] = "TAIL-B".into();
        let edge = view(&orig, &lines.join("\n"));
        let mut edge_host = surface.host(edge.clone());
        let edge_body = edge_host
            .update(edge.state().text().line(181).unwrap().range, |_, a| {
                cx.new(|_| Controls {
                    actions: a.to_vec(),
                    scene: scene.clone(),
                })
            })
            .unwrap()
            .pop()
            .unwrap()
            .1;
        let filtered = FilteredPair::ordered(Side::B);
        let first_revert = filtered.control().unwrap();
        eprintln!("scene-ready");
        Self {
            owner,
            clone,
            first,
            second,
            body,
            calls,
            edge,
            edge_host,
            edge_body,
            filtered,
            revert: Some(first_revert.clone()),
            first_revert,
            phase: 0,
            frames: None,
        }
    }
    fn advance(&mut self, cx: &mut Context<Self>) {
        match self.phase {
            0 => {
                let moved = self
                    .second
                    .update(0..0, |_, _| unreachable!())
                    .unwrap()
                    .pop()
                    .unwrap()
                    .1;
                let left = !self
                    .first
                    .update(0..0, |_, _| unreachable!())
                    .unwrap()
                    .is_empty();
                println!(
                    "shared-widget\t{}\t{left}\t{}",
                    self.calls,
                    Rc::ptr_eq(&self.body, &moved)
                );
                self.body = moved;
            }
            2 => {
                let scene = cx.weak_entity();
                self.edge_host
                    .update(0..0, |_, a| {
                        cx.new(|_| Controls {
                            actions: a.to_vec(),
                            scene: scene.clone(),
                        })
                    })
                    .unwrap();
            }
            3 => {
                let saved = self.edge_body.read(cx).actions[1].clone();
                let attached = self.edge_host.click(&saved).unwrap();
                assert!(!attached);
                let count = || {
                    cm::get_chunks(&self.edge.state())
                        .unwrap()
                        .unwrap()
                        .chunks
                        .len()
                };
                let n = count();
                assert!(saved.invoke_saved().unwrap());
                println!(
                    "detached-edge\t{attached}\t{n}\t{}\t{}",
                    count(),
                    row(&self.edge, 180)
                );
                println!(
                    "detached-result\t{}\t{}",
                    row(&self.edge, 0),
                    row(&self.edge, 259)
                );
            }
            7 => {
                self.filtered.continue_edit();
                self.revert = self.filtered.control();
            }
            _ => unreachable!(),
        }
        self.phase += 1;
        cx.notify();
    }
}
impl Render for Scene {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .relative()
            .size_full()
            .bg(rgb(0xffffff))
            .text_color(rgb(0));
        if let Some(frames) = &self.frames {
            return root.child(frames.clone());
        }
        if self.phase < 3 {
            let node = if self.phase == 2 {
                &self.edge_body
            } else {
                &self.body
            };
            let x = if self.phase == 1 { 168. } else { 12. };
            root = root.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(10.))
                    .child(node.as_ref().clone()),
            );
        }
        if matches!(self.phase, 4..=6 | 8) {
            let id = self.revert.clone().expect("visible revert");
            let first = self.phase == 6;
            let key = match self.phase {
                4 => "ordered-control-b",
                5 => "ordered-control-a",
                6 => "filtered-1",
                _ => "filtered-2",
            };
            return root.child(
                div()
                    .id(key)
                    .absolute()
                    .left(px(12.))
                    .top(px(10.))
                    .w(px(100.))
                    .h(px(32.))
                    .bg(rgb(0xb8d2ea))
                    .child(if self.phase == 5 {
                        "Copy B to A"
                    } else {
                        "Copy A to B"
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let p = &s.filtered.pair;
                        if s.phase < 6 {
                            let handled = p.click_revert_control(&id).unwrap();
                            println!(
                                "{key}\t{handled}\t{}\t{}\t{}\t{}",
                                row(&p.a, 0),
                                row(&p.b, 0),
                                p.chunks().len(),
                                s.filtered.control().is_some()
                            );
                            s.filtered = if s.phase == 4 {
                                FilteredPair::ordered(Side::A)
                            } else {
                                FilteredPair::new()
                            };
                            s.revert = s.filtered.control();
                            s.first_revert = s.revert.clone().unwrap();
                            s.phase += 1;
                            cx.notify();
                        } else if first {
                            let handled = p.click_revert_control(&id).unwrap();
                            s.revert = s.filtered.control();
                            println!(
                                "paired-control-filter\t{handled}\t{}\t{}\t{}\t{}",
                                row(&p.a, 0),
                                row(&p.b, 0),
                                p.chunks().len(),
                                s.revert.is_some()
                            );
                            s.phase += 1;
                            cx.notify();
                        } else {
                            let stale = p.click_revert_control(&s.first_revert).unwrap();
                            let handled = p.click_revert_control(&id).unwrap();
                            println!(
                                "paired-control-continue\t{stale}\t{handled}\t{}\t{}",
                                row(&p.b, 0),
                                p.chunks().len()
                            );
                            s.frames = Some(cx.new(|_| frames::Frames::new(Side::A)));
                            cx.notify();
                        }
                    })),
            );
        }
        if self.phase != 1 {
            let (x, label) = match self.phase {
                0 => (168., "Mount sibling"),
                2 => (168., "Unmount far row"),
                3 => (12., "Invoke saved handler"),
                7 => (12., "Edit A"),
                _ => unreachable!(),
            };
            root = root.child(
                div()
                    .id("advance")
                    .absolute()
                    .left(px(x))
                    .top(px(10.))
                    .w(px(150.))
                    .h(px(32.))
                    .bg(rgb(0xcccccc))
                    .child(label)
                    .on_click(cx.listener(|s, _, _, cx| s.advance(cx))),
            );
        }
        root
    }
}
fn main() {
    gpui::Application::new_inaccessible(gpui_platform::current_platform(false)).run(
        |cx: &mut App| {
            cx.open_window(WindowOptions::default(), |win, cx| {
                win.set_window_title("Stock merge controls");
                cx.new(Scene::new)
            })
            .unwrap();
            cx.activate(true);
        },
    );
}
