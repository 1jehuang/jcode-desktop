use super::*;
use gpui::{Div, Rgba, Stateful};

const MAX_CSS: usize = 16 * 1024;

fn hex(c: Rgba) -> String {
    let channel = |v: f32| (v * 255.).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        channel(c.r),
        channel(c.g),
        channel(c.b)
    )
}

fn theme_css(theme: &Theme) -> String {
    let bg = theme.PANEL_BG;
    let scheme = if bg.r + bg.g + bg.b < 1.5 {
        "dark"
    } else {
        "light"
    };
    format!(
        "@layer jcode {{ :root {{ color-scheme:{scheme}; --jc-bg:{}; --jc-surface:{}; --jc-text:{}; --jc-muted:{}; --jc-border:{}; --jc-accent:{}; --jc-link:{}; --jc-font:{:?},system-ui,sans-serif; --jc-mono:{:?},monospace; }} }}\n{}",
        hex(bg),
        hex(theme.USER_BG),
        hex(theme.TEXT),
        hex(theme.TEXT_DIM),
        hex(theme.PANEL_BORDER),
        hex(theme.ACCENT),
        hex(theme.LINK),
        theme.FONT_UI,
        theme.FONT_MONO,
        include_str!("html_preview.css")
    )
}

pub(super) fn pill(id: &'static str, label: &'static str, active: bool) -> Stateful<Div> {
    let theme = Theme::global();
    div()
        .id(id)
        .cursor_pointer()
        .rounded_full()
        .px_2()
        .py(px(3.))
        .text_size(px(11.))
        .text_color(if active { theme.ACCENT } else { theme.TEXT })
        .bg(if active {
            theme.ACCENT.opacity(0.16)
        } else {
            theme.TEXT.opacity(0.065)
        })
        .hover(|el| el.bg(theme.TEXT.opacity(0.13)))
        .child(label)
}

pub(super) struct Styles {
    pub open: bool,
    pub themed: bool,
    pub overrides: String,
    pub editor: Option<gpui::Entity<PromptInput>>,
    pub preset: ThemePreset,
}

impl Default for Styles {
    fn default() -> Self {
        Self {
            open: false,
            themed: true,
            overrides: String::new(),
            editor: None,
            preset: Theme::active_preset(),
        }
    }
}

impl Styles {
    pub fn css(&self) -> String {
        let mut css = if self.themed {
            theme_css(Theme::selected())
        } else {
            String::new()
        };
        css.push_str(&self.overrides);
        css
    }
}

impl Preview {
    pub(super) fn sync_style(&mut self) {
        self.styles.preset = Theme::active_preset();
        self.send(json!({"type":"style", "css":self.styles.css()}));
    }

    pub(super) fn style_controls(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::global();
        let editor = self
            .styles
            .editor
            .get_or_insert_with(|| {
                cx.new(|cx| {
                    let mut field = PromptInput::new(
                        cx,
                        "CSS overrides, e.g. body { font-size: 18px }",
                        |_, _, _, _| {},
                    )
                    .without_command_completion()
                    .without_chrome();
                    field.set_submission_enabled(false, cx);
                    field
                })
            })
            .clone();
        let too_long = editor.read(cx).content.len() > MAX_CSS;
        let mut choices = div().flex().items_center().flex_wrap().gap_2();
        for (label, themed) in [("Desktop theme", true), ("Original", false)] {
            choices = choices.child(pill(label, label, self.styles.themed == themed).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.styles.themed = themed;
                    this.sync_style();
                    cx.notify();
                }),
            ));
        }
        choices = choices
            .child(pill("html-css-reset", "Reset", false).on_click(cx.listener(
                |this, _, _, cx| {
                    this.styles.themed = true;
                    this.styles.overrides.clear();
                    if let Some(editor) = &this.styles.editor {
                        editor.update(cx, |field, cx| field.set_content(String::new(), cx));
                    }
                    this.sync_style();
                    cx.notify();
                },
            )))
            .child(
                pill("html-css-apply", "Apply CSS", true).on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(editor) = &this.styles.editor {
                            let text = &editor.read(cx).content;
                            if text.len() <= MAX_CSS {
                                this.styles.overrides = text.to_string();
                                this.sync_style();
                            }
                            cx.notify();
                        }
                    },
                )),
            );
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(theme.CODE_BG)
            .child(choices)
            .child(div().rounded_xl().px_3().bg(theme.INPUT_BG).child(editor))
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(if too_long {
                        theme.ERROR
                    } else {
                        theme.TEXT_DIM
                    })
                    .child(if too_long {
                        "CSS exceeds 16 KiB. Shorten it and apply again."
                    } else {
                        "Overrides apply to this preview only. Shift+Enter inserts a line break."
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_tracks_palette_and_overrides_follow_base_rules() {
        let dark = theme_css(Theme::preview(ThemePreset::NeutralDark));
        let light = theme_css(Theme::preview(ThemePreset::NeutralLight));
        assert!(dark.contains("color-scheme:dark"));
        assert!(light.contains("color-scheme:light"));
        assert!(light.contains("--jc-accent:#"));
        let mut styles = Styles {
            overrides: "body { color: red }".into(),
            ..Default::default()
        };
        assert!(styles.css().ends_with(&styles.overrides));
        styles.themed = false;
        assert_eq!(styles.css(), styles.overrides);
    }
}
