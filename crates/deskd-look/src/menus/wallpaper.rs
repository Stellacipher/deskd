//! Wallpaper: a grid of images for the desktop or the lock screen. Choosing one uses it
//! and keeps the menu open, to try another.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::UNIX_EPOCH;
use std::{fs, process, thread};

use deskd_core::command::run;
use deskd_core::hypr::Hypr;
use deskd_core::look::Look;
use deskd_core::paths::Paths;
use deskd_core::text::clean;
use deskd_ui::edge::Along;
use deskd_ui::gtk4::pango::EllipsizeMode;
use deskd_ui::gtk4::prelude::*;
use deskd_ui::gtk4::{
    Box as GtkBox, ContentFit, Grid, Label, Orientation, Overflow, Overlay, Picture,
};
use deskd_ui::jobs::{Newest, background};
use deskd_ui::list::{Height, List};
use deskd_ui::menu::{Arrow, Card, Context, Menu, NoSettings, Status};
use deskd_ui::rows::{Row, Uses, text_label};
use deskd_ui::{gdk, glib};

use crate::wallpaper::{Target, list, set, set_random};

const COLUMNS: usize = 3;
const LINES_SHOWN: usize = 3;
const GAP: i32 = 4;
/// For 15px text.
const TILE: (f64, f64) = (264.0, 148.0);

/// None: another image from the folder.
type Wanted = (Paths, Option<Hypr>, Target, Option<PathBuf>);

struct Tile {
    image: PathBuf,
    row: Row,
    frame: GtkBox,
    picture: Picture,
    label: Label,
    name: String,
}

pub struct WallpaperMenu {
    this: Weak<Self>,
    context: Context,
    target: Cell<Target>,
    desktop: Row,
    lockscreen: Row,
    random: Row,
    back: Row,
    list: OnceCell<List>,
    status: OnceCell<Status>,
    tiles: RefCell<Vec<Tile>>,
    /// The tiles that still need their picture. Emptied when the menu closes.
    waiting: RefCell<VecDeque<usize>>,
    setter: Rc<Newest<Wanted, Result<(), String>>>,
}

