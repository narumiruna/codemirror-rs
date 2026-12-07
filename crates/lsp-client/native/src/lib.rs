//! GPUI layout for the host-neutral LSP document. The caller owns the overlay
//! lifetime, local text styles, and any decision after a link hit.
use accesskit::{Role, Toggled};
use codemirror_rs::lsp::documentation::{CellAlign, DocNode, DocRole, DocRun, DocSurface};
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, InteractiveText, Render, StyledText,
    TextRun, Window, div, font, prelude::*, px, rgb,
};
use std::rc::Rc;

pub fn text_style(r: &DocRun) -> TextRun {
    let mut font = font(if r.style.code {
        "DejaVu Sans Mono"
    } else {
        "DejaVu Sans"
    });
    if r.style.strong {
        font = font.bold();
    }
    if r.style.emphasis {
        font = font.italic();
    }
    TextRun {
        len: r.text.len(),
        font,
        color: rgb(if r.style.link { 0x154577 } else { 0 }).into(),
        background_color: r.style.code.then(|| rgb(0xd4dced).into()),
        underline: r.style.link.then(|| gpui::UnderlineStyle {
            thickness: px(1.),
            ..Default::default()
        }),
        strikethrough: r.style.strike.then(|| gpui::StrikethroughStyle {
            thickness: px(1.),
            ..Default::default()
        }),
    }
}

/// Receives data on a hit on shaped link text or Enter on a focused link.
pub type LinkHit = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub type TextStyles<'a> = &'a dyn Fn(&DocRun, &[String]) -> Vec<TextRun>;

/// Give each simultaneously mounted document a distinct local ID. A style callback
/// may recognize installed class names; its run lengths must sum to the UTF-8 length.
pub fn paint_document(
    id: impl Into<ElementId>,
    doc: &DocNode,
    surface: Option<DocSurface>,
    styles: TextStyles<'_>,
    link: Option<LinkHit>,
) -> impl IntoElement {
    let mut p = Paint {
        styles,
        link,
        next: 0,
        surface,
    };
    div()
        .id(id)
        .when(
            matches!(surface, Some(DocSurface::Hover | DocSurface::Completion)),
            |d| d.px(px(7.)),
        )
        .child(p.block(doc))
}
struct Paint<'a> {
    styles: TextStyles<'a>,
    link: Option<LinkHit>,
    next: usize,
    surface: Option<DocSurface>,
}
#[derive(Default)]
struct Part {
    text: String,
    styles: Vec<TextRun>,
    link: Option<(String, Option<String>)>,
}
#[derive(Default)]
struct Line(Vec<Part>);

