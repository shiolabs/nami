//! App icons rendered once at the exact pixel size they're drawn. gpui downsampling a much larger
//! icon (a 512px PNG, or an SVG it draws at twice its size) is grainy and breaks fine lines, and
//! a slightly larger one drawn smaller is soft. SVGs go through resvg, bitmaps through Lanczos.
//! Cached in ~/.cache/nami/icons by file and mtime; made off the window thread, showing the
//! nearest size (or the file) until ready.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};

/// Above this many pixels, the file is used as it is.
const LARGEST: u32 = 512;

/// Hundredths; the largest any window has reported.
static SCALE: AtomicU32 = AtomicU32::new(100);

/// Bumped per picture made, so windows drawn earlier redraw.
static MADE: AtomicU64 = AtomicU64::new(0);

/// None for a size means the file is best as it is.
static KNOWN: Mutex<Option<HashMap<PathBuf, BTreeMap<u32, Option<PathBuf>>>>> = Mutex::new(None);

static MADE_FROM: Mutex<Option<HashMap<PathBuf, PathBuf>>> = Mutex::new(None);

static ASKED: Mutex<Option<HashSet<(PathBuf, u32)>>> = Mutex::new(None);

pub fn screen_scale(scale: f32) {
    SCALE.fetch_max((scale * 100.).round() as u32, Ordering::Relaxed);
}

/// Includes the look's own scale.
pub fn scale_now() -> f32 {
    SCALE.load(Ordering::Relaxed) as f32 / 100. * crate::look::scale()
}

pub fn made() -> u64 {
    MADE.load(Ordering::Acquire)
}

fn pixels_for(size: f32, scale: f32) -> Option<u32> {
    let pixels = (size * crate::look::scale() * scale).round() as u32;
    (1..=LARGEST).contains(&pixels).then_some(pixels)
}

/// Never waits: until made, the nearest larger one already made, else the file.
pub fn sharp(path: &Path, size: f32) -> PathBuf {
    let path = MADE_FROM.lock().ok().and_then(|m| m.as_ref()?.get(path).cloned()).unwrap_or_else(|| path.to_path_buf());
    if !worth_it(&path) {
        return path;
    }
    let Some(pixels) = pixels_for(size, SCALE.load(Ordering::Relaxed) as f32 / 100.) else { return path };
    let sizes = KNOWN.lock().ok().and_then(|k| k.as_ref()?.get(&path).cloned()).unwrap_or_default();
    if let Some(known) = sizes.get(&pixels) {
        return known.clone().unwrap_or(path);
    }
    ask((path.clone(), pixels));
    sizes.range(pixels..).find_map(|(_, made)| made.clone()).unwrap_or(path)
}

/// For the desktop, which shows apps at known sizes; Settings only makes what it draws.
#[allow(dead_code)]
pub fn ahead(path: &Path, sizes: &[f32]) {
    if !worth_it(path) {
        return;
    }
    let scale = SCALE.load(Ordering::Relaxed) as f32 / 100.;
    for pixels in sizes.iter().filter_map(|s| pixels_for(*s, scale)) {
        if KNOWN.lock().ok().is_some_and(|k| k.as_ref().and_then(|k| k.get(path)).is_some_and(|s| s.contains_key(&pixels))) {
            continue;
        }
        ask((path.to_path_buf(), pixels));
    }
}

/// Not theme symbolic SVGs, which are drawn as a mask in the text colour.
fn worth_it(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    !name.ends_with("-symbolic.svg") && [".svg", ".png", ".jpg", ".jpeg", ".webp"].iter().any(|e| name.ends_with(e))
}