impl Menu for WallpaperMenu {
    const NAME: &'static str = "wallpaper";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 900;
    const CSS: &'static str = include_str!("../style.css");
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        Rc::new_cyclic(|this: &Weak<Self>| {
            let target_row = |target: Target, text: &str, letter: char| {
                let menu = this.clone();
                Row::mark(target.name(), text, "", "", Some(letter), move || {
                    if let Some(menu) = menu.upgrade() {
                        menu.show_target(target);
                    }
                })
            };
            let (randomizing, done) = (this.clone(), this.clone());
            Self {
                this: this.clone(),
                context: context.clone(),
                target: Cell::new(Target::Desktop),
                desktop: target_row(Target::Desktop, "Desktop", 'd'),
                lockscreen: target_row(Target::Lockscreen, "Lock screen", 'l'),
                random: Row::action("random", "Random", Some('r'), None, move || {
                    if let Some(menu) = randomizing.upgrade() {
                        menu.choose(None);
                    }
                }),
                back: Row::back(),
                list: OnceCell::new(),
                status: OnceCell::new(),
                tiles: RefCell::default(),
                waiting: RefCell::default(),
                setter: Newest::new(
                    |(paths, hypr, target, image): Wanted| {
                        let done = match image {
                            Some(image) => set(&paths, hypr.as_ref(), target, &image),
                            None => set_random(&paths, hypr.as_ref(), target),
                        };
                        done.map_err(|error| format!("{error:#}"))
                    },
                    move |result| {
                        if let Some(menu) = done.upgrade() {
                            menu.set_status(&result.err().unwrap_or_default());
                            menu.show_marks();
                        }
                    },
                ),
            }
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        card.add(&self.desktop);
        card.add(&self.lockscreen);
        card.title("Images");
        let _ = self.list.set(card.list(Height::Fixed(TILE.1)));
        card.add(&self.random);
        let _ = self.status.set(card.status());
        card.add(&self.back);
    }

    fn rows(&self) -> Vec<Row> {
        let tiles = self.tiles.borrow();
        [&self.desktop, &self.lockscreen]
            .into_iter()
            .chain(tiles.iter().map(|tile| &tile.row))
            .chain([&self.random, &self.back])
            .cloned()
            .collect()
    }

    fn opened(&self) {
        self.target.set(Target::Desktop);
        self.fill();
        self.show_marks();
    }

    fn closed(&self) {
        self.clear(); // frees the pictures
    }

    fn first(&self) -> Option<String> {
        self.current_tile()
    }

    fn fit(&self, look: &Look) {
        for tile in &*self.tiles.borrow() {
            tile.frame
                .set_size_request(look.px(TILE.0), look.px(TILE.1));
        }
    }

    fn beside(&self, row: &Row, arrow: Arrow) -> Option<String> {
        let tiles = self.tiles.borrow();
        let at = tiles.iter().position(|tile| tile.row.key() == row.key())?;
        let count = tiles.len();
        let to = match arrow {
            Arrow::Left => (at + count - 1) % count,
            Arrow::Right => (at + 1) % count,
            Arrow::Up if at < COLUMNS => return Some(self.lockscreen.key().to_owned()),
            Arrow::Up => at - COLUMNS,
            Arrow::Down if at + COLUMNS < count => at + COLUMNS,
            // The last line can be shorter than the one above it.
            Arrow::Down if at / COLUMNS < (count - 1) / COLUMNS => count - 1,
            Arrow::Down => return Some(self.random.key().to_owned()),
        };
        Some(tiles[to].row.key().to_owned())
    }
}

impl WallpaperMenu {
    fn fill(&self) {
        self.clear();
        let (Some(images), Some(card)) = (Some(list(&self.context.paths)), self.list.get()) else {
            return;
        };
        let grid = Grid::builder()
            .column_homogeneous(true)
            .column_spacing(GAP)
            .row_spacing(GAP)
            .build();
        card.content().append(&grid);
        let mut tiles = Vec::new();
        for (index, image) in images.into_iter().enumerate() {
            let tile = self.tile(image);
            let (column, line) = (index % COLUMNS, index / COLUMNS);
            grid.attach(tile.row.widget(), column as i32, line as i32, 1, 1);
            card.adopt(&tile.row);
            tiles.push(tile);
        }
        let lines = tiles.len().div_ceil(COLUMNS).min(LINES_SHOWN);
        card.set_height(Height::Rows(Some(lines)));
        if tiles.is_empty() {
            self.set_status("No images in ~/Pictures/Wallpapers");
        }
        self.waiting.replace((0..tiles.len()).collect());
        self.tiles.replace(tiles);
        self.fit(&self.context.look());
        let cores = thread::available_parallelism().map_or(2, usize::from);
        for _ in 0..workers(cores) {
            self.load_next();
        }
    }

    fn clear(&self) {
        self.waiting.take();
        self.tiles.take();
        if let Some(list) = self.list.get() {
            list.clear();
        }
    }

    fn tile(&self, image: PathBuf) -> Tile {
        let picture = Picture::builder().content_fit(ContentFit::Cover).build();
        // An overlay takes its size from the empty box, not from the picture.
        let frame = GtkBox::new(Orientation::Vertical, 0);
        let overlay = Overlay::builder()
            .child(&frame)
            .overflow(Overflow::Hidden)
            .build();
        overlay.add_css_class("wp-frame");
        overlay.add_overlay(&picture);
        let name = image.file_stem().unwrap_or_default().to_string_lossy();
        let name = clean(&name);
        let label = text_label(&name);
        label.set_ellipsize(EllipsizeMode::Middle);
        label.set_xalign(0.5);
        let widget = GtkBox::new(Orientation::Vertical, 6);
        widget.add_css_class("wp-tile");
        widget.append(&overlay);
        widget.append(&label);
        let (menu, chosen) = (self.this.clone(), image.clone());
        let uses = Uses {
            activate: Some(Box::new(move || {
                if let Some(menu) = menu.upgrade() {
                    menu.choose(Some(chosen.clone()));
                }
            })),
            adjust: None,
            ..Uses::default()
        };
        Tile {
            row: Row::custom(&key(&image), None, widget, uses),
            image,
            frame,
            picture,
            label,
            name,
        }
    }

