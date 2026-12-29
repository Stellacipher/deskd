use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use deskd_look::{AppearanceMenu, ThemeMenu, WallpaperMenu, follow};
use deskd_testing::Desk;
use deskd_ui::gdk::Key;

const LOOK: &str = ".config/deskd/look.toml";

fn link(desk: &Desk, path: &str) -> PathBuf {
    fs::read_link(desk.path(path)).unwrap_or_default()
}

fn hook(desk: &Desk, name: &str, commands: &str) {
    let path = format!(".config/deskd/hooks/theme.d/{name}");
    desk.write(&path, format!("#!/bin/sh\n{commands}\n"));
    fs::set_permissions(desk.path(&path), fs::Permissions::from_mode(0o755)).unwrap();
}

fn prepare(desk: &Desk) {
    for name in [
        "gsettings",
        "pkill",
        "swaync-client",
        "systemctl",
        "nautilus",
        "hyprctl",
    ] {
        desk.program(name, "");
    }
    desk.program("pgrep", "exit 1");
    desk.program("pidof", "");
    let mut list = String::new();
    for (name, label, mode) in [
        ("test", "Test", "dark"),
        ("rose-pine", "Rosé Pine", "dark"),
        ("day", "Day", "light"),
    ] {
        list += &format!(
            "[{name}]\nlabel = \"{label}\"\nmode = \"{mode}\"\n[{name}.extra]\nzed = \"Z {label}\"\n"
        );
        let colors = desk.read(".config/waybar/colors-test.css");
        desk.write(&format!(".config/waybar/colors-{name}.css"), colors);
        desk.write(&format!(".config/hypr/themes/{name}.lua"), "");
    }
    desk.write(".config/deskd/themes.toml", list);
    desk.write(".config/gtk-3.0/settings.ini", "mine");
    let variables = "$DESKD_THEME $DESKD_MODE $DESKD_EXTRA_ZED";
    let out = desk.path("hooked");
    hook(
        desk,
        "tell",
        &format!("echo \"{variables}\" >'{}'", out.display()),
    );
    desk.compositor.answer(
        "monitors",
        &serde_json::json!([{"name": "eDP-1"}, {"name": "DP-2"}]),
    );
}

fn themes(desk: &Desk) {
    desk.open("theme");
    assert_eq!(desk.selected(), "✓ Test");
    desk.type_text("rose");
    assert_eq!(desk.selected(), "Rosé Pine");
    desk.enter();
    assert!(desk.shows("Switching…"));
    desk.wait("the switch", || {
        desk.selected() == "✓ Rosé Pine" && !desk.shows("Switching…")
    });
    assert_eq!(
        link(desk, ".config/waybar/colors.css"),
        Path::new("colors-rose-pine.css")
    );
    assert_eq!(
        link(desk, ".config/hypr/theme.lua"),
        Path::new("themes/rose-pine.lua")
    );
    // Other apps are left to the hooks.
    assert_eq!(desk.read("hooked"), "rose-pine dark Z Rosé Pine\n");
    assert_eq!(desk.read(".config/gtk-3.0/settings.ini"), "mine");
    for app in ["alacritty", "rofi", "zed"] {
        assert!(!desk.path(&format!(".config/{app}")).exists(), "{app}");
    }
    assert_eq!(desk.read(LOOK), "theme = \"rose-pine\"\n");
    assert_eq!(desk.compositor.commands(), ["/reload"]);
    let log = desk.log().join("\n");
    for command in [
        "gsettings set org.gnome.desktop.interface color-scheme prefer-dark",
        "pkill -USR2 -x waybar",
    ] {
        assert!(log.contains(command), "{command} is not in {log}");
    }
    for other in ["swaync-client", "nautilus", "portal"] {
        assert!(!log.contains(other), "{other} is in {log}");
    }

    // A file that is missing.
    let colors = desk.path(".config/waybar/colors-day.css");
    let moved = colors.with_extension("moved");
    fs::rename(&colors, &moved).unwrap();
    desk.tap(Key::Escape);
    desk.type_text("light");
    desk.enter();
    desk.wait("the problem", || desk.shows("colors-day.css"));
    assert_eq!(
        link(desk, ".config/waybar/colors.css"),
        Path::new("colors-rose-pine.css")
    );

    // A hook that fails is named, and the theme is switched anyway.
    fs::rename(&moved, &colors).unwrap();
    hook(desk, "broken", "exit 1");
    desk.enter();
    desk.wait("the hook's name", || desk.shows("broken"));
    assert_eq!(
        link(desk, ".config/waybar/colors.css"),
        Path::new("colors-day.css")
    );
    assert_eq!(desk.read("hooked"), "day light Z Day\n");
    fs::remove_file(desk.path(".config/deskd/hooks/theme.d/broken")).unwrap();

    // Edited by hand.
    desk.write(LOOK, "theme = \"test\"\n");
    desk.host.reload_all();
    desk.wait("the edited theme", || {
        link(desk, ".config/waybar/colors.css") == Path::new("colors-test.css")
    });
    desk.write(LOOK, "theme = \"nope\"\n");
    desk.host.reload_all();
    let notes = std::cell::RefCell::new(Vec::new());
    desk.wait("the mistake", || {
        notes.borrow_mut().extend(desk.notes());
        !notes.borrow().is_empty()
    });
    assert!(notes.borrow()[0].contains("no theme \"nope\"; the themes are: day, rose-pine, test"));
    desk.write(LOOK, "");
    desk.host.reload_all();
    desk.check_sizes();
}

