//! HTML presentations.
//!
//! Import: the HTML file and everything it uses (its folder, when the folder is the
//! presentation's own; otherwise just the files it references) are packed into one archive
//! in the media library, so a presentation is a single file like any other media: it syncs,
//! goes into project bundles and gets cleaned up the same way.
//!
//! Playback: the `bimaweb` protocol serves files straight from that archive with real paths
//! (`http://bimaweb.localhost/<archive>/<path>` on Windows, `bimaweb://localhost/...` on macOS),
//! so relative links inside the presentation work. HTML pages get a small bridge script
//! (web_bridge.js) that lets Bima step the presentation and know when it has ended.
use crate::e2s;
use crate::media::{media_dir, short_id};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};
use tauri::{
    http::{header, Request, Response, StatusCode},
    AppHandle,
};

const BRIDGE: &str = include_str!("web_bridge.js");
pub const EXT: &str = "bimaweb";

/// Whole folder is taken only when it looks like the presentation's own folder.
const FOLDER_MAX_FILES: usize = 600;
const FOLDER_MAX_BYTES: u64 = 400 * 1024 * 1024;

#[derive(serde::Serialize)]
pub struct WebImport {
    /// archive name in the media library
    file: String,
    /// the page to open, inside the archive
    entry: String,
    title: String,
    files: usize,
}

#[tauri::command]
pub async fn import_web(app: AppHandle, path: String) -> Result<WebImport, String> {
    let dir = media_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || pack(Path::new(&path), &dir))
        .await
        .map_err(e2s)?
}

fn pack(html: &Path, media: &Path) -> Result<WebImport, String> {
    let meta = fs::metadata(html).map_err(|e| format!("הקובץ לא נמצא: {e}"))?;
    if !meta.is_file() {
        return Err("זה לא קובץ".into());
    }
    let root = html.parent().ok_or("תיקייה לא תקינה")?.to_path_buf();
    let entry = rel(&root, html).ok_or("נתיב לא תקין")?;
    let text = String::from_utf8_lossy(&fs::read(html).map_err(e2s)?).into_owned();
    let title = title_of(&text).unwrap_or_else(|| {
        html.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "מצגת HTML".into())
    });

    let files = match own_folder(&root, html) {
        Some(all) => all,
        None => referenced(&root, html, &text),
    };

    let name = format!("{}.{EXT}", short_id());
    let dest = media.join(&name);
    let tmp = media.join(format!("{name}.part"));
    let write = || -> Result<(), String> {
        use zip::write::SimpleFileOptions;
        use zip::CompressionMethod;
        let mut zw = zip::ZipWriter::new(std::io::BufWriter::new(fs::File::create(&tmp).map_err(e2s)?));
        for f in &files {
            let Some(r) = rel(&root, f) else { continue };
            // already-compressed media are stored as they are
            let packed = matches!(ext_of(&r).as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "mp4" | "webm" | "mp3" | "m4a" | "ogg" | "woff2" | "zip");
            let opts = SimpleFileOptions::default()
                .compression_method(if packed { CompressionMethod::Stored } else { CompressionMethod::Deflated })
                .large_file(true);
            zw.start_file(r.as_str(), opts).map_err(e2s)?;
            let mut src = fs::File::open(f).map_err(e2s)?;
            std::io::copy(&mut src, &mut zw).map_err(e2s)?;
        }
        zw.finish().map_err(e2s)?.flush().map_err(e2s)?;
        Ok(())
    };
    if let Err(e) = write() {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::rename(&tmp, &dest).map_err(e2s)?;
    Ok(WebImport { file: name, entry, title, files: files.len() })
}

/// The presentation's folder, if it has no other pages and isn't huge (a Downloads folder isn't).
fn own_folder(root: &Path, html: &Path) -> Option<Vec<PathBuf>> {
    let others = fs::read_dir(root)
        .ok()?
        .flatten()
        .filter(|e| e.path() != html && matches!(ext_of(&e.path().to_string_lossy()).as_str(), "html" | "htm"))
        .count();
    if others > 0 {
        return None;
    }
    let mut out = Vec::new();
    let mut bytes = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).ok()?.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name == "node_modules" {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                stack.push(p);
            } else if m.is_file() {
                bytes += m.len();
                out.push(p);
                if out.len() > FOLDER_MAX_FILES || bytes > FOLDER_MAX_BYTES {
                    return None;
                }
            }
        }
    }
    Some(out)
}

