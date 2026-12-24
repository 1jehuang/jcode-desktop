//! Stateful, bounded image gestures shared by inline transcript attachments.
//! State is scoped to the mounted row and image identity, not the panel ABI.
mod flowchart;

use crate::theme::Theme;
use flowchart::Flowchart;
use gpui::{
    App, ClickEvent, Context, CursorStyle, Image, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, PinchEvent, Pixels, Point, Render, RenderOnce,
    ScrollHandle, ScrollWheelEvent, SharedString, Window, canvas, div, img, point, prelude::*, px,
    relative,
};
use std::{rc::Rc, sync::Arc};

pub(crate) type GestureHandler = Rc<dyn Fn(&mut Window, &mut App)>;
pub(crate) type FitScroll = Rc<dyn Fn(&ScrollWheelEvent, &mut Window, &mut App)>;

#[derive(Clone)]
enum Media {
    Image(Arc<Image>),
    Diagram(Arc<crate::native_mermaid::NativeMermaid>),
    Flowchart(Flowchart),
}

impl Media {
    fn element(&self, cx: &mut Context<ImageView>) -> gpui::AnyElement {
        match self {
            Self::Image(image) => img(crate::image_cache::source(image.clone()))
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded_md()
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            Self::Diagram(diagram) => diagram.viewport_element(),
            Self::Flowchart(chart) => chart.element(cx),
        }
    }
}

#[derive(IntoElement)]
pub(crate) struct InlineImage {
    key: SharedString,
    media: Media,
    fit_size: Option<(f32, f32)>,
    metadata: Option<SharedString>,
    fit_scroll: Option<FitScroll>,
    on_gesture: Option<GestureHandler>,
}

impl InlineImage {
    pub(crate) fn new(row: usize, image: Arc<Image>) -> Self {
        Self {
            key: format!("inline-image-{row}-{}", image.id).into(),
            fit_size: None,
            media: Media::Image(image),
            metadata: None,
            fit_scroll: None,
            on_gesture: None,
        }
    }
}

impl InlineImage {
    /// Reuse image gestures while painting Mermaid's cached vector scene.
    pub(crate) fn diagram(
        key: SharedString,
        diagram: Arc<crate::native_mermaid::NativeMermaid>,
    ) -> Self {
        let scale = (crate::native_mermaid::MAX_DIAGRAM_HEIGHT / diagram.height()).min(1.0);
        Self {
            key: format!("inline-diagram-{key}").into(),
            fit_size: Some((diagram.width() * scale, diagram.height() * scale)),
            media: Media::Diagram(diagram),
            metadata: Some("Mermaid diagram".into()),
            fit_scroll: None,
            on_gesture: None,
        }
    }

    pub(crate) fn navigation(
        mut self,
        fit_scroll: Option<FitScroll>,
        on_gesture: Option<GestureHandler>,
    ) -> Self {
        self.fit_scroll = fit_scroll;
        self.on_gesture = on_gesture;
        self
    }

    pub(crate) fn metadata(mut self, metadata: impl Into<SharedString>) -> Self {
        self.metadata = Some(metadata.into());
        self
    }

    /// A capturing parent scroller can delegate fit scrolling explicitly. In
    /// this mode the image occludes its parent only inside the viewport.
    pub(crate) fn on_fit_scroll(
        mut self,
        callback: impl Fn(&ScrollWheelEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.fit_scroll = Some(Rc::new(callback));
        self
    }

    pub(crate) fn on_gesture(mut self, callback: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_gesture = Some(Rc::new(callback));
        self
    }
}

impl RenderOnce for InlineImage {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.key, cx, |_, _| ImageView {
            fit_size: self.fit_size.unwrap_or_else(|| match &self.media {
                Media::Image(image) => inline_fit_size(image),
                Media::Diagram(_) | Media::Flowchart(_) => {
                    unreachable!("diagram fit size is explicit")
                }
            }),
            media: self.media.clone(),
            metadata: self.metadata.clone(),
            fit_scroll: self.fit_scroll.clone(),
            on_gesture: self.on_gesture.clone(),
            expanded: false,
            zoom: 1.0,
            pinch_active: false,
            scroll: ScrollHandle::new(),
            drag: None,
            dragged: false,
        });
        // Refresh metadata and callbacks without losing the row's zoom or expansion.
        state.update(cx, |state, _| {
            if let Media::Flowchart(chart) = self.media {
                state.reflow(chart.fit);
            }
            state.metadata = self.metadata;
            state.fit_scroll = self.fit_scroll;
            state.on_gesture = self.on_gesture;
        });
        state
    }
}