fn appearance(desk: &Desk) {
    desk.program("gsettings", "echo \"'Roboto Mono 12'\"");
    desk.open("appearance");
    desk.log();
    assert_eq!(desk.selected(), "Text size 18 ‹ ›");
    desk.tap(Key::Right);
    desk.tap(Key::Right);
    assert_eq!(desk.selected(), "Text size 20 ‹ ›");
    assert_eq!(desk.read(LOOK), "[text]\nsize = 20\n");
    assert_eq!(desk.host.look().px(15.0), 20);
    desk.wait("the font of apps", || {
        desk.read("log").contains("font-name Roboto Mono 13")
    });
    assert_eq!(desk.log().len(), 2, "once for both steps");
    desk.enter();
    desk.fill_in("40");
    desk.enter();
    assert!(desk.shows("Enter a number from 12 to 22"));
    desk.fill_in("12");
    desk.enter();
    assert_eq!(desk.selected(), "Text size 12 ‹ ›");
    desk.go_to("corners");
    desk.tap(Key::Left);
    assert_eq!(desk.selected(), "Rounded corners 10 ‹ ›");
    desk.go_to("animation");
    desk.tap(Key::Right);
    assert_eq!(desk.selected(), "Opening animation Slow ‹ ›");
    assert_eq!(desk.host.look().slide_ms(), 400);
    desk.tap(Key::r);
    desk.tap(Key::y);
    assert_eq!(desk.host.look(), Default::default());
    assert_eq!(
        desk.selected(),
        "Text size 18 ‹ ›",
        "Reset can't be used again"
    );
    desk.tap(Key::r);
    assert!(!desk.shows("Reset all"));

    desk.write(LOOK, "[text\n");
    desk.tap(Key::Right);
    assert!(desk.shows("Not saved: look.toml, line 1"));
    assert_eq!(desk.selected(), "Text size 18 ‹ ›");
    desk.write(LOOK, "");
    desk.notes();
    desk.check_sizes();
}

