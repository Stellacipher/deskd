use super::*;

/// (pid, parent, name, arguments)
type Row<'a> = (i32, i32, &'a str, &'a [&'a str]);

fn name_of(pid: i32, rows: &[Row]) -> String {
    let folder = tempfile::tempdir().unwrap();
    let mut processes = HashMap::new();
    for (pid, parent, name, arguments) in rows {
        let process = folder.path().join("proc").join(pid.to_string());
        fs::create_dir_all(&process).unwrap();
        fs::write(process.join("cmdline"), arguments.join("\0") + "\0").unwrap();
        processes.insert(
            *pid,
            Process {
                name: (*name).to_owned(),
                parent: *parent,
                ticks: 0,
            },
        );
    }
    Names::new(folder.path(), &processes).program(pid)
}

fn in_unit(unit: &str) -> Option<String> {
    app_of_unit(unit)
}

#[test]
fn the_top_of_the_tree_gives_the_name() {
    let rows: &[Row] = &[
        (1, 0, "systemd", &["/usr/lib/systemd/systemd"]),
        (10, 1, "Hyprland", &["Hyprland"]),
        (20, 10, "kitty", &["/usr/bin/kitty"]),
        (30, 20, "helper", &["helper"]),
        (40, 30, "deeper", &["deeper"]),
    ];
    assert_eq!(name_of(40, rows), "kitty");
    assert_eq!(name_of(10, rows), "Hyprland");
}

#[test]
fn programs_in_a_terminal_count_for_themselves() {
    let rows: &[Row] = &[
        (20, 1, "kitty", &["kitty"]),
        (30, 20, "fish", &["-fish"]),
        (40, 30, "cargo", &["/usr/bin/cargo", "build"]),
        (50, 40, "rustc", &["rustc"]),
    ];
    assert_eq!(name_of(50, rows), "cargo");
}

#[test]
fn shells_that_only_start_something_are_skipped() {
    let rows: &[Row] = &[
        (10, 1, "Hyprland", &["Hyprland"]),
        (20, 10, "sh", &["sh", "-c", "waybar"]),
        (30, 20, "waybar", &["waybar"]),
        (40, 10, "sh", &["/bin/sh", "-c", "loop"]),
    ];
    assert_eq!(name_of(30, rows), "waybar");
    assert_eq!(name_of(40, rows), "sh");
}

#[test]
fn scripts_have_their_own_name() {
    for (arguments, expected) in [
        (
            &["python3.14", "-u", "/home/x/hyprbar.py"][..],
            "hyprbar.py",
        ),
        (&["bash", "/x/clock-field.sh"], "clock-field.sh"),
        (&["python3", "-c", "print()"], "python3"),
        (&["/usr/lib/firefox --type tab"], "firefox"),
        (&["nodes", "x.js"], "nodes"),
        (&["/"], "comm"),
    ] {
        assert_eq!(name_of(5, &[(5, 1, "comm", arguments)]), expected);
    }
    // No arguments at all.
    assert_eq!(name_of(5, &[(5, 1, "comm", &[])]), "comm");
}

#[test]
fn java_programs_are_named_after_their_class_or_jar() {
    for (arguments, expected) in [
        (
            &[
                "/usr/bin/java",
                "-cp",
                "a.jar",
                "-Xmx1g",
                "net.runelite.client.RuneLite",
            ][..],
            "RuneLite",
        ),
        (&["java", "-jar", "/opt/tool.jar", "x"], "tool"),
        (&["java", "-m", "a.b/c.d.Main"], "Main"),
        (&["java", "-version"], "java"),
    ] {
        // Even inside another program.
        let rows: &[Row] = &[(4, 1, "java", arguments)];
        assert_eq!(name_of(4, rows), expected);
    }
}

#[test]
fn kernel_threads_are_one_program() {
    let rows: &[Row] = &[(2, 0, "kthreadd", &[]), (7, 2, "kworker/0:1", &[])];
    assert_eq!(name_of(2, rows), "kernel");
    assert_eq!(name_of(7, rows), "kernel");
}

#[test]
fn a_loop_of_parents_ends() {
    // Ids get used again while reading.
    let rows: &[Row] = &[(4, 5, "a", &["a"]), (5, 4, "b", &["b"])];
    assert!(["a", "b"].contains(&name_of(4, rows).as_str()));
}

#[test]
fn units_name_their_app() {
    for (unit, expected) in [
        ("app-librewolf.desktop-12.scope", Some("librewolf")),
        ("app-foo.desktop@autostart.service", Some("foo")),
        ("app-flatpak-com.adamcake.Bolt-123.scope", Some("Bolt")),
        ("app-Hyprland-kitty-1a2b.scope", Some("Hyprland-kitty")),
        ("app-a-b.service", Some("a")),
        ("app-x.slice", None),
        ("session-2.scope", None),
        ("app-.scope", None),
    ] {
        assert_eq!(in_unit(unit).as_deref(), expected, "{unit}");
    }
}