/// The page and the files it points to (and, for style sheets, the files they point to).
fn referenced(root: &Path, html: &Path, text: &str) -> Vec<PathBuf> {
    let mut found = BTreeSet::new();
    found.insert(html.to_path_buf());
    let mut queue = vec![(html.to_path_buf(), text.to_string())];
    while let Some((file, body)) = queue.pop() {
        let base = file.parent().unwrap_or(root).to_path_buf();
        for r in refs(&body) {
            let p = base.join(r.replace('/', std::path::MAIN_SEPARATOR_STR));
            let Ok(p) = p.canonicalize().map(strip_unc) else { continue };
            let Ok(rootc) = root.canonicalize().map(strip_unc) else { continue };
            if !p.starts_with(&rootc) || !p.is_file() || found.contains(&p) {
                continue;
            }
            // keep the original (non-canonical) spelling under root so relative names match
            let p = root.join(p.strip_prefix(&rootc).unwrap_or(&p));
            if ext_of(&p.to_string_lossy()) == "css" {
                if let Ok(b) = fs::read(&p) {
                    queue.push((p.clone(), String::from_utf8_lossy(&b).into_owned()));
                }
            }
            found.insert(p);
        }
    }
    found.into_iter().collect()
}

fn strip_unc(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p,
    }
}