fn wallpapers(desk: &Desk) {
    desk.open("wallpaper");
    assert!(desk.shows("No images in ~/Pictures/Wallpapers"));
    desk.tap(Key::r);
    desk.wait("the problem", || desk.shows("no other images"));

    // Seven images: three lines, with one in the last.
    desk.program("magick", "exec /usr/bin/magick \"$@\"");
    let folder = desk.path("Pictures/Wallpapers");
    fs::create_dir_all(&folder).unwrap();
    for number in 1..=7 {
        let image = folder.join(format!("{number}, it's.png"));
        let made = std::process::Command::new("/usr/bin/magick")
            .args(["-size", "64x36", "xc:#3060a0"])
            .arg(&image)
            .status();
        assert!(made.unwrap().success());
    }
    desk.log();
    desk.open("wallpaper");
    desk.wait("the pictures", || {
        fs::read_dir(desk.path(".cache/wallpaper-thumbs")).is_ok_and(|files| {
            files
                .flatten()
                .filter(|file| file.path().extension().unwrap() == "png")
                .count()
                == 7
        })
    });
    let made = desk.log();
    let made: Vec<_> = made.iter().filter(|l| l.starts_with("magick")).collect();
    assert_eq!(made.len(), 7);
    let is_modest = |line: &&String| line.contains("-limit thread 1 -define jpeg:size=960x540 ");
    assert!(made.iter().all(is_modest), "{made:#?}");
    assert_eq!(desk.selected(), "✓ Desktop D");
    desk.go_to("1, it's");
    desk.tap(Key::Right);
    assert_eq!(desk.selected(), "2, it's");
    desk.tap(Key::Down);
    assert_eq!(desk.selected(), "5, it's");
    desk.tap(Key::Down);
    assert_eq!(desk.selected(), "7, it's", "the last line is shorter");
    desk.tap(Key::Right);
    assert_eq!(desk.selected(), "1, it's");
    desk.tap(Key::Up);
    assert_eq!(desk.selected(), "Lock screen L");
    desk.go_to("1, it's");
    desk.tap(Key::Left);
    desk.enter();
    desk.wait("the image", || desk.selected() == "✓ 7, it's");
    let bg = desk.path(".config/hypr/backgrounds/desktop.bg");
    assert_eq!(fs::read_link(&bg).unwrap(), folder.join("7, it's.png"));
    let log = desk.log();
    for monitor in ["eDP-1", "DP-2"] {
        let wanted = format!(
            "hyprctl hyprpaper wallpaper {monitor}, {}, cover",
            bg.display()
        );
        assert!(log.contains(&wanted), "{log:#?}");
    }
    assert_eq!(
        desk.read(LOOK),
        "[wallpapers.test]\ndesktop = \"~/Pictures/Wallpapers/7, it's.png\"\n"
    );
    // The lock screen has its own, and hyprpaper hears nothing of it.
    desk.tap(Key::l);
    assert!(desk.shows("✓") && !desk.shows("✓ 7"));
    desk.go_to("1, it's");
    desk.tap(Key::Right);
    desk.tap(Key::Right);
    desk.enter();
    desk.wait("the image", || desk.selected() == "✓ 3, it's");
    assert!(!desk.log().join("").contains("hyprctl"));
    desk.tap(Key::d);
    assert_eq!(desk.selected(), "✓ 7, it's");

    // By hand, and back to the image of the menu's last choice.
    desk.write(
        LOOK,
        "[wallpapers.test]\ndesktop = \"~/Pictures/Wallpapers/2, it's.png\"\n",
    );
    desk.host.reload_all();
    desk.wait("the edited image", || {
        fs::read_link(&bg).unwrap() == folder.join("2, it's.png")
    });
    desk.open("wallpaper");
    assert_eq!(desk.selected(), "✓ 2, it's");
    desk.idle(Duration::from_millis(50));
    desk.check_sizes();
}

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn look_menus() {
    let desk = Desk::new();
    prepare(&desk);
    desk.add::<ThemeMenu>();
    desk.add::<AppearanceMenu>();
    desk.add::<WallpaperMenu>();
    follow(&desk.host, &desk.context);
    themes(&desk);
    appearance(&desk);
    wallpapers(&desk);
}
