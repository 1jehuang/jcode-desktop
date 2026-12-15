//! File selection and drops share the same inline media limits. Videos are
//! opaque model inputs, not images to decode or transcode for the composer.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{fs, io::Read, path::Path};

const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_VIDEO_BYTES: u64 = 16 * 1024 * 1024;

pub enum PromptFile {
    Path,
    Image {
        media_type: &'static str,
        bytes: Vec<u8>,
    },
    Video {
        media_type: &'static str,
        encoded: String,
    },
    RejectedVideo(&'static str),
}

fn media_type(path: &Path) -> Option<&'static str> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "gif" => "image/gif",
            "mp4" | "m4v" => "video/mp4",
            "mov" => "video/quicktime",
            "webm" => "video/webm",
            "mkv" => "video/x-matroska",
            "avi" => "video/x-msvideo",
            "mpeg" | "mpg" => "video/mpeg",
            "3gp" => "video/3gpp",
            "flv" => "video/x-flv",
            "wmv" => "video/x-ms-wmv",
            _ => return None,
        },
    )
}

/// Preserve the existing path fallback for unsupported files and failed images.
/// A rejected video should never look like it was sent to the model.
pub fn load(path: &Path) -> PromptFile {
    let Some(media_type) = media_type(path) else {
        return PromptFile::Path;
    };
    let video = media_type.starts_with("video/");
    let limit = if video {
        MAX_VIDEO_BYTES
    } else {
        MAX_IMAGE_BYTES
    };
    let unreadable = || {
        if video {
            PromptFile::RejectedVideo("Could not attach video. Choose a readable, non-empty file.")
        } else {
            PromptFile::Path
        }
    };
    let too_large = || {
        if video {
            PromptFile::RejectedVideo("Video not attached. The maximum size is 16 MiB.")
        } else {
            PromptFile::Path
        }
    };
    let Ok(metadata) = fs::metadata(path) else {
        return unreadable();
    };
    if !metadata.is_file() {
        return PromptFile::Path;
    }
    if metadata.len() > limit {
        return too_large();
    }
    // The file may still be recording. Bound the read even after checking its size.
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    if fs::File::open(path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .is_err()
        || bytes.is_empty()
    {
        return unreadable();
    }
    if bytes.len() as u64 > limit {
        return too_large();
    }
    if video {
        PromptFile::Video {
            media_type,
            encoded: STANDARD.encode(bytes),
        }
    } else {
        PromptFile::Image { media_type, bytes }
    }
}

/// Shared by queued-prompt labels and composer notices.
pub fn attachment_count<'a>(types: impl Iterator<Item = &'a str>) -> Option<String> {
    let (mut images, mut videos) = (0, 0);
    for mime in types {
        if mime.starts_with("video/") {
            videos += 1
        } else {
            images += 1
        }
    }
    Some(match (images, videos) {
        (0, 0) => return None,
        (1, 0) => "1 image".into(),
        (n, 0) => format!("{n} images"),
        (0, 1) => "1 video".into(),
        (0, n) => format!("{n} videos"),
        (i, v) => format!("{} attachments", i + v),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_video_containers_keep_their_mime_and_exact_bytes() {
        let dir = tempfile::tempdir().unwrap();
        for (extension, expected) in [
            ("MP4", "video/mp4"),
            ("m4v", "video/mp4"),
            ("MoV", "video/quicktime"),
            ("webm", "video/webm"),
            ("mkv", "video/x-matroska"),
            ("avi", "video/x-msvideo"),
            ("mpeg", "video/mpeg"),
            ("mpg", "video/mpeg"),
            ("3gp", "video/3gpp"),
            ("flv", "video/x-flv"),
            ("wmv", "video/x-ms-wmv"),
        ] {
            let path = dir.path().join(format!("clip.{extension}"));
            fs::write(&path, [251, 255, 0, 1]).unwrap();
            let PromptFile::Video {
                media_type,
                encoded,
            } = load(&path)
            else {
                panic!("{extension}")
            };
            assert_eq!(media_type, expected);
            assert_eq!(encoded, "+/8AAQ==");
        }
    }

    #[test]
    fn video_limit_counts_raw_bytes_and_rejects_empty_or_missing_videos() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recording.mp4");
        assert!(matches!(load(&path), PromptFile::RejectedVideo(_)));
        let file = fs::File::create(&path).unwrap();
        assert!(matches!(load(&path), PromptFile::RejectedVideo(_)));
        file.set_len(MAX_VIDEO_BYTES + 1).unwrap();
        assert!(
            matches!(load(&path), PromptFile::RejectedVideo(message) if message.contains("16 MiB"))
        );
        file.set_len(MAX_VIDEO_BYTES).unwrap();
        assert!(matches!(load(&path), PromptFile::Video { encoded, .. }
            if encoded.len() == base64::encoded_len(MAX_VIDEO_BYTES as usize, true).unwrap()));
    }

    #[test]
    fn only_small_images_attach_and_other_paths_stay_references() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shot.PNG");
        assert!(matches!(load(&path), PromptFile::Path));
        fs::write(&path, b"png").unwrap();
        assert!(matches!(
            load(&path),
            PromptFile::Image {
                media_type: "image/png",
                ..
            }
        ));
        fs::File::create(&path)
            .unwrap()
            .set_len(MAX_IMAGE_BYTES + 1)
            .unwrap();
        assert!(matches!(load(&path), PromptFile::Path));
        let folder = dir.path().join("folder.mov");
        fs::create_dir(&folder).unwrap();
        assert!(matches!(load(&folder), PromptFile::Path));
        assert!(matches!(load(Path::new("/tmp/file.md")), PromptFile::Path));
    }
}
