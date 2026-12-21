//! Back up, wipe the sources, restore, and compare every file's hash, permissions, size and time.

mod support;

use std::{fs, os::unix::fs::PermissionsExt};

use support::{Env, noise, tree};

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
