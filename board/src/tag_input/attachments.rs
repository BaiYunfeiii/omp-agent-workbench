use super::*;
use crate::{AMBER, MUTED, TEAL, column, media, row, text};
use ::image::{DynamicImage, GenericImageView, ImageDecoder};
use std::{
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

const LARGE: &str = "图片过大，请裁剪后再试。";
const BAD: &str = "图片无法读取，请重新截图或选择其他图片。";
const STORE: &str = "图片未能加密保存，请检查本机存储权限和空间。";
const FULL: &str = "每次最多添加 4 张图片。";
const SOURCE_MAX: usize = 24 * 1024 * 1024;
struct Picture {
    id: String,
    image: Option<Arc<Image>>,
}
pub(super) struct Attachments {
    instance: String,
    editor: uuid::Uuid,
    removed: std::cell::RefCell<Vec<String>>,
    photos: Vec<Picture>,
    expanded: Option<usize>,
    error: Option<&'static str>,
    importing: bool,
}
enum Source {
    Encoded(Vec<u8>),
    Dib(Vec<u8>),
    File(PathBuf),
}

fn picture_file(file: &Path) -> bool {
    matches!(
        file.extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif"
    ) && !file.is_dir()
}

// Preserve the order of paths, including spaces and Chinese names. No @
// expansion, shell evaluation or reading data from non-image files.
fn paths(files: &[PathBuf]) -> (Vec<PathBuf>, String) {
    let (pictures, other): (Vec<_>, Vec<_>) = files.iter().cloned().partition(|p| picture_file(p));
    let lines = other
        .into_iter()
        .map(|p| format!("\"{}\"", p.display()))
        .collect::<Vec<_>>()
        .join("\n");
    (pictures, lines)
}

fn normalize(source: Source) -> Result<Vec<u8>, &'static str> {
    let mut bytes = Vec::new();
    let dib = matches!(source, Source::Dib(_));
    match source {
        Source::File(p) => {
            let file = fs::File::open(p).map_err(|_| BAD)?;
            if !file.metadata().is_ok_and(|m| m.is_file()) {
                return Err(BAD);
            }
            file.take(SOURCE_MAX as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| BAD)?;
        }
        Source::Encoded(b) | Source::Dib(b) => bytes = b,
    };
    if bytes.len() > SOURCE_MAX {
        return Err(LARGE);
    }
    let mut decoder: Box<dyn ImageDecoder> = if dib {
        Box::new(
            ::image::codecs::bmp::BmpDecoder::new_without_file_header(Cursor::new(bytes))
                .map_err(|_| BAD)?,
        )
    } else {
        let mut reader = ::image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|_| BAD)?;
        if !matches!(
            reader.format(),
            Some(
                ::image::ImageFormat::Png
                    | ::image::ImageFormat::Jpeg
                    | ::image::ImageFormat::WebP
                    | ::image::ImageFormat::Bmp
                    | ::image::ImageFormat::Gif
            )
        ) {
            return Err(BAD);
        }
        let mut limits = ::image::Limits::default();
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        Box::new(reader.into_decoder().map_err(|_| BAD)?)
    };
    let (w, h) = decoder.dimensions();
    if w == 0
        || h == 0
        || w.max(h) > 16384
        || w as u64 * h as u64 > 32_000_000
        || decoder.total_bytes() > 128 * 1024 * 1024
    {
        return Err(LARGE);
    }
    let rotation = decoder.orientation().ok();
    let mut frame = DynamicImage::from_decoder(decoder).map_err(|_| BAD)?;
    if let Some(orientation) = rotation {
        frame.apply_orientation(orientation);
    }
    // Bound both the rendered bitmap and the message on the loopback link.
    // Re-encoding also strips source metadata, paths and animation.
    for max in [2560, 1920, 1280, 960] {
        if frame.width().max(frame.height()) > max {
            frame = frame.thumbnail(max, max)
        }
        let mut output = Vec::new();
        let (w, h) = frame.dimensions();
        let rgba = frame.to_rgba8();
        use ::image::ImageEncoder;
        ::image::codecs::png::PngEncoder::new(&mut output)
            .write_image(rgba.as_raw(), w, h, ::image::ExtendedColorType::Rgba8)
            .map_err(|_| BAD)?;
        if output.len() <= media::BYTES {
            return Ok(output);
        }
    }
    Err(LARGE)
}

fn store(instance: &str, source: Source) -> Result<(String, Vec<u8>), &'static str> {
    let bytes = normalize(source)?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let path = media::path(instance, &id)?;
    let encrypted = media::protect(&bytes, true, &media::entropy(instance, &id))?;
    fs::create_dir_all(path.parent().ok_or(STORE)?).map_err(|_| STORE)?;
    let mut file = fs::File::create_new(&path).map_err(|_| STORE)?;
    if file
        .write_all(&encrypted)
        .and_then(|_| file.sync_all())
        .is_err()
    {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(STORE);
    }
    Ok((id, bytes))
}

