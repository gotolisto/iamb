//! Rich snippets in the service (task 3.8, ADR-0018, architecture §9): the clipboard content of
//! a `Paste`, built from the core's sanitised HTML and the attachments on disk.
//!
//! The engine's `Paste` action carries HTML whose images reference attachments as
//! `<img src="attachment:<sha256>" alt="…">` (exactly that form: `iamb_core::rich` writes it).
//! Before the injector runs, [`prepare_steps`] reads each attachment (checked against its hash,
//! `iamb_store::attachments::read_verified`) and builds what the clipboard carries:
//!
//! | Content | Clipboard |
//! | --- | --- |
//! | Text and formatting | the HTML as the core wrote it, and the plain-text version |
//! | An image (PNG, JPEG, GIF, WebP) | embedded in the HTML as a `data:` URI |
//! | An image that is all the content | the same, and the image file itself, offered as a file list like a lone media file (WhatsApp and Telegram paste from the file, not from the HTML) |
//! | A media file (PDF, MP4, MP3, WAV) among other content | its name (the alt text) in the HTML |
//! | A media file that is all the content | its name in the HTML and the file itself, offered as a file list (a copy named after the alt text in `run/paste/<sha256>/`, which the worker empties at start) |
//!
//! Each OS crate writes these flavours in its own formats (Windows: `CF_UNICODETEXT`, the HTML
//! format with its header of byte offsets, `CF_HDROP`; macOS: `public.utf8-plain-text`,
//! `public.html`, file URLs), marks them for clipboard history and puts the user's clipboard
//! back afterwards (architecture §8 rule 8).
//!
//! An attachment that is missing or damaged turns that `Paste` into typing its plain text
//! (`TypeText`), and the worker records the diagnostic `attachment_missing` for the snippet.

use std::path::{Path, PathBuf};
use std::str::FromStr;

use base64::Engine as _;
use iamb_core::model::{Id, Sha256};
use iamb_ipc::WireAttachment;
use iamb_platform::{ClipboardContent, InjectionStep};
use iamb_store::attachments;

/// The start of an attachment image in the core's HTML.
const IMG_START: &str = "<img src=\"attachment:";
/// Between the hash and the alt text.
const IMG_ALT: &str = "\" alt=\"";
/// The end of the tag.
const IMG_END: &str = "\">";

/// Makes the copy of a lone media file to offer (its hash, the file name, the bytes) and gives
/// its path.
pub type Offer<'a> = dyn FnMut(&Sha256, &str, &[u8]) -> Option<PathBuf> + 'a;

/// The directory under `run/` that holds the copies of media files offered as files.
pub const PASTE_DIR: &str = "paste";

/// One attachment image of the core's HTML.
struct ImageTag<'a> {
    /// Byte range of the whole tag in the HTML.
    range: std::ops::Range<usize>,
    sha: Sha256,
    /// The alt text, HTML-escaped as the core wrote it.
    alt: &'a str,
}

fn image_tags(html: &str) -> Vec<ImageTag<'_>> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(found) = html[from..].find(IMG_START) {
        let start = from + found;
        let after = start + IMG_START.len();
        let parsed = (|| {
            let hex = html.get(after..after + 64)?;
            let sha = Sha256::from_str(hex).ok()?;
            let rest = html.get(after + 64..)?.strip_prefix(IMG_ALT)?;
            let alt_len = rest.find(IMG_END)?;
            let alt = &rest[..alt_len];
            let end = after + 64 + IMG_ALT.len() + alt_len + IMG_END.len();
            Some(ImageTag {
                range: start..end,
                sha,
                alt,
            })
        })();
        match parsed {
            Some(tag) => {
                from = tag.range.end;
                out.push(tag);
            }
            None => from = after,
        }
    }
    out
}

