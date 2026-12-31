//! `site`: adds the packages of one build to its channel's signed manifest
//! in the update site's folder (`<site>/<channel>/latest.json`, served by
//! GitHub Pages), and writes the site's download page.

use std::path::{Path, PathBuf};

use crate::manifest::{self, Entry};
use crate::package::{self, output};
use crate::{Opts, Result, SEED_VAR, parse};

const DOWNLOAD_PAGE: &str = include_str!("../site/index.html");
const INSTALL_SCRIPT: &str = include_str!("../site/install.sh");

/// What the page loads from next to it.
const PAGE_FILES: [(&str, &[u8]); 4] = [
    ("stash.svg", include_bytes!("../../../app/assets/icon/stash.svg")),
    (
        "IBMPlexSans-Regular.woff2",
        include_bytes!("../site/IBMPlexSans-Regular.woff2"),
    ),
    (
        "IBMPlexSans-SemiBold.woff2",
        include_bytes!("../site/IBMPlexSans-SemiBold.woff2"),
    ),
    (
        "IBMPlexSans-OFL.txt",
        include_bytes!("../../../app/assets/fonts/IBMPlexSans-OFL.txt"),
    ),
];

/// `site <dir> --channel <c> --build <n> --packages <dir> --releases <url> --tag <tag>`
pub fn run(args: &[String]) -> Result<()> {
    let (site, opts) = parse(args)?;
    let site = Path::new(site);
    let get = |name: &str| required(&opts, name);
    let channel = get("channel")?;
    if !manifest::CHANNELS.contains(&channel) {
        return Err(format!("unknown channel {channel:?}: dev or stable"));
    }
    let build: u64 = get("build")?.parse().map_err(|_| "--build must be a number")?;
    let releases = get("releases")?.trim_end_matches('/');
    let download = format!("{releases}/download/{}", get("tag")?);

    let seed = std::env::var(SEED_VAR).map_err(|_| format!("set {SEED_VAR} to the secret seed"))?;
    let seed = manifest::parse_seed(&seed).map_err(|e| format!("{SEED_VAR}: {e}"))?;
    let public_key = manifest::public_key(&seed);
    if let Ok(key) = std::env::var("STASH_UPDATE_KEY")
        && !key.trim().is_empty()
        && key.trim() != public_key
    {
        return Err(format!(
            "{SEED_VAR} doesn't belong to STASH_UPDATE_KEY: builds would reject their own updates"
        ));
    }
    let public = manifest::parse_public_key(&public_key)?;

    let root = PathBuf::from(output("git", &["rev-parse", "--show-toplevel"], None)?);
    let app = root.join("app");
    let version =
        package::pubspec_version(&std::fs::read_to_string(app.join("pubspec.yaml")).map_err(|e| e.to_string())?)?;
    let head = output("git", &["rev-parse", "HEAD"], Some(&root))?;
    let notes = if channel == "stable" {
        let tag = format!("app-v{version}");
        let tags = output("git", &["tag", "--points-at", "HEAD"], Some(&root))?;
        if !tags.lines().any(|t| t == tag) {
            return Err(format!("stable builds come from the release tag, and HEAD isn't {tag}"));
        }
        let changelog = std::fs::read_to_string(app.join("assets/CHANGELOG.md")).map_err(|e| e.to_string())?;
        changelog_section(&changelog, &version).ok_or(format!("CHANGELOG.md has no section for {version}"))?
    } else {
        let since = output(
            "git",
            &["describe", "--tags", "--match", "app-v*", "--abbrev=0"],
            Some(&root),
        )
        .ok();
        let range = since.map_or("HEAD".to_string(), |tag| format!("{tag}..HEAD"));
        let titles = output("git", &["log", "--format=%s", &range], Some(&root))?;
        dev_notes(titles.lines())
    };
    let shown_version = if channel == "stable" {
        version
    } else {
        format!("{version}+dev.{build}")
    };

    let packages_dir = get("packages")?;
    let mut packages: Vec<(package::Target, String, PathBuf)> = Vec::new();
    for item in std::fs::read_dir(packages_dir).map_err(|e| format!("{packages_dir}: {e}"))? {
        let path = item.map_err(|e| e.to_string())?.path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        if let Some(target) = package::target_of(&name) {
            packages.push((target, name, path));
        }
    }
    if packages.is_empty() {
        return Err(format!("no packages in {packages_dir}"));
    }

    let latest = site.join(channel).join("latest.json");
    let mut existing = match std::fs::read_to_string(&latest) {
        Ok(text) => Some(manifest::open(&text, &public).map_err(|e| format!("{}: {e}", latest.display()))?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", latest.display())),
    };
    let mut signed = String::new();
    for (target, name, path) in &packages {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let entry = Entry {
            version: &shown_version,
            build,
            protocol: stash_schema::PROTOCOL_VERSION,
            notes: &notes,
            url: &format!("{download}/{name}"),
            commit: Some(&head),
            older_than: &[],
            file: &bytes,
        };
        signed = manifest::update(existing, channel, target.key(), &entry, &seed)?;
        existing = Some(manifest::open(&signed, &public)?);
        eprintln!("{channel}: {} {shown_version} (build {build})", target.key());
    }
    std::fs::create_dir_all(site.join(channel)).map_err(|e| e.to_string())?;
    std::fs::write(&latest, signed).map_err(|e| format!("{}: {e}", latest.display()))?;
    // The page reads and verifies the manifests itself; writing it each time
    // keeps it in step with this tool's manifest format.
    std::fs::write(site.join("index.html"), download_page(&public_key, releases)).map_err(|e| e.to_string())?;
    std::fs::write(
        site.join("install.sh"),
        INSTALL_SCRIPT.replace("STASH_RELEASES_PLACEHOLDER", releases),
    )
    .map_err(|e| e.to_string())?;
    for (name, bytes) in PAGE_FILES {
        std::fs::write(site.join(name), bytes).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

fn required<'a>(opts: &'a Opts, name: &str) -> Result<&'a str> {
    opts.get(name).ok_or(format!("missing --{name}"))
}

/// The page, with the release key it verifies manifests against and the
/// releases page its links may point into.
fn download_page(public_key: &str, releases: &str) -> String {
    DOWNLOAD_PAGE
        .replace("STASH_UPDATE_KEY_PLACEHOLDER", public_key)
        .replace("STASH_RELEASES_PLACEHOLDER", releases)
}

/// The release's section of a release-please changelog, heading included.
fn changelog_section(changelog: &str, version: &str) -> Option<String> {
    let mut lines = changelog
        .lines()
        .skip_while(|l| !(l.starts_with(&format!("## [{version}]")) || l.starts_with(&format!("## {version} "))));
    let heading = lines.next()?;
    let body: Vec<&str> = lines.take_while(|l| !l.starts_with("## ")).collect();
    Some(format!("{heading}\n{}", body.join("\n")).trim().to_string())
}

/// Commit titles since the last release, as changelog sections the app
/// renders. Only the kinds release-please lists in release notes.
fn dev_notes<'a>(titles: impl Iterator<Item = &'a str>) -> String {
    let mut breaking = Vec::new();
    let mut sections: [(&str, &str, Vec<String>); 3] = [
        ("feat", "Features", Vec::new()),
        ("fix", "Fixes", Vec::new()),
        ("perf", "Performance", Vec::new()),
    ];
    for title in titles {
        let Some((kind, text)) = title.split_once(": ") else {
            continue;
        };
        let bang = kind.ends_with('!');
        let kind = kind.trim_end_matches('!');
        let kind = kind.split('(').next().unwrap_or(kind);
        // "(#123)" means nothing in the app, which doesn't link it.
        let text = match text.rsplit_once(" (#") {
            Some((t, rest)) if rest.ends_with(')') => t,
            _ => text,
        };
        if let Some((_, _, entries)) = sections.iter_mut().find(|(k, _, _)| *k == kind) {
            entries.push(text.to_string());
            if bang {
                breaking.push(text.to_string());
            }
        }
    }
    let mut out = String::new();
    let mut section = |title: &str, entries: &[String]| {
        if entries.is_empty() {
            return;
        }
        out.push_str(&format!("### {title}\n\n"));
        for e in entries {
            out.push_str(&format!("* {e}\n"));
        }
        out.push('\n');
    };
    section("⚠ BREAKING CHANGES", &breaking);
    for (_, title, entries) in &sections {
        section(title, entries);
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_one_section_from_the_changelog() {
        let changelog = "# Changelog\n\n## [0.3.0](https://x/compare) (2026-11-26)\n\n### Features\n\n* new\n\n## [0.2.0](https://x) (2026-10-31)\n\n### Fixes\n\n* old\n";
        let section = changelog_section(changelog, "0.3.0").unwrap();
        assert!(section.starts_with("## [0.3.0]"));
        assert!(section.contains("* new"));
        assert!(!section.contains("old"));
        assert!(changelog_section(changelog, "0.2.0").unwrap().ends_with("* old"));
        assert!(changelog_section(changelog, "0.4.0").is_none());
    }

    #[test]
    fn dev_notes_list_features_fixes_and_breaking_changes() {
        let titles = [
            "feat!: retime edits (#179)",
            "fix(ui): keep pairing secrets (#176)",
            "refactor: split files (#180)",
            "chore: release dev",
            "perf: faster sync",
            "not conventional",
        ];
        assert_eq!(
            dev_notes(titles.into_iter()),
            "### ⚠ BREAKING CHANGES\n\n* retime edits\n\n\
             ### Features\n\n* retime edits\n\n\
             ### Fixes\n\n* keep pairing secrets\n\n\
             ### Performance\n\n* faster sync"
        );
        assert_eq!(dev_notes(["chore: x"].into_iter()), "");
    }

    #[test]
    fn fills_in_the_download_page() {
        let page = download_page("KEY=", "https://github.com/o/r/releases");
        assert!(page.contains(r#"const releaseKey = "KEY=";"#));
        assert!(page.contains(r#"const releases = "https://github.com/o/r/releases";"#));
        assert!(!page.contains("PLACEHOLDER"));
    }

    #[test]
    fn writes_every_file_the_page_loads() {
        for (name, _) in PAGE_FILES.iter().filter(|(n, _)| !n.ends_with(".txt")) {
            assert!(DOWNLOAD_PAGE.contains(name), "{name}");
        }
        for part in DOWNLOAD_PAGE.split(&['"', '(', ')'][..]) {
            if [".webp", ".woff2", ".svg"].iter().any(|e| part.ends_with(e)) {
                assert!(PAGE_FILES.iter().any(|(n, _)| *n == part), "{part}");
            }
        }
    }
}