    /// Load the picture of a tile, and then the next one's.
    fn load_next(&self) {
        let Some(index) = self.waiting.borrow_mut().pop_front() else {
            return;
        };
        let tiles = self.tiles.borrow();
        let Some(tile) = tiles.get(index) else { return };
        let (paths, image) = (self.context.paths.clone(), tile.image.clone());
        // Gone if the menu closed since.
        let (menu, picture) = (self.this.clone(), tile.picture.downgrade());
        background(
            move || {
                let small = thumbnail(&paths, &image)?;
                gdk::Texture::from_filename(small).ok()
            },
            move |texture| {
                if let (Some(picture), Some(texture)) = (picture.upgrade(), texture) {
                    picture.set_paintable(Some(&texture));
                }
                if let Some(menu) = menu.upgrade() {
                    menu.load_next();
                }
            },
        );
    }

    fn current_tile(&self) -> Option<String> {
        let current = self.target.get().current(&self.context.paths)?;
        let tiles = self.tiles.borrow();
        let tile = tiles.iter().find(|tile| tile.image == current)?;
        Some(tile.row.key().to_owned())
    }

    fn show_target(&self, target: Target) {
        self.target.set(target);
        self.show_marks();
        if let Some(tile) = self.current_tile() {
            self.context.select(&tile);
        }
    }

    fn show_marks(&self) {
        let target = self.target.get();
        for (row, of) in [
            (&self.desktop, Target::Desktop),
            (&self.lockscreen, Target::Lockscreen),
        ] {
            row.set_mark(if of == target { "✓" } else { "" });
        }
        let current = target.current(&self.context.paths);
        for tile in &*self.tiles.borrow() {
            let mark = if Some(&tile.image) == current.as_ref() {
                "✓ "
            } else {
                ""
            };
            tile.label.set_text(&format!("{mark}{}", tile.name));
        }
    }

    fn choose(&self, image: Option<PathBuf>) {
        self.set_status("");
        let (paths, hypr) = (self.context.paths.clone(), self.context.hypr.clone());
        self.setter.start((paths, hypr, self.target.get(), image));
    }

    fn set_status(&self, text: &str) {
        if let Some(status) = self.status.get() {
            status.set(text);
        }
    }
}

/// How many images to make small at once. Large ones take a lot of memory.
fn workers(cores: usize) -> usize {
    (cores / 2).clamp(1, 4)
}

fn key(image: &Path) -> String {
    format!("image {}", image.display())
}

/// The file with a small copy of an image, made if there is none.
fn thumbnail(paths: &Paths, image: &Path) -> Option<PathBuf> {
    let changed = fs::metadata(image).ok()?.modified().ok()?;
    let changed = changed.duration_since(UNIX_EPOCH).ok()?.as_secs();
    // With the time, so that a changed image gets a new one.
    let name = format!("{}:{changed}", image.display());
    let name = glib::compute_checksum_for_string(glib::ChecksumType::Sha1, &name)?;
    let folder = paths.cache.join("wallpaper-thumbs");
    let small = folder.join(format!("{name}.png"));
    if small.exists() {
        return Some(small);
    }
    fs::create_dir_all(&folder).ok()?;
    // Under another name first, so that stopping midway leaves no broken one.
    let part = folder.join(format!("{name}.{}.tmp", process::id()));
    // The name before the colon keeps magick from reading one in the path.
    let kind = image.extension()?.to_str()?.to_ascii_lowercase();
    let made = run(&[
        "magick",
        // Several run at once.
        "-limit",
        "thread",
        "1",
        // Lets JPEGs be read at a part of their size, but no smaller than this.
        "-define",
        "jpeg:size=960x540",
        &format!("{kind}:{}", image.to_str()?),
        "-auto-orient",
        "-thumbnail",
        "480x270^",
        "-gravity",
        "center",
        "-extent",
        "480x270",
        &format!("png:{}", part.to_str()?),
    ]);
    if made.is_err() {
        let _ = fs::remove_file(&part);
        return None;
    }
    fs::rename(&part, &small).ok()?;
    Some(small)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_the_computer_some_room() {
        assert_eq!([1, 2, 4, 32].map(workers), [1, 1, 2, 4]);
    }
}
