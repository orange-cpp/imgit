//! Inline previews shared by the diff and file history views.

use std::io::Cursor;

use dear_imgui_rs::{MouseButton, MouseCursor, TextureId};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};
use imgit_app::Job;
use imgit_git::repository::DiffContent;
use imgit_git::{FileDiff, Revision};

use super::{css_text_y, toggle_button, toggle_width};
use crate::gfx::Textures;
use crate::theme::Color;
use crate::ui::{Cx, Rect, Vec2, vec2};

type Side<T> = Option<Result<T, &'static str>>;
const TOO_LARGE: &str = "Image too large to preview";
const INVALID: &str = "Cannot decode image";

pub(super) fn format(diff: &FileDiff) -> Option<ImageFormat> {
    if diff.old_content.is_none() && diff.new_content.is_none() {
        return None;
    }
    ImageFormat::from_path(&diff.path)
        .ok()
        .filter(ImageFormat::reading_enabled)
}

struct Decoded {
    pixels: RgbaImage,
    bytes: usize,
    transparent: bool,
}

fn decode(source: DiffContent, format: ImageFormat) -> Result<Decoded, &'static str> {
    let bytes = source
        .read(64 * 1024 * 1024)
        .map_err(|_| "Cannot read image")?
        .ok_or(TOO_LARGE)?;
    // Prefer the actual signature. TGA and some other formats need the extension as a hint.
    let mut reader = ImageReader::with_format(Cursor::new(&bytes), format)
        .with_guessed_format()
        .map_err(|_| INVALID)?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(192 * 1024 * 1024);
    reader.limits(limits);
    let error = |e| match e {
        image::ImageError::Limits(_) => TOO_LARGE,
        _ => INVALID,
    };
    let mut decoder = reader.into_decoder().map_err(error)?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 {
        return Err(INVALID);
    }
    if u64::from(w) * u64::from(h) > 32 * 1024 * 1024 || decoder.total_bytes() > 192 * 1024 * 1024 {
        return Err(TOO_LARGE);
    }
    let orientation = decoder.orientation().ok();
    let mut image = DynamicImage::from_decoder(decoder).map_err(error)?;
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    let has_alpha = image.color().has_alpha();
    let pixels = image.into_rgba8();
    let transparent = has_alpha && pixels.pixels().any(|pixel| pixel[3] < 255);
    Ok(Decoded {
        pixels,
        bytes: bytes.len(),
        transparent,
    })
}

struct Picture {
    texture: TextureId,
    size: Vec2,
    info: String,
    transparent: bool,
    zoom: Option<f32>,
    pan: Vec2,
}

impl Picture {
    fn upload(textures: &mut dyn Textures, image: Decoded) -> Result<Self, &'static str> {
        let (w, h) = image.pixels.dimensions();
        let texture = textures
            .create_texture(w, h, &image.pixels)
            .map_err(|_| "Cannot display image")?;
        Ok(Self {
            texture,
            size: vec2(w as f32, h as f32),
            info: format!("{w} × {h}    {:.1} KiB", image.bytes as f32 / 1024.0),
            transparent: image.transparent,
            zoom: None,
            pan: Vec2::ZERO,
        })
    }
}

/// Only the visible editor needs textures. Keep at most one decode in flight when rapidly
/// navigating revisions and discard a stale result before uploading anything to the GPU.
#[derive(Default)]
pub(crate) struct Preview {
    job: Job<(Revision, [Side<Decoded>; 2])>,
    revision: Option<Revision>,
    sides: [Side<Picture>; 2],
    visible: bool,
}

impl Preview {
    pub(crate) fn busy(&self) -> bool {
        self.visible && self.job.is_running()
    }

    pub(crate) fn clear(&mut self, textures: &mut dyn Textures) {
        for picture in std::mem::take(&mut self.sides)
            .into_iter()
            .flatten()
            .flatten()
        {
            textures.destroy_texture(picture.texture);
        }
        self.revision = None;
    }

