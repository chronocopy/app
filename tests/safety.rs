//! The rules that no change may break: what is never deleted, never written, never believed or never shown.

mod support;

use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

use chrono::Utc;
use chronocopy::{
    commands::{
        backup::{self, Options},
        progress::{Event, Progress},
    },
    domain::failure::{Code, Failure},
};
use support::{Env, at, back_up_at};

fn first_file(folder: &Path) -> std::path::PathBuf {
    let mut names: Vec<_> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).collect();
    names.sort();
    names.remove(0)
}

/// A stored file that no manifest refers to, which `cleanup --sweep` is meant to remove.
fn leave_an_orphan(env: &Env) -> std::path::PathBuf {
    let hex = blake3::hash(b"nobody needs this").to_hex().to_string();
    let path = env.repo().join("objects").join(&hex[..2]).join(&hex[2..4]).join(&hex);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "nobody needs this").unwrap();
    path
}

#[test]
fn maintenance_deletes_nothing_while_a_manifest_cannot_be_read() {
    let env = Env::new();
    // Two snapshots of one past day, so that `compress` has one to remove and reads the manifests.
    env.write("docs/a.txt", "first");
    back_up_at(&env, at(10, 9));
    env.write("docs/a.txt", "second version");
    back_up_at(&env, at(10, 15));
    let orphan = leave_an_orphan(&env);

    let snapshot = first_file(&env.repo().join("snapshots/testmac"));
    let good = fs::read(&snapshot).unwrap();
    fs::write(&snapshot, "not a manifest").unwrap();
    let before = (env.count("objects"), env.count("snapshots"), env.count("inventory"));

    for arguments in [
        &["cleanup", "--keep-days", "1", "--sweep", "--yes"][..],
        &["compress", "--after-days", "0", "--yes"],
        &["purge", "--yes", "docs"],
    ] {
        let run = env.run(arguments).exits(1);
        assert!(run.err.contains("cannot read manifest"), "{}", run.err);
        assert_eq!((env.count("objects"), env.count("snapshots"), env.count("inventory")), before);
        assert!(orphan.exists(), "{arguments:?} deleted something it could not account for");
    }

    // The same command does delete the orphan once everything can be read.
    fs::write(&snapshot, good).unwrap();
    env.run(&["cleanup", "--keep-days", "1", "--sweep", "--yes"]).exits(0);
    assert!(!orphan.exists());
}

#[test]
fn a_backup_that_cannot_write_leaves_no_snapshot() {
    let env = Env::new();
    env.write("docs/a.txt", "content");
    let objects = env.repo().join("objects");
    fs::set_permissions(&objects, fs::Permissions::from_mode(0o500)).unwrap();
    let writable = fs::File::create(objects.join("probe")).is_ok();
    let run = env.run(&["--json", "backup"]);
    fs::set_permissions(&objects, fs::Permissions::from_mode(0o755)).unwrap();
    if writable {
        return; // running as root: permissions do not stop it
    }

    let error = run.exits(1).json();
    assert_eq!(error["code"], "repository");
    for folder in ["snapshots", "inventory", "tmp", "locks"] {
        assert_eq!(env.count(folder), 0, "{folder}");
    }
    env.run(&["backup"]).exits(0);
    assert_eq!(env.count("snapshots"), 1);
}

#[test]
fn an_interrupted_backup_leaves_no_snapshot_and_no_lock() {
    let env = Env::new();
    for name in ["a", "b", "c"] {
        env.write(&format!("docs/{name}.txt"), name);
    }
    let mut session = env.session();
    let interrupt = session.interrupt.clone();
    // Ctrl-C after the first file is done.
    session.progress = Progress::new(move |event| {
        if matches!(event, Event::FileDone(..)) {
            interrupt.raise();
        }
    });
    let options = Options { dry_run: false, rehash: false, strict: false, break_lock: false, now: Utc::now() };
    let error = backup::run(&session, options).unwrap_err();

    assert_eq!(error.downcast_ref::<Failure>().map(|failure| failure.code), Some(Code::Interrupted));
    for folder in ["snapshots", "inventory", "tmp", "locks"] {
        assert_eq!(env.count(folder), 0, "{folder}");
    }
    env.run(&["backup"]).exits(0);
    assert_eq!(env.run(&["--json", "ls"]).json()["files"].as_array().unwrap().len(), 3);
}

