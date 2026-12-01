use codemirror_rs::{
    EditorSelection, EditorState, Extension, Text,
    setup::{SetupEditor, basic_setup},
    view::{
        ClipboardLinewiseMemory, clipboard_input_filter, clipboard_output_filter,
        keymap::KeyPlatform, plan_clipboard_copy, plan_clipboard_paste,
    },
};
use gpui::{App, ClipboardItem};

#[derive(Default)]
pub struct ClipboardProbe(ClipboardLinewiseMemory);

impl ClipboardProbe {
    pub fn editor() -> SetupEditor<()> {
        let filters = Extension::group([
            clipboard_output_filter(|text, _| format!("copy:{text}")),
            clipboard_input_filter(|text, _| format!("paste:{text}")),
        ]);
        let state = EditorState::create_from_text(
            Text::new("aéb"),
            Some(EditorSelection::single(1, 3)),
            filters,
        )
        .unwrap();
        basic_setup(state, KeyPlatform::Linux).unwrap()
    }

    pub fn handle(&mut self, key: &str, editor: &mut SetupEditor<()>, app: &mut App) -> bool {
        let view = editor.view_mut();
        let transaction = match key {
            "c" | "x" => {
                let copy = plan_clipboard_copy(view.state()).unwrap().unwrap();
                self.0.record_copy(&copy);
                app.write_to_clipboard(ClipboardItem::new_string(copy.text().to_owned()));
                if key == "x" {
                    copy.cut_transaction(view.state()).unwrap()
                } else {
                    None
                }
            }
            "v" => {
                let text = app
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap();
                plan_clipboard_paste(view.state(), &text, &self.0).unwrap()
            }
            _ => return false,
        };
        if let Some(transaction) = transaction {
            view.update(transaction, (), |_| (None, ())).unwrap();
        }
        true
    }
}