    pub(crate) fn begin_frame(&mut self, textures: &mut dyn Textures) {
        if !self.visible {
            self.clear(textures);
            self.job.cancel();
        }
        self.visible = false;
    }

    fn load(
        &mut self,
        textures: &mut dyn Textures,
        diff: &FileDiff,
        revision: Revision,
        format: ImageFormat,
    ) {
        self.visible = true;
        if self.revision == Some(revision) {
            return;
        }
        self.clear(textures);
        if let Some((loaded, sides)) = self.job.poll()
            && loaded == revision
        {
            self.revision = Some(loaded);
            self.sides = sides.map(|side| {
                side.map(|result| result.and_then(|image| Picture::upload(textures, image)))
            });
        } else if !self.job.is_running() {
            let sources = [diff.old_content.clone(), diff.new_content.clone()];
            self.job = Job::spawn(move || {
                (
                    revision,
                    sources.map(|side| side.map(|source| decode(source, format))),
                )
            });
        }
    }
}

/// Return false for a text file with an image extension (e.g. a Git LFS pointer).
pub(super) fn draw(cx: &mut Cx<'_>, diff: &FileDiff, area: Rect, file_view: bool) -> bool {
    let (Some(revision), Some(format)) = (diff.revision, format(diff)) else {
        return false;
    };
    let preview = &mut cx.state.diff_editors.preview;
    preview.load(cx.shell.textures, diff, revision, format);
    if preview.busy() {
        cx.keep_animating();
        centered(cx, area, "Loading image...");
        return true;
    }
    let has_image = preview.sides.iter().any(|side| matches!(side, Some(Ok(_))));
    if !diff.hunks.is_empty() && !has_image {
        return false;
    }
    let mut sides = std::mem::take(&mut preview.sides);
    let bottom = area.max.y - cx.px(30.0);
    if has_image && area.width() > cx.px(330.0) && area.height() > cx.px(72.0) {
        centered(
            cx,
            Rect::new(vec2(area.min.x, bottom), area.max),
            "Scroll to zoom    ·    Drag to pan    ·    Double-click to fit",
        );
    }
    let area = Rect::new(area.min, vec2(area.max.x, bottom));
    let [old, new] = &mut sides;
    match (old, new) {
        (Some(before), Some(after)) if !file_view => {
            let mid = area.center().x.floor();
            pane(
                cx,
                Rect::new(area.min, vec2(mid, area.max.y)),
                "Before",
                before,
            );
            pane(
                cx,
                Rect::new(vec2(mid + 1.0, area.min.y), area.max),
                "After",
                after,
            );
            cx.window_draw_list().add_rect_filled(
                vec2(mid, area.min.y),
                vec2(mid + 1.0, area.max.y),
                cx.palette.section_border,
                0.0,
            );
        }
        (_, Some(image)) => pane(cx, area, if file_view { "Image" } else { "Added" }, image),
        (Some(image), None) => pane(cx, area, "Deleted", image),
        _ => {}
    }
    cx.state.diff_editors.preview.sides = sides;
    true
}

fn centered(cx: &Cx<'_>, area: Rect, text: &str) {
    let pos = (area.center() - cx.text_size(cx.fonts.regular, 12.0, text) / 2.0).round();
    cx.draw_text(
        cx.window_draw_list(),
        cx.fonts.regular,
        12.0,
        pos,
        cx.palette.text_secondary,
        text,
    );
}

