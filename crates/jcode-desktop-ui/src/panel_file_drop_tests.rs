use super::*;
use gpui::{ExternalPaths, FileDropEvent};

/// A real platform drop: files enter the window over the panel, then land.
#[gpui::test]
fn files_dropped_from_the_file_manager_attach_images_and_videos_and_reference_paths(
    cx: &mut gpui::TestAppContext,
) {
    cx.update(crate::input::bind_keys);
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("screenshot.png");
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(4, 3)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(&image, png.get_ref()).unwrap();
    let video = dir.path().join("screen recording.MOV");
    std::fs::write(&video, [251, 255, 0, 1]).unwrap();
    let notes = dir.path().join("design notes.md");
    std::fs::write(&notes, "# notes").unwrap();

    let (bridge, commands) = crate::harness::spawn_recording();
    let (panel, vcx) = cx.add_window_view(|_, cx| {
        let mut panel = Panel::new("drop-test".into(), None, None, bridge, cx);
        panel.history_loaded = true;
        panel
    });
    vcx.update(|window, cx| {
        Panel::connect_input(&panel, cx);
        let handle = panel.read(cx).input.read(cx).focus_handle.clone();
        window.focus(&handle, cx);
    });
    vcx.simulate_input("look at");
    vcx.run_until_parked();

    let target = vcx.debug_bounds("prompt-input").unwrap().center();
    // Typing first, then dragging a file in, is the common real sequence. It
    // used to leave the window in keyboard modality, which ignored the drop.
    vcx.simulate_event(FileDropEvent::Entered {
        position: target,
        paths: ExternalPaths(vec![video, image, notes.clone()].into()),
    });
    vcx.simulate_event(FileDropEvent::Pending { position: target });
    vcx.run_until_parked();
    let dragging = vcx.update(|_, cx| cx.has_active_drag());
    assert!(dragging, "the platform drag is active over the panel");
    vcx.simulate_event(FileDropEvent::Submit { position: target });
    vcx.run_until_parked();

    panel.read_with(vcx, |panel, cx| {
        let input = panel.input.read(cx).snapshot();
        assert_eq!(input.attachments.len(), 2);
        assert_eq!(input.attachments[0].media_type, "video/quicktime");
        assert_eq!(input.attachments[0].label, "screen recording.MOV");
        assert_eq!(input.attachments[1].media_type, "image/png");
        assert_eq!(input.attachments[1].label, "4×3");
        assert_eq!(
            input.content,
            format!("look at \"{}\" ", notes.display()),
            "other files are referenced by quoted path"
        );
    });
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let Command::Send {
        content, images, ..
    } = commands.try_recv().unwrap()
    else {
        panic!("expected prompt");
    };
    assert_eq!(content, format!("look at \"{}\"", notes.display()));
    assert_eq!(
        images,
        vec![
            ("video/quicktime".into(), "+/8AAQ==".into()),
            (
                "image/png".into(),
                base64::engine::general_purpose::STANDARD.encode(png.get_ref())
            ),
        ]
    );
    panel.read_with(vcx, |p, _| {
        assert_eq!(p.session_image_indices(), vec![2]);
        assert_eq!(p.selected_session_image_index(), Some(2));
    });
}

#[gpui::test]
fn picked_video_survives_draft_restore_and_queue_recall_without_an_image_preview(
    cx: &mut gpui::TestAppContext,
) {
    cx.update(crate::input::bind_keys);
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("demo.webm");
    std::fs::write(&video, [0x1a, 0x45, 0xdf, 0xa3]).unwrap();
    let (bridge, commands) = crate::harness::spawn_recording();
    let (panel, vcx) = cx.add_window_view(|_, cx| {
        let mut panel = Panel::new("picker-test".into(), None, None, bridge, cx);
        panel.history_loaded = true;
        panel.status = "running".into();
        panel
    });
    vcx.update(|_, cx| Panel::connect_input(&panel, cx));
    vcx.run_until_parked();
    let button = vcx.debug_bounds("attach-files").unwrap();
    assert!(vcx.debug_bounds("prompt-editor").unwrap().right() <= button.left());
    assert!(button.right() <= vcx.debug_bounds("voice-toggle").unwrap().left());
    vcx.simulate_click(button.center(), gpui::Modifiers::default());
    vcx.simulate_path_prompt_response(|options| {
        assert!(options.files && options.multiple && !options.directories);
        Some(vec![video.clone()])
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("video-attachment").is_some());
    assert!(vcx.debug_bounds("paste-image-preview").is_none());
    std::fs::remove_file(video).unwrap();
    let input = panel.read_with(vcx, |p, _| p.input.clone());
    input.update(vcx, |input, cx| {
        let draft = input.snapshot();
        assert!(draft.content.is_empty());
        assert_eq!(draft.attachments[0].label, "demo.webm");
        input.restore(draft.clone(), cx);
        assert_eq!(input.snapshot(), draft);
    });
    vcx.simulate_keystrokes("ctrl-enter");
    vcx.run_until_parked();
    assert!(commands.try_recv().is_err());
    let recall = vcx.debug_bounds("recall-queued-prompt-0").unwrap();
    vcx.simulate_click(recall.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("video-attachment").is_some());
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let Command::Send {
        content, images, ..
    } = commands.try_recv().unwrap()
    else {
        panic!("expected recalled video");
    };
    assert_eq!(content, "[video]");
    assert_eq!(images, [("video/webm".into(), "GkXfow==".into())]);
    assert!(vcx.debug_bounds("video-attachment").is_none());
    assert!(vcx.debug_bounds("transcript-video").is_some());
    assert!(vcx.debug_bounds("panel-images").is_none());
    panel.read_with(vcx, |p, _| {
        assert!(matches!(p.items.get(1), Some(Item::Image(item))
            if item.is_video() && item.preview.is_none() && item.data == "GkXfow=="));
    });
}
