//! Films an opening window picture by picture, to find what flickers. Only in debug builds:
//!
//! `NIX_MANAGER_FILM=/some/folder` saves the pictures there, and `report.txt` with one line for each of them. While it
//! films, every animation moves on by the same time from one picture to the next, however long a picture takes.

use std::{
    cell::{Cell, RefCell},
    fmt::Write,
    path::{Path, PathBuf},
    rc::Rc,
    sync::LazyLock,
};

use gtk::{gdk, glib, graphene, prelude::*};

static FOLDER: LazyLock<Option<PathBuf>> =
    LazyLock::new(|| std::env::var_os("NIX_MANAGER_FILM").map(PathBuf::from));

/// The time from one picture to the next.
const STEP: f64 = 1.0 / 60.0;
/// So many pictures are taken: a second and a half.
const LENGTH: usize = 100;
/// A pixel that differs by less than the first number is the same, by more than the second one it is something else.
/// Between them, the same thing is drawn in another way, and that is what flickers.
const FAINT: std::ops::Range<u8> = 3..40;

/// The brightness of every pixel.
type Picture = Vec<u8>;

/// How much time an animation has to believe has passed, while a film is made.
pub fn step() -> Option<f64> {
    FOLDER.as_ref().map(|_| STEP)
}

pub fn start(widget: &gtk::Widget) {
    let Some(folder) = &*FOLDER else { return };
    let film = Rc::new(RefCell::new(Vec::<gdk::Texture>::new()));
    let painter = gtk::WidgetPaintable::new(Some(widget));
    let listens = Cell::new(false);
    widget.add_tick_callback(glib::clone!(
        #[strong]
        film,
        move |widget, clock| {
            if !listens.replace(true) {
                clock.connect_after_paint(glib::clone!(
                    #[strong]
                    film,
                    #[strong]
                    painter,
                    #[weak]
                    widget,
                    move |_| {
                        let mut film = film.borrow_mut();
                        if film.len() < LENGTH {
                            film.extend(take(&widget, &painter));
                            if film.len() == LENGTH {
                                develop(&film, folder);
                            }
                        }
                    }
                ));
            }
            widget.queue_draw();
            if film.borrow().len() < LENGTH { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        }
    ));
}

fn take(widget: &gtk::Widget, painter: &gtk::WidgetPaintable) -> Option<gdk::Texture> {
    let native = widget.native()?;
    let scale = native.surface()?.scale();
    let (width, height) = (f64::from(widget.width()) * scale, f64::from(widget.height()) * scale);
    let snapshot = gtk::Snapshot::new();
    painter.snapshot(&snapshot, width, height);
    let part = graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
    let texture = native.renderer()?.render_texture(snapshot.to_node()?, Some(&part));
    // Only this thread can read what is on the graphics card.
    let format = gdk::MemoryFormat::B8g8r8a8Premultiplied;
    let mut downloader = gdk::TextureDownloader::new(&texture);
    downloader.set_format(format);
    let (bytes, stride) = downloader.download_bytes();
    Some(gdk::MemoryTexture::new(texture.width(), texture.height(), format, &bytes, stride).upcast())
}

/// Saves the pictures and compares them, on all cores. The window has to wait for it.
fn develop(film: &[gdk::Texture], folder: &Path) {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let length = film.len().div_ceil(cores);
    let pictures: Vec<Picture> = std::thread::scope(|scope| {
        let parts = film.chunks(length).enumerate().map(|(part, textures)| {
            scope.spawn(move || {
                let names = (part * length..).map(|at| folder.join(format!("{at:03}.png")));
                let developed = textures.iter().zip(names).map(|(texture, name)| {
                    let _ = texture.save_to_png(name);
                    brightness(texture)
                });
                developed.collect::<Vec<_>>()
            })
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().flat_map(|part| part.join().unwrap_or_default()).collect()
    });
    let _ = std::fs::write(folder.join("report.txt"), report(&pictures));
}

fn brightness(texture: &gdk::Texture) -> Picture {
    let mut downloader = gdk::TextureDownloader::new(texture);
    downloader.set_format(gdk::MemoryFormat::G8);
    let (bytes, stride) = downloader.download_bytes();
    bytes.chunks(stride).flat_map(|line| &line[..texture.width() as usize]).copied().collect()
}

/// Every picture compared with the last one, where everything stands still.
fn report(pictures: &[Picture]) -> String {
    let mut text = String::from("time     elsewhere      faint     turned\n");
    let Some(last) = pictures.last() else { return text };
    for (at, picture) in pictures.iter().enumerate() {
        let differs = |pixel: &(&u8, &u8)| pixel.0.abs_diff(*pixel.1);
        let elsewhere = picture.iter().zip(last).filter(|pixel| differs(pixel) >= FAINT.end).count();
        let faint = picture.iter().zip(last).filter(|pixel| FAINT.contains(&differs(pixel))).count();
        let turned =
            at.checked_sub(2).map_or(0, |first| turned(&pictures[first], &pictures[at - 1], picture));
        let _ = writeln!(text, "{:.3} {elsewhere:>12} {faint:>10} {turned:>10}", at as f64 * STEP);
    }
    text
}

/// How many pixels became brighter and then darker again, or the other way around.
fn turned(first: &Picture, second: &Picture, third: &Picture) -> usize {
    let steps = first.iter().zip(second).zip(third);
    steps
        .filter(|((first, second), third)| {
            let (before, after) = (second.abs_diff(**first), third.abs_diff(**second));
            before.min(after) >= FAINT.start && (second > first) == (second > third)
        })
        .count()
}