fn unescape_html(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// The clipboard content for a `Paste` whose HTML may reference attachments (module docs).
/// `read` gives an attachment's checked bytes; `offer` makes the copy of a lone media file and
/// gives its path.
///
/// # Errors
///
/// The first attachment `read` cannot give.
pub fn resolve_content(
    content: &ClipboardContent,
    read: &mut dyn FnMut(&Sha256) -> Option<Vec<u8>>,
    offer: &mut Offer<'_>,
) -> Result<ClipboardContent, Sha256> {
    let Some(html) = &content.html else {
        return Ok(content.clone());
    };
    let tags = image_tags(html);
    if tags.is_empty() {
        return Ok(content.clone());
    }
    let lone = tags.len() == 1
        && html
            .strip_prefix("<p>")
            .and_then(|r| r.strip_suffix("</p>"))
            == Some(&html[tags[0].range.clone()]);
    let mut out = String::with_capacity(html.len());
    let mut files = content.files.clone();
    let mut at = 0;
    for tag in &tags {
        let bytes = read(&tag.sha).ok_or(tag.sha)?;
        out.push_str(&html[at..tag.range.start]);
        match attachments::sniff(&bytes) {
            Some(mime) if attachments::is_image(mime) => {
                // A lone image is also offered as a file: WhatsApp and Telegram paste an image
                // from a file, and ignore the HTML (Telegram pastes the alt text instead).
                if lone && let Some(ext) = attachments::image_extension_for(mime) {
                    let name = offered_name(&unescape_html(tag.alt), ext);
                    if let Some(path) = offer(&tag.sha, &name, &bytes) {
                        files.push(path);
                    }
                }
                out.push_str("<img src=\"data:");
                out.push_str(mime);
                out.push_str(";base64,");
                out.push_str(&base64::engine::general_purpose::STANDARD.encode(&bytes));
                out.push_str(IMG_ALT);
                out.push_str(tag.alt);
                out.push_str(IMG_END);
            }
            mime => {
                out.push_str(tag.alt);
                // Only an accepted media type is offered, and its name ends in that type's
                // extension, never in one the alt text chose (`offered_name`).
                if lone && let Some(ext) = mime.and_then(attachments::extension_for) {
                    let name = offered_name(&unescape_html(tag.alt), ext);
                    if let Some(path) = offer(&tag.sha, &name, &bytes) {
                        files.push(path);
                    }
                }
            }
        }
        at = tag.range.end;
    }
    out.push_str(&html[at..]);
    Ok(ClipboardContent {
        text: content.text.clone(),
        html: Some(out),
        files,
    })
}

/// The longest base name an offered file gets, in characters.
const MAX_OFFERED_STEM_CHARS: usize = 100;

/// The name a lone media file is offered under (the Phase 3 UI review's finding 7): a base name
/// made from its alt text, then `.` and `ext`, the extension of the type its bytes were sniffed
/// as. The alt text is the author's: from someone else's library (an import, a shared folder) it
/// could say `Invoice.cmd` over bytes that start like a PDF, and a file named so would run when
/// opened. So an extension the alt text ends with is dropped when it is `ext` itself, and
/// every character that is not a letter, a digit, a space, `-`, `_`, `(` or `)` becomes `_`
/// (dots and path separators included); the base is at most [`MAX_OFFERED_STEM_CHARS`]
/// characters, a Windows device name (`CON`, `COM1`, …) gets a `_`, and an empty base becomes
/// the type's kind ("document", "video", "audio").
fn offered_name(alt: &str, ext: &str) -> String {
    let alt = alt.trim();
    let stem = alt
        .len()
        .checked_sub(ext.len() + 1)
        .filter(|&at| {
            alt.is_char_boundary(at)
                && alt[at..].starts_with('.')
                && alt[at + 1..].eq_ignore_ascii_case(ext)
        })
        .map_or(alt, |at| &alt[..at]);
    let cleaned: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '(' | ')') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut base: String = cleaned
        .trim_matches(|c: char| c == '_' || c.is_whitespace())
        .chars()
        .take(MAX_OFFERED_STEM_CHARS)
        .collect();
    if base.is_empty() {
        base.push_str(match ext {
            "pdf" => "document",
            "png" | "jpg" | "gif" | "webp" => "image",
            "mp4" => "video",
            _ => "audio",
        });
    }
    let device = base.to_ascii_uppercase();
    let reserved = matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (device.len() == 4
            && (device.starts_with("COM") || device.starts_with("LPT"))
            && device.as_bytes()[3].is_ascii_digit());
    if reserved {
        base.push('_');
    }
    format!("{base}.{ext}")
}

