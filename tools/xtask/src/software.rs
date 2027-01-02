use crate::Arch;
use crate::ports;
use crate::userland::SYSTEM_CMDLINE;

pub struct Component {
    pub key: String,
    pub title: String,
    pub is_default: bool,
    paths: Vec<String>,
    services: &'static [&'static str],
    pub needs: &'static [&'static str],
}

pub const DESKTOP: &str = "desktop";
const NETWORK: &str = "network";
const WAYLAND: &str = "wayland";

struct Described {
    key: &'static str,
    title: &'static str,
    is_default: bool,
    paths: &'static [&'static str],
    services: &'static [&'static str],
    needs: &'static [&'static str],
}

const COMPONENTS: [Described; 7] = [
    Described {
        key: DESKTOP,
        title: "Nook desktop and its applications",
        is_default: true,
        paths: &[
            "bin/hxdisplay",
            "bin/nook*",
            "etc/nook.conf",
            "usr/share/nook/*",
            "usr/share/icons/*",
            "usr/share/applications/*",
            "usr/share/fonts/*",
        ],
        services: &["bin/hxdisplay>/svc/display"],
        needs: &[],
    },
    Described {
        key: WAYLAND,
        title: "Wayland compositor for ported applications",
        is_default: true,
        paths: &["bin/hxwayland", "usr/share/X11/*"],
        services: &[],
        needs: &[DESKTOP],
    },
    Described {
        key: NETWORK,
        title: "Network stack",
        is_default: true,
        paths: &["bin/hxnet", "lib/firmware/*"],
        services: &["bin/hxnet>/svc/net"],
        needs: &[],
    },
    Described {
        key: "audio",
        title: "Sound",
        is_default: true,
        paths: &["bin/hxaudio"],
        services: &["bin/hxaudio>/svc/audio"],
        needs: &[],
    },
    Described {
        key: "pantry",
        title: "pantry package manager",
        is_default: true,
        paths: &["bin/pantry", "etc/pantry/*", "var/lib/pantry/*", "var/cache/pantry/*"],
        services: &[],
        needs: &[NETWORK],
    },
    Described {
        key: "hxtop",
        title: "hxtop process monitor",
        is_default: true,
        paths: &["bin/hxtop"],
        services: &[],
        needs: &[],
    },
    Described {
        key: "tests",
        title: "Self tests and device probes (for developers)",
        is_default: false,
        paths: &[
            "bin/*-test",
            "bin/*-probe",
            "bin/*-storm",
            "bin/microhx-selftest",
            "etc/selftest/*",
            "usr/lib/hxlibc-test/*",
            "usr/share/hxutils/*",
        ],
        services: &[],
        needs: &[],
    },
];

fn matches(pattern: &str, path: &str) -> bool {
    if let Some(directory) = pattern.strip_suffix("/*") {
        return path
            .strip_prefix(directory)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    }
    match pattern.split_once('*') {
        Some((before, after)) => {
            path.len() >= before.len() + after.len() && path.starts_with(before) && path.ends_with(after)
        }
        None => path == pattern,
    }
}

pub fn available(arch: Arch) -> Vec<Component> {
    let own = COMPONENTS.iter().map(|c| Component {
        key: c.key.into(),
        title: c.title.into(),
        is_default: c.is_default,
        paths: c.paths.iter().map(|&path| path.into()).collect(),
        services: c.services,
        needs: c.needs,
    });
    let installed = ports::installed(arch);
    let ported = ports::programs()
        .filter(|(_, paths)| installed.iter().any(|(path, _)| path == paths[0]))
        .map(|(name, paths)| Component {
            key: name.into(),
            title: format!("{name} (third-party port)"),
            is_default: false,
            paths: paths.into_iter().map(String::from).collect(),
            services: &[],
            needs: if ports::uses_wayland(name) { &[WAYLAND] } else { &[] },
        });
    own.chain(ported).collect()
}

pub struct Software {
    pub components: Vec<(Component, bool)>,
}

impl Software {
    pub fn defaults(arch: Arch) -> Self {
        Self {
            components: available(arch)
                .into_iter()
                .map(|component| {
                    let is_default = component.is_default;
                    (component, is_default)
                })
                .collect(),
        }
    }

    pub fn is_whole(&self, arch: Arch) -> bool {
        Self::defaults(arch)
            .components
            .iter()
            .all(|(component, chosen)| !chosen || self.has(&component.key))
    }

    pub fn has(&self, key: &str) -> bool {
        self.components.iter().any(|(c, chosen)| *chosen && c.key == key)
    }

    pub fn set(&mut self, key: &str, wanted: bool) -> Result<(), String> {
        let at = self
            .components
            .iter()
            .position(|(c, _)| c.key == key)
            .ok_or_else(|| format!("unknown software `{key}`"))?;
        self.components[at].1 = wanted;
        let related: Vec<String> = match wanted {
            true => self.components[at].0.needs.iter().map(|&need| need.into()).collect(),
            false => self
                .components
                .iter()
                .filter(|(c, chosen)| *chosen && c.needs.contains(&key))
                .map(|(c, _)| c.key.clone())
                .collect(),
        };
        related.iter().try_for_each(|other| self.set(other, wanted))
    }