#[test]
fn a_symlink_is_never_followed_and_special_files_are_not_backed_up() {
    let env = Env::new();
    env.configure("gitignore = true\n");
    env.write("docs/a.txt", "real");
    env.write("outside/list", "*.log\n");
    env.write("dev/x.log", "would be ignored by a real .gitignore");
    let link = |target: &str, name: &str| std::os::unix::fs::symlink(env.path(target), env.path(name)).unwrap();
    link("docs/a.txt", "docs/link.txt");
    link("dev", "docs/linked-folder");
    link("outside/list", "dev/.gitignore");
    let fifo = Command::new("mkfifo").arg(env.path("docs/pipe")).status().unwrap();
    assert!(fifo.success());

    let backup = env.run(&["--json", "backup"]).exits(0).json();
    assert!(backup["warnings"].as_array().unwrap().is_empty(), "{backup}");
    let ls = env.run(&["--json", "ls"]).exits(0).json();
    let mut paths: Vec<_> = ls["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let path = format!("{}/{}", f["source"].as_str().unwrap(), f["path"].as_str().unwrap());
            (path, !f["link_target"].is_null())
        })
        .collect();
    paths.sort();
    // The links are kept as links: nothing below `linked-folder`, and the linked `.gitignore` ignores nothing.
    let expected = [
        ("dev/.gitignore", true),
        ("dev/x.log", false),
        ("docs/a.txt", false),
        ("docs/link.txt", true),
        ("docs/linked-folder", true),
    ];
    assert_eq!(paths, expected.map(|(path, link)| (path.to_string(), link)));
}

/// A manifest is not trusted: a link and a file "below" it must not let the file land where the link points.
#[test]
fn a_link_from_a_manifest_is_never_written_through() {
    let env = Env::new();
    env.write("docs/inside/file.txt", "content");
    fs::create_dir(env.path("outside")).unwrap();
    env.run(&["backup"]).exits(0);

    rewrite_snapshot(&env, |manifest| {
        let files = manifest["files"].as_array_mut().unwrap();
        let mut link = files[0].clone();
        link["path"] = "inside".into();
        link["store"] = "link".into();
        link["mode"] = serde_json::Value::Null;
        link["link"] = env.path("outside").display().to_string().into();
        files.insert(0, link);
    });

    // Both into an empty folder, and again where the first run left its folders behind.
    for _ in 0..2 {
        // The link is left out, with a warning.
        env.run(&["restore", "--date", "latest", "--overwrite", "--to", &env.to("out")]).exits(2);
        assert_eq!(env.read("out/docs/inside/file.txt"), "content");
        assert!(!env.path("outside/file.txt").exists());
    }

    // A link that is already in the way stops the file.
    fs::remove_dir_all(env.path("out")).unwrap();
    fs::create_dir_all(env.path("out/docs")).unwrap();
    std::os::unix::fs::symlink(env.path("outside"), env.path("out/docs/inside")).unwrap();
    env.run(&["restore", "--date", "latest", "--overwrite", "--to", &env.to("out")]).exits(2);
    assert!(!env.path("outside/file.txt").exists());
}

/// Edits the only snapshot of the host, as someone with access to the share could.
fn rewrite_snapshot(env: &Env, edit: impl FnOnce(&mut serde_json::Value)) {
    let path = first_file(&env.repo().join("snapshots/testmac"));
    let mut manifest = serde_json::from_slice(&zstd::decode_all(&fs::read(&path).unwrap()[..]).unwrap()).unwrap();
    edit(&mut manifest);
    fs::write(&path, zstd::encode_all(&serde_json::to_vec(&manifest).unwrap()[..], 3).unwrap()).unwrap();
}

