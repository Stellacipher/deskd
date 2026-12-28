//! The file systems on this computer's disks.

#[derive(Clone, Debug, PartialEq)]
pub struct Mount {
    pub path: String,
    /// All sizes are as `df -h` writes them.
    pub size: String,
    pub used: String,
    pub free: String,
    /// How full it is, such as "45%".
    pub part: String,
    /// Whether it is a part of a btrfs disk, for which `df` tells the use of the whole
    /// disk. / is not: it stands for the disk.
    pub is_part: bool,
}

pub const DF: [&str; 13] = [
    "df",
    "-h",
    "--output=fstype,size,used,avail,pcent,target",
    "-x",
    "tmpfs",
    "-x",
    "devtmpfs",
    "-x",
    "squashfs",
    "-x",
    "overlay",
    "-x",
    "efivarfs",
];

/// From what DF prints, sorted by path.
pub fn parse(text: &str) -> Vec<Mount> {
    let lines = text.lines().skip(1);
    let mut mounts: Vec<Mount> = lines.filter_map(mount).collect();
    mounts.sort_by(|a, b| a.path.cmp(&b.path));
    mounts
}

fn mount(line: &str) -> Option<Mount> {
    let mut rest = line;
    let mut next = || {
        let (word, others) = rest.trim_start().split_once(' ')?;
        rest = others;
        Some(word.to_owned())
    };
    let (kind, size, used, free, part) = (next()?, next()?, next()?, next()?, next()?);
    let path = rest.trim_start().to_owned(); // can have spaces
    Some(Mount {
        is_part: kind == "btrfs" && path != "/",
        path,
        size,
        used,
        free,
        part,
    })
}

/// How much of a size this is, rounded up like `df` does. Both are as `du -h` writes them.
pub fn percent(used: &str, size: &str) -> Option<String> {
    let part = bytes(used)? / bytes(size).filter(|size| *size > 0.0)?;
    Some(format!("{}%", (part * 100.0).ceil()))
}

fn bytes(text: &str) -> Option<f64> {
    let digits = text.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let unit = match &text[digits.len()..] {
        "" => 0,
        unit => "KMGTPE".find(unit)? + 1,
    };
    // A comma in some languages.
    let number: f64 = digits.replace(',', ".").parse().ok()?;
    Some(number * 1024_f64.powi(unit as i32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_of_a_disk() {
        for (used, size, part) in [
            ("3.2G", "60G", Some("6%")),
            ("300M", "1.8T", Some("1%")),
            ("30G", "60G", Some("50%")),
            ("0", "60G", Some("0%")),
            ("?", "60G", None),
            ("1G", "0", None),
        ] {
            assert_eq!(percent(used, size).as_deref(), part, "{used} of {size}");
        }
    }

    #[test]
    fn mounts() {
        let text = "\
Type   Size  Used Avail Use% Mounted on
btrfs   60G  8.4G   50G  15% /home
vfat   100M   22M   79M  22% /boot/efi
btrfs   60G  8.4G   50G  15% /
ext4   1.8T  1.1T  700G  62% /run/media/me/My Disk
";
        let found = parse(text);
        let paths: Vec<&str> = found.iter().map(|mount| mount.path.as_str()).collect();
        assert_eq!(paths, ["/", "/boot/efi", "/home", "/run/media/me/My Disk"]);
        let parts: Vec<bool> = found.iter().map(|mount| mount.is_part).collect();
        assert_eq!(parts, [false, false, true, false]);
        let Mount {
            size,
            used,
            free,
            part,
            ..
        } = &found[3];
        assert_eq!([size, used, free, part], ["1.8T", "1.1T", "700G", "62%"]);
        assert_eq!(parse(""), []);
    }
}