struct Title(String);
impl Render for Title {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(4.))
            .py(px(2.))
            .bg(rgb(0xffffdc))
            .text_color(rgb(0x171717))
            .child(self.0.clone())
    }
}
impl Paint<'_> {
    fn id(&mut self) -> ElementId {
        self.next += 1;
        ("doc", self.next).into()
    }
    fn inline(&self, n: &DocNode, line: &mut Line, classes: &mut Vec<String>) {
        match n {
            DocNode::Text(r) => {
                if line.0.is_empty() {
                    line.0.push(Part::default());
                }
                let part = line.0.last_mut().unwrap();
                part.text += &r.text;
                part.styles.extend((self.styles)(r, classes));
            }
            DocNode::Group(role, nodes) => {
                if let DocRole::Link { href, title } = role {
                    line.0.push(Part {
                        link: Some((href.clone(), title.clone())),
                        ..Default::default()
                    });
                }
                let count = classes.len();
                if let DocRole::Span { classes: names } = role {
                    classes.extend_from_slice(names);
                }
                for c in nodes {
                    self.inline(c, line, classes);
                }
                classes.truncate(count);
                if matches!(role, DocRole::Link { .. }) {
                    line.0.push(Part::default());
                }
            }
            _ => (),
        }
    }
    fn line(&mut self, line: Line) -> AnyElement {
        let mut parts = line
            .0
            .into_iter()
            .filter(|p| !p.text.is_empty())
            .map(|part| self.part(part));
        let first = parts.next();
        match (first, parts.next()) {
            (Some(a), Some(b)) => div()
                .flex()
                .flex_wrap()
                .items_start()
                .child(a)
                .child(b)
                .children(parts)
                .into_any_element(),
            (Some(a), None) => a,
            _ => div().into_any_element(),
        }
    }
    fn part(&mut self, part: Part) -> AnyElement {
        let Some((href, title)) = part.link else {
            return StyledText::new(part.text)
                .with_runs(part.styles)
                .into_any_element();
        };
        let len = part.text.len();
        let anchor = div()
            .id(self.id())
            .role(Role::Link)
            .aria_label(part.text.clone())
            .when_some(title.clone(), |d, t| d.aria_description(t))
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .focus_visible(|s| s.bg(rgb(0xd6ebff)));
        let text = StyledText::new(part.text).with_runs(part.styles);
        let layout = text.layout().clone();
        let mut label = InteractiveText::new("label", text);
        if let Some(title) = title.filter(|s| !s.is_empty()) {
            label = label.tooltip(move |index, _, cx| {
                (index < len).then(|| cx.new(|_| Title(title.clone())).into())
            });
        }
        let hit = self.link.clone();
        let target = href.clone();
        anchor
            .child(label)
            .on_key_down(move |e, w, cx| {
                if e.keystroke.key == "enter" && !e.keystroke.modifiers.modified() {
                    w.prevent_default();
                    cx.stop_propagation();
                    if let Some(hit) = &hit {
                        hit(&target, w, cx);
                    }
                }
            })
            .when_some(self.link.clone(), |d, hit| {
                d.on_click(move |event, w, cx| {
                    if let ClickEvent::Mouse(e) = event
                        && [e.down.position, e.up.position]
                            .iter()
                            .all(|p| layout.index_for_position(*p).is_ok_and(|i| i < len))
                    {
                        hit(&href, w, cx);
                    }
                })
            })
            .into_any_element()
    }
    fn checkbox(&mut self, b: bool) -> AnyElement {
        div()
            .id(self.id())
            .role(Role::CheckBox)
            .aria_toggled(if b { Toggled::True } else { Toggled::False })
            .a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
            .size(px(15.))
            .mr(px(4.))
            .border_1()
            .border_color(rgb(0x727272))
            .rounded(px(2.))
            .bg(rgb(if b { 0x718395 } else { 0xf3f3f3 }))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(12.))
            .text_color(rgb(0xffffff))
            .when(b, |d| d.child("✓"))
            .into_any_element()
    }
    fn flow(&mut self, nodes: &[DocNode], class: Option<&String>) -> Div {
        let mut col = div().flex().flex_col();
        let mut line = Line::default();
        let mut controls = Vec::new();
        let mut classes: Vec<_> = self
            .surface
            .into_iter()
            .flat_map(DocSurface::classes)
            .map(str::to_owned)
            .collect();
        classes.extend(class.cloned());
        for n in nodes {
            match n {
                DocNode::Text(_)
                | DocNode::Group(DocRole::Link { .. } | DocRole::Span { .. }, _) => {
                    self.inline(n, &mut line, &mut classes)
                }
                DocNode::Checkbox(b) => {
                    if !line.0.is_empty() {
                        controls.push(self.line(std::mem::take(&mut line)));
                    }
                    controls.push(self.checkbox(*b));
                }
                block => {
                    col = self.flush(col, &mut line, &mut controls);
                    col = col.child(self.block(block));
                }
            }
        }
        self.flush(col, &mut line, &mut controls)
    }
    fn flush(&mut self, col: Div, line: &mut Line, controls: &mut Vec<AnyElement>) -> Div {
        if !line.0.is_empty() {
            let t = self.line(std::mem::take(line));
            if controls.is_empty() {
                return col.child(t);
            }
            controls.push(t);
        }
        if controls.is_empty() {
            col
        } else {
            col.child(
                div()
                    .flex()
                    .items_center()
                    .children(std::mem::take(controls)),
            )
        }
    }
    fn block(&mut self, n: &DocNode) -> AnyElement {
        let DocNode::Group(role, nodes) = n else {
            return match n {
                DocNode::Rule => div()
                    .h(px(1.))
                    .min_w(px(24.))
                    .bg(rgb(0x777777))
                    .into_any_element(),
                _ => self.flow(std::slice::from_ref(n), None).into_any_element(),
            };
        };
        match role {
            DocRole::Table => {
                let rows = nodes.iter().filter_map(|n| match n {
                    DocNode::Group(DocRole::Row, c) => Some(c),
                    _ => None,
                });
                let span = |n: &DocNode| match n {
                    DocNode::Group(DocRole::ColumnSpan(width), _) => (*width).clamp(1, 1000),
                    _ => 1,
                };
                let cols = rows
                    .clone()
                    .map(|row| row.iter().map(&span).fold(0u16, u16::saturating_add))
                    .max()
                    .unwrap_or(0)
                    .clamp(1, i16::MAX as u16 - 1);
                let mut grid = div()
                    .grid()
                    .grid_cols_max_content(cols)
                    .gap_x(px(4.))
                    .gap_y(px(2.));
                for row in rows {
                    let mut used = 0;
                    for c in row {
                        let width = span(c).min(cols - used);
                        if width == 0 {
                            break;
                        }
                        grid = grid.child(
                            div()
                                .col_start(used as i16 + 1)
                                .col_end((used + width) as i16 + 1)
                                .child(self.block(c)),
                        );
                        used += width;
                    }
                }
                grid.into_any_element()
            }
            DocRole::List { start } => {
                let mut list = div().flex().flex_col().pl(px(16.));
                for (i, item) in nodes.iter().enumerate() {
                    let marker = start.map_or_else(
                        || "•".into(),
                        |n| format!("{}.", n.saturating_add(i as i64)),
                    );
                    list = list.child(
                        div()
                            .flex()
                            .gap_x(px(5.))
                            .child(marker)
                            .child(self.block(item)),
                    );
                }
                list.into_any_element()
            }
            DocRole::Cell { header, align } => {
                let cell = self.flow(nodes, None).px(px(3.));
                match align {
                    CellAlign::Right => cell.items_end(),
                    CellAlign::Center => cell.items_center(),
                    CellAlign::Auto if *header => cell.items_center(),
                    _ => cell.items_start(),
                }
                .into_any_element()
            }
            DocRole::Quote => self
                .flow(nodes, None)
                .pl(px(12.))
                .border_l_2()
                .border_color(rgb(0xaaaaaa))
                .into_any_element(),
            DocRole::Heading(level) => self
                .flow(nodes, None)
                .text_size(px(match level {
                    1 => 30.,
                    2 => 25.,
                    3 => 21.,
                    _ => 18.,
                }))
                .into_any_element(),
            DocRole::Pre { language_class } => self
                .flow(nodes, language_class.as_ref())
                .my(px(2.))
                .into_any_element(),
            DocRole::Paragraph => self.flow(nodes, None).my(px(2.)).into_any_element(),
            DocRole::Link { .. } | DocRole::Span { .. } => {
                self.flow(std::slice::from_ref(n), None).into_any_element()
            }
            _ => self.flow(nodes, None).into_any_element(),
        }
    }
}
