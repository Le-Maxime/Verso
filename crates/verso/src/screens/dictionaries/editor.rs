//! The name and folder editor.

use super::*;

impl Editor {
    fn new(field: Field, value: String, t: &Theme, screen: Rect, layouts: &[KeyboardLayout], l10n: L10n) -> Self {
        let area = screen.split_top(t.top_bar).1.inset(t.margin);
        let placeholder_key = if matches!(field, Field::Languages(_)) {
            "dicts-editor-languages-placeholder"
        } else {
            "dicts-editor-set-placeholder"
        };
        let mut input = TextField::new(l10n.t(placeholder_key));
        input.edit(&TextInput::Insert(value));
        input.focused = true;
        input.place(Rect { h: t.target, ..area });
        let mut keyboard = Keyboard::new(layouts);
        keyboard.set_submit(l10n.t("action-save"));
        keyboard.visible = true;
        keyboard.place(screen, t);
        let y = area.y + t.target + t.mm(18.0);
        let w = (area.w - t.mm(3.0)) / 2;
        let mut cancel = Button::new(l10n.t("common-cancel"), ButtonKind::Secondary);
        cancel.place(Rect::new(area.x, y, w, t.button_h), t);
        let mut save = Button::new(l10n.t("action-save"), ButtonKind::Primary);
        save.place(Rect::new(area.right() - w, y, w, t.button_h), t);
        if screen.w > screen.h {
            let field_w = area.w * 3 / 5 - t.mm(3.0);
            input.place(Rect::new(area.x, area.y, field_w, t.target));
            let w = (area.w - field_w - 2 * t.mm(3.0)) / 2;
            cancel.place(Rect::new(area.x + field_w + t.mm(3.0), area.y, w, t.target), t);
            save.place(Rect::new(area.right() - w, area.y, w, t.target), t);
        }
        Self {
            field,
            input,
            keyboard,
            cancel,
            save,
            hint: Rect::new(area.x, area.y + t.target + t.mm(2.0), area.w, t.mm(15.0)),
        }
    }
}

impl Dictionaries {
    pub(super) fn start_editor(&mut self, field: Field, value: String, t: &Theme) {
        self.editor =
            Some(Editor::new(field, value, t, self.screen, &self.store.settings().keyboard_layouts, self.l10n));
        self.layout(t);
    }
    pub(super) fn save_editor(&mut self, cx: &mut EventCx) {
        let Some(editor) = &self.editor else { return };
        let value = editor.input.value().trim().to_owned();
        let edit = match &editor.field {
            Field::New | Field::Rename(_) if value.is_empty() => {
                cx.toast(cx.l10n.t("dicts-enter-set-name"), None);
                return;
            }
            Field::New => {
                let id = format!(
                    "set-{}",
                    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
                );
                Edit::Create { id, name: value }
            }
            Field::Rename(set) => Edit::Rename { set: set.clone(), name: value },
            Field::Languages(set) => Edit::Languages {
                set: set.clone(),
                languages: value
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
            },
        };
        // Use the backend's validation before closing the editor.
        let mut preferences = Preferences { sets: self.sets.clone() };
        if let Err(error) = preferences.edit(edit.clone()) {
            let msg = if error.is::<crate::dictionary::sets::InvalidLanguageTag>() {
                cx.l10n.t("dicts-invalid-language-tag").into_owned()
            } else {
                error.to_string()
            };
            cx.toast(msg, None);
            return;
        }
        self.editor = None;
        self.edit(edit);
        self.layout(cx.theme);
    }
}