// Read only the header once per mounted image, not pixels on every render.
fn inline_fit_size(image: &Image) -> (f32, f32) {
    use image::{ImageDecoder, metadata::Orientation};
    let dimensions = image::ImageReader::new(std::io::Cursor::new(&image.bytes))
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_decoder().ok())
        .map(|mut decoder| {
            let (width, height) = decoder.dimensions();
            match decoder.orientation().unwrap_or(Orientation::NoTransforms) {
                Orientation::Rotate90
                | Orientation::Rotate270
                | Orientation::Rotate90FlipH
                | Orientation::Rotate270FlipH => (height, width),
                _ => (width, height),
            }
        })
        .filter(|(width, height)| *width > 0 && *height > 0)
        .unwrap_or((320, 320));
    let (width, height) = (dimensions.0 as f32, dimensions.1 as f32);
    let scale = (400.0 / height).min(1.0);
    (width * scale, height * scale)
}

struct ImageView {
    fit_size: (f32, f32),
    media: Media,
    metadata: Option<SharedString>,
    fit_scroll: Option<FitScroll>,
    on_gesture: Option<GestureHandler>,
    expanded: bool,
    zoom: f32,
    pinch_active: bool,
    scroll: ScrollHandle,
    drag: Option<(Point<Pixels>, Point<Pixels>)>,
    dragged: bool,
}

impl ImageView {
    fn pan_to(&self, offset: Point<Pixels>) {
        let size = self.scroll.bounds().size;
        self.scroll.set_offset(point(
            offset.x.clamp(-size.width * (self.zoom - 1.0), px(0.0)),
            offset.y.clamp(-size.height * (self.zoom - 1.0), px(0.0)),
        ));
    }

    fn zoom_at(&mut self, zoom: f32, position: Point<Pixels>, cx: &mut Context<Self>) {
        if !zoom.is_finite() {
            return;
        }
        let max = if matches!(self.media, Media::Flowchart(_)) {
            flowchart::MAX_ZOOM
        } else {
            4.0
        };
        let zoom = zoom.clamp(1.0, max);
        let ratio = zoom / self.zoom;
        let anchor = position - self.scroll.bounds().origin;
        let offset = self.scroll.offset() * ratio + anchor * (1.0 - ratio);
        self.zoom = zoom;
        self.pan_to(offset);
        cx.notify();
    }
}