/// Relative references in HTML / CSS: src, href, poster, data-*, srcset, url(...), @import.
fn refs(body: &str) -> Vec<String> {
    use std::sync::OnceLock;
    static ATTR: OnceLock<regex::Regex> = OnceLock::new();
    static URL: OnceLock<regex::Regex> = OnceLock::new();
    static SRCSET: OnceLock<regex::Regex> = OnceLock::new();
    let attr = ATTR.get_or_init(|| {
        regex::Regex::new(r#"(?i)\b(?:src|href|poster|data-src|data-background(?:-image|-video)?|content)\s*=\s*["']([^"'<>]+)["']"#).unwrap()
    });
    let url = URL.get_or_init(|| regex::Regex::new(r#"(?i)url\(\s*["']?([^"')]+)["']?\s*\)|@import\s+["']([^"']+)["']"#).unwrap());
    let srcset = SRCSET.get_or_init(|| regex::Regex::new(r#"(?i)\bsrcset\s*=\s*["']([^"']+)["']"#).unwrap());

    let mut out = Vec::new();
    for c in attr.captures_iter(body) {
        out.push(c[1].to_string());
    }
    for c in url.captures_iter(body) {
        if let Some(m) = c.get(1).or_else(|| c.get(2)) {
            out.push(m.as_str().to_string());
        }
    }
    for c in srcset.captures_iter(body) {
        for part in c[1].split(',') {
            if let Some(u) = part.split_whitespace().next() {
                out.push(u.to_string());
            }
        }
    }
    out.into_iter()
        .map(|r| r.trim().to_string())
        .filter(|r| {
            let l = r.to_ascii_lowercase();
            !(r.is_empty()
                || r.starts_with('#')
                || r.starts_with("//")
                || r.starts_with('/')
                || l.contains(':')) // http:, data:, mailto:, javascript: ...
        })
        .map(|r| {
            let r = r.split(['?', '#']).next().unwrap_or("").to_string();
            percent_decode(&r)
        })
        .filter(|r| !r.is_empty())
        .collect()
}

fn title_of(html: &str) -> Option<String> {
    let re = regex::Regex::new(r"(?is)<title[^>]*>(.*?)</title>").ok()?;
    let t = re.captures(html)?[1].trim().to_string();
    let t = t.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">");
    (!t.is_empty()).then(|| t.chars().take(80).collect())
}

/// `path` relative to `root`, with forward slashes; None if it escapes root.
fn rel(root: &Path, path: &Path) -> Option<String> {
    let r = path.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for c in r.components() {
        match c {
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn ext_of(p: &str) -> String {
    p.rsplit('.').next().filter(|e| !e.contains(['/', '\\'])).unwrap_or("").to_ascii_lowercase()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/* ------------------------------------------------------------------ serving */

fn mime(path: &str) -> &'static str {
    match ext_of(path).as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        "xml" => "application/xml",
        _ => "application/octet-stream",
    }
}

fn archive_name_ok(s: &str) -> bool {
    s.ends_with(&format!(".{EXT}")) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
}

/// Splits "/<archive>/<path>" → (archive, path). A root-relative link inside a presentation
/// ("/img/a.png") loses the archive part; the page that asked for it (Referer) supplies it.
fn locate(req: &Request<Vec<u8>>) -> Option<(String, String)> {
    let path = percent_decode(req.uri().path());
    let path = path.trim_start_matches('/');
    let (first, rest) = path.split_once('/').unwrap_or((path, ""));
    if archive_name_ok(first) {
        return Some((first.to_string(), rest.to_string()));
    }
    let referer = req.headers().get(header::REFERER)?.to_str().ok()?;
    let after = referer.split("localhost/").nth(1)?;
    let archive = after.split('/').next()?;
    archive_name_ok(archive).then(|| (archive.to_string(), path.to_string()))
}

fn read_entry(app: &AppHandle, archive: &str, path: &str) -> Result<Vec<u8>, StatusCode> {
    let file = media_dir(app).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.join(archive);
    let f = fs::File::open(file).map_err(|_| StatusCode::NOT_FOUND)?;
    let mut za = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let path = if path.is_empty() || path.ends_with('/') { format!("{path}index.html") } else { path.to_string() };
    let mut e = za.by_name(&path).map_err(|_| StatusCode::NOT_FOUND)?;
    let mut buf = Vec::with_capacity(e.size() as usize);
    e.read_to_end(&mut buf).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(buf)
}

/// The bridge goes first in <head>, so it sees every key handler the page adds after it.
fn inject(html: Vec<u8>) -> Vec<u8> {
    let text = String::from_utf8_lossy(&html).into_owned();
    let tag = format!("<script>{BRIDGE}</script>");
    let head = regex::Regex::new(r"(?i)<head(\s[^>]*)?>").unwrap();
    let html = regex::Regex::new(r"(?i)<html(\s[^>]*)?>").unwrap();
    let out = match head.find(&text).or_else(|| html.find(&text)) {
        Some(m) => format!("{}{}{}", &text[..m.end()], tag, &text[m.end()..]),
        None => format!("{tag}{text}"),
    };
    out.into_bytes()
}

pub fn serve(app: &AppHandle, req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let reply = |status: StatusCode, ctype: &str, body: Vec<u8>| {
        Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, ctype)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(header::CACHE_CONTROL, "no-cache")
            .body(body)
            .unwrap()
    };
    let Some((archive, path)) = locate(req) else {
        return reply(StatusCode::NOT_FOUND, "text/plain", Vec::new());
    };
    match read_entry(app, &archive, &path) {
        Ok(body) => {
            let ct = mime(if path.is_empty() || path.ends_with('/') { "index.html" } else { &path });
            let body = if ct.starts_with("text/html") { inject(body) } else { body };
            reply(StatusCode::OK, ct, body)
        }
        Err(s) => reply(s, "text/plain", Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_relative_refs_only() {
        let html = r##"<link href="css/a.css"><img src='img/b%20c.png?v=2'><script src="https://x.com/y.js"></script>
            <div style="background:url(bg.jpg)"></div><img srcset="s1.png 1x, s2.png 2x"><a href="#top"></a><img src="data:image/png;base64,AA">"##;
        let r = refs(html);
        assert!(r.contains(&"css/a.css".to_string()));
        assert!(r.contains(&"img/b c.png".to_string()));
        assert!(r.contains(&"bg.jpg".to_string()));
        assert!(r.contains(&"s2.png".to_string()));
        assert!(!r.iter().any(|x| x.contains("x.com") || x.starts_with('#') || x.starts_with("data")));
    }

    #[test]
    fn injects_after_head() {
        let out = String::from_utf8(inject(b"<html><head lang=he><title>t</title></head></html>".to_vec())).unwrap();
        assert!(out.starts_with("<html><head lang=he><script>"));
        let bare = String::from_utf8(inject(b"<p>hi</p>".to_vec())).unwrap();
        assert!(bare.starts_with("<script>"));
    }

    #[test]
    fn packs_a_folder_and_serves_from_it() {
        let base = std::env::temp_dir().join(format!("bima-web-{}", short_id()));
        let deck = base.join("deck");
        let media = base.join("media");
        fs::create_dir_all(deck.join("img")).unwrap();
        fs::create_dir_all(&media).unwrap();
        fs::write(deck.join("index.html"), "<html><head><title>שיעור 3</title></head><body><img src=img/a.png></body></html>").unwrap();
        fs::write(deck.join("img").join("a.png"), b"PNG").unwrap();
        let r = pack(&deck.join("index.html"), &media).unwrap();
        assert_eq!(r.entry, "index.html");
        assert_eq!(r.title, "שיעור 3");
        assert_eq!(r.files, 2);
        let f = fs::File::open(media.join(&r.file)).unwrap();
        let mut za = zip::ZipArchive::new(f).unwrap();
        assert!(za.by_name("img/a.png").is_ok());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_crowded_folder_takes_only_what_the_page_uses() {
        let base = std::env::temp_dir().join(format!("bima-web-{}", short_id()));
        let dl = base.join("downloads");
        let media = base.join("media");
        fs::create_dir_all(&dl).unwrap();
        fs::create_dir_all(&media).unwrap();
        fs::write(dl.join("deck.html"), r#"<link rel=stylesheet href="deck.css"><p>x</p>"#).unwrap();
        fs::write(dl.join("deck.css"), "body{background:url('bg.png')}").unwrap();
        fs::write(dl.join("bg.png"), b"PNG").unwrap();
        fs::write(dl.join("other.html"), "unrelated").unwrap();
        fs::write(dl.join("big.iso"), b"unrelated").unwrap();
        let r = pack(&dl.join("deck.html"), &media).unwrap();
        assert_eq!(r.files, 3); // deck.html, deck.css, bg.png
        let _ = fs::remove_dir_all(&base);
    }
}