/// Replaces every `Paste` step's content with the resolved one (module docs), reading the
/// attachments of `profile` under the data root `root`. A `Paste` whose attachment cannot be
/// read becomes `TypeText` of its plain text. Returns the attachments that were missing.
pub fn prepare_steps(steps: &mut [InjectionStep], root: &Path, profile: Id) -> Vec<Sha256> {
    let mut missing = Vec::new();
    for step in steps.iter_mut() {
        let InjectionStep::Paste(content) = step else {
            continue;
        };
        let mut read = |sha: &Sha256| {
            attachments::read_verified(root, profile, sha)
                .ok()
                .flatten()
        };
        let mut offer = |sha: &Sha256, name: &str, bytes: &[u8]| offer_file(root, sha, name, bytes);
        match resolve_content(content, &mut read, &mut offer) {
            Ok(resolved) => *content = resolved,
            Err(sha) => {
                missing.push(sha);
                *step = InjectionStep::TypeText(content.text.clone().unwrap_or_default());
            }
        }
    }
    missing
}

/// The copy of a lone media file to offer as a file: `run/paste/<sha256>/<name>`.
fn offer_file(root: &Path, sha: &Sha256, name: &str, bytes: &[u8]) -> Option<PathBuf> {
    let dir = root.join("run").join(PASTE_DIR).join(sha.to_string());
    let path = dir.join(name);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() == bytes.len() as u64) {
        return Some(path);
    }
    std::fs::create_dir_all(&dir).ok()?;
    std::fs::write(&path, bytes).ok()?;
    Some(path)
}

/// Removes the copies of earlier runs (best effort): the worker calls it at start.
pub fn clear_offered_files(root: &Path) {
    let _ = std::fs::remove_dir_all(root.join("run").join(PASTE_DIR));
}

