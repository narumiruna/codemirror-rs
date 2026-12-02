use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Text, Transaction,
    language::{
        HighlightProperties, TextDecoration,
        markdown::{markdown, markdown_snapshot},
    },
    setup::{SetupEditor, minimal_setup},
    theme_one_dark::{Color, highlighting_for, one_dark, one_dark_highlighting, one_dark_theme},
    view::keymap::KeyPlatform,
};
use gpui::{FontStyle, FontWeight, StrikethroughStyle, TextRun, UnderlineStyle, font, px, rgba};

const SOURCE: &str = "# Head **Bold** *Italic* [Link](https://example.invalid)";
const TOKENS: [&str; 4] = ["Head", "Bold", "Italic", "Link"];

pub struct HighlightProbe {
    appearance: Compartment,
    phase: u32,
}

impl HighlightProbe {
    pub fn start() -> (SetupEditor<()>, Self) {
        let appearance = Compartment::new();
        let extension = Extension::group([
            markdown(Default::default()),
            appearance.of(Extension::default()),
        ]);
        let state = EditorState::create_from_text(
            Text::new(SOURCE),
            Some(EditorSelection::single(SOURCE.len(), SOURCE.len())),
            extension,
        )
        .unwrap();
        (
            minimal_setup(state, KeyPlatform::Linux),
            Self {
                appearance,
                phase: 7,
            },
        )
    }

    pub fn update(&mut self, key: &str, setup: &mut SetupEditor<()>) -> bool {
        let (phase, theme) = match key {
            "f8" => (8, one_dark_theme()),
            "f9" => (9, one_dark_highlighting()),
            "f10" => (10, one_dark()),
            "f11" => (11, Extension::default()),
            _ => return false,
        };
        let transaction = Transaction::default().with_effects([self.appearance.reconfigure(theme)]);
        setup
            .view_mut()
            .update(transaction, (), |_| (None, ()))
            .unwrap();
        self.phase = phase;
        true
    }

    pub fn frame_marker(&self) -> u32 {
        0xc83400 | self.phase
    }

    pub fn report(state: &EditorState, phase: &str, foreground: Color) {
        let snapshot = markdown_snapshot(state).unwrap();
        let spans = snapshot.highlights(0..state.text().len()).unwrap();
        for token in TOKENS {
            let start = SOURCE.find(token).unwrap();
            let properties = spans
                .iter()
                .find(|span| span.range.contains(&start))
                .map_or(HighlightProperties::EMPTY, |span| {
                    highlighting_for(state, span.tags, None)
                });
            let color = properties.foreground.unwrap_or(foreground).rgba32() >> 8;
            let weight = if properties.bold { 700 } else { 400 };
            let decoration = match properties.text_decoration {
                Some(TextDecoration::Underline) => "underline",
                Some(TextDecoration::LineThrough) => "line-through",
                None => "none",
            };
            println!(
                "style={phase}/{token} color=#{color:06x} weight={weight} italic={} decoration={decoration}",
                properties.italic
            );
        }
    }

    pub fn runs(state: &EditorState, foreground: Color) -> Vec<TextRun> {
        let snapshot = markdown_snapshot(state).unwrap();
        let spans = snapshot.highlights(0..state.text().len()).unwrap();
        let mut runs = Vec::new();
        let mut start = 0;
        for span in spans {
            assert!(span.range.start >= start);
            if span.range.start > start {
                runs.push(run(
                    span.range.start - start,
                    foreground,
                    HighlightProperties::EMPTY,
                ));
            }
            let properties = highlighting_for(state, span.tags, None);
            runs.push(run(span.range.len(), foreground, properties));
            start = span.range.end;
        }
        if start < state.text().len() {
            runs.push(run(
                state.text().len() - start,
                foreground,
                HighlightProperties::EMPTY,
            ));
        }
        runs
    }
}

pub fn run(len: usize, foreground: Color, properties: HighlightProperties) -> TextRun {
    let color = rgba(properties.foreground.unwrap_or(foreground).rgba32()).into();
    let mut font = font("DejaVu Sans Mono");
    if properties.bold {
        font.weight = FontWeight::BOLD;
    }
    if properties.italic {
        font.style = FontStyle::Italic;
    }
    TextRun {
        len,
        font,
        color,
        background_color: None,
        underline: (properties.text_decoration == Some(TextDecoration::Underline)).then_some(
            UnderlineStyle {
                thickness: px(1.),
                color: Some(color),
                wavy: false,
            },
        ),
        strikethrough: (properties.text_decoration == Some(TextDecoration::LineThrough)).then_some(
            StrikethroughStyle {
                thickness: px(1.),
                color: Some(color),
            },
        ),
    }
}