fn ask(key: (PathBuf, u32)) {
    if !ASKED.lock().is_ok_and(|mut a| a.get_or_insert_with(HashSet::new).insert(key.clone())) {
        return;
    }
    static MAKER: OnceLock<mpsc::Sender<(PathBuf, u32)>> = OnceLock::new();
    let maker = MAKER.get_or_init(|| {
        let (send, asked) = mpsc::channel::<(PathBuf, u32)>();
        std::thread::spawn(move || {
            // Low priority: it only ever makes things sharper sooner.
            #[cfg(target_os = "linux")]
            unsafe {
                libc::setpriority(libc::PRIO_PROCESS, 0, 10);
            }
            for (path, pixels) in asked {
                let made = made_file(&path, pixels);
                if let (Some(file), Ok(mut from)) = (&made, MADE_FROM.lock()) {
                    from.get_or_insert_with(HashMap::new).insert(file.clone(), path.clone());
                }
                if let Ok(mut known) = KNOWN.lock() {
                    known.get_or_insert_with(HashMap::new).entry(path.clone()).or_default().insert(pixels, made);
                }
                if let Ok(mut a) = ASKED.lock() {
                    a.get_or_insert_with(HashSet::new).remove(&(path, pixels));
                }
                MADE.fetch_add(1, Ordering::Release);
            }
        });
        send
    });
    let _ = maker.send(key);
}

fn cache() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".cache")))?;
    Some(base.join("nami/icons"))
}

/// None if the file is as good.
fn made_file(path: &Path, pixels: u32) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(path).ok()?;
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (path, meta.len(), meta.modified().ok()).hash(&mut hash);
    let dir = cache()?;
    let file = dir.join(format!("{:016x}-{pixels}.png", hash.finish()));
    // An empty file records that the original is as good.
    match std::fs::metadata(&file) {
        Ok(m) if m.len() == 0 => return None,
        Ok(_) => return Some(file),
        Err(_) => {}
    }
    let _ = std::fs::create_dir_all(&dir);
    let picture = picture_at(path, pixels);
    let part = file.with_extension("part");
    let saved = match &picture {
        Some(p) => p.save_with_format(&part, image::ImageFormat::Png).is_ok(),
        None => std::fs::write(&part, b"").is_ok(),
    };
    if !saved || std::fs::rename(&part, &file).is_err() {
        let _ = std::fs::remove_file(&part);
        return None;
    }
    picture.map(|_| file)
}

fn picture_at(path: &Path, pixels: u32) -> Option<image::RgbaImage> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
        return drawn(&std::fs::read(path).ok()?, pixels);
    }
    let picture = image::open(path).ok()?;
    if picture.width() <= pixels && picture.height() <= pixels {
        return None;
    }
    Some(picture.resize(pixels, pixels, image::imageops::FilterType::Lanczos3).to_rgba8())
}

pub fn drawn(bytes: &[u8], pixels: u32) -> Option<image::RgbaImage> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).ok()?;
    let size = tree.size();
    let scale = (pixels as f32 / size.width()).min(pixels as f32 / size.height());
    let (width, height) = (((size.width() * scale).round() as u32).max(1), ((size.height() * scale).round() as u32).max(1));
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    // tiny-skia's pixels are premultiplied; a PNG's aren't.
    let pixels: Vec<u8> = pixmap.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    }).collect();
    image::RgbaImage::from_raw(width, height, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn made_at_the_size_drawn_in_the_screens_pixels() {
        let pixels = |points: f32, scale: f32| (points * crate::look::scale() * scale).round() as u32;
        assert_eq!(pixels_for(44., 1.), Some(pixels(44., 1.)));
        assert_eq!(pixels_for(44., 2.), Some(pixels(44., 2.)));
        assert_eq!(pixels_for(22., 1.5), Some(pixels(22., 1.5)));
        assert_eq!(pixels_for(400., 2.), None);
    }

    #[test]
    fn an_svg_is_drawn_at_the_size_asked() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="128" height="64" viewBox="0 0 128 64"><rect width="128" height="64" fill="#45577a"/></svg>"##;
        let picture = drawn(svg, 48).unwrap();
        assert_eq!((picture.width(), picture.height()), (48, 24));
        assert_eq!(picture.get_pixel(10, 10).0, [0x45, 0x57, 0x7a, 255]);
    }

    #[test]
    fn what_is_made_and_what_is_left_as_it_is() {
        assert!(worth_it(Path::new("/x/firefox.png")));
        assert!(worth_it(Path::new("/x/org.gnome.Nautilus.svg")));
        assert!(!worth_it(Path::new("/x/audio-volume-high-symbolic.svg")));
        assert!(!worth_it(Path::new("/x/xterm.xpm")));
    }
}