impl Render for ImageView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _render_scope = crate::render_stats::scope("ImageView");
        let flow = matches!(self.media, Media::Flowchart(_));
        div()
            .relative()
            .w(px(self.fit_size.0))
            .when(self.expanded || flow, |view| view.w_full())
            .max_w_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .id("inline-image-viewport")
                    .debug_selector(|| "inline-image-viewport".into())
                    .relative()
                    .w_full()
                    .when(flow && !self.expanded, |view| {
                        view.w(px(self.fit_size.0)).max_w_full()
                    })
                    .aspect_ratio(self.fit_size.0 / self.fit_size.1)
                    .rounded_md()
                    .flex_none()
                    .overflow_hidden()
                    .track_scroll(&self.scroll)
                    .when(self.fit_scroll.is_some(), |view| view.occlude())
                    .cursor(if self.drag.is_some() {
                        CursorStyle::ClosedHand
                    } else if self.zoom > 1.0 {
                        CursorStyle::OpenHand
                    } else {
                        CursorStyle::PointingHand
                    })
                    .capture_pinch(cx.listener(|this, event: &PinchEvent, _, _| {
                        // Terminal events must release ownership even if the
                        // pointer has left this viewport. Capture is not hover-gated.
                        if matches!(
                            event.phase,
                            gpui::TouchPhase::Ended | gpui::TouchPhase::Cancelled
                        ) {
                            this.pinch_active = false;
                        }
                    }))
                    .on_pinch(cx.listener(|this, event: &PinchEvent, window, cx| {
                        match event.phase {
                            gpui::TouchPhase::Started => this.pinch_active = true,
                            gpui::TouchPhase::Ended | gpui::TouchPhase::Cancelled => {
                                this.pinch_active = false;
                            }
                            gpui::TouchPhase::Moved => {}
                        }
                        if let Some(begin) = &this.on_gesture {
                            begin(window, cx);
                        }
                        this.zoom_at(this.zoom * (1.0 + event.delta), event.position, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    }))
                    .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| {
                        if this.pinch_active || event.modifiers.control || this.zoom > 1.0 {
                            if let Some(begin) = &this.on_gesture {
                                begin(window, cx);
                            }
                        }
                        let delta = event.delta.pixel_delta(px(20.0));
                        if this.pinch_active {
                            // Linux forwards native pinch translation as precise
                            // scroll after the scale event. It remains a pan even
                            // with Ctrl held or when zoom has reached Fit.
                            this.pan_to(this.scroll.offset() + delta);
                            cx.notify();
                        } else if event.modifiers.control {
                            let factor = (f32::from(delta.y) * 0.01).clamp(-1.0, 1.0).exp();
                            this.zoom_at(this.zoom * factor, event.position, cx);
                        } else if this.zoom > 1.0 {
                            this.pan_to(this.scroll.offset() + delta);
                            cx.notify();
                        } else {
                            // At fit, preserve the parent's exact scroll policy.
                            if let Some(scroll) = &this.fit_scroll {
                                scroll(event, window, cx);
                                window.prevent_default();
                                cx.stop_propagation();
                            }
                            return;
                        }
                        // Consume even at an edge, preventing scroll chaining to chat.
                        window.prevent_default();
                        cx.stop_propagation();
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            if this.zoom > 1.0 {
                                if let Some(begin) = &this.on_gesture {
                                    begin(window, cx);
                                }
                            }
                            this.dragged = false;
                            this.drag = Some((event.position, event.position));
                            cx.notify();
                            cx.stop_propagation();
                        }),
                    )
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        let displaced = matches!(event, ClickEvent::Mouse(event)
                            if (event.up.position - event.down.position).magnitude() > 4.0);
                        if !this.dragged && !displaced {
                            if let Some(begin) = &this.on_gesture {
                                begin(window, cx);
                            }
                            if !this.select_at(event.position()) {
                                this.expanded = !this.expanded;
                                this.reset_view();
                            }
                        }
                        this.drag = None;
                        cx.notify();
                        cx.stop_propagation();
                    }))
                    .child(
                        div()
                            .w(relative(self.zoom))
                            .h(relative(self.zoom))
                            .relative()
                            .flex_none()
                            .child(
                                div()
                                    .debug_selector(|| "inline-image-content".into())
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .size_full()
                                    .child(self.media.element(cx)),
                            ),
                    )
                    .child({
                        let entity = cx.entity();
                        // Capture while dragging, even after leaving the viewport.
                        canvas(
                            |_, _, _| (),
                            move |_, _, window, _| {
                                let moved = entity.clone();
                                window.on_mouse_event(
                                    move |event: &MouseMoveEvent, phase, _, cx| {
                                        if !phase.capture() || moved.read(cx).drag.is_none() {
                                            return;
                                        }
                                        moved.update(cx, |this, cx| {
                                            if event.pressed_button != Some(MouseButton::Left) {
                                                this.drag = None;
                                            } else if let Some((start, previous)) = this.drag {
                                                this.dragged |=
                                                    (event.position - start).magnitude() > 4.0;
                                                if this.zoom > 1.0 && this.dragged {
                                                    this.pan_to(
                                                        this.scroll.offset() + event.position
                                                            - previous,
                                                    );
                                                }
                                                this.drag = Some((start, event.position));
                                            }
                                            cx.notify();
                                        });
                                        cx.stop_propagation();
                                    },
                                );
                                let released = entity.clone();
                                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                                    if phase.capture()
                                        && event.button == MouseButton::Left
                                        && released.read(cx).drag.is_some()
                                    {
                                        released.update(cx, |this, cx| {
                                            this.drag = None;
                                            cx.notify();
                                        });
                                        // Let GPUI synthesize click. `dragged` survives release.
                                    }
                                });
                            },
                        )
                        .absolute()
                        .size_full()
                    }),
            )
            .when_some(self.flowchart_toolbar(cx), |view, toolbar| {
                view.child(toolbar)
            })
            .when(
                !flow && (self.metadata.is_some() || self.expanded || self.zoom > 1.0),
                |view| {
                    view.child(
                        div()
                            .debug_selector(|| "inline-image-metadata".into())
                            .w_full()
                            .min_h(px(28.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_size(px(11.0))
                            .text_color(Theme::global().TEXT_DIM)
                            .when_some(self.metadata.clone(), |row, metadata| {
                                row.child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(metadata),
                                )
                            })
                            .when(self.expanded || self.zoom > 1.0, |row| {
                                row.child(
                                    div()
                                        .id("inline-image-fit")
                                        .debug_selector(|| "inline-image-fit".into())
                                        .flex_none()
                                        .px_2()
                                        .py_1()
                                        .rounded_full()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(Theme::global().QUOTE_BG))
                                        .child("Fit")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.expanded = false;
                                            this.drag = None;
                                            this.dragged = false;
                                            this.zoom_at(1.0, this.scroll.bounds().center(), cx);
                                            cx.stop_propagation();
                                        })),
                                )
                                .child(
                                    div()
                                        .debug_selector(|| "inline-image-zoom".into())
                                        .flex_none()
                                        .child(format!("{:.0}%", self.zoom * 100.0)),
                                )
                            }),
                    )
                },
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        Bounds, Entity, ImageFormat, Modifiers, ScrollDelta, TestAppContext, TouchPhase,
        VisualTestContext,
    };

    #[test]
    fn inline_image_fit_preserves_aspect_ratio_without_upscaling() {
        for (width, height, expected) in [
            (1000, 600, (666.6667, 400.0)),
            (600, 1000, (240.0, 400.0)),
            (64, 48, (64.0, 48.0)),
        ] {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(width, height)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            let image = Image::from_bytes(ImageFormat::Png, bytes.into_inner());
            let size = inline_fit_size(&image);
            assert!((size.0 - expected.0).abs() < 0.001);
            assert!((size.1 - expected.1).abs() < 0.001);
        }
        assert_eq!(inline_fit_size(&Image::empty()), (320.0, 320.0));
    }

    #[gpui::test]
    fn inline_image_is_left_aligned_without_default_controls(cx: &mut TestAppContext) {
        let (entity, cx) = setup(cx);
        cx.run_until_parked();
        let transcript = cx.debug_bounds("test-transcript").unwrap();
        let viewport = cx.debug_bounds("inline-image-viewport").unwrap();
        assert_eq!(viewport.left(), transcript.left());
        assert!(viewport.size.width < transcript.size.width);
        assert_eq!(bounds(cx).size, viewport.size);
        assert!(cx.debug_bounds("inline-image-fit").is_none());
        assert!(cx.debug_bounds("inline-image-open").is_none());
        entity.update(cx, |view, cx| {
            view.width = 240.0;
            cx.notify();
        });
        cx.run_until_parked();
        let narrow = cx.debug_bounds("inline-image-viewport").unwrap();
        assert_eq!(narrow.left(), transcript.left());
        assert_eq!(narrow.size.width, px(240.0));
        assert!((narrow.size.height - px(144.0)).abs() < px(1.0));
    }

    struct Transcript {
        width: f32,
        image: Arc<Image>,
        scroll: ScrollHandle,
        revision: usize,
    }

    impl Render for Transcript {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("test-transcript")
                .debug_selector(|| "test-transcript".into())
                .w(px(self.width))
                .h(px(500.0))
                .overflow_scroll()
                .track_scroll(&self.scroll)
                .child(InlineImage::new(0, self.image.clone()).metadata("Image preview test chart"))
                .child(div().h(px(1000.0)).child(format!("tail {}", self.revision)))
        }
    }

    fn setup(cx: &mut TestAppContext) -> (Entity<Transcript>, &mut VisualTestContext) {
        cx.add_window_view(|_, _| Transcript {
            width: 800.0,
            image: crate::image_cache::encoded(
                ImageFormat::Png,
                include_bytes!("../../../assets/previews/image-preview.png").to_vec(),
            ),
            scroll: ScrollHandle::new(),
            revision: 0,
        })
    }

    fn wheel(cx: &mut VisualTestContext, position: Point<Pixels>, x: f32, y: f32, control: bool) {
        cx.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(x), px(y))),
            modifiers: Modifiers {
                control,
                ..Default::default()
            },
            touch_phase: TouchPhase::Moved,
        });
        cx.run_until_parked();
    }

    fn pinch(cx: &mut VisualTestContext, position: Point<Pixels>, delta: f32) {
        cx.simulate_event(PinchEvent {
            position,
            delta,
            phase: TouchPhase::Moved,
            ..Default::default()
        });
        cx.run_until_parked();
    }

    fn bounds(cx: &mut VisualTestContext) -> Bounds<Pixels> {
        cx.debug_bounds("inline-image-content")
            .expect("image paints")
    }

    fn assert_near(a: Point<Pixels>, b: Point<Pixels>) {
        assert!((a.x - b.x).abs() < px(1.0), "x: {a:?} != {b:?}");
        assert!((a.y - b.y).abs() < px(1.0), "y: {a:?} != {b:?}");
    }

    #[gpui::test]
    fn inline_image_pinch_end_outside_releases_ownership(cx: &mut TestAppContext) {
        for phase in [TouchPhase::Ended, TouchPhase::Cancelled] {
            let (_, vcx) = setup(cx);
            vcx.run_until_parked();
            let before = bounds(vcx);
            let anchor = before.center();
            vcx.simulate_event(PinchEvent {
                position: anchor,
                phase: TouchPhase::Started,
                ..Default::default()
            });
            vcx.run_until_parked();
            let outside = before.bottom_right() + point(px(40.0), px(40.0));
            vcx.simulate_event(MouseMoveEvent {
                position: outside,
                ..Default::default()
            });
            vcx.simulate_event(PinchEvent {
                position: outside,
                phase,
                ..Default::default()
            });
            vcx.run_until_parked();
            vcx.simulate_event(MouseMoveEvent {
                position: anchor,
                ..Default::default()
            });
            wheel(vcx, anchor, 0.0, 10.0, true);
            assert!(
                bounds(vcx).size.width > before.size.width,
                "outside {phase:?} must not leave Ctrl-wheel trapped as pan"
            );
        }
    }

    #[gpui::test]
    fn inline_image_pans_during_continuous_pinch(cx: &mut TestAppContext) {
        let (transcript, cx) = setup(cx);
        cx.run_until_parked();
        let anchor = cx.debug_bounds("inline-image-viewport").unwrap().center();
        cx.simulate_event(PinchEvent {
            position: anchor,
            phase: TouchPhase::Started,
            ..Default::default()
        });
        // Native Linux delivers scale then translation for each update, with
        // no intervening frame or finger lift. Zero-scale updates still pan.
        for (delta, x, y, control) in [
            (1.0, 15.0, -12.0, false),
            (0.0, -8.0, 9.0, true),
            (0.5, 12.0, -5.0, false),
            (0.0, -7.0, 8.0, false),
        ] {
            let before = bounds(cx);
            cx.simulate_event(PinchEvent {
                position: anchor,
                delta,
                phase: TouchPhase::Moved,
                ..Default::default()
            });
            wheel(cx, anchor, x, y, control);
            let after = bounds(cx);
            assert!((after.size.width - before.size.width * (1.0 + delta)).abs() < px(1.0));
            assert_near(
                after.origin,
                anchor + (before.origin - anchor) * (1.0 + delta) + point(px(x), px(y)),
            );
            assert_eq!(
                transcript.read_with(cx, |t, _| t.scroll.offset()),
                Point::default()
            );
        }
        cx.simulate_event(PinchEvent {
            position: anchor,
            phase: TouchPhase::Ended,
            ..Default::default()
        });
        let before = bounds(cx);
        wheel(cx, anchor, 0.0, 10.0, true);
        assert!(
            bounds(cx).size.width > before.size.width,
            "Ctrl-wheel zoom resumes after pinch ends"
        );
    }

    #[gpui::test]
    fn inline_image_pinch_translation_at_fit_never_scrolls_chat(cx: &mut TestAppContext) {
        let (transcript, cx) = setup(cx);
        cx.run_until_parked();
        let before = bounds(cx);
        let anchor = before.center();
        cx.simulate_event(PinchEvent {
            position: anchor,
            phase: TouchPhase::Started,
            ..Default::default()
        });
        wheel(cx, anchor, -20.0, -40.0, false);
        assert_eq!(bounds(cx), before);
        assert_eq!(
            transcript.read_with(cx, |t, _| t.scroll.offset()),
            Point::default()
        );
        cx.simulate_event(PinchEvent {
            position: anchor,
            phase: TouchPhase::Ended,
            ..Default::default()
        });
        wheel(cx, anchor, 0.0, -40.0, false);
        assert!(transcript.read_with(cx, |t, _| t.scroll.offset().y) < px(0.0));
    }

    #[gpui::test]
    fn inline_image_pointer_zoom_limits_and_fit(cx: &mut TestAppContext) {
        let (transcript, cx) = setup(cx);
        cx.run_until_parked();
        let viewport = cx.debug_bounds("inline-image-viewport").unwrap();
        assert_eq!(viewport.size.height, px(400.0));
        let before = bounds(cx);
        assert_eq!(before.size, viewport.size);
        let anchor = viewport.origin + point(viewport.size.width * 0.3, px(120.0));
        pinch(cx, anchor, 1.0);
        let after = bounds(cx);
        assert_eq!(after.size.width, before.size.width * 2.0);
        assert_eq!(after.size.height, before.size.height * 2.0);
        assert_near(after.origin, anchor + (before.origin - anchor) * 2.0);
        wheel(cx, anchor, 0.0, 10.0, true);
        let factor = 0.1_f32.exp();
        assert_near(bounds(cx).origin, anchor + (after.origin - anchor) * factor);
        assert_eq!(
            cx.debug_bounds("inline-image-viewport")
                .unwrap()
                .size
                .height,
            px(400.0)
        );
        for (delta, scale) in [(100.0, 4.0), (f32::NAN, 4.0), (-0.99, 1.0)] {
            pinch(cx, anchor, delta);
            assert!((bounds(cx).size.width - before.size.width * scale).abs() < px(1.0));
            assert!((bounds(cx).size.height - before.size.height * scale).abs() < px(1.0));
        }
        assert_near(bounds(cx).origin, before.origin);
        pinch(cx, anchor, 1.0);
        let fit = cx.debug_bounds("inline-image-fit").unwrap();
        let metadata = cx.debug_bounds("inline-image-metadata").unwrap();
        let viewport = cx.debug_bounds("inline-image-viewport").unwrap();
        let percentage = cx.debug_bounds("inline-image-zoom").unwrap();
        assert!(metadata.top() >= viewport.bottom());
        assert!(fit.top() >= viewport.bottom());
        assert!(percentage.top() >= viewport.bottom());
        assert!(metadata.contains(&fit.center()));
        assert!(metadata.contains(&percentage.center()));
        cx.simulate_click(fit.center(), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(bounds(cx), before);

        assert_eq!(
            transcript.read_with(cx, |t, _| t.scroll.offset()),
            Point::default()
        );
    }

    #[gpui::test]
    fn inline_image_scroll_routing_and_edges(cx: &mut TestAppContext) {
        let (transcript, cx) = setup(cx);
        cx.run_until_parked();
        let anchor = cx.debug_bounds("inline-image-viewport").unwrap().center();
        pinch(cx, anchor, 1.0);
        let before = bounds(cx);
        wheel(cx, anchor, -15.0, -20.0, false);
        assert_near(
            bounds(cx).origin,
            before.origin + point(px(-15.0), px(-20.0)),
        );
        assert_eq!(bounds(cx).size, before.size);
        for delta in [-10000.0, -10000.0, 10000.0, 10000.0] {
            wheel(cx, anchor, delta, delta, false);
            assert_eq!(
                transcript.read_with(cx, |t, _| t.scroll.offset()),
                Point::default()
            );
        }
        let fit = cx.debug_bounds("inline-image-fit").unwrap();
        cx.simulate_click(fit.center(), Modifiers::default());
        cx.run_until_parked();
        wheel(cx, anchor, 0.0, -80.0, false);
        assert!(
            transcript.read_with(cx, |t, _| t.scroll.offset().y) < px(0.0),
            "ordinary fit scroll must reach transcript"
        );
    }

    #[gpui::test]
    fn inline_image_drag_round_trip_outside_release_and_expand(cx: &mut TestAppContext) {
        let (_, cx) = setup(cx);
        cx.run_until_parked();
        let viewport = cx.debug_bounds("inline-image-viewport").unwrap();
        let anchor = viewport.center();
        pinch(cx, anchor, 1.0);
        let before = bounds(cx);
        cx.simulate_event(MouseDownEvent {
            position: anchor,
            button: MouseButton::Left,
            ..Default::default()
        });
        cx.run_until_parked();
        let moved = anchor + point(px(30.0), px(20.0));
        cx.simulate_event(MouseMoveEvent {
            position: moved,
            pressed_button: Some(MouseButton::Left),
            ..Default::default()
        });
        cx.run_until_parked();
        assert_near(bounds(cx).origin, before.origin + point(px(30.0), px(20.0)));
        cx.simulate_event(MouseMoveEvent {
            position: anchor,
            pressed_button: Some(MouseButton::Left),
            ..Default::default()
        });
        cx.run_until_parked();
        cx.simulate_event(MouseUpEvent {
            position: anchor,
            button: MouseButton::Left,
            ..Default::default()
        });
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("inline-image-viewport").unwrap().size,
            viewport.size,
            "round-trip drag must not expand the image"
        );
        assert_near(bounds(cx).origin, before.origin);
        cx.simulate_event(MouseDownEvent {
            position: anchor,
            button: MouseButton::Left,
            ..Default::default()
        });
        cx.run_until_parked();
        let outside = viewport.bottom_right() + point(px(15.0), px(15.0));
        cx.simulate_event(MouseMoveEvent {
            position: outside,
            pressed_button: Some(MouseButton::Left),
            ..Default::default()
        });
        cx.run_until_parked();
        cx.simulate_event(MouseUpEvent {
            position: outside,
            button: MouseButton::Left,
            ..Default::default()
        });
        cx.run_until_parked();
        let released = bounds(cx);
        cx.simulate_event(MouseMoveEvent {
            position: anchor,
            ..Default::default()
        });
        cx.run_until_parked();
        assert_eq!(bounds(cx), released, "release outside ends capture");

        let fit = cx.debug_bounds("inline-image-fit").unwrap();
        cx.simulate_click(fit.center(), Modifiers::default());
        cx.run_until_parked();
        cx.simulate_click(anchor, Modifiers::default());
        cx.run_until_parked();

        assert_eq!(
            cx.debug_bounds("inline-image-viewport").unwrap().size.width,
            px(800.0)
        );
        assert!(cx.debug_bounds("inline-image-fit").is_some());
        assert!(cx.debug_bounds("inline-image-open").is_none());
        cx.simulate_click(anchor, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(bounds(cx).size, viewport.size);
    }

    #[gpui::test]
    fn inline_image_state_survives_render_but_not_image_replacement(cx: &mut TestAppContext) {
        let (transcript, cx) = setup(cx);
        cx.run_until_parked();
        let before = bounds(cx);
        pinch(cx, before.center(), 1.0);
        let zoomed = bounds(cx);
        transcript.update(cx, |t, cx| {
            t.revision += 1;
            cx.notify();
        });
        cx.run_until_parked();
        assert_eq!(bounds(cx), zoomed);
        transcript.update(cx, |t, cx| {
            t.image = crate::image_cache::encoded(ImageFormat::Svg,
                br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="red"/></svg>"#.to_vec());
            cx.notify();
        });
        cx.run_until_parked();
        assert_eq!(
            bounds(cx),
            cx.debug_bounds("inline-image-viewport").unwrap(),
            "replacement must start at fit using its own aspect ratio"
        );
    }
}
