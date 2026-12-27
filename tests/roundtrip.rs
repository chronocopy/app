//! Back up, wipe the sources, restore, and compare every file's hash, permissions, size and time.

mod support;

use std::{fs, os::unix::fs::PermissionsExt};

use support::{Env, extras, noise, tag, tree};

const FOLDERS: &[&str] = &["docs", "dev"];
/// Only the 3 MB file is over the limit, so it keeps one current copy and no history.
const LARGE: &str = "[large_files]\ndefault_limit = \"2MB\"\n";

fn first_state(env: &Env) {
    env.write_bytes("docs/plain.txt", b"hello");
    env.write_bytes("docs/empty", b"");
    env.write_bytes("docs/with space/accent \u{e9}\u{e1}.txt", b"names survive");
    env.write_bytes("docs/colon:name.txt", b"colon");
    env.write_bytes("docs/deep/er/and/deeper/file.bin", &noise(1, 700 * 1024));
    env.write_bytes("docs/random.bin", &noise(2, 1024 * 1024 + 17));
    env.write_bytes("dev/copy-a.bin", &noise(3, 300 * 1024));
    env.write_bytes("dev/other folder/copy-b.bin", &noise(3, 300 * 1024));
    env.write_bytes("dev/run.sh", b"#!/bin/sh\necho hi\n");
    fs::set_permissions(env.path("dev/run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    env.write_bytes("dev/private.key", b"secret");
    fs::set_permissions(env.path("dev/private.key"), fs::Permissions::from_mode(0o600)).unwrap();
    env.write_bytes("docs/big.bin", &noise(4, 3 * 1024 * 1024));
}

fn second_state(env: &Env) {
    env.write_bytes("docs/plain.txt", b"hello, changed");
    env.write_bytes("docs/random.bin", &noise(5, 900 * 1024));
    env.write_bytes("docs/new/added.txt", b"added later");
    env.remove("dev/copy-a.bin");
}

#[test]
fn back_up_wipe_restore_and_compare() {
    let env = Env::new();
    env.configure(LARGE);
    first_state(&env);
    env.run(&["backup"]).exits(0);
    let first = tree(&env.path(""), FOLDERS);

    second_state(&env);
    env.run(&["backup"]).exits(0);
    let second = tree(&env.path(""), FOLDERS);
    assert_ne!(first, second);

    // Both ways of checking agree that the repository is whole.
    env.run(&["check", "--quick"]).exits(0);
    env.run(&["check"]).exits(0);

    for folder in FOLDERS {
        fs::remove_dir_all(env.path(folder)).unwrap();
    }
    assert!(tree(&env.path(""), FOLDERS).is_empty());

    // The newest state comes back exactly, big file included.
    let latest = env.run(&["restore", "--date", "latest", "--to", &env.to("latest")]);
    latest.exits(0);
    assert_eq!(tree(&env.path("latest"), FOLDERS), second);

    // The older state comes back too, except that the big file is only available as its latest copy.
    env.run(&["restore", "--date", "~1", "--to", &env.to("older")]).exits(0);
    let mut older = tree(&env.path("older"), FOLDERS);
    assert_eq!(older.remove("docs/big.bin"), second.get("docs/big.bin").cloned());
    let mut expected = first;
    expected.remove("docs/big.bin");
    assert_eq!(older, expected);
}

#[test]
fn a_damaged_stored_file_is_caught_before_a_restore_trusts_it() {
    let env = Env::new();
    first_state(&env);
    env.run(&["backup"]).exits(0);

    // Same size, one flipped bit: the cheap check cannot see it, the full read-back can.
    let object = walkdir::WalkDir::new(env.repo().join("objects"))
        .into_iter()
        .map(Result::unwrap)
        .find(|entry| entry.file_type().is_file() && entry.metadata().unwrap().len() > 1000)
        .unwrap();
    let mut bytes = fs::read(object.path()).unwrap();
    bytes[500] ^= 0x01;
    fs::write(object.path(), bytes).unwrap();

    env.run(&["check", "--quick"]).exits(0);
    let check = env.run(&["--json", "check"]).exits(3).json();
    assert_eq!(check["damaged"].as_array().unwrap().len(), 1, "{check}");
}

fn link(env: &Env, target: &str, name: &str) {
    std::os::unix::fs::symlink(target, env.path(name)).unwrap();
}

#[test]
fn links_empty_folders_and_attributes_come_back() {
    let env = Env::new();
    env.write("docs/a.txt", "content");
    env.write("docs/sub/b.txt", "more");
    fs::create_dir_all(env.path("docs/empty/nested")).unwrap();
    fs::create_dir(env.path("docs/tagged folder")).unwrap();
    link(&env, "a.txt", "docs/relative");
    link(&env, "sub", "docs/to a folder");
    link(&env, "/nowhere/at all", "dev/dangling");
    tag(&env, "docs/a.txt", "colour", b"red");
    tag(&env, "docs/sub", "note", b"a folder with files");
    tag(&env, "docs/tagged folder", "note", b"an empty one");
    env.run(&["backup"]).exits(0);
    let first = extras(&env.path(""), FOLDERS);
    assert_eq!(first["docs/relative"], "-> a.txt");
    assert_eq!(first["docs/empty/nested/"], "");

    // Only a tag and a link target change: the time of the file does not.
    tag(&env, "docs/a.txt", "colour", b"blue");
    fs::remove_file(env.path("docs/relative")).unwrap();
    link(&env, "sub/b.txt", "docs/relative");
    let report = env.run(&["--json", "backup"]).exits(0).json();
    let docs = &report["sources"][0];
    assert_eq!(docs["attributes_changed"][0]["path"], "a.txt", "{report}");
    assert_eq!(docs["modified"][0]["path"], "relative", "{report}");
    assert!(report["snapshot"].is_string(), "{report}");
    let second = extras(&env.path(""), FOLDERS);
    assert_ne!(first, second);
    let unchanged = env.run(&["--json", "backup"]).exits(0).json();
    assert!(unchanged["snapshot"].is_null(), "{unchanged}");

    for folder in FOLDERS {
        fs::remove_dir_all(env.path(folder)).unwrap();
        fs::create_dir(env.path(folder)).unwrap();
    }
    for (date, out, expected) in [("latest", "latest", &second), ("~1", "older", &first)] {
        env.run(&["restore", "--date", date, "--to", &env.to(out)]).exits(0);
        assert_eq!(&extras(&env.path(out), FOLDERS), expected, "{date}");
        // Restoring again into the same place leaves it as it is.
        env.run(&["restore", "--date", date, "--overwrite", "--to", &env.to(out)]).exits(0);
        assert_eq!(&extras(&env.path(out), FOLDERS), expected, "{date} again");
    }
}

#[test]
fn a_deleted_link_and_an_older_target_can_be_restored() {
    let env = Env::new();
    env.write("docs/a.txt", "content");
    link(&env, "first", "docs/moved");
    link(&env, "a.txt", "docs/gone");
    env.run(&["backup"]).exits(0);
    fs::remove_file(env.path("docs/gone")).unwrap();
    fs::remove_file(env.path("docs/moved")).unwrap();
    link(&env, "second", "docs/moved");
    env.run(&["backup"]).exits(0);

    env.run(&["restore", "--deleted", "--date", "latest", "--to", &env.to("deleted")]).exits(0);
    assert_eq!(fs::read_link(env.path("deleted/docs/gone")).unwrap().to_str(), Some("a.txt"));
    env.run(&["restore", "--version", "1", "docs/moved", "--to", &env.to("older")]).exits(0);
    assert_eq!(fs::read_link(env.path("older/docs/moved")).unwrap().to_str(), Some("first"));
    env.run(&["check"]).exits(0);
}

#[test]
fn purging_a_folder_takes_it_out_of_the_history() {
    let env = Env::new();
    env.write("docs/a.txt", "content");
    fs::create_dir(env.path("docs/secret project")).unwrap();
    env.run(&["backup"]).exits(0);
    fs::remove_dir(env.path("docs/secret project")).unwrap();
    env.run(&["purge", "--yes", "docs/secret project"]).exits(0);
    env.run(&["restore", "--date", "~0", "--to", &env.to("out")]).exits(0);
    assert!(!env.exists("out/docs/secret project"));
}

/// Large values are stored as objects. ext4 on the Linux CI cannot hold one this large.
#[cfg(target_os = "macos")]
#[test]
fn large_attributes_are_stored_once_checked_repaired_and_kept_while_in_use() {
    let env = Env::new();
    let icon = noise(7, 200 * 1024);
    env.write("docs/a.txt", "content");
    env.write("docs/b.txt", "other content");
    fs::create_dir(env.path("docs/folder")).unwrap();
    for path in ["docs/a.txt", "docs/b.txt", "docs/folder"] {
        tag(&env, path, "icon", &icon);
    }
    env.run(&["backup"]).exits(0);
    // Two contents and one icon, however many have it.
    assert_eq!(env.count("objects"), 3);
    let backed_up = extras(&env.path(""), FOLDERS);
    env.run(&["restore", "--date", "latest", "--to", &env.to("out")]).exits(0);
    assert_eq!(extras(&env.path("out"), FOLDERS), backed_up);

    let hex = blake3::hash(&icon).to_hex().to_string();
    let object = env.repo().join("objects").join(&hex[..2]).join(&hex[2..4]).join(&hex);
    fs::remove_file(&object).unwrap();
    let check = env.run(&["--json", "check"]).exits(3).json();
    assert_eq!(check["missing"].as_array().unwrap().len(), 1, "{check}");
    env.run(&["check", "--repair"]).exits(0);
    assert_eq!(fs::read(&object).unwrap(), icon);

    // Still in use by the others after one file and its history are gone.
    env.remove("docs/a.txt");
    env.run(&["purge", "--yes", "docs/a.txt"]).exits(0);
    env.run(&["cleanup", "--keep-days", "1", "--sweep", "--yes"]).exits(0);
    assert!(object.exists());
    env.run(&["check"]).exits(0);

    env.remove("docs/b.txt");
    fs::remove_dir(env.path("docs/folder")).unwrap();
    env.run(&["purge", "--yes", "docs"]).exits(0);
    assert!(!object.exists(), "nothing needs it any more");
}

/// macOS hands a resource fork out in parts, so reading only the first one would cut it short.
#[cfg(target_os = "macos")]
#[test]
fn a_resource_fork_comes_back_whole() {
    let env = Env::new();
    env.write("docs/a.txt", "content");
    let fork = noise(8, 200 * 1024);
    fs::write(env.path("docs/a.txt/..namedfork/rsrc"), &fork).unwrap();
    env.run(&["backup"]).exits(0);
    env.run(&["restore", "--date", "latest", "--to", &env.to("out")]).exits(0);
    assert_eq!(fs::read(env.path("out/docs/a.txt/..namedfork/rsrc")).unwrap(), fork);
}
