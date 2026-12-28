//! The images of the desktop and the lock screen. Each theme can have its own.

use std::path::{Path, PathBuf};
use std::{fs, path};

use anyhow::{Context, Result, bail};
use deskd_core::command::run;
use deskd_core::config::{self, Change};
use deskd_core::hypr::Hypr;
use deskd_core::look::Look;
use deskd_core::paths::Paths;

use crate::files::{expand, link, shorten};
use crate::theme;

const KINDS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "jxl"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Desktop,
    Lockscreen,
}

impl Target {
    pub const ALL: [Self; 2] = [Self::Desktop, Self::Lockscreen];

    /// As written in look.toml and in the link's name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Lockscreen => "lockscreen",
        }
    }

    /// The link that hyprpaper or hyprlock reads.
    pub fn link(self, paths: &Paths) -> PathBuf {
        let links = paths.user_config.join("hypr/backgrounds");
        links.join(format!("{}.bg", self.name()))
    }

    /// The image in use.
    pub fn current(self, paths: &Paths) -> Option<PathBuf> {
        fs::read_link(self.link(paths)).ok()
    }

    /// The image that look.toml has for a theme.
    pub fn wanted(self, paths: &Paths, look: &Look, theme: &str) -> Option<PathBuf> {
        let images = look.wallpapers.get(theme)?;
        let image = match self {
            Self::Desktop => &images.desktop,
            Self::Lockscreen => &images.lockscreen,
        };
        image.as_ref().map(|image| expand(paths, image))
    }
}

/// The folder that images are chosen from.
pub fn folder(paths: &Paths) -> PathBuf {
    paths.home.join("Pictures/Wallpapers")
}

/// Every image in the folder and the folders in it.
pub fn list(paths: &Paths) -> Vec<PathBuf> {
    let mut images = Vec::new();
    collect(&folder(paths), &mut Vec::new(), &mut images);
    images.sort();
    images
}

fn collect(folder: &Path, seen: &mut Vec<PathBuf>, images: &mut Vec<PathBuf>) {
    // Links to folders are followed, and could lead around in circles.
    let Ok(real) = fs::canonicalize(folder) else {
        return;
    };
    if seen.contains(&real) {
        return;
    }
    seen.push(real);
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, seen, images);
        } else if path.is_file()
            && let Some(kind) = path.extension().and_then(|kind| kind.to_str())
            && KINDS.contains(&kind.to_ascii_lowercase().as_str())
        {
            images.push(path);
        }
    }
}

/// Use an image, and note it in look.toml for the theme in use.
pub fn set(paths: &Paths, hypr: Option<&Hypr>, target: Target, image: &Path) -> Result<()> {
    let image = path::absolute(expand(paths, image))?;
    if !image.is_file() {
        bail!("no such image: {}", image.display());
    }
    if let Some(theme) = theme::current(paths) {
        let table = format!("wallpapers.{theme}");
        let short = shorten(paths, &image);
        let short = short.to_str().context("the image's name isn't text")?;
        let change = (table.as_str(), target.name(), Change::Set(short.into()));
        config::edit(&Look::file(paths), &[change])?;
    }
    apply(paths, hypr, target, &image)
}

/// Use another image of the folder.
pub fn set_random(paths: &Paths, hypr: Option<&Hypr>, target: Target) -> Result<()> {
    let current = target.current(paths);
    let mut others = list(paths);
    others.retain(|image| Some(image) != current.as_ref());
    if others.is_empty() {
        bail!("no other images in {}", folder(paths).display());
    }
    let mut number = [0; 8];
    rustix::rand::getrandom(&mut number, rustix::rand::GetRandomFlags::empty())?;
    let index = usize::from_ne_bytes(number) % others.len();
    set(paths, hypr, target, &others[index])
}

/// Use the images that look.toml has for a theme.
pub fn restore(paths: &Paths, hypr: Option<&Hypr>, theme: &str, look: &Look) -> Result<()> {
    for target in Target::ALL {
        if let Some(image) = target.wanted(paths, look, theme)
            && target.current(paths).as_ref() != Some(&image)
        {
            if !image.is_file() {
                bail!("no such image: {}", image.display());
            }
            apply(paths, hypr, target, &image)?;
        }
    }
    Ok(())
}

fn apply(paths: &Paths, hypr: Option<&Hypr>, target: Target, image: &Path) -> Result<()> {
    let at = target.link(paths);
    link(image, &at).with_context(|| at.display().to_string())?;
    // hyprlock reads its link each time it starts.
    if target == Target::Lockscreen || run(&["pidof", "hyprpaper"]).is_err() {
        return Ok(());
    }
    let Some(hypr) = hypr else { return Ok(()) };
    let monitors = hypr.query("monitors")?;
    let monitors = monitors.as_array().into_iter().flatten();
    for name in monitors.filter_map(|monitor| monitor["name"].as_str()) {
        // hyprpaper splits this at commas, so it gets the link and not the image's name.
        let request = format!("{name}, {}, cover", at.display());
        run(&["hyprctl", "hyprpaper", "wallpaper", &request])?;
    }
    Ok(())
}