#[cfg(windows)]
fn clipboard_bitmap() -> Option<Source> {
    use windows_sys::Win32::System::{
        DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    };
    // GPUI handles named PNG/JFIF formats. Some Windows capture programs
    // offer only CF_DIB or CF_DIBV5 (a bitmap without the 14-byte header).
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let result = [17, 8].into_iter().find_map(|format| {
            let h = GetClipboardData(format);
            if h.is_null() {
                return None;
            }
            let n = GlobalSize(h);
            if n > SOURCE_MAX {
                return Some(Source::Dib(vec![]));
            }
            let data = GlobalLock(h);
            if data.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(data.cast::<u8>(), n).to_vec();
            GlobalUnlock(h);
            Some(Source::Dib(bytes))
        });
        CloseClipboard();
        result
    }
}
#[cfg(not(windows))]
fn clipboard_bitmap() -> Option<Source> {
    None
}

fn preview(bytes: Vec<u8>) -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::Png, bytes))
}

#[cfg(test)]
mod tests {
    use super::{Cursor, DynamicImage, GenericImageView, Source, fs, media, normalize, paths};

    #[test]
    fn mixed_drop_uses_only_paths_for_documents_and_directories() {
        let dir = std::env::temp_dir().join(format!("目录 {}.png", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let name = dir.join("合同 示例.docx");
        let pic = dir.join("配图.JpG");
        let doc = dir.join("附件.pdf");
        let (pictures, insert) = paths(&[name.clone(), pic.clone(), dir.clone(), doc.clone()]);
        assert_eq!(pictures, [pic]);
        assert_eq!(
            insert,
            format!(
                "\"{}\"\n\"{}\"\n\"{}\"",
                name.display(),
                dir.display(),
                doc.display()
            )
        );
        fs::remove_dir(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "Dedicated GPUI process with an isolated LOCALAPPDATA directory"]
    fn editor_paste_then_drop() {
        use super::TagInput;
        use gpui::{AppContext, Application, ClipboardItem, Timer};
        use std::time::Duration;
        // Exercise GPUI's actual input and background import without touching
        // the interactive user's clipboard, keyboard state, or Explorer.
        let dir = std::path::PathBuf::from(std::env::var_os("OMP_IMAGE_TEST").unwrap());
        assert_eq!(
            dir,
            std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
        );
        let instance = uuid::Uuid::new_v4().simple().to_string();
        let pic = dir.join("蓝色图.jpg");
        let doc = dir.join("说明 文件.pdf");
        DynamicImage::new_rgb8(73, 41).save(&pic).unwrap();
        let mut png = Cursor::new(vec![]);
        DynamicImage::new_rgb8(29, 59)
            .write_to(&mut png, ::image::ImageFormat::Png)
            .unwrap();
        let item = ClipboardItem::new_image(&super::preview(png.into_inner()));
        let check = dir.join("checked");
        Application::new().run(move |app| {
            let editor = app.new(|cx| TagInput::editor(cx, "task", 4));
            editor.update(app, |v, cx| {
                v.resume_text("前后".into(), cx);
                v.move_to("前".len(), false);
                v.task_images(&instance, &[], cx);
                assert!(v.paste_picture(Some(&item), cx));
            });
            app.spawn(async move |cx| {
                for phase in 0..2 {
                    for _ in 0..100 {
                        Timer::after(Duration::from_millis(30)).await;
                        if cx.update(|app| editor.read(app).images_ready()).unwrap() {
                            break;
                        }
                    }
                    editor
                        .update(cx, |v, cx| {
                            assert_eq!(v.image_ids().len(), phase + 1);
                            if phase == 0 {
                                v.insert_files(&[doc.clone(), pic.clone(), dir.clone()], cx)
                            } else {
                                assert_eq!(
                                    v.value().unwrap(),
                                    format!("前\n\"{}\"\n\"{}\"\n后", doc.display(), dir.display())
                                );
                                let ids = v.image_ids();
                                fs::remove_file(&pic).unwrap();
                                for (id, size) in ids.iter().zip([(29, 59), (73, 41)]) {
                                    let bytes = media::load(&instance, id).unwrap();
                                    assert_eq!(
                                        ::image::load_from_memory(&bytes).unwrap().dimensions(),
                                        size
                                    );
                                }
                                fs::write(dir.join("checked"), "ok").unwrap();
                            }
                        })
                        .unwrap();
                }
                cx.update(|app| app.quit()).unwrap();
            })
            .detach();
        });
        assert!(check.is_file());
    }

    #[test]
    fn bitmap_only_clipboard_and_png_use_the_same_pixels() {
        let image = DynamicImage::ImageRgb8(::image::RgbImage::from_pixel(
            96,
            72,
            ::image::Rgb([171, 42, 65]),
        ));
        let mut bmp = Cursor::new(vec![]);
        image.write_to(&mut bmp, ::image::ImageFormat::Bmp).unwrap();
        let png = normalize(Source::Dib(bmp.into_inner()[14..].to_vec())).unwrap();
        assert_eq!(png, normalize(Source::Encoded(png.clone())).unwrap());
        let decoded = ::image::load_from_memory(&png).unwrap();
        assert_eq!(decoded.dimensions(), (96, 72));
        assert_eq!(decoded.get_pixel(50, 30).0, [171, 42, 65, 255]);
        assert!(normalize(Source::Encoded(b"fake.png".to_vec())).is_err());
        assert!(normalize(Source::Dib(vec![])).is_err());
    }

    #[test]
    fn large_frames_are_resized_and_untrusted_paths_are_rejected() {
        let mut data = Cursor::new(vec![]);
        DynamicImage::new_rgb8(3840, 2160)
            .write_to(&mut data, ::image::ImageFormat::Png)
            .unwrap();
        let png = normalize(Source::Encoded(data.into_inner())).unwrap();
        assert_eq!(
            ::image::load_from_memory(&png).unwrap().dimensions(),
            (2560, 1440)
        );
        assert!(media::path(&"a".repeat(32), "../f").is_err());
        assert!(media::path("X:", &"a".repeat(32)).is_err());
    }

    #[test]
    #[cfg(windows)]
    fn snapshots_are_encrypted_and_bound_to_their_own_identity() {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let mut bytes = Cursor::new(vec![]);
        DynamicImage::new_rgb8(32, 16)
            .write_to(&mut bytes, ::image::ImageFormat::Png)
            .unwrap();
        let png = bytes.into_inner();
        let protected = media::protect(&png, true, &media::entropy(&id, "one")).unwrap();
        assert!(!protected.windows(png.len()).any(|w| w == png));
        assert_eq!(
            media::protect(&protected, false, &media::entropy(&id, "one")).unwrap(),
            png
        );
        assert!(media::protect(&protected, false, &media::entropy(&id, "two")).is_err());
    }
}

impl TagInput {
    pub fn task_images(&mut self, instance: &str, ids: &[String], cx: &mut Context<Self>) {
        self.attachments = Some(Attachments {
            instance: instance.to_owned(),
            editor: uuid::Uuid::new_v4(),
            removed: Default::default(),
            expanded: None,
            importing: false,
            error: None,
            photos: ids
                .iter()
                .map(|id| Picture {
                    id: id.clone(),
                    image: media::load(instance, id).ok().map(preview),
                })
                .collect(),
        });
        cx.notify()
    }
    pub fn image_ids(&self) -> Vec<String> {
        self.attachments
            .as_ref()
            .map(|a| a.photos.iter().map(|p| p.id.clone()).collect())
            .unwrap_or_default()
    }
    // Called after the updated draft has been atomically saved. Another
    // window losing a draft-generation race must not delete the winner's file.
    pub fn remove_saved_images(&self) {
        if let Some(a) = &self.attachments {
            a.removed.borrow_mut().retain(|id| {
                media::path(&a.instance, id).is_ok_and(|p| {
                    fs::remove_file(p).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound)
                })
            });
        }
    }
    pub fn images_ready(&self) -> bool {
        self.attachments
            .as_ref()
            .is_none_or(|a| !a.importing && a.photos.iter().all(|p| p.image.is_some()))
    }
    pub fn importing(&self) -> bool {
        self.attachments.as_ref().is_some_and(|a| a.importing)
    }

    pub(super) fn paste_picture(
        &mut self,
        item: Option<&ClipboardItem>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.attachments.is_none() {
            return false;
        }
        let encoded = item.and_then(|i| {
            i.entries().iter().find_map(|entry| match entry {
                ClipboardEntry::Image(pic) => Some(Source::Encoded(pic.bytes().to_vec())),
                _ => None,
            })
        });
        if let Some(src) = encoded.or_else(|| {
            if item.and_then(|i| i.text()).is_none() {
                clipboard_bitmap()
            } else {
                None
            }
        }) {
            self.import(vec![src], cx);
            return true;
        }
        false
    }

    pub(super) fn drop_files(
        &mut self,
        files: &ExternalPaths,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.marked.is_some() || self.attachments.is_none() {
            return;
        }
        self.focus(w);
        self.insert_files(files.paths(), cx);
    }
    fn insert_files(&mut self, files: &[PathBuf], cx: &mut Context<Self>) {
        let (photos, lines) = paths(files);
        if !lines.is_empty() {
            let at = self.range();
            let prefix = if at.start > 0 && !self.value[..at.start].ends_with(char::is_whitespace) {
                "\n"
            } else {
                ""
            };
            let suffix = if at.end < self.value.len()
                && !self.value[at.end..].starts_with(char::is_whitespace)
            {
                "\n"
            } else {
                ""
            };
            self.replace(at, &format!("{prefix}{lines}{suffix}"));
        }
        if !photos.is_empty() {
            self.import(photos.into_iter().map(Source::File).collect(), cx)
        }
        cx.notify();
    }
    fn import(&mut self, sources: Vec<Source>, cx: &mut Context<Self>) {
        let Some(a) = self.attachments.as_mut() else {
            return;
        };
        if a.importing || a.photos.len() + sources.len() > media::LIMIT {
            a.error = Some(if a.importing {
                "正在添加图片，请稍后再试。"
            } else {
                FULL
            });
            cx.notify();
            return;
        }
        let instance = a.instance.clone();
        let origin = a.editor;
        a.error = None;
        a.importing = true;
        let work = cx.background_executor().spawn(async move {
            sources
                .into_iter()
                .map(|input| store(&instance, input))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let results = work.await;
            let _ = this.update(cx, |editor, cx| {
                let Some(a) = editor
                    .attachments
                    .as_mut()
                    .filter(|a| a.importing && a.editor == origin)
                else {
                    return;
                };
                a.importing = false;
                for result in results {
                    match result {
                        Ok((id, data)) => a.photos.push(Picture {
                            id,
                            image: Some(preview(data)),
                        }),
                        Err(reason) => a.error = Some(reason),
                    }
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }

    pub(super) fn picture_strip(&self, cx: &mut Context<Self>) -> Div {
        let mut view = column().gap(px(5.)).w_full();
        let Some(a) = self.attachments.as_ref() else {
            return view;
        };
        if !a.photos.is_empty() {
            let mut strip = row().mt(px(7.)).gap(px(7.));
            for (i, p) in a.photos.iter().enumerate() {
                let thumb = div()
                    .id(("picture", i))
                    .rounded(px(6.))
                    .bg(rgb(0xf3f6f7))
                    .border_1()
                    .border_color(rgb(if a.expanded == Some(i) {
                        TEAL
                    } else {
                        0xdce4e7
                    }))
                    .w(px(60.))
                    .h(px(46.))
                    .overflow_hidden()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when_some(p.image.clone(), |d, image| {
                        d.child(img(image).size_full().object_fit(ObjectFit::Contain))
                    })
                    .when(p.image.is_none(), |d| d.child(text("失效", 12., AMBER)))
                    .on_click(cx.listener(move |e, _, _, cx| {
                        if let Some(a) = &mut e.attachments {
                            a.expanded = (a.expanded != Some(i)).then_some(i);
                            cx.notify();
                        }
                    }));
                let remove = div()
                    .id(("remove-image", i))
                    .cursor_pointer()
                    .px(px(4.))
                    .py(px(5.))
                    .child(text("×", 17., MUTED))
                    .hover(|d| d.bg(rgb(0xfbe7e2)))
                    .on_click(cx.listener(move |e, _, _, cx| {
                        if let Some(a) = &mut e.attachments
                            && i < a.photos.len()
                        {
                            a.removed.borrow_mut().push(a.photos.remove(i).id);
                            a.expanded = None;
                            a.error = None;
                            cx.notify();
                        }
                    }));
                strip = strip.child(row().child(thumb).child(remove));
            }
            view = view.child(strip);
        }
        if let Some(i) = a.expanded
            && let Some(image) = a.photos.get(i).and_then(|p| p.image.clone())
        {
            view = view.child(
                div()
                    .id("expanded-image")
                    .w_full()
                    .h(px(210.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .bg(rgb(0xf2f5f6))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .child(
                        img(image)
                            .w_full()
                            .h(px(210.))
                            .object_fit(ObjectFit::Contain),
                    )
                    .on_click(cx.listener(|e, _, _, cx| {
                        if let Some(a) = &mut e.attachments {
                            a.expanded = None;
                            cx.notify();
                        }
                    })),
            );
        }
        if let Some(note) = a.error.or_else(|| {
            a.photos
                .iter()
                .any(|p| p.image.is_none())
                .then_some("图片已失效，请移除后重新粘贴。")
        }) {
            view = view.child(text(note, 13., AMBER));
        } else if a.importing {
            view = view.child(text("正在添加图片…", 13., MUTED))
        } else if !a.photos.is_empty() && self.value.trim().is_empty() {
            view = view.child(text("写一句希望 OMP 怎么处理图片。", 13., MUTED))
        }
        view
    }
}
