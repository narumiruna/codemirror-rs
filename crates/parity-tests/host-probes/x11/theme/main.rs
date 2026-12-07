use codemirror_rs::{
    language::{
        HighlightContext, HighlightLayer, HighlightPaintRoot, HighlightProperties, HighlightRule,
        HighlightSelector,
        html::html_language,
        javascript::javascript_language,
        lezer::unit_highlight_snapshot,
        markdown::{markdown_syntax_utf16, markdown_utf16_extension},
        static_highlight_style,
    },
    language_data::NativeLanguage,
    theme_one_dark::{
        Color, EditorSurfaceColors, InlineTextPaint, MatchPaint, MatchPaintRole, SurfaceStyle,
        TextDecoration, TextDecorationColor, TextDecorationThickness,
        decoration_plan::{DecorationMetrics, DecorationPlan, GlyphInk, SkipInk, StrokeRect},
        highlight_runs_in_root,
    },
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
        theme_one_dark::*,
        view::{
            panels::PanelPlacement,
            tooltips::{SHOW_TOOLTIP, Tooltip},
        },
    },
    view::gutters::GutterSide,
};
use gpui::{
    App, Context, FocusHandle, FontStyle, FontWeight, IntoElement, KeyDownEvent, MouseButton,
    PlatformTextSystem, Render, RenderGlyphParams, TextAlign, TextRun, Window, WindowOptions,
    WrappedLine, canvas, div, font, point, prelude::*, px, rgb, rgba,
};

use std::sync::Arc;

// This probe uses an unwrapped LTR line and a one-device-pixel CSS pixel.
fn glyph_ink(
    platform: &dyn PlatformTextSystem,
    line: &WrappedLine,
    baseline: f32,
) -> Vec<GlyphInk> {
    let mut masks = Vec::new();
    for run in line.runs() {
        for g in &run.glyphs {
            let x = f32::from(g.position.x);
            let y = baseline + f32::from(g.position.y);
            // Match GPUI's quarter-pixel x origin and whole-pixel y origin.
            let quarter = (x * 4. - 0.5).ceil() as i32;
            let params = RenderGlyphParams {
                font_id: run.font_id,
                glyph_id: g.id,
                font_size: line.font_size(),
                subpixel_variant: point(quarter.rem_euclid(4) as u8, 0),
                scale_factor: 1.,
                is_emoji: g.is_emoji,
                subpixel_rendering: false,
                dilation: 0,
            };
            let bounds = platform.glyph_raster_bounds(&params).unwrap();
            if bounds.size.width.0 == 0 || bounds.size.height.0 == 0 {
                continue;
            }
            let (size, bytes) = platform.rasterize_glyph(&params, bounds).unwrap();
            let area = (size.width.0 * size.height.0) as usize;
            let alpha = if bytes.len() == area {
                bytes
            } else {
                assert_eq!(bytes.len(), area * 4);
                bytes.chunks_exact(4).map(|p| p[3]).collect()
            };
            masks.push(GlyphInk {
                left: quarter.div_euclid(4) + bounds.origin.x.0,
                top: (y - 0.5).ceil() as i32 + bounds.origin.y.0,
                width: size.width.0 as usize,
                alpha,
            });
        }
    }
    masks
}

fn paint_rects(rects: &[StrokeRect], origin: gpui::Point<gpui::Pixels>, win: &mut Window) {
    for rect in rects {
        win.paint_quad(gpui::fill(
            gpui::Bounds::new(
                origin + point(px(rect.x.start as f32), px(rect.y.start as f32)),
                gpui::size(px(rect.x.len() as f32), px(rect.y.len() as f32)),
            ),
            rgba(rect.color.rgba32()),
        ));
    }
}

const DOC: &str =
    "é(Host\n\n> <script>let Value = 10\n> Value</script>\n\nAfter\n[Word    gyp    Word](url)";
const JS_RULES: &[HighlightRule<'static>] = &[HighlightRule::new(
    &[HighlightSelector::new("keyword")],
    HighlightProperties::color(Color::from_rgba32(0x20d6aeff)),
)];
const BLACK: Color = Color::from_rgba32(0x000000ff);
const WHITE: Color = Color::from_rgba32(0xffffffff);