/// Make sure that both links lead to an image, for when the desktop starts. A broken one
/// gets the theme's image, or `~/Pictures/desktop.png` and the like.
pub fn repair(paths: &Paths) {
    let look = Look::load(paths).unwrap_or_default();
    let theme = theme::current(paths).unwrap_or_default();
    for target in Target::ALL {
        let at = target.link(paths);
        if at.is_file() {
            continue;
        }
        let pictures = paths.home.join("Pictures");
        let plain = ["png", "jpg", "jpeg", "svg"]
            .map(|kind| pictures.join(format!("{}.{kind}", target.name())));
        let mut images = target.wanted(paths, &look, &theme).into_iter().chain(plain);
        let done = match images.find(|image| image.is_file()) {
            Some(image) => link(&image, &at),
            None => {
                let name = target.name();
                eprintln!("deskd: no image for the {name}: no ~/Pictures/{name}.png or .jpg");
                let _ = fs::remove_file(&at);
                Ok(())
            }
        };
        if let Err(error) = done {
            eprintln!("deskd: {}: {error}", at.display());
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn home() -> (tempfile::TempDir, Paths) {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().to_owned();
        let paths = Paths {
            config: home.join(".config/deskd"),
            state: home.join(".local/state/deskd"),
            cache: home.join(".cache"),
            user_config: home.join(".config"),
            root: home.join("root"),
            home,
        };
        fs::create_dir_all(paths.home.join("Pictures/Wallpapers/more")).unwrap();
        fs::create_dir_all(paths.user_config.join("waybar")).unwrap();
        link(
            Path::new("colors-nord.css"),
            &paths.user_config.join("waybar/colors.css"),
        )
        .unwrap();
        (folder, paths)
    }

    fn image(paths: &Paths, name: &str) -> PathBuf {
        let path = paths.home.join("Pictures").join(name);
        fs::write(&path, "").unwrap();
        path
    }

    #[test]
    fn lists_images_in_every_folder() {
        let (_folder, paths) = home();
        let b = image(&paths, "Wallpapers/b.JPG");
        let a = image(&paths, "Wallpapers/more/a, x.png");
        image(&paths, "Wallpapers/notes.txt");
        fs::create_dir(paths.home.join("Pictures/Wallpapers/dir.png")).unwrap();
        link(&folder(&paths), &folder(&paths).join("more/around")).unwrap();
        assert_eq!(list(&paths), [b, a]);
    }

    #[test]
    fn each_theme_remembers_its_image() {
        let (_folder, paths) = home();
        let (one, two) = (image(&paths, "1.png"), image(&paths, "it's.png"));
        set(&paths, None, Target::Desktop, &one).unwrap();
        assert_eq!(Target::Desktop.current(&paths), Some(one.clone()));
        link(
            Path::new("colors-other.css"),
            &paths.user_config.join("waybar/colors.css"),
        )
        .unwrap();
        set(&paths, None, Target::Desktop, &two).unwrap();
        assert_eq!(
            fs::read_to_string(Look::file(&paths)).unwrap(),
            "[wallpapers.nord]\ndesktop = \"~/Pictures/1.png\"\n\n\
             [wallpapers.other]\ndesktop = \"~/Pictures/it's.png\"\n"
        );
        let look = Look::load(&paths).unwrap();
        restore(&paths, None, "nord", &look).unwrap();
        assert_eq!(Target::Desktop.current(&paths), Some(one));
        assert_eq!(Target::Lockscreen.current(&paths), None);
        // A theme without one keeps what is there.
        restore(&paths, None, "third", &look).unwrap();
        assert!(Target::Desktop.current(&paths).is_some());
        assert!(set(&paths, None, Target::Desktop, Path::new("~/none.png")).is_err());
    }

    #[test]
    fn random_is_another_one() {
        let (_folder, paths) = home();
        let first = image(&paths, "Wallpapers/1.png");
        let problem = set_random(&paths, None, Target::Lockscreen)
            .and_then(|()| set_random(&paths, None, Target::Lockscreen));
        assert!(problem.unwrap_err().to_string().contains("no other images"));
        assert_eq!(Target::Lockscreen.current(&paths), Some(first.clone()));
        let second = image(&paths, "Wallpapers/2.png");
        for wanted in [&second, &first, &second] {
            set_random(&paths, None, Target::Lockscreen).unwrap();
            assert_eq!(Target::Lockscreen.current(&paths).as_ref(), Some(wanted));
        }
    }

    #[test]
    fn broken_links_are_repaired() {
        let (_folder, paths) = home();
        let kept = image(&paths, "kept.png");
        link(&kept, &Target::Desktop.link(&paths)).unwrap();
        link(Path::new("/gone"), &Target::Lockscreen.link(&paths)).unwrap();
        repair(&paths);
        assert_eq!(Target::Desktop.current(&paths), Some(kept));
        assert_eq!(Target::Lockscreen.current(&paths), None);
        let plain = image(&paths, "lockscreen.jpg");
        repair(&paths);
        assert_eq!(Target::Lockscreen.current(&paths), Some(plain));
    }
}