/// An attachment of `profile` for the editor's preview: its media type and size read from the
/// file, and its path when the file is there. The preview only shows the image, so the hash is
/// not checked here (an expansion checks it); the UI host reads the file from the path.
#[must_use]
pub fn attachment_info(root: &Path, profile: Id, sha: &Sha256) -> WireAttachment {
    let path = attachments::path_in(root, profile, sha);
    let head = std::fs::File::open(&path).ok().and_then(|mut f| {
        use std::io::Read;
        let mut buf = [0u8; 16];
        let n = f.read(&mut buf).ok()?;
        let size = f.metadata().ok()?.len();
        Some((buf, n, size))
    });
    match head {
        Some((buf, n, size)) => WireAttachment {
            sha256: *sha,
            mime: attachments::sniff(&buf[..n]).unwrap_or_default().to_owned(),
            size,
            file_name: String::new(),
            path: Some(path),
        },
        None => WireAttachment {
            sha256: *sha,
            mime: String::new(),
            size: 0,
            file_name: String::new(),
            path: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png() -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
        b.extend_from_slice(&[7; 8]);
        b
    }

    fn sha_of(bytes: &[u8]) -> Sha256 {
        attachments::sha256_of(bytes)
    }

    #[test]
    fn images_become_data_uris() {
        let bytes = png();
        let sha = sha_of(&bytes);
        let html = format!("<p>Hi <img src=\"attachment:{sha}\" alt=\"Logo &amp; co\"></p>");
        let content = ClipboardContent::rich("Hi Logo & co", html);
        let out = resolve_content(&content, &mut |_| Some(bytes.clone()), &mut |_, _, _| None)
            .expect("resolves");
        let html = out.html.expect("html");
        assert!(html.starts_with("<p>Hi <img src=\"data:image/png;base64,iVBORw0KGgo"));
        assert!(html.ends_with("\" alt=\"Logo &amp; co\"></p>"));
        assert!(!html.contains("attachment:"));
        assert_eq!(out.text.as_deref(), Some("Hi Logo & co"));
        assert!(
            out.files.is_empty(),
            "an image among other text is not offered as a file"
        );
    }

    #[test]
    fn a_lone_image_is_also_a_file_for_apps_that_ignore_html() {
        // WhatsApp and Telegram read a pasted image from a file (or bitmap), never from the
        // HTML's data URI; Telegram took the alt text instead.
        for (bytes, ext) in [
            (png(), "png"),
            (b"\xff\xd8\xff\xe0 jpeg".to_vec(), "jpg"),
            (b"GIF89a gif".to_vec(), "gif"),
            (b"RIFF\0\0\0\0WEBPVP8 ".to_vec(), "webp"),
        ] {
            let sha = sha_of(&bytes);
            let html = format!("<p><img src=\"attachment:{sha}\" alt=\"shut.up\"></p>");
            let content = ClipboardContent::rich("shut.up", html);
            let mut offered = Vec::new();
            let out = resolve_content(&content, &mut |_| Some(bytes.clone()), &mut |s, n, _| {
                offered.push((*s, n.to_owned()));
                Some(PathBuf::from(format!("/run/paste/{s}/{n}")))
            })
            .expect("resolves");
            assert_eq!(offered, [(sha, format!("shut_up.{ext}"))]);
            assert_eq!(out.files.len(), 1, "{ext}");
            // The HTML still carries the image, for Word, Gmail, Google Docs.
            assert!(out.html.expect("html").contains("<img src=\"data:image/"));
        }

        // Among other content it is embedded only.
        let bytes = png();
        let sha = sha_of(&bytes);
        let html = format!("<p>See <img src=\"attachment:{sha}\" alt=\"x\"></p>");
        let content = ClipboardContent::rich("See x", html);
        let out = resolve_content(&content, &mut |_| Some(bytes.clone()), &mut |_, _, _| {
            panic!("not offered")
        })
        .expect("resolves");
        assert!(out.files.is_empty());
    }

    #[test]
    fn a_lone_media_file_is_also_a_file() {
        let pdf = b"%PDF-1.7 tiny".to_vec();
        let sha = sha_of(&pdf);
        let html = format!("<p><img src=\"attachment:{sha}\" alt=\"Price list.pdf\"></p>");
        let content = ClipboardContent::rich("Price list.pdf", html);
        let mut offered = Vec::new();
        let out = resolve_content(&content, &mut |_| Some(pdf.clone()), &mut |s, name, _| {
            offered.push((*s, name.to_owned()));
            Some(PathBuf::from(format!("/run/paste/{s}/{name}")))
        })
        .expect("resolves");
        assert_eq!(out.html.as_deref(), Some("<p>Price list.pdf</p>"));
        assert_eq!(offered, [(sha, "Price list.pdf".to_owned())]);
        assert_eq!(out.files.len(), 1);

        // Among other content it is only named.
        let html = format!("<p>See <img src=\"attachment:{sha}\" alt=\"list.pdf\"></p>");
        let content = ClipboardContent::rich("See list.pdf", html);
        let out = resolve_content(&content, &mut |_| Some(pdf.clone()), &mut |_, _, _| {
            panic!("not offered")
        })
        .expect("resolves");
        assert_eq!(out.html.as_deref(), Some("<p>See list.pdf</p>"));
        assert!(out.files.is_empty());
    }

    /// The name a lone media file `bytes` is offered under, when its alt text is `alt`.
    fn offered_name(bytes: &[u8], alt: &str) -> Option<String> {
        let sha = sha_of(bytes);
        let html = format!("<p><img src=\"attachment:{sha}\" alt=\"{alt}\"></p>");
        let content = ClipboardContent::rich("x", html);
        let mut offered = None;
        resolve_content(
            &content,
            &mut |_| Some(bytes.to_vec()),
            &mut |_, name, _| {
                offered = Some(name.to_owned());
                Some(PathBuf::from(name))
            },
        )
        .expect("resolves");
        offered
    }

    #[test]
    fn an_offered_file_s_extension_is_its_type_s_never_the_alt_text_s() {
        // The Phase 3 UI review's finding 7: bytes that pass for a PDF, followed by commands.
        let pdf = b"%PDF-1.7\r\ncalc.exe\r\n".to_vec();
        assert_eq!(
            offered_name(&pdf, "Invoice.cmd").as_deref(),
            Some("Invoice_cmd.pdf")
        );
        assert_eq!(
            offered_name(&pdf, "Invoice.HTA").as_deref(),
            Some("Invoice_HTA.pdf")
        );
        assert_eq!(
            offered_name(&pdf, "Invoice.PDF").as_deref(),
            Some("Invoice.pdf")
        );
        assert_eq!(
            offered_name(&pdf, "a.pdf.exe").as_deref(),
            Some("a_pdf_exe.pdf")
        );
        // Path separators and anything else outside a plain name are replaced.
        assert_eq!(
            offered_name(&pdf, "..\\..\\Startup/run.bat").as_deref(),
            Some("Startup_run_bat.pdf")
        );
        assert_eq!(
            offered_name(&pdf, "a:b*c?d").as_deref(),
            Some("a_b_c_d.pdf")
        );
        assert_eq!(offered_name(&pdf, "../..").as_deref(), Some("document.pdf"));
        assert_eq!(offered_name(&pdf, "").as_deref(), Some("document.pdf"));
        assert_eq!(
            offered_name(&pdf, "CON").as_deref(),
            Some("CON_.pdf"),
            "a device name"
        );
        assert_eq!(
            offered_name(&pdf, "Preisliste März").as_deref(),
            Some("Preisliste März.pdf")
        );
        let long = "x".repeat(400);
        let name = offered_name(&pdf, &long).expect("offered");
        assert!(
            name.chars().count() <= 104 && name == format!("{}.pdf", "x".repeat(100)),
            "{name}"
        );
        assert_eq!(
            offered_name(b"ID3\x04 tune", "song.wav").as_deref(),
            Some("song_wav.mp3")
        );
        assert_eq!(
            offered_name(b"\0\0\0\x18ftypmp42", "clip").as_deref(),
            Some("clip.mp4")
        );
    }

    #[test]
    fn only_the_accepted_types_count_as_images_or_media() {
        // Exact types, not prefixes: a type the store never sniffs is neither.
        assert!(attachments::is_image("image/png"));
        assert!(!attachments::is_image("image/svg+xml"));
        assert!(!attachments::is_image("image/"));
        assert_eq!(attachments::extension_for("application/pdf"), Some("pdf"));
        assert_eq!(attachments::extension_for("application/pdfx"), None);
        assert_eq!(attachments::extension_for("text/html"), None);
    }

    #[test]
    fn a_missing_attachment_types_the_plain_text() {
        let dir = tempfile::tempdir().expect("dir");
        let profile = Id::from_bytes([3; 16]);
        let sha = sha_of(&png());
        let html = format!("<p><strong>Hi</strong> <img src=\"attachment:{sha}\" alt=\"x\"></p>");
        let mut steps = vec![
            InjectionStep::Paste(ClipboardContent::rich("Hi x", html)),
            InjectionStep::Paste(ClipboardContent::rich("plain", "<p>plain</p>")),
        ];
        let missing = prepare_steps(&mut steps, dir.path(), profile);
        assert_eq!(missing, [sha]);
        assert_eq!(steps[0], InjectionStep::TypeText("Hi x".to_owned()));
        assert_eq!(
            steps[1],
            InjectionStep::Paste(ClipboardContent::rich("plain", "<p>plain</p>"))
        );

        // With the bytes in place (and only when they match the hash) it pastes.
        let path = attachments::path_in(dir.path(), profile, &sha);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(&path, b"\x89PNG\r\n\x1a\nother").expect("write");
        let html = format!("<p><img src=\"attachment:{sha}\" alt=\"x\"></p>");
        let mut steps = vec![InjectionStep::Paste(ClipboardContent::rich(
            "x",
            html.clone(),
        ))];
        assert_eq!(prepare_steps(&mut steps, dir.path(), profile), [sha]);
        std::fs::write(&path, png()).expect("write");
        let mut steps = vec![InjectionStep::Paste(ClipboardContent::rich("x", html))];
        assert!(prepare_steps(&mut steps, dir.path(), profile).is_empty());
        let InjectionStep::Paste(content) = &steps[0] else {
            panic!("still a paste");
        };
        assert!(
            content
                .html
                .as_deref()
                .is_some_and(|h| h.contains("data:image/png"))
        );
    }

    #[test]
    fn malformed_references_are_left_alone() {
        let html = "<p>&lt;img src=\"attachment:zz\" alt=\"x\"&gt;</p>";
        let content = ClipboardContent::rich("t", html);
        let out = resolve_content(&content, &mut |_| None, &mut |_, _, _| None).expect("nothing");
        assert_eq!(out, content);
    }
}
