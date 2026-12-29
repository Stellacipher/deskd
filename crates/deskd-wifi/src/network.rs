//! Networks, out of the access points in range.

use std::collections::BTreeMap;

/// The ranges of frequencies, in the order shown.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Band {
    Two,
    Five,
    Six,
}

impl Band {
    pub const ALL: [Self; 3] = [Self::Two, Self::Five, Self::Six];

    pub fn of(frequency: u32) -> Self {
        match frequency {
            ..3000 => Self::Two,
            3000..5925 => Self::Five,
            _ => Self::Six,
        }
    }

    /// NetworkManager's name for it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Two => "bg",
            Self::Five => "a",
            Self::Six => "6GHz",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|band| band.key() == key)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Two => "2.4 GHz",
            Self::Five => "5 GHz",
            Self::Six => "6 GHz",
        }
    }
}

pub fn channel(frequency: u32) -> u32 {
    match frequency {
        2484 => 14,
        ..2484 => frequency.saturating_sub(2407) / 5,
        2485..5000 => frequency.saturating_sub(4000) / 5,
        5000..5925 => (frequency - 5000) / 5,
        5935 => 2,
        _ => frequency.saturating_sub(5950) / 5,
    }
}

/// What joining needs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Security {
    Open,
    Password,
    /// An old kind that this doesn't support.
    Wep,
    /// A user name too, as in companies.
    Enterprise,
}