fn pane(cx: &mut Cx<'_>, area: Rect, label: &str, side: &mut Result<Picture, &'static str>) {
    if area.width() < cx.px(22.0) || area.height() < cx.px(42.0) {
        return;
    }
    let ui = cx.ui;
    let _id = ui.push_id(label);
    let draw = cx.window_draw_list();
    draw.with_clip_rect(area.min, area.max, true, || {
        let p = cx.palette;
        let pos = area.min + vec2(cx.px(10.0), cx.px(3.0));
        let y = css_text_y(cx, 12.0, pos.y, false);
        let tone = match label {
            "Before" | "Deleted" => p.red,
            "After" | "Added" => p.green,
            _ => p.text_normal,
        };
        cx.draw_text(draw, cx.fonts.regular, 12.0, vec2(pos.x, y), tone, label);
        let picture = match side {
            Ok(picture) => picture,
            Err(error) => return centered(cx, area, error),
        };
        let canvas = Rect::new(
            area.min + vec2(cx.px(10.0), cx.px(36.0)),
            area.max - vec2(cx.px(10.0), 0.0),
        );
        let fit = (canvas.width() / picture.size.x)
            .min(canvas.height() / picture.size.y)
            .min(1.0);
        let right = area.max.x - cx.px(10.0);
        let actual_x = right - toggle_width(cx, Some("1:1"), None);
        let fit_x = actual_x - toggle_width(cx, Some("Fit"), None);
        if fit_x > pos.x + cx.px(64.0) {
            if toggle_button(
                cx,
                "##fit",
                Some("Fit"),
                None,
                vec2(fit_x, area.min.y),
                picture.zoom.is_none(),
                Some("Fit to pane"),
            ) {
                picture.zoom = None;
                picture.pan = Vec2::ZERO;
            }
            if toggle_button(
                cx,
                "##actual",
                Some("1:1"),
                None,
                vec2(actual_x, area.min.y),
                picture.zoom == Some(1.0),
                Some("Actual pixels"),
            ) {
                picture.zoom = Some(1.0);
                picture.pan = Vec2::ZERO;
            }
        }
        cx.set_cursor(canvas.min);
        ui.invisible_button("##image", canvas.size());
        let mut zoom = picture.zoom.unwrap_or(fit);
        if ui.is_item_hovered() {
            let wheel = ui.io().mouse_wheel();
            if ui.is_mouse_double_clicked(MouseButton::Left) {
                picture.zoom = None;
                zoom = fit;
            } else if wheel != 0.0 {
                let next = (zoom * 1.2_f32.powf(wheel)).clamp(fit, 64.0);
                let anchor = cx.mouse_pos() - canvas.center();
                picture.pan = anchor + (picture.pan - anchor) * (next / zoom);
                picture.zoom = (next > fit).then_some(next);
                zoom = next;
            }
        }
        if ui.is_item_active() {
            picture.pan += Vec2::from(ui.io().mouse_delta());
        }
        let size = (picture.size * zoom).round().max(Vec2::splat(1.0));
        let bound = ((size - canvas.size()) / 2.0).max(Vec2::ZERO);
        picture.pan = picture.pan.max(-bound).min(bound);
        if bound != Vec2::ZERO && (ui.is_item_hovered() || ui.is_item_active()) {
            ui.set_mouse_cursor(Some(MouseCursor::Hand));
        }
        let min = (canvas.center() + picture.pan - size / 2.0).round();
        draw.with_clip_rect(canvas.min, canvas.max, true, || {
            if picture.transparent {
                checkerboard(
                    cx,
                    Rect::new(min.max(canvas.min), (min + size).min(canvas.max)),
                );
            }
            draw.add_image(
                picture.texture,
                min,
                min + size,
                Vec2::ZERO,
                Vec2::splat(1.0),
                Color::WHITE,
            );
        });
        let info_x = pos.x + cx.text_size(cx.fonts.regular, 12.0, label).x + cx.px(14.0);
        let info = format!("{}    {:.0}%", picture.info, zoom * 100.0);
        if fit_x > info_x + cx.px(15.0) {
            cx.draw_text_ellipsis(
                draw,
                cx.fonts.regular,
                12.0,
                vec2(info_x, y),
                fit_x - info_x - cx.px(8.0),
                p.text_secondary,
                &info,
            );
        }
    });
}

