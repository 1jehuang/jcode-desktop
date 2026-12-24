//! A Mermaid fence is ordinary, selectable code until a complete scene is ready.
//! Like Mobile, start the bounded filter from visible paint, not measurement,
//! and share only immutable routes, never a diagram's selection or camera.
use super::{MediaPreviewHandler, TextSelection, code_block_with_selection, hash};
use crate::{
    inline_image::InlineImage,
    native_mermaid::{MAX_DIAGRAM_HEIGHT, NativeMermaid},
    theme::{Theme, ThemePreset},
};
use gpui::{
    App, Context, Entity, Global, RenderOnce, SharedString, Subscription, Window, canvas, div,
    prelude::*,
};
use jcode_desktop_model::mermaid::{Fit, Graph, Space};
use std::{collections::VecDeque, sync::Arc};

#[cfg(test)]
mod tests;

#[derive(IntoElement)]
pub(super) struct Diagram {
    pub key: SharedString,
    pub lang: SharedString,
    pub source: SharedString,
    pub selection: Entity<TextSelection>,
    pub navigation: MediaPreviewHandler,
}

fn mermaid_theme(theme: &Theme) -> mermaid_rs_renderer::Theme {
    fn hex(color: gpui::Rgba) -> String {
        format!(
            "#{:02x}{:02x}{:02x}",
            (color.r * 255.0).round() as u8,
            (color.g * 255.0).round() as u8,
            (color.b * 255.0).round() as u8
        )
    }
    let mut diagram = if theme.PANEL_BG.r + theme.PANEL_BG.g + theme.PANEL_BG.b < 1.5 {
        mermaid_rs_renderer::Theme::dark()
    } else {
        mermaid_rs_renderer::Theme::modern()
    };
    diagram.font_family = theme.FONT_UI.to_owned();
    diagram.font_size = 14.0;
    diagram.background = hex(theme.PANEL_BG);
    diagram.primary_color = hex(theme.USER_BG);
    diagram.primary_text_color = hex(theme.TEXT);
    diagram.primary_border_color = hex(theme.TEXT_DIM);
    diagram.text_color = hex(theme.TEXT);
    diagram.line_color = hex(theme.TEXT_DIM);
    diagram.secondary_color = hex(theme.TOOL_BG);
    diagram.tertiary_color = hex(theme.PANEL_BG);
    diagram.edge_label_background = hex(theme.PANEL_BG);
    diagram.cluster_background = hex(theme.QUOTE_BG);
    diagram.cluster_border = hex(theme.PANEL_BORDER);
    diagram.sequence_actor_fill = diagram.primary_color.clone();
    diagram.sequence_actor_border = diagram.primary_border_color.clone();
    diagram.sequence_actor_line = diagram.line_color.clone();
    diagram.sequence_note_fill = diagram.secondary_color.clone();
    diagram.sequence_note_border = diagram.primary_border_color.clone();
    diagram.sequence_activation_fill = diagram.secondary_color.clone();
    diagram.sequence_activation_border = diagram.primary_border_color.clone();
    diagram.pie_title_text_color = diagram.text_color.clone();
    diagram.pie_section_text_color = diagram.text_color.clone();
    diagram.pie_legend_text_color = diagram.text_color.clone();
    diagram
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Engine {
    Form,
    Other(ThemePreset),
}

impl Engine {
    fn for_source(source: &str) -> Self {
        // Keep the other chart families already supported by Desktop. A
        // rejected flowchart must never be retried in an unbounded renderer.
        // Match the scene parser's first header, including its front matter
        // and version suffix rules, without running a parser on the UI thread.
        let mut front_matter = false;
        let header = source
            .lines()
            .map(str::trim)
            .find_map(|line| {
                if line == "---" {
                    front_matter = !front_matter;
                    return None;
                }
                if front_matter || line.is_empty() || line.starts_with("%%") {
                    return None;
                }
                line.split(|c: char| !c.is_ascii_alphanumeric()).next()
            })
            .unwrap_or_default();
        match header.to_ascii_lowercase().as_str() {
            "architecture" | "block" | "c4" | "c4context" | "c4container" | "c4component"
            | "c4dynamic" | "c4deployment" | "classdiagram" | "erdiagram" | "gantt"
            | "gitgraph" | "journey" | "kanban" | "mindmap" | "packet" | "pie"
            | "quadrantchart" | "radar" | "requirementdiagram" | "sankey" | "sequencediagram"
            | "statediagram" | "timeline" | "treemap" | "xychart" | "zenuml" => {
                Self::Other(Theme::active_preset())
            }
            _ => Self::Form,
        }
    }

    fn layout(self, source: &str) -> Option<Geometry> {
        match self {
            Self::Form => Graph::layout(source).map(Geometry::Flow),
            Self::Other(preset) => {
                let options = mermaid_rs_renderer::RenderOptions {
                    theme: mermaid_theme(Theme::preview(preset)),
                    ..Default::default()
                };
                let scene = mermaid_rs_renderer::render_scene(source, options).ok()?;
                let native = NativeMermaid::new(&scene).ok()?;
                Some(Geometry::Other(Arc::new(native)))
            }
        }
    }
}

enum Geometry {
    Flow(Graph),
    Other(Arc<NativeMermaid>),
}

// Pending and rejected requests both show source and stay deduplicated.
struct Layout(Option<Geometry>);

const CAPACITY: usize = 16;
#[derive(Default)]
struct Cache {
    entries: VecDeque<(SharedString, Engine, Entity<Layout>)>,
    worker: Arc<async_lock::Mutex<()>>,
}
impl Global for Cache {}

impl Cache {
    fn request(source: SharedString, engine: Engine, cx: &mut App) -> Entity<Layout> {
        let cache = cx.default_global::<Self>();
        if let Some(index) = cache
            .entries
            .iter()
            .position(|(s, e, _)| s == &source && *e == engine)
        {
            let entry = cache.entries.remove(index).unwrap();
            let layout = entry.2.clone();
            cache.entries.push_front(entry);
            return layout;
        }
        let worker = cache.worker.clone();
        let input = source.clone();
        let layout = cx.new(|cx| {
            cx.spawn(async move |this, cx| {
                // At most one evaluator arena. A row evicted from both the
                // transcript and cache can be skipped without doing any work.
                let _permit = worker.lock().await;
                if this.upgrade().is_none() {
                    return;
                }
                let geometry = cx
                    .background_spawn(async move {
                        std::panic::catch_unwind(|| engine.layout(&input))
                            .ok()
                            .flatten()
                    })
                    .await;
                if let Some(geometry) = geometry {
                    let _ = this.update(cx, |layout: &mut Layout, cx| {
                        layout.0 = Some(geometry);
                        cx.notify();
                    });
                }
            })
            .detach();
            Layout(None)
        });
        let cache = cx.default_global::<Self>();
        cache.entries.push_front((source, engine, layout.clone()));
        cache.entries.truncate(CAPACITY);
        layout
    }
}

#[derive(Default)]
struct Mounted {
    binding: Option<(Entity<Layout>, Subscription)>,
    space: Option<Space>,
    fit: Option<Fit>,
}

impl Mounted {
    fn reflow(&mut self, cx: &mut Context<Self>) {
        if let Some((layout, _)) = &self.binding
            && let Some(geometry) = &layout.read(cx).0
            && let Some(space) = self.space
        {
            if let Geometry::Flow(graph) = geometry {
                let fit = graph.fit(space);
                // Expanding a small chart can change the reader's mask. Do not
                // discard the camera if the actual tracks still fit unchanged.
                if self.fit.as_ref() == Some(&fit) {
                    return;
                }
                self.fit = Some(fit);
            }
            cx.notify();
        }
    }

    fn media(&self, key: SharedString, source: SharedString, cx: &App) -> Option<InlineImage> {
        let layout = &self.binding.as_ref()?.0;
        match layout.read(cx).0.as_ref()? {
            Geometry::Flow(_) => Some(InlineImage::flowchart(key, source, self.fit.clone()?)),
            Geometry::Other(native) => Some(InlineImage::diagram(key, native.clone())),
        }
    }
}

impl RenderOnce for Diagram {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            key,
            lang,
            source,
            selection,
            navigation,
        } = self;
        let engine = Engine::for_source(&source);
        let id: SharedString = format!("mermaid-{key}-{:x}-{engine:?}", hash(&source)).into();
        let slot = window.use_keyed_state(id.clone(), cx, |_, _| Mounted::default());
        let child = if let Some(image) = slot.read(cx).media(id, source.clone(), cx) {
            div()
                .debug_selector(|| "md-mermaid".into())
                .my_1()
                .w_full()
                .min_w_0()
                .child(image.navigation(navigation.fit_scroll, navigation.on_gesture))
                .into_any_element()
        } else {
            code_block_with_selection(&lang, &source, window, Some((&selection, key.clone(), cx)))
        };
        let body = f32::from(window.text_style().font_size.to_pixels(window.rem_size()));
        div()
            .id(key)
            .relative()
            .w_full()
            .min_w_0()
            .child(child)
            .child(
                canvas(
                    move |bounds, window, _| {
                        // Outside the plot's clip: use the whole reader height, not
                        // the changing visible slice of a scrolling transcript row.
                        let reader = window.content_mask().bounds;
                        (!bounds.is_empty() && bounds.intersects(&reader)).then(|| Space {
                            width: f32::from(bounds.size.width),
                            height: (f32::from(reader.size.height) * 0.8 - 32.)
                                .clamp(44., MAX_DIAGRAM_HEIGHT),
                            body,
                        })
                    },
                    move |_, space, _, cx| {
                        let Some(space) = space else { return };
                        if slot.read(cx).space == Some(space) {
                            return;
                        }
                        // GPUI suppresses invalidation during draw. Dispatch after
                        // paint so a cache hit or resize doesn't need another event.
                        let weak = slot.downgrade();
                        cx.defer(move |cx| {
                            let _ = weak.update(cx, |mounted, cx| {
                                if mounted.binding.is_none() {
                                    let layout = Cache::request(source, engine, cx);
                                    let watch = cx.observe(&layout, |m, _, cx| m.reflow(cx));
                                    mounted.binding = Some((layout, watch));
                                }
                                mounted.space = Some(space);
                                mounted.reflow(cx);
                            });
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}
