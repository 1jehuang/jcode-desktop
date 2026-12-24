//! Per-occurrence Form interaction. The image viewport owns the camera, scroll
//! capture and draft-preserving gesture callbacks, just as for attachments.
use super::{ImageView, InlineImage, Media};
use crate::{native_mermaid::form, theme::Theme};
use gpui::{ClipboardItem, Context, Div, Pixels, Point, Role, SharedString, div, prelude::*, px};
use jcode_desktop_model::mermaid::{BODY, Fit, Target};
use std::{rc::Rc, sync::Arc};

pub(super) const MAX_ZOOM: f32 = 12.;

#[derive(Clone)]
pub(super) struct Flowchart {
    pub(super) fit: Fit,
    source: SharedString,
    selected: Option<Target>,
    copied: bool,
}

impl InlineImage {
    pub(crate) fn flowchart(key: SharedString, source: SharedString, fit: Fit) -> Self {
        Self {
            key: format!("inline-flowchart-{key}").into(),
            fit_size: Some((fit.width, fit.height)),
            media: Media::Flowchart(Flowchart {
                fit,
                source,
                selected: None,
                copied: false,
            }),
            metadata: None,
            fit_scroll: None,
            on_gesture: None,
        }
    }
}

impl Flowchart {
    fn select(&mut self, hit: Option<Target>) {
        self.selected = hit.filter(|target| Some(*target) != self.selected);
        self.copied = false;
    }

    pub(super) fn element(&self, cx: &mut Context<ImageView>) -> gpui::AnyElement {
        let view = cx.weak_entity();
        form::viewport_element(
            &self.fit,
            self.selected,
            Rc::new(move |target, _, cx| {
                let _ = view.update(cx, |view, cx| {
                    if let Media::Flowchart(chart) = &mut view.media {
                        chart.select(Some(target));
                        cx.notify();
                    }
                });
            }),
        )
    }
}

impl ImageView {
    pub(super) fn reset_view(&mut self) {
        self.zoom = 1.;
        self.scroll.set_offset(Point::default());
    }

    pub(super) fn reflow(&mut self, fit: Fit) {
        let Media::Flowchart(chart) = &mut self.media else {
            return;
        };
        if Arc::ptr_eq(&fit.scene, &chart.fit.scene) {
            return;
        }
        // IDs survive a resize. A pixel offset into the previous wrapping or
        // orientation does not. Repainting the same fit keeps the camera.
        self.fit_size = (fit.width, fit.height);
        chart.fit = fit;
        self.expanded = false;
        self.drag = None;
        self.reset_view();
    }

    /// Called only for clicks, after the viewport's drag suppression. Blank
    /// space first clears a selection, then uses Desktop's inline expansion.
    pub(super) fn select_at(&mut self, position: Point<Pixels>) -> bool {
        let Media::Flowchart(chart) = &mut self.media else {
            return false;
        };
        let Some(mut content) = self.scroll.bounds_for_item(0) else {
            return false;
        };
        content.origin += self.scroll.offset();
        let hit = form::hit(&chart.fit, content, position);
        let handled = hit.is_some() || chart.selected.is_some();
        chart.select(hit);
        handled
    }

    fn zoom_chart(&mut self) {
        if self.zoom > 1. || self.expanded {
            self.expanded = false;
            self.reset_view();
            return;
        }
        let Media::Flowchart(chart) = &self.media else {
            return;
        };
        let viewport = self.scroll.bounds();
        let focus = chart
            .selected
            .map(|target| form::anchor(&chart.fit, viewport, target))
            .unwrap_or_else(|| viewport.center());
        // At least double the size. A dense overview may need more than
        // that to make the selected label readable at a normal body size.
        let scale = f32::from(viewport.size.height) / chart.fit.scene.height;
        self.zoom = (14. / (BODY * scale)).clamp(2., MAX_ZOOM);
        let center = viewport.center() - viewport.origin;
        self.pan_to(center - (focus - viewport.origin) * self.zoom);
    }

    pub(super) fn flowchart_toolbar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let Media::Flowchart(chart) = &self.media else {
            return None;
        };
        let theme = Theme::global();
        let caption = match chart.selected {
            Some(target) => target.describe(&chart.fit.scene),
            None if chart.fit.scene.edges.is_empty() => "Select a node".to_owned(),
            None => "Select a node or line".to_owned(),
        };
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .role(Role::Button)
                .aria_label(label)
                .tab_index(0)
                .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                    window.prevent_default()
                })
                .focus_visible(|s| s.border_1().border_color(theme.ACCENT))
                .flex_none()
                .px_2()
                .py_1()
                .rounded_full()
                .cursor_pointer()
                .bg(theme.QUOTE_BG)
                .text_color(theme.TEXT)
                .hover(|s| s.bg(theme.ACCENT_MUTED))
                .child(label)
        };
        let copy = if chart.copied {
            "Copied"
        } else if chart.selected.is_some() {
            "Copy"
        } else {
            "Copy source"
        };
        let zoomed = self.zoom > 1. || self.expanded;
        let (zoom_id, action) = if zoomed {
            ("inline-image-fit", "Fit")
        } else {
            ("md-mermaid-zoom", "Zoom")
        };
        Some(
            div()
                .debug_selector(|| "inline-image-metadata".into())
                .w_full()
                .when(!self.expanded, |bar| {
                    bar.max_w(px(self.fit_size.0.max(310.)))
                })
                .h(px(28.))
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .overflow_hidden()
                .text_size(px(11.))
                .text_color(theme.TEXT_DIM)
                .child(
                    div()
                        .debug_selector(|| "md-mermaid-caption".into())
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .when(chart.selected.is_some(), |label| {
                            label.text_color(theme.TEXT)
                        })
                        .child(caption),
                )
                .child(
                    button("md-mermaid-copy", copy).on_click(cx.listener(|view, _, _, cx| {
                        cx.stop_propagation();
                        if let Media::Flowchart(chart) = &mut view.media {
                            let text = match chart.selected {
                                Some(target) => target.text(&chart.fit.scene),
                                None => chart.source.to_string(),
                            };
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            chart.copied = true;
                            cx.notify();
                        }
                    })),
                )
                .child(
                    button(zoom_id, action).on_click(cx.listener(|view, _, window, cx| {
                        cx.stop_propagation();
                        if let Some(begin) = &view.on_gesture {
                            begin(window, cx);
                        }
                        view.zoom_chart();
                        cx.notify();
                    })),
                )
                .when(zoomed, |bar| {
                    bar.child(
                        div()
                            .debug_selector(|| "inline-image-zoom".into())
                            .flex_none()
                            .child(format!("{:.0}%", self.zoom * 100.)),
                    )
                }),
        )
    }
}