fn checkerboard(cx: &Cx<'_>, area: Rect) {
    let draw = cx.window_draw_list();
    let step = cx.px(12.0).max(1.0);
    draw.add_rect_filled(area.min, area.max, cx.palette.panel_bg1, 0.0);
    for row in 0..(area.height() / step).ceil() as usize {
        for col in ((row % 2)..(area.width() / step).ceil() as usize).step_by(2) {
            let pos = area.min + vec2(col as f32, row as f32) * step;
            draw.add_rect_filled(
                pos,
                (pos + Vec2::splat(step)).min(area.max),
                cx.palette.ink(0.12),
                0.0,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::test_frame::TestFrames;
    use imgit_git::Repository;
    use std::time::{Duration, Instant};

    fn workdir_diff(repo: &Repository, name: &str) -> FileDiff {
        repo.workdir_file_diff(name, false, Default::default())
            .unwrap()
    }

    #[test]
    fn preview_decodes_common_formats_and_rejects_bad_or_oversized_images() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path()).unwrap();
        for ext in [
            "JPG", "jpeg", "png", "bmp", "ico", "webp", "gif", "tiff", "tga", "qoi", "ppm",
        ] {
            let name = format!("sample.{ext}");
            // PNG entries in ICO use 32-bit RGBA.
            let sample = if ext == "ico" {
                DynamicImage::new_rgba8(16, 16)
            } else {
                DynamicImage::new_rgb8(16, 16)
            };
            sample.save(dir.path().join(&name)).unwrap();
            let diff = workdir_diff(&repo, &name);
            let format = format(&diff).unwrap();
            let decoded = decode(diff.new_content.unwrap(), format).expect(ext);
            assert_eq!(decoded.pixels.dimensions(), (16, 16));
        }
        std::fs::write(dir.path().join("broken.png"), b"broken\0").unwrap();
        let bad = workdir_diff(&repo, "broken.png").new_content.unwrap();
        assert!(matches!(decode(bad, ImageFormat::Png), Err(INVALID)));
        DynamicImage::new_rgb8(8193, 1)
            .save(dir.path().join("large.png"))
            .unwrap();
        let large = workdir_diff(&repo, "large.png").new_content.unwrap();
        assert!(matches!(decode(large, ImageFormat::Png), Err(TOO_LARGE)));
        std::fs::write(dir.path().join("binary.dat"), b"binary\0").unwrap();
        assert!(format(&workdir_diff(&repo, "binary.dat")).is_none());
    }

    #[test]
    fn preview_uploads_both_versions_once_and_resets_on_navigation() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path()).unwrap();
        let path = dir.path().join("icon.png");
        let before = RgbaImage::from_pixel(16, 16, image::Rgba([1, 2, 3, 100]));
        let after = RgbaImage::from_pixel(16, 16, image::Rgba([4, 5, 6, 255]));
        before.save(&path).unwrap();
        repo.stage(&["icon.png"]).unwrap();
        after.save(&path).unwrap();
        let diff = workdir_diff(&repo, "icon.png");
        let mut frames = TestFrames::new();
        let area = Rect::new(vec2(20.0, 30.0), vec2(860.0, 610.0));
        let render = |cx: &mut Cx<'_>| assert!(draw(cx, &diff, area, false));
        let deadline = Instant::now() + Duration::from_secs(5);
        while frames.uploads().is_empty() {
            frames.draw(render);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        frames.move_mouse([640.0, 320.0]);
        frames.draw(render);
        frames.scroll_vertical(2.0);
        frames.draw(|cx| {
            render(cx);
            let [Some(Ok(old)), Some(Ok(new))] = &cx.state.diff_editors.preview.sides else {
                panic!("expected both sides");
            };
            assert!(old.transparent && !new.transparent);
            assert_eq!(old.zoom, None);
            assert!(new.zoom.unwrap() > 1.0);
        });
        frames.draw(|cx| assert!(draw(cx, &diff, area, true)));
        assert_eq!(frames.uploads(), &[before.into_raw(), after.into_raw()]);
        std::fs::remove_file(path).unwrap();
        let deleted = workdir_diff(&repo, "icon.png");
        frames.draw(|cx| {
            assert!(draw(cx, &deleted, area, false));
            assert!(
                cx.state
                    .diff_editors
                    .preview
                    .sides
                    .iter()
                    .all(Option::is_none)
            );
        });
        frames.draw(|_| {});
        frames.draw(|cx| assert!(!cx.state.diff_editors.preview.job.is_running()));
    }
}
