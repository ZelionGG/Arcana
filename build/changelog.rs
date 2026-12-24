use semver::Version;
use serde::Deserialize;
use std::{env, fmt::Write, fs, path::PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Text {
    en: String,
    fr: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Section {
    icon: String,
    title: Text,
    notes: Vec<Text>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    #[serde(rename = "github_summary")]
    _github_summary: Option<String>,
    date: Text,
    sections: Vec<Section>,
}

pub fn generate() -> PathBuf {
    println!("cargo:rerun-if-changed=changelog");
    let mut releases = Vec::new();
    for entry in fs::read_dir("changelog").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let version = Version::parse(path.file_stem().unwrap().to_str().unwrap())
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert!(
            version.pre.is_empty() && version.build.is_empty(),
            "{}: expected a stable version",
            path.display()
        );
        let release: Release = serde_json::from_slice(&fs::read(&path).unwrap())
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        releases.push((version, release));
    }
    assert!(
        !releases.is_empty(),
        "changelog/ needs at least one release"
    );
    releases.sort_by(|a, b| b.0.cmp(&a.0));

    releases.truncate(10);
    let mut source = String::from(
        r#"
import { Icon, IconSet } from "@lucide";
struct Section { title: string, glyph: Icon, notes: [string] }
export struct Release { version: string, date: string, sections: [Section] }
export global ChangelogData {
    private property <bool> french: @tr("en") == "fr";
    out property <[Release]> releases: [
"#,
    );
    for (version, release) in releases {
        let text = |value: &Text| {
            for s in [&value.en, &value.fr] {
                assert!(
                    !s.trim().is_empty() && !s.contains(char::is_control),
                    "changelog/{version}.json: expected non-empty, single-line translations"
                );
            }
            format!("(self.french ? {:?} : {:?})", value.fr, value.en)
        };
        assert!(
            !release.sections.is_empty(),
            "changelog/{version}.json: missing sections"
        );
        writeln!(
            source,
            r#"{{ version: "{version}", date: {}, sections: ["#,
            text(&release.date)
        )
        .unwrap();
        for section in release.sections {
            let icon = section.icon;
            assert!(
                !icon.is_empty() && icon.bytes().all(|b| b.is_ascii_alphanumeric()),
                "changelog/{version}.json: invalid Lucide icon {icon:?}"
            );
            assert!(
                !section.notes.is_empty(),
                "changelog/{version}.json: missing notes for {icon}"
            );
            writeln!(
                source,
                "{{ title: {}, glyph: IconSet.{icon}, notes: [",
                text(&section.title)
            )
            .unwrap();
            for note in section.notes {
                writeln!(source, "{},", text(&note)).unwrap();
            }
            source.push_str("] },\n");
        }
        source.push_str("] },\n");
    }
    source.push_str("];\n}\n");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("releases.slint");
    fs::write(&output, source).unwrap();
    output
}