#[test]
fn a_repository_of_an_older_format_is_refused() {
    let env = Env::new();
    let descriptor = env.repo().join("repo.toml");
    let text = fs::read_to_string(&descriptor).unwrap().replace("format = 2", "format = 1");
    fs::write(&descriptor, text).unwrap();
    let run = env.run(&["backup"]).exits(1);
    assert!(run.err.contains("older format") && run.err.contains("repo init"), "{}", run.err);
}

#[test]
fn a_name_with_control_characters_cannot_draw_on_the_terminal() {
    let env = Env::new();
    let evil = "docs/evil\u{1b}[31m\nforged line.txt";
    env.write(evil, "content");
    env.run(&["backup"]).exits(0);

    let ls = env.run(&["ls"]).exits(0);
    assert!(ls.out.contains("evil?[31m?forged line.txt"), "{:?}", ls.out);
    assert!(!ls.out.contains('\u{1b}') && !ls.out.lines().any(|line| line.starts_with("forged")), "{:?}", ls.out);
    assert_eq!(env.run(&["--json", "ls"]).json()["files"][0]["path"], "evil\u{1b}[31m\nforged line.txt");

    // Problems and warnings name the file as well.
    fs::remove_dir_all(env.repo().join("objects")).unwrap();
    let check = env.run(&["check"]).exits(3);
    assert!(check.out.contains("used by testmac: docs/evil?[31m?forged line.txt"), "{:?}", check.out);
    let restore = |to: &str| env.run(&["restore", "--date", "latest", "--to", &env.to(to)]);
    env.write("out/docs/evil\u{1b}[31m\nforged line.txt", "already here");
    let again = restore("out");
    assert!(again.err.contains("evil?[31m?forged line.txt"), "{:?}", again.err);
    for text in [&check.out, &check.err, &again.out, &again.err] {
        assert!(!text.contains('\u{1b}'), "{text:?}");
    }
}

#[test]
fn the_old_command_names_are_gone_and_maintenance_respects_locks() {
    let env = Env::new();
    env.write("docs/a.txt", "a");
    env.run(&["backup"]).exits(0);
    for old in [&["list"][..], &["init"]] {
        assert_eq!(env.run_json(old).code, 1, "{old:?}");
    }

    let lock = "{\"host\":\"othermac\",\"pid\":1,\"started_at\":\"2026-12-20T00:00:00Z\"}";
    env.write("nas/repo/locks/othermac.lock", lock);
    for arguments in [
        &["cleanup", "--keep-days", "1", "--yes"][..],
        &["compress", "--after-days", "0", "--yes"],
        &["purge", "--yes", "docs"],
    ] {
        let run = env.run(&[&["--json"], arguments].concat()).exits(1);
        assert_eq!(run.json()["code"], "locked", "{arguments:?}");
    }
    env.run(&["cleanup", "--keep-days", "1", "--yes", "--break-lock"]).exits(0);
    assert!(!env.exists("nas/repo/locks/othermac.lock"));
}

#[test]
fn a_name_that_is_not_utf8_is_skipped_with_a_warning() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let env = Env::new();
    env.write("docs/ok.txt", "ok");
    let bad = env.path("docs").join(OsStr::from_bytes(b"bad\xff.txt"));
    if fs::write(&bad, "x").is_err() {
        return; // macOS file systems refuse such names, so only other systems can test this
    }
    let backup = env.run(&["--json", "backup"]).exits(2).json();
    assert!(backup["warnings"][0].as_str().unwrap().contains("not UTF-8"), "{backup}");
    assert_eq!(env.run(&["--json", "ls"]).json()["files"].as_array().unwrap().len(), 1);
}