impl Security {
    /// From an access point's flags. `wpa` and `rsn` are NM80211ApSecurityFlags.
    pub fn of(flags: u32, wpa: u32, rsn: u32) -> Self {
        const PSK: u32 = 0x100;
        const EAP: u32 = 0x200;
        const SAE: u32 = 0x400;
        const OWE: u32 = 0x800;
        const OWE_TM: u32 = 0x1000;
        const EAP_SUITE_B: u32 = 0x2000;
        let has = |bits| (wpa | rsn) & bits != 0;
        if has(PSK | SAE) {
            Self::Password
        } else if has(EAP | EAP_SUITE_B) {
            Self::Enterprise
        } else if has(OWE | OWE_TM) || flags & 1 == 0 {
            Self::Open
        } else {
            Self::Wep
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AccessPoint {
    pub path: String,
    pub ssid: Vec<u8>,
    pub strength: u8,
    pub frequency: u32,
    pub security: Security,
}

/// All access points with one name, as its strongest one. Open ones are a network of their
/// own, as anyone can give theirs the name of a protected one.
#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub ssid: Vec<u8>,
    pub strength: u8,
    pub security: Security,
    /// The strongest signal in each band.
    pub bands: BTreeMap<Band, u8>,
    pub point: String,
}

impl Network {
    pub fn is_open(&self) -> bool {
        self.security == Security::Open
    }
}

/// Hidden ones are left out.
pub fn group(points: Vec<AccessPoint>) -> Vec<Network> {
    let mut found: BTreeMap<(Vec<u8>, bool), Network> = BTreeMap::new();
    for point in points {
        if point.ssid.iter().all(|byte| *byte == 0) {
            continue;
        }
        let key = (point.ssid.clone(), point.security == Security::Open);
        let network = found.entry(key).or_insert(Network {
            ssid: point.ssid,
            strength: 0,
            security: point.security,
            bands: BTreeMap::new(),
            point: point.path.clone(),
        });
        let signal = network.bands.entry(Band::of(point.frequency)).or_default();
        *signal = point.strength.max(*signal);
        if point.strength > network.strength {
            network.strength = point.strength;
            network.security = point.security;
            network.point = point.path;
        }
    }
    found.into_values().collect()
}

pub fn signal_icon(strength: u8) -> &'static str {
    match strength {
        80.. => "󰤨",
        60.. => "󰤥",
        40.. => "󰤢",
        20.. => "󰤟",
        _ => "󰤯",
    }
}

/// Whether it can be a WPA password, or its key in hexadecimal digits.
pub fn is_password(text: &str) -> bool {
    (8..=63).contains(&text.len())
        || (text.len() == 64 && text.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Bytes per second.
pub fn rate(bytes: f64) -> String {
    let mut value = bytes;
    for unit in ["B/s", "KB/s", "MB/s"] {
        if value < 1024.0 {
            return if unit == "B/s" {
                format!("{value:.0} {unit}")
            } else {
                format!("{value:.1} {unit}")
            };
        }
        value /= 1024.0;
    }
    format!("{value:.1} GB/s")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(name: &[u8], strength: u8, frequency: u32, path: &str) -> AccessPoint {
        AccessPoint {
            path: path.into(),
            ssid: name.into(),
            strength,
            frequency,
            security: Security::Password,
        }
    }

    #[test]
    fn one_network_per_name_with_its_strongest_access_point() {
        let networks = group(vec![
            point(b"Home", 40, 2412, "1"),
            point(b"Home", 70, 5180, "2"),
            point(b"Home", 55, 5500, "3"),
            point(b"Cafe", 30, 6135, "4"),
            // Hidden.
            point(b"", 9, 2412, "5"),
            point(b"\0\0", 9, 2412, "6"),
        ]);
        assert_eq!(networks.len(), 2);
        assert_eq!(networks[0].bands, [(Band::Six, 30)].into());
        let home = &networks[1];
        assert_eq!((home.strength, home.point.as_str()), (70, "2"));
        assert_eq!(home.bands, [(Band::Two, 40), (Band::Five, 70)].into());
    }

    #[test]
    fn an_open_network_does_not_stand_in_for_a_protected_one() {
        let twin = AccessPoint {
            security: Security::Open,
            ..point(b"Cafe", 95, 2412, "twin")
        };
        let networks = group(vec![point(b"Cafe", 40, 2412, "real"), twin]);
        let found: Vec<_> = networks
            .iter()
            .map(|network| (network.security, network.point.as_str()))
            .collect();
        assert_eq!(
            found,
            [(Security::Password, "real"), (Security::Open, "twin")]
        );
    }

    #[test]
    fn security() {
        use Security::*;
        const PSK: u32 = 0x100;
        const EAP: u32 = 0x200;
        const SAE: u32 = 0x400;
        const OWE: u32 = 0x800;
        for ((flags, wpa, rsn), expected) in [
            ((1, 0, PSK), Password),
            ((1, PSK, 0), Password),
            ((1, 0, SAE), Password),
            ((1, 0, EAP), Enterprise),
            ((1, 0, PSK | EAP), Password),
            ((0, 0, OWE), Open),
            ((1, 0, 0), Wep),
            ((0, 0, 0), Open),
        ] {
            let found = Security::of(flags, wpa, rsn);
            assert_eq!(found, expected, "{flags} {wpa:x} {rsn:x}");
        }
    }

    #[test]
    fn passwords() {
        for good in ["12345678", &"x".repeat(63), &"aF".repeat(32)] {
            assert!(is_password(good));
        }
        for bad in ["", "1234567", &"x".repeat(64)] {
            assert!(!is_password(bad));
        }
    }

    #[test]
    fn every_strength_has_an_icon() {
        let mut icons: Vec<_> = (0..=100).map(signal_icon).collect();
        icons.dedup();
        assert_eq!(icons.len(), 5);
    }

    #[test]
    fn channels_and_rates() {
        let channels = [2412, 2472, 2484, 5180, 5825, 5955, 6135].map(channel);
        assert_eq!(channels, [1, 13, 14, 36, 165, 1, 37]);
        let rates = [0.0, 1023.0, 1536.0, 5.0 * 1024.0 * 1024.0].map(rate);
        assert_eq!(rates, ["0 B/s", "1023 B/s", "1.5 KB/s", "5.0 MB/s"]);
        assert_eq!(rate(3.0 * 1024f64.powi(4)), "3072.0 GB/s");
    }
}