fn open(doc: &str, ext: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(&doc.encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(0, 0),
        ext,
    )
    .unwrap()
}
fn host_colors(text: u32, bracket: u32) -> Extension {
    Extension::group([
        override_editor_surface(EditorSurfaceColors {
            foreground: Some(Color::from_rgba32(text)),
            background: None,
        }),
        override_match_paint(
            MatchPaintRole::MatchingBracket,
            MatchPaint {
                background: Some(Color::from_rgba32(bracket)),
                outline: None,
            },
        ),
    ])
}
fn placed(values: [u32; 5]) -> Extension {
    use ViewColorProperty::{Background, Foreground};
    use ViewColorRole::{ActiveLineGutter, BottomPanel, TopPanel};
    Extension::group(
        [
            (TopPanel, Foreground),
            (TopPanel, Background),
            (BottomPanel, Foreground),
            (BottomPanel, Background),
            (ActiveLineGutter, Foreground),
        ]
        .into_iter()
        .zip(values)
        .map(|((role, prop), rgb)| {
            override_view_color(role, prop, Color::from_rgba32(rgb << 8 | 255))
        }),
    )
}
struct Scene {
    state: EditorState,
    root: HighlightPaintRoot<'static>,
    slot: Compartment,
    red: Extension,
    green: Extension,
    html: Extension,
    js: Extension,
    a: Extension,
    b: Extension,
    editor: FocusHandle,
    field: FocusHandle,
    phase: u32,
    skip: SkipInk,
    restyled: bool,
    platform: Arc<dyn PlatformTextSystem>,
}
impl Scene {
    fn new(
        platform: Arc<dyn PlatformTextSystem>,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let red = host_colors(0xbd3355ff, 0x427a6bff);
        let green = host_colors(0x19834aff, 0xa34723ff);
        let html = highlight_layer(HighlightLayer::Active(
            static_highlight_style!(&[])
                .with_data_facet_scope(html_language().data_facet().id())
                .with_all(HighlightProperties::color(Color::from_rgba32(0xe76820ff))),
        ));
        let js = highlight_layer(HighlightLayer::Active(
            static_highlight_style!(JS_RULES)
                .with_data_facet_scope(javascript_language(Default::default()).data_facet().id())
                .with_all(HighlightProperties::color(Color::from_rgba32(0xdd7733ff))),
        ));
        let a = placed([0xf4efdc, 0x30281f, 0xd4f3ce, 0x183319, 0xff8f93]);
        let b = placed([0xd1eaff, 0x163d6a, 0xffbbed, 0x481032, 0x67ccaa]);
        let slot = Compartment::new();
        let state = open(
            DOC,
            Extension::group([
                markdown_utf16_extension(),
                slot.of(Extension::group([
                    js.clone(),
                    html.clone(),
                    one_dark(),
                    red.clone(),
                    green.clone(),
                    a.clone(),
                    b.clone(),
                ])),
                SHOW_TOOLTIP.of(Some(Tooltip::new(DOC.encode_utf16().count()))),
            ]),
        );
        let mut root = HighlightPaintRoot::default();
        mount_highlight_root(&mut root, &state);
        let editor = cx.focus_handle();
        editor.focus(win, cx);
        Self {
            state,
            root,
            slot,
            red,
            green,
            html,
            js,
            a,
            b,
            editor,
            field: cx.focus_handle(),
            phase: 0,
            skip: SkipInk::Auto,
            restyled: false,
            platform,
        }
    }
    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match (self.phase, e.keystroke.key.as_str()) {
            (0, "f2") | (3, "f2") => {
                let mut layers = vec![self.green.clone(), self.red.clone()];
                if self.phase == 0 {
                    layers.extend([
                        one_dark(),
                        self.html.clone(),
                        self.js.clone(),
                        self.b.clone(),
                        self.a.clone(),
                    ]);
                }
                mount_highlight_root(&mut self.root, &open("", Extension::group(layers)));
                self.phase += 1;
            }
            (2, "f3") => {
                let ext = Extension::group([self.red.clone(), self.green.clone()]);
                let next = self
                    .state
                    .prepare_transaction(&[TransactionSpec {
                        effects: &[self.slot.reconfigure(ext)],
                        ..Default::default()
                    }])
                    .unwrap()
                    .apply()
                    .unwrap()
                    .state;
                update_highlight_root(&mut self.root, &self.state, &next);
                self.state = next;
                self.phase += 1;
            }
            (0, "f5") => self.restyled = !self.restyled,
            (0, "f4") => {
                self.skip = if self.skip == SkipInk::Auto {
                    SkipInk::None
                } else {
                    SkipInk::Auto
                }
            }
            (_, "f12") => cx.quit(),
            _ => return,
        }
        cx.notify();
    }
}
impl Render for Scene {
    fn render(&mut self, win: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = &self.state;
        let surface = editor_surface_colors_in_root(&self.root, state);
        let fg = surface.foreground.unwrap_or(BLACK);
        let bg = surface.background.unwrap_or(WHITE);
        let panel = panel_style_in_root(&self.root, state, PanelPlacement::Top);
        let bottom = panel_style_in_root(&self.root, state, PanelPlacement::Bottom);
        let gutter = gutter_style_in_root(&self.root, state, GutterSide::Before);
        let field = text_field_style(
            state,
            SurfaceStyle {
                foreground: panel.foreground,
                background: Color::from_rgba32(0),
            },
        );
        let tooltip = tooltip_surface_colors_in_root(&self.root, state, BLACK);
        let outline = editor_focus_outline_in_root(&self.root, state, self.editor.is_focused(win));
        let snapshot = unit_highlight_snapshot(state).unwrap().unwrap();
        let md = markdown_syntax_utf16(state).unwrap().unwrap();
        let mut scopes = vec![(
            0..state.text().len(),
            Some(HighlightContext::new(
                NativeLanguage::Markdown.highlight_id(),
            )),
        )];
        for html in md.html_overlays().unwrap() {
            scopes.extend(
                html.included_ranges()
                    .iter()
                    .cloned()
                    .map(|r| (r, html.tree().highlight_context())),
            );
            for script in html.mounts() {
                scopes.extend(
                    script
                        .included_ranges()
                        .iter()
                        .cloned()
                        .map(|r| (r, script.tree().highlight_context())),
                );
            }
        }
        let (layers, appearance) = highlight_configuration(state);
        let visible = 0..state.text().len();
        let styles = highlight_runs_in_root(
            &self.root,
            &layers,
            appearance,
            visible.clone(),
            snapshot.highlights(visible).unwrap(),
            scopes,
        )
        .unwrap();
        let units = state.text().to_units();
        let mut runs = Vec::new();
        let mut fragments = Vec::new();
        let mut byte_start = 0;
        // This fixed outer mark surrounds the link, not the syntax module.
        // Split even when theme removal coalesces all syntax into one run.
        let mark = DOC[..DOC.rfind('[').unwrap()].encode_utf16().count();
        let second = DOC[..DOC.rfind("    ").unwrap()].encode_utf16().count();
        for (r, style) in styles {
            for part in [
                r.start..r.end.min(mark),
                r.start.max(mark)..r.end.min(second),
                r.start.max(second)..r.end,
            ] {
                if part.is_empty() {
                    continue;
                }
                let mut paint = InlineTextPaint::new(fg);
                if part.start >= mark {
                    paint.descend(HighlightProperties {
                        text_decoration: Some(TextDecoration::LineThrough),
                        text_decoration_color: Some(TextDecorationColor::Explicit(
                            Color::from_rgba32(0xff0000ff),
                        )),
                        text_decoration_thickness: Some(TextDecorationThickness::Pixels(3)),
                        ..HighlightProperties::EMPTY
                    });
                }
                if part.start >= second {
                    paint.descend(HighlightProperties {
                        text_decoration: Some(TextDecoration::Underline),
                        text_decoration_color: Some(TextDecorationColor::Explicit(
                            Color::from_rgba32(if self.restyled {
                                0x415afbff
                            } else {
                                0x00aa55ff
                            }),
                        )),
                        text_decoration_thickness: Some(TextDecorationThickness::Pixels(
                            if self.restyled { 8 } else { 6 },
                        )),
                        ..HighlightProperties::EMPTY
                    });
                }
                let mut style = style;
                if self.restyled
                    && part.start >= second
                    && style.text_decoration == Some(TextDecoration::Underline)
                {
                    style.text_decoration_thickness = Some(TextDecorationThickness::Pixels(4));
                    style.text_decoration_color = Some(TextDecorationColor::Explicit(
                        Color::from_rgba32(0xed822aff),
                    ));
                }
                paint.descend(style);
                let mut face = font("DejaVu Sans Mono");
                if style.bold {
                    face.weight = FontWeight::BOLD;
                }
                if style.italic {
                    face.style = FontStyle::Italic;
                }
                let run = TextRun {
                    len: String::from_utf16(&units[part]).unwrap().len(),
                    font: face,
                    color: rgba(paint.foreground.rgba32()).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                if !paint.strokes.is_empty() {
                    fragments.push((byte_start..byte_start + run.len, paint.strokes));
                }
                byte_start += run.len;
                runs.push(run);
            }
        }
        let source = String::from_utf16(&units).unwrap();
        assert_eq!(source, DOC);
        let lines = win
            .text_system()
            .shape_text(source.into(), px(24.), &runs, None, None)
            .unwrap();
        assert_eq!(win.scale_factor(), 1.);
        let mut line_start = 0;
        let mut plans = Vec::new();
        for line in &lines {
            let line_end = line_start + line.len();
            let baseline = (32. + f32::from(line.ascent() - line.descent())) / 2.;
            let mut plan = DecorationPlan::default();
            let mut masks = None;
            for (bytes, strokes) in &fragments {
                let start = bytes.start.max(line_start);
                let end = bytes.end.min(line_end);
                if start >= end {
                    continue;
                }
                let layout = &line.unwrapped_layout;
                let x = |index| f32::from(layout.x_for_index(index - line_start)).round() as i32;
                let font_id = layout.font_id_for_index(start - line_start).unwrap();
                let size = line.font_size();
                let metrics = DecorationMetrics {
                    baseline: baseline.round() as i32,
                    font_size: size.into(),
                    ascent: win.text_system().ascent(font_id, size).into(),
                    device_pixels_per_css_pixel: 1.,
                };
                for &stroke in strokes {
                    let ink =
                        if self.skip == SkipInk::Auto && stroke.line == TextDecoration::Underline {
                            masks
                                .get_or_insert_with(|| glyph_ink(&*self.platform, line, baseline))
                                .as_slice()
                        } else {
                            &[]
                        };
                    plan.push_solid(stroke, x(start)..x(end), &metrics, self.skip, ink);
                }
            }
            plans.push(plan);
            line_start = line_end + 1; // shape_text excludes the newline
        }
        // After removing One Dark the host marks the first '(' without bracketMatching.
        let bracket = if self.phase >= 3 {
            bracket_match_paint_in_root(&self.root, state, true, self.editor.is_focused(win))
                .background
        } else {
            None
        };
        let text = canvas(
            |_, _, _| (),
            move |_, (), win, cx| {
                for (index, (line, plan)) in lines.iter().zip(&plans).enumerate() {
                    let origin = point(px(52.), px(60. + 32. * index as f32));
                    if index == 0
                        && let Some(fill) = bracket
                    {
                        let layout = &line.unwrapped_layout;
                        let start = layout.x_for_index("é".len());
                        let end = layout.x_for_index("é(".len());
                        win.paint_quad(gpui::fill(
                            gpui::Bounds::new(
                                origin + point(start, px(0.)),
                                gpui::size(end - start, px(32.)),
                            ),
                            rgba(fill.rgba32()),
                        ));
                    }
                    paint_rects(&plan.below_glyphs, origin, win);
                    line.paint(origin, px(32.), TextAlign::Left, None, win, cx)
                        .unwrap();
                    paint_rects(&plan.above_glyphs, origin, win);
                }
            },
        )
        .absolute()
        .size_full();
        // On the Linux Chromium reference the platform focus ring covers the
        // CSS border. Paint it without changing the field's box or theme data.
        let focused = self.field.is_focused(win);
        let input = div()
            .absolute()
            .left(px(160.))
            .top(px(6.))
            .w(px(100.))
            .h(px(32.))
            .track_focus(&self.field)
            .bg(rgba(field.background.rgba32()))
            .border(px(if focused { 2. } else { 1. }))
            .border_color(if focused {
                rgb(0x101010)
            } else {
                rgba(field.border.unwrap().color.rgba32())
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, win, cx| {
                    cx.stop_propagation();
                    this.field.focus(win, cx);
                    if this.phase == 1 {
                        this.phase = 2;
                    }
                    cx.notify();
                }),
            );
        let border = panel.border.unwrap();
        let panel = div()
            .occlude()
            .absolute()
            .w_full()
            .h(px(48.))
            .pl(px(20.))
            .bg(rgba(panel.background.rgba32()))
            .text_color(rgba(panel.foreground.rgba32()))
            .border_b(px(f32::from(border.width_px)))
            .border_color(rgba(border.color.rgba32()))
            .child("Panel")
            .children(focused.then(|| {
                div()
                    .absolute()
                    .left(px(159.))
                    .top(px(5.))
                    .w(px(102.))
                    .h(px(34.))
                    .border_1()
                    .border_color(rgb(0xffffff))
            }))
            .child(input);
        let tip = div()
            .absolute()
            .left(px(20.))
            .top(px(286.))
            .w(px(240.))
            .h(px(36.))
            .bg(rgba(tooltip.background.rgba32()))
            .text_color(rgba(tooltip.foreground.rgba32()))
            .child("Tooltip");
        let gutter = div()
            .absolute()
            .top(px(60.))
            .w(px(32.))
            .bg(rgba(gutter.surface.background.rgba32()))
            .text_color(rgba(gutter.surface.foreground.rgba32()))
            .children((1..=DOC.lines().count()).map(|n| {
                let row = div().h(px(32.)).child(n.to_string());
                if n == 1 {
                    row.bg(rgba(gutter.active_line.background.rgba32()))
                        .text_color(rgba(gutter.active_line.foreground.rgba32()))
                } else {
                    row
                }
            }));
        let bottom = div()
            .absolute()
            .top(px(324.))
            .h(px(40.))
            .w_full()
            .pl(px(20.))
            .bg(rgba(bottom.background.rgba32()))
            .text_color(rgba(bottom.foreground.rgba32()))
            .border_t(px(f32::from(bottom.border.unwrap().width_px)))
            .border_color(rgba(bottom.border.unwrap().color.rgba32()))
            .child("Bottom");
        let body = div()
            .absolute()
            .size_full()
            .track_focus(&self.editor)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, win, cx| {
                    this.editor.focus(win, cx);
                    if this.phase == 4 {
                        this.phase = 5;
                    }
                    cx.notify();
                }),
            )
            .child(text);
        let expected_focus = if (2..=4).contains(&self.phase) {
            &self.field
        } else {
            &self.editor
        };
        // The marker changes only once the required focus owner has painted.
        let marker = if expected_focus.is_focused(win) {
            0xc83400
                + self.phase
                + if self.restyled {
                    7
                } else if self.skip == SkipInk::None {
                    6
                } else {
                    0
                }
        } else {
            0x555555
        };
        let editor = div()
            .relative()
            .w(px(450.))
            .h(px(364.))
            .font_family("DejaVu Sans Mono")
            .text_size(px(24.))
            .bg(rgba(bg.rgba32()))
            .on_key_down(cx.listener(Self::key))
            .child(body)
            .child(gutter)
            .child(bottom)
            .child(panel)
            .child(tip)
            .child(div().absolute().size(px(12.)).bg(rgb(marker)));
        // Top and left are at the window clip. Keep the outline outside the
        // editor so that focus does not move content or the panel border.
        let edge = canvas(
            |_, _, _| (),
            move |_, (), win, _| {
                if let FocusOutline::Dotted(stroke) = outline {
                    let dot = px(f32::from(stroke.width_px));
                    let mut paint = |x, y| {
                        win.paint_quad(gpui::fill(
                            gpui::Bounds::new(point(px(x), px(y)), gpui::size(dot, dot)),
                            rgba(stroke.color.rgba32()),
                        ))
                    };
                    for x in (0..450).step_by(2) {
                        paint(x as f32, 364.);
                    }
                    for y in (0..364).step_by(2) {
                        paint(450., y as f32);
                    }
                }
            },
        )
        .absolute()
        .size_full();
        div()
            .relative()
            .size_full()
            .bg(rgb(0xffffff))
            .child(editor)
            .child(edge)
    }
}
fn main() {
    let platform = gpui_platform::current_platform(false);
    let text_system = platform.text_system();
    gpui::Application::new_inaccessible(platform).run(move |cx: &mut App| {
        cx.open_window(WindowOptions::default(), move |win, cx| {
            win.set_window_title("codemirror-rs theme probe");
            cx.new(|cx| Scene::new(text_system, win, cx))
        })
        .unwrap();
    });
}