    pub fn includes(&self, path: &str) -> bool {
        let mut owners = self
            .components
            .iter()
            .filter(|(c, _)| c.paths.iter().any(|pattern| matches(pattern, path)))
            .peekable();
        owners.peek().is_none() || owners.any(|(_, chosen)| *chosen)
    }

    fn dropped_services(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        self.components
            .iter()
            .filter(|(_, chosen)| !chosen)
            .flat_map(|(c, _)| c.services)
            .filter_map(|service| service.split_once('>'))
    }

    pub fn cmdline(&self) -> String {
        let (programs, names): (Vec<&str>, Vec<&str>) = self.dropped_services().unzip();
        let words = SYSTEM_CMDLINE.split_ascii_whitespace().map(|word| {
            let Some(started) = word.strip_prefix("hxroot.start=") else {
                return word.to_string();
            };
            let kept: Vec<String> = started
                .split(',')
                .filter(|entry| !programs.iter().any(|program| entry.starts_with(&format!("{program}@"))))
                .map(|entry| without_names(entry, &names))
                .collect();
            format!("hxroot.start={}", kept.join(","))
        });
        words.collect::<Vec<_>>().join(" ")
    }
}

fn without_names(entry: &str, names: &[&str]) -> String {
    let mut parts = entry.split('<');
    let program = parts.next().unwrap_or_default().to_string();
    parts.fold(program, |line, part| {
        let (name, rest) = part.split_once('>').map_or((part, ""), |(name, rest)| (name, rest));
        match (names.contains(&name), rest) {
            (true, "") => line,
            (true, rest) => format!("{line}>{rest}"),
            (false, _) => format!("{line}<{part}"),
        }
    })
}

pub fn on_volume(cmdline: &str, volume: &str, version: &str) -> Result<String, String> {
    let mut line = cmdline.to_string();
    for (from, to) in [
        (
            "bin/hxfs@2<",
            format!(
                "bin/hxunlock@2</svc/console>/svc/disk-key,bin/hxslot@2:volume={volume}</svc/blk>/svc/slot,\
                 bin/hxfs@2:volume={volume}</svc/disk-key<"
            ),
        ),
        (":overlay=64<", format!(":root=volume:base={version}<")),
        ("!/cap/asid>/svc/proc<", "!/cap/asid>/svc/proc</svc/slot<".to_string()),
        ("bin/hxsetup@2</svc/blk</svc/fs</svc/swap>/svc/setup,", String::new()),
        ("</svc/setup", String::new()),
    ] {
        if !line.contains(from) {
            return Err(format!("the system command line has no {from:?}"));
        }
        line = line.replace(from, &to);
    }
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn software() -> Software {
        Software {
            components: COMPONENTS
                .iter()
                .map(|c| {
                    let component = Component {
                        key: c.key.into(),
                        title: c.title.into(),
                        is_default: c.is_default,
                        paths: c.paths.iter().map(|&path| path.into()).collect(),
                        services: c.services,
                        needs: c.needs,
                    };
                    (component, true)
                })
                .collect(),
        }
    }

    #[test]
    fn everything_keeps_the_whole_command_line() {
        let words: Vec<&str> = SYSTEM_CMDLINE.split_ascii_whitespace().collect();
        assert_eq!(software().cmdline(), words.join(" "));
    }

    #[test]
    fn dropping_a_service_removes_its_program_and_every_client() {
        let mut software = software();
        software.set(NETWORK, false).unwrap();
        software.set(DESKTOP, false).unwrap();
        let line = software.cmdline();
        for gone in ["bin/hxnet", "</svc/net", "bin/hxdisplay", "/svc/display"] {
            assert!(!line.contains(gone), "{gone} in {line}");
        }
        assert!(line.contains(">/svc/dev/net"));
        assert!(line.contains("</svc/audio"));
        assert!(!software.has("pantry") && !software.has(WAYLAND));
        assert!(!software.includes("bin/hxnet") && !software.includes("bin/nook-files"));
        assert!(software.includes("bin/hxsh") && software.includes("usr/share"));
        assert!(!software.includes("usr/share/fonts") && !software.includes("usr/share/fonts/noto/x"));
    }

    #[test]
    fn choosing_software_brings_what_it_needs() {
        let mut software = software();
        software.set(DESKTOP, false).unwrap();
        software.set(WAYLAND, true).unwrap();
        assert!(software.has(DESKTOP));
        assert!(software.set("nothing", true).is_err());
    }

    #[test]
    fn an_installed_system_names_its_volume() {
        let volume = "ab".repeat(16);
        let line = on_volume(SYSTEM_CMDLINE, &volume, "1.2").unwrap();
        assert!(line.contains(&format!("bin/hxfs@2:volume={volume}</svc/disk-key</svc/blk")));
        assert!(line.contains("bin/hxunlock@2</svc/console>/svc/disk-key,"));
        assert!(line.contains(&format!("bin/hxslot@2:volume={volume}</svc/blk>/svc/slot,")));
        assert!(line.contains(">/svc/proc</svc/slot<"));
        assert!(line.contains(":tmp=32:root=volume:base=1.2</svc/initrd"));
        assert!(!line.contains("overlay") && !line.contains("setup"));
    }
}
