//! The committed documentation must match the binary. `UPDATE_DOCS=1 cargo test --test docs` rewrites it.

use std::{env, fs, path::Path};

use chronocopy::cli::docs;

#[test]
fn generated_documents_are_current() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let update = env::var_os("UPDATE_DOCS").is_some();
    let documents = [
        ("llms.txt", docs::llms_txt()),
        ("llms-full.txt", docs::llms_full()),
        ("docs/commands.md", docs::commands_md()),
        ("docs/config.md", docs::config_md()),
        ("docs/json.md", docs::json_md()),
    ];
    for (name, text) in documents {
        let path = root.join(name);
        if update {
            fs::write(&path, &text).unwrap();
        }
        let committed = fs::read_to_string(&path).unwrap_or_default();
        assert!(committed == text, "{name} is out of date: run `UPDATE_DOCS=1 cargo test --test docs`");
    }
}

#[test]
fn the_guide_leaves_the_json_formats_to_their_own_flag() {
    let (guide, formats) = (docs::llm_guide(), docs::json_md());
    assert!(!guide.contains("# JSON output") && guide.contains("llm-guide --json-formats"));
    assert!(docs::llms_full() == format!("{guide}\n{formats}"));
}

#[test]
fn the_changelog_has_a_section_for_this_version() {
    let changelog = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("CHANGELOG.md")).unwrap();
    let section = match env!("CARGO_PKG_VERSION") {
        "0.0.0" => "## [Unreleased]".into(),
        version => format!("## [{version}]"),
    };
    assert!(changelog.contains(&section), "CHANGELOG.md lacks {section}");
}

#[test]
fn the_example_config_loads() {
    let config = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/example-config.toml");
    chronocopy::infra::config::Config::load(&config).unwrap();
}
