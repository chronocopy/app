//! The binary from the outside: back up, change things, and get everything back.

mod support;

use std::{
    fs::{self, File},
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
    time::SystemTime,
};

use chronocopy::domain::types::HostName;
use support::{Env, at, back_up_at, extras, tag, tree};

const SMALL_LIMIT: &str = "[large_files]\ndefault_limit = \"10\"\n";

#[test]
fn back_up_change_and_restore() {
    let env = Env::new();
    env.write("docs/notes.txt", "first");
    env.write("docs/old.txt", "to be deleted");
    env.write("dev/app/main.rs", "fn main() {}");
    env.write("dev/app/node_modules/x.js", "ignored");

    let diff = env.run(&["--json", "diff"]).exits(0).json();
    assert_eq!(diff["schema"], "chronocopy.diff/1");
    assert_eq!(diff["transfer"]["history"]["files"], 3);
    assert_eq!(env.count("objects"), 0, "diff changes nothing");

    env.run(&["backup"]).exits(0);
    env.write("docs/notes.txt", "second version");
    env.remove("docs/old.txt");
    env.write("docs/new.txt", "new");
    let backup = env.run(&["--json", "backup"]).exits(0).json();
    let docs = &backup["sources"][0];
    assert_eq!(docs["added"][0]["path"], "new.txt");
    assert_eq!(docs["modified"][0]["path"], "notes.txt");
    assert_eq!(docs["deleted"][0]["path"], "old.txt");

    env.run(&["restore", "--date", "~1", "--to", &env.to("first")]).exits(0);
    assert_eq!(env.read("first/docs/notes.txt"), "first");
    assert_eq!(env.read("first/docs/old.txt"), "to be deleted");
    assert_eq!(env.read("first/dev/app/main.rs"), "fn main() {}");
    assert!(!env.exists("first/docs/new.txt") && !env.exists("first/dev/app/node_modules"));
    let modified = |path: &str| fs::metadata(env.path(path)).unwrap().modified().unwrap();
    assert_eq!(modified("first/dev/app/main.rs"), modified("dev/app/main.rs"));

    env.run(&["restore", "--version", "~1", "--to", &env.to("previous"), "docs/notes.txt"]).exits(0);
    assert_eq!(env.read("previous/docs/notes.txt"), "first");

    env.run(&["restore", "--deleted", "--to", &env.to("gone")]).exits(0);
    assert_eq!(env.read("gone/docs/old.txt"), "to be deleted");
    assert!(!env.exists("gone/docs/notes.txt"));

    let versions = env.run(&["--json", "versions", "docs"]).exits(0).json();
    let changes = |file: usize| -> Vec<String> {
        versions["files"][file]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["change"].as_str().unwrap().into())
            .collect()
    };
    assert_eq!(changes(1), ["added", "modified"]);
    assert_eq!(changes(2), ["added", "deleted"]);

    let list = env.run(&["--json", "snapshots"]).exits(0).json();
    assert_eq!(list["snapshots"].as_array().unwrap().len(), 2);
    assert_eq!(list["snapshots"][1]["index"], "~0");
    assert_eq!(list["snapshots"][1]["new_bytes"], "second version".len() + "new".len());
    assert!(env.run(&["ls", "--deleted"]).exits(0).out.contains("docs/old.txt"));
    let status = env.run(&["status"]).exits(0).out;
    assert!(status.contains("deleted files (kept)") && status.contains("\nScheduler "), "{status}");
    env.run(&["check"]).exits(0);
}

#[test]
fn changes_lists_what_differs_between_two_snapshots() {
    let env = Env::new();
    let paths = |report: &serde_json::Value, list: &str| -> Vec<String> {
        let files = report[list].as_array().unwrap();
        files.iter().map(|f| format!("{}/{}", f["source"].as_str().unwrap(), f["path"].as_str().unwrap())).collect()
    };
    let changes = |arguments: &[&str]| env.run_json(&[&["changes"], arguments].concat()).exits(0).json();
    let lists = |report: &serde_json::Value| {
        ["added", "modified", "deleted", "no_longer_backed_up"].map(|list| paths(report, list))
    };
    let none: [Vec<String>; 4] = Default::default();

    let error = env.run(&["changes"]).exits(1);
    assert!(error.err.contains("no snapshots yet"), "{}", error.err);

    for file in ["docs/early.txt", "docs/notes.txt", "docs/old.txt", "docs/skip.log", "docs/touched.txt", "dev/run.sh"]
    {
        env.write(file, "first");
    }
    env.run(&["backup"]).exits(0);
    let first = changes(&[]);
    assert_eq!(first["schema"], "chronocopy.changes/1");
    assert!(first["from"].is_null(), "{first}");
    assert_eq!(paths(&first, "added").len(), 6);
    assert!(env.run(&["changes"]).exits(0).out.starts_with("Changes up to "));

    env.remove("docs/early.txt");
    env.run(&["backup"]).exits(0);

    env.write("docs/notes.txt", "second version");
    env.write("docs/new.txt", "new");
    env.write("docs/touched.txt", "first");
    env.remove("docs/old.txt");
    fs::set_permissions(env.path("dev/run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    let excluded =
        fs::read_to_string(env.path("config.toml")).unwrap().replace("repo =", "exclude = [\"*.log\"]\nrepo =");
    fs::write(env.path("config.toml"), excluded).unwrap();
    env.run(&["backup"]).exits(0);

    // What the last backup did: a new time or new permissions alone are not a change.
    let last = changes(&[]);
    assert_eq!(
        lists(&last),
        [vec!["docs/new.txt"], vec!["docs/notes.txt"], vec!["docs/old.txt"], vec!["docs/skip.log"]]
    );
    assert_eq!(last["modified"][0]["size"], "second version".len());
    assert_eq!(last["deleted"][0]["size"], "first".len());
    let text = env.run(&["changes"]).exits(0).out;
    assert!(text.contains("\n~ ") && text.contains("docs/notes.txt"), "{text}");
    assert!(text.ends_with("1 added, 1 changed, 1 deleted, 1 no longer backed up.\n"), "{text}");

    assert_eq!(paths(&changes(&["--from", "~2"]), "deleted"), ["docs/early.txt", "docs/old.txt"]);
    let middle = changes(&["--to", "~1"]);
    assert_eq!(middle["from"], first["to"]);
    assert_eq!(lists(&middle), [vec![], vec![], vec!["docs/early.txt".to_string()], vec![]]);

    assert_eq!(lists(&changes(&["--from", "latest"])), none);
    assert!(env.run(&["changes", "--from", "latest"]).exits(0).out.ends_with("No changes.\n"));
    let error = env.run_json(&["changes", "--from", "latest", "--to", "~1"]).exits(1).json();
    assert_eq!(error["code"], "usage");

    assert_eq!(lists(&changes(&["dev"])), none);
    let narrowed = changes(&["docs", "--exclude", "docs/n*"]);
    assert_eq!(lists(&narrowed), [vec![], vec![], vec!["docs/old.txt".to_string()], vec!["docs/skip.log".to_string()]]);
}

#[test]
fn only_real_changes_write_a_snapshot_and_identical_content_is_stored_once() {
    let env = Env::new();
    env.write("docs/a.txt", "same content");
    env.write("dev/b.txt", "same content");
    env.run(&["backup"]).exits(0);
    assert_eq!(env.count("objects"), 1);
    assert!(env.run(&["backup"]).exits(0).out.contains("no snapshot"));
    assert_eq!(env.count("snapshots"), 1);

    // Touched only: recorded, so it is not hashed again, but not reported as a change.
    env.write("docs/a.txt", "same content");
    let backup = env.run(&["--json", "backup"]).exits(0).json();
    assert_eq!(backup["sources"].as_array().unwrap().len(), 0);
    assert_eq!(env.count("snapshots"), 2);
    assert_eq!(env.count("objects"), 1);
    assert_eq!(env.count("tmp"), 0);
}

#[test]
fn a_stale_inventory_gives_way_to_the_newest_snapshot() {
    let env = Env::new();
    env.write("docs/a.txt", "a");
    env.run(&["backup"]).exits(0);
    let inventory = env.repo().join("inventory/testmac.json.zst");
    let stale = fs::read(&inventory).unwrap();
    env.write("docs/b.txt", "b");
    env.run(&["backup"]).exits(0);
    fs::write(&inventory, stale).unwrap();
    assert!(env.run(&["backup"]).exits(0).out.contains("no snapshot"));
}

#[test]
fn names_with_spaces_accents_and_colons_survive() {
    let env = Env::new();
    env.configure(SMALL_LIMIT);
    let small = "docs/Árvíztűrő mappa/12:30 jegyzet.txt";
    let large = "docs/Árvíztűrő mappa/nagy fájl [1].bin";
    env.write(small, "kicsi");
    env.write(large, "ez egy nagy fájl");
    env.run(&["backup"]).exits(0);
    env.run(&["cleanup", "--keep-days", "1", "--yes"]).exits(0);
    env.run(&["check"]).exits(0);
    env.run(&["restore", "--date", "latest", "--to", &env.to("out")]).exits(0);
    assert_eq!(env.read(&small.replacen("docs", "out/docs", 1)), "kicsi");
    assert_eq!(env.read(&large.replacen("docs", "out/docs", 1)), "ez egy nagy fájl");
}

#[test]
fn permissions_are_backed_up_and_restored() {
    let env = Env::new();
    env.configure(SMALL_LIMIT);
    env.write("dev/run.sh", "#!/bin/sh");
    env.write("dev/key", "a large secret key");
    let chmod = |path: &str, mode| fs::set_permissions(env.path(path), fs::Permissions::from_mode(mode)).unwrap();
    let mode = |path: &str| fs::metadata(env.path(path)).unwrap().permissions().mode() & 0o7777;
    chmod("dev/run.sh", 0o644);
    chmod("dev/key", 0o600);
    env.run(&["backup"]).exits(0);

    chmod("dev/run.sh", 0o755);
    let diff = env.run(&["diff"]).exits(0);
    assert!(diff.out.contains("1 permissions changed"), "{}", diff.out);
    let backup = env.run(&["--json", "backup"]).exits(0).json();
    assert_eq!(backup["sources"][0]["permissions_changed"][0]["path"], "run.sh");
    assert_eq!(backup["transfer"]["history"]["files"], 0);
    assert_eq!(env.count("snapshots"), 2);
    assert!(env.run(&["backup"]).exits(0).out.contains("no snapshot"));

    env.run(&["restore", "--date", "latest", "--to", &env.to("new")]).exits(0);
    assert_eq!((mode("new/dev/run.sh"), mode("new/dev/key")), (0o755, 0o600));
    env.run(&["restore", "--date", "~1", "--to", &env.to("old")]).exits(0);
    assert_eq!(mode("old/dev/run.sh"), 0o644);

    // A read-only file can be restored again over its earlier restore.
    chmod("dev/run.sh", 0o444);
    env.run(&["backup"]).exits(0);
    for _ in 0..2 {
        env.run(&["restore", "--date", "latest", "--overwrite", "--to", &env.to("ro")]).exits(0);
        assert_eq!(mode("ro/dev/run.sh"), 0o444);
    }
}

#[test]
fn a_large_files_copy_is_looked_for_from_the_newest_snapshot_back() {
    let env = Env::new();
    env.configure(SMALL_LIMIT);
    env.write("dev/big.bin", "large content one");
    back_up_at(&env, at(9, 12));
    env.write("dev/big.bin", "large content, second");
    back_up_at(&env, at(8, 12));

    // The newest snapshot names the copy, so a damaged older one is never read.
    let oldest = fs::read_dir(env.repo().join("snapshots/testmac")).unwrap();
    let oldest = oldest.map(|entry| entry.unwrap().path()).min().unwrap();
    let good = fs::read(&oldest).unwrap();
    fs::write(&oldest, "damaged").unwrap();
    env.run(&["restore", "--date", "latest", "--to", &env.to("newest")]).exits(0);
    assert_eq!(env.read("newest/dev/big.bin"), "large content, second");
    fs::write(&oldest, good).unwrap();

    // Once no longer backed up, the copy is described only further back than one round of reads.
    env.configure(&format!("include = [\"*.txt\"]\n{SMALL_LIMIT}"));
    for day in (1..=6).rev() {
        env.write("dev/a.txt", &"a".repeat(day as usize));
        back_up_at(&env, at(day, 12));
    }
    let restore =
        env.run(&["--json", "restore", "--date", "~7", "--to", &env.to("out"), "dev/big.bin"]).exits(0).json();
    assert_eq!(restore["latest_copy_only"][0]["path"], "big.bin");
    assert_eq!(restore["files"][0]["size"], "large content, second".len());
    assert_eq!(env.read("out/dev/big.bin"), "large content, second");
}

#[test]
fn large_files_keep_one_current_copy() {
    let env = Env::new();
    env.configure(SMALL_LIMIT);
    env.write("docs/big.bin", "large content one");
    env.run(&["backup"]).exits(0);
    env.write("docs/big.bin", "large content, second");
    env.run(&["backup"]).exits(0);
    assert_eq!(env.count("objects"), 0);
    assert_eq!(env.read("nas/repo/current/testmac/docs/big.bin"), "large content, second");

    let restore = env.run(&["--json", "restore", "--date", "~1", "--to", &env.to("out")]).exits(0).json();
    assert_eq!(restore["latest_copy_only"][0]["path"], "big.bin");
    assert_eq!(env.read("out/docs/big.bin"), "large content, second");
    let error = env.run(&["restore", "--version", "~1", "--to", &env.to("v1"), "docs/big.bin"]).exits(1);
    assert!(error.err.contains("only their newest copy"), "{}", error.err);

    // A changed limit moves unchanged files between the two stores.
    env.configure("");
    env.run(&["backup"]).exits(0);
    assert_eq!(env.count("objects"), 1);
    env.run(&["check"]).exits(0);
}

#[test]
fn a_missing_or_emptied_source_is_never_a_deletion() {
    let env = Env::new();
    env.write("docs/a.txt", "a");
    env.write("dev/b.txt", "b");
    env.run(&["backup"]).exits(0);

    fs::remove_dir_all(env.path("docs")).unwrap();
    env.write("dev/c.txt", "c");
    let backup = env.run(&["--json", "backup"]).exits(2).json();
    assert!(backup["warnings"][0].as_str().unwrap().contains("docs"));
    fs::create_dir(env.path("docs")).unwrap();
    env.run(&["backup"]).exits(2);
    env.run(&["backup", "--strict"]).exits(1);

    let ls = env.run(&["--json", "ls"]).exits(0).json();
    assert_eq!(ls["files"].as_array().unwrap().len(), 3);
    assert!(env.run(&["--json", "ls", "--deleted"]).exits(0).json()["files"].as_array().unwrap().is_empty());
}

#[test]
fn an_unreadable_folder_keeps_its_last_backup() {
    let env = Env::new();
    env.write("docs/locked/a.txt", "a");
    env.write("docs/b.txt", "b");
    env.run(&["backup"]).exits(0);
    let chmod = |mode| fs::set_permissions(env.path("docs/locked"), fs::Permissions::from_mode(mode)).unwrap();
    chmod(0o000);
    let run = env.run(&["--json", "backup"]);
    chmod(0o700);
    assert!(run.exits(2).json()["sources"].as_array().unwrap().is_empty());
    assert_eq!(env.run(&["--json", "ls"]).json()["files"].as_array().unwrap().len(), 2);
}

#[test]
fn excluding_a_file_is_not_deleting_it() {
    let env = Env::new();
    env.write("docs/keep.txt", "k");
    env.write("docs/skip.log", "s");
    env.run(&["backup"]).exits(0);
    env.configure("[retention]\nkeep_days = 30\n");
    let excluded =
        fs::read_to_string(env.path("config.toml")).unwrap().replace("repo =", "exclude = [\"*.log\"]\nrepo =");
    fs::write(env.path("config.toml"), excluded).unwrap();
    let backup = env.run(&["--json", "backup"]).exits(0).json();
    assert_eq!(backup["sources"][0]["no_longer_backed_up"][0]["path"], "skip.log");
    assert!(env.run(&["--json", "ls", "--deleted"]).json()["files"].as_array().unwrap().is_empty());
    let versions = env.run(&["versions", "docs/skip.log"]).exits(0).out;
    assert!(versions.contains("no longer backed up"), "{versions}");
}

#[test]
fn gitignore_files_are_obeyed_and_newly_ignored_files_are_not_deletions() {
    let env = Env::new();
    // The `dev` source comes last in the test config, so these lines belong to it.
    env.configure("gitignore = true\ngitignore_keep = [\".env\"]\n");
    env.write("dev/one/.gitignore", "target/\n.env\n*.log\n");
    env.write("dev/one/main.rs", "fn main() {}");
    env.write("dev/one/.env", "SECRET=1");
    env.write("dev/one/debug.log", "noise");
    env.write("dev/one/target/debug/app", "binary");
    env.write("dev/two/.gitignore", "/dist\n");
    env.write("dev/two/dist/bundle.js", "built");
    env.write("dev/two/src/dist/kept.js", "source");
    env.write("dev/two/later.txt", "soon ignored");
    env.write("dev/two/out/a.txt", "folder soon ignored");
    // `docs` did not ask for it.
    env.write("docs/.gitignore", "*.txt\n");
    env.write("docs/notes.txt", "notes");

    env.run(&["backup"]).exits(0);
    env.run(&["restore", "--date", "latest", "--to", &env.to("first")]).exits(0);
    for present in ["dev/one/.gitignore", "dev/one/main.rs", "dev/one/.env", "dev/two/src/dist/kept.js"] {
        assert!(env.exists(&format!("first/{present}")), "{present}");
    }
    assert!(env.exists("first/docs/notes.txt"));
    for absent in ["dev/one/debug.log", "dev/one/target", "dev/two/dist"] {
        assert!(!env.exists(&format!("first/{absent}")), "{absent}");
    }

    env.write("dev/two/.gitignore", "/dist\nlater.txt\nout/\n");
    let backup = env.run(&["--json", "backup"]).exits(0).json();
    let dev = &backup["sources"][0];
    let paths = |list: &str| -> Vec<&str> {
        dev[list].as_array().unwrap().iter().map(|file| file["path"].as_str().unwrap()).collect()
    };
    assert_eq!(paths("no_longer_backed_up"), ["two/later.txt", "two/out/a.txt"]);
    assert!(paths("deleted").is_empty());
    assert!(!env.run(&["ls", "--deleted"]).exits(0).out.contains("later.txt"));

    let purge = env.run(&["--json", "purge", "--dry-run", "dev/two/later.txt", "dev/two/out"]).exits(0).json();
    assert_eq!(purge["files"].as_array().unwrap().len(), 2);
    assert!(purge["warnings"].as_array().unwrap().is_empty(), "{purge}");
    let purge = env.run(&["--json", "purge", "--dry-run", "dev/one/.env"]).exits(2).json();
    assert!(purge["warnings"][0].as_str().unwrap().contains("copy again"));

    let check = env.run(&["config", "check"]).exits(0).out;
    assert!(check.contains("gitignore obeyed") && check.contains("keep      .env"), "{check}");
}

#[test]
fn config_evaluate_lists_what_diff_sees_and_still_does_after_a_backup() {
    let env = Env::new();
    env.configure("gitignore = true\ngitignore_keep = [\".env\"]\n[large_files]\ndefault_limit = \"20B\"\n");
    env.write("dev/one/.gitignore", "target/\n.env\n*.log\n");
    env.write("dev/one/main.rs", "fn main() {}");
    env.write("dev/one/.env", "SECRET=1");
    env.write("dev/one/debug.log", "noise");
    env.write("dev/one/target/debug/app", "binary");
    env.write("dev/one/node_modules/lib.js", "excluded by config");
    env.write("dev/one/big.bin", &"x".repeat(40));
    env.write("docs/.gitignore", "*.txt\n");
    env.write("docs/notes.txt", "gitignore is off for docs");

    let evaluated = |env: &Env| -> Vec<String> {
        let json = env.run(&["--json", "config", "evaluate"]).exits(0).json();
        assert_eq!(json["schema"], "chronocopy.config-evaluate/1");
        let mut paths: Vec<String> = json["sources"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|source| {
                let name = source["name"].as_str().unwrap();
                source["files"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(move |f| format!("{name}/{}", f["path"].as_str().unwrap()))
            })
            .collect();
        paths.sort();
        paths
    };

    // Before any backup everything is `added`, so `diff` and `config evaluate` must agree.
    let diff = env.run(&["--json", "diff"]).exits(0).json();
    let mut added: Vec<String> = diff["sources"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|source| {
            let name = source["name"].as_str().unwrap();
            source["added"].as_array().unwrap().iter().map(move |f| format!("{name}/{}", f["path"].as_str().unwrap()))
        })
        .collect();
    added.sort();
    let listed = evaluated(&env);
    assert_eq!(listed, added);
    assert_eq!(
        listed,
        [
            "dev/one/.env",
            "dev/one/.gitignore",
            "dev/one/big.bin",
            "dev/one/main.rs",
            "docs/.gitignore",
            "docs/notes.txt"
        ]
    );

    // After the backup `diff` has nothing to say, but the list is the same, and needs no NAS.
    env.run(&["backup"]).exits(0);
    assert!(env.run(&["--json", "diff"]).exits(0).json()["sources"].as_array().unwrap().is_empty());
    std::fs::remove_dir_all(env.path("nas")).unwrap();
    assert_eq!(evaluated(&env), listed);

    let text = env.run(&["config", "evaluate"]).exits(0).out;
    assert!(text.contains("big.bin  (current only)") && !text.contains("main.rs  (current only)"), "{text}");
    assert!(text.contains("6 files") && text.contains("in total"), "{text}");

    env.write("dev/one/src/bin/tool.rs", "fn main() {}");
    let text = env.run(&["config", "evaluate", "--level", "1"]).exits(0).out;
    assert!(text.contains("one/  (5 files)") && text.contains("(2 files directly here)"), "{text}");
    assert!(!text.contains("main.rs") && text.contains("7 files"), "{text}");
    let json = env.run(&["--json", "config", "evaluate", "--level", "2"]).exits(0).json();
    let dev = json["sources"].as_array().unwrap().iter().find(|source| source["name"] == "dev").unwrap();
    assert!(dev["files"].as_array().unwrap().is_empty(), "{dev}");
    assert!(dev["folders"].as_array().unwrap().iter().any(|f| f["path"] == "one/src" && f["files"] == 1), "{dev}");
}

#[test]
fn purge_needs_confirmation_and_spares_other_hosts() {
    let env = Env::new();
    env.write("docs/secret.txt", "shared secret");
    env.write("docs/mine.log", "only mine");
    env.configure_as("other", "");
    env.run(&["backup"]).exits(0);
    env.configure_as("testmac", "");
    env.run(&["backup"]).exits(0);

    let preview = env.run(&["--json", "purge", "--dry-run", "docs"]).exits(2).json();
    assert_eq!(preview["files"].as_array().unwrap().len(), 2);
    // The other host still has the same two files.
    assert_eq!(preview["freed"]["files"], 0);
    env.run(&["purge", "docs"]).exits(4);
    assert_eq!(env.run(&["--json", "ls"]).json()["files"].as_array().unwrap().len(), 2);

    let purged = env.run(&["purge", "--yes", "docs/**/*.log"]).exits(2);
    assert!(purged.err.contains("will copy again"), "{}", purged.err);
    env.configure_as("other", "");
    env.run(&["purge", "--yes", "docs/**/*.log"]).exits(2);
    assert_eq!(env.count("objects"), 1, "the purged content is gone once no host refers to it");
    env.run(&["check"]).exits(0);
}

#[test]
fn check_finds_damage() {
    let env = Env::new();
    env.configure(SMALL_LIMIT);
    env.write("docs/a.txt", "small");
    env.write("docs/big.bin", "a large file here");
    env.run(&["backup"]).exits(0);

    // What an interrupted run leaves behind: a newer copy than the snapshot knows.
    env.write("nas/repo/current/testmac/docs/big.bin", "replaced later, longer");
    let check = env.run(&["--json", "check"]).exits(2).json();
    assert!(check["warnings"][0].as_str().unwrap().contains("newer"));

    let object = walkdir::WalkDir::new(env.repo().join("objects"))
        .into_iter()
        .map(Result::unwrap)
        .find(|entry| entry.file_type().is_file())
        .unwrap();
    fs::write(object.path(), "SMALL").unwrap();
    env.run(&["check", "--quick"]).exits(2);
    let check = env.run(&["--json", "check"]).exits(3).json();
    assert_eq!(check["damaged"][0]["used_by"][0], "testmac: docs/a.txt");
    fs::remove_file(object.path()).unwrap();
    env.run(&["check", "--quick"]).exits(3);
}

#[test]
fn rehash_replaces_a_deleted_bad_file() {
    let env = Env::new();
    env.configure(SMALL_LIMIT);
    env.write("docs/a.txt", "small");
    env.write("docs/big.bin", "a large file here");
    env.run(&["backup"]).exits(0);
    fs::remove_dir_all(env.repo().join("objects")).unwrap();
    fs::remove_dir_all(env.repo().join("current")).unwrap();
    env.run(&["check"]).exits(3);
    env.run(&["backup", "--rehash"]).exits(0);
    env.run(&["check"]).exits(0);
}

/// The file in `objects/` that holds `content`.
fn object(env: &Env, content: &str) -> PathBuf {
    let hex = blake3::hash(content.as_bytes()).to_hex().to_string();
    env.repo().join("objects").join(&hex[..2]).join(&hex[2..4]).join(hex)
}

#[test]
fn repair_writes_damaged_and_missing_files_again() {
    for quick in [false, true] {
        let env = Env::new();
        env.configure(SMALL_LIMIT);
        env.write("docs/a.txt", "small");
        env.write("docs/big.bin", "a large file here");
        env.write("docs/rot.bin", "another large file");
        env.run(&["backup"]).exits(0);

        let current = env.repo().join("current/testmac/docs");
        fs::write(object(&env, "small"), "damaged").unwrap();
        fs::remove_file(current.join("big.bin")).unwrap();
        // Older than the snapshot, so it is damage and not the copy of an interrupted backup.
        fs::write(current.join("rot.bin"), "rotten").unwrap();
        File::options()
            .write(true)
            .open(current.join("rot.bin"))
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH)
            .unwrap();

        let mode: &[&str] = if quick { &["--quick"] } else { &[] };
        let check = env.run(&[&["--json", "check", "--repair"], mode].concat()).exits(0).json();
        assert_eq!(check["repaired"].as_array().unwrap().len(), 3, "{check}");
        assert!(check["missing"].as_array().unwrap().is_empty() && check["damaged"].as_array().unwrap().is_empty());
        assert_eq!(fs::read_to_string(object(&env, "small")).unwrap(), "small");
        assert_eq!(fs::read_to_string(current.join("big.bin")).unwrap(), "a large file here");
        assert_eq!(fs::read_to_string(current.join("rot.bin")).unwrap(), "another large file");
        assert_eq!((env.count("tmp"), env.count("locks")), (0, 0));
        env.run(&["check"]).exits(0);

        fs::remove_file(object(&env, "small")).unwrap();
        let text = env.run(&["check", "--repair"]).exits(0).out;
        assert!(text.contains("REPAIRED  objects/") && text.contains("used by testmac: docs/a.txt"), "{text}");
        assert!(text.contains("1 repaired, all good"), "{text}");
    }
}

#[test]
fn repair_only_uses_a_file_that_is_still_backed_up_and_unchanged() {
    let env = Env::new();
    env.write("docs/changed.txt", "small");
    env.write("docs/gone.txt", "going");
    env.write("dev/excluded.txt", "tiny");
    env.run(&["backup"]).exits(0);
    for content in ["small", "going", "tiny"] {
        fs::write(object(&env, content), "damaged").unwrap();
    }
    // The same size as before, so only the hash tells.
    env.write("docs/changed.txt", "other");
    env.remove("docs/gone.txt");
    let config = env.read("config.toml").replace(r#"["node_modules"]"#, r#"["node_modules", "excluded.txt"]"#);
    env.write("config.toml", &config);

    let check = env.run(&["--json", "check", "--repair"]).exits(3).json();
    assert_eq!(check["damaged"].as_array().unwrap().len(), 3, "{check}");
    assert!(check["repaired"].as_array().unwrap().is_empty(), "{check}");
    for content in ["small", "going", "tiny"] {
        assert_eq!(fs::read_to_string(object(&env, content)).unwrap(), "damaged");
    }
}

#[test]
fn another_macs_large_file_is_repaired_on_that_mac() {
    let env = Env::new();
    env.configure_as("other", SMALL_LIMIT);
    env.write("docs/big.bin", "a large file here");
    env.run(&["backup"]).exits(0);
    fs::remove_file(env.repo().join("current/other/docs/big.bin")).unwrap();

    env.configure(SMALL_LIMIT);
    let check = env.run(&["--json", "check", "--repair"]).exits(3).json();
    assert_eq!(check["missing"][0]["used_by"][0], "other: docs/big.bin");
    let warning = check["warnings"][0].as_str().unwrap();
    assert!(warning.ends_with("`chronocopy check --repair` on other"), "{warning}");

    env.configure_as("other", SMALL_LIMIT);
    env.run(&["check", "--repair"]).exits(0);
}

#[test]
fn only_a_repair_takes_a_lock() {
    let env = Env::new();
    env.write("docs/a.txt", "small");
    env.run(&["backup"]).exits(0);
    let session = env.session();
    let _cleanup = session.repo.lock_for_maintenance(&HostName::parse("othermac").unwrap(), false).unwrap();

    env.run(&["check"]).exits(0);
    let locked = env.run_json(&["check", "--repair"]).exits(1).json();
    assert!(locked["hint"].as_str().unwrap().contains("--break-lock"), "{locked}");
    env.run(&["check", "--break-lock"]).exits(1);
    env.run(&["check", "--repair", "--break-lock"]).exits(0);
}

#[test]
fn progress_goes_to_stderr_and_leaves_the_report_alone() {
    let env = Env::new();
    env.configure(SMALL_LIMIT);
    env.write("docs/a.txt", "small");
    env.write("docs/twin.txt", "small");
    env.write("docs/big.bin", &"large ".repeat(500_000));

    let dry = env.run(&["backup", "--dry-run"]).exits(0);
    assert!(dry.err.is_empty(), "{}", dry.err);
    // `--json` keeps stderr quiet too.
    let quiet = env.run(&["--json", "backup", "--rehash"]).exits(0);
    assert_eq!(quiet.json()["schema"], "chronocopy.backup/1");
    assert!(quiet.err.is_empty(), "{}", quiet.err);
    let hidden = env.run(&["backup", "--rehash", "--no-progress"]).exits(0);
    assert!(hidden.err.is_empty(), "{}", hidden.err);
    let backup = env.run(&["backup", "--rehash"]).exits(0);
    assert!(backup.err.contains("Scanning sources"), "{}", backup.err);
    assert!(backup.err.contains("docs/twin.txt  (already stored)"), "{}", backup.err);
    assert!(backup.err.contains("[100%]"), "{}", backup.err);
    // A pipe gets whole lines only, without the live line or its escape codes.
    assert!(!backup.err.contains(['\r', '\x1b']));

    for check in [&["check"][..], &["check", "--quick"]] {
        let plain = env.run(&[check, &["--no-progress"]].concat()).exits(0);
        assert!(plain.err.is_empty(), "{}", plain.err);
        let shown = env.run(check).exits(0);
        assert_eq!(shown.out, plain.out);
        assert!(shown.err.contains("[100%]") && shown.err.contains("testmac: docs/big.bin"), "{}", shown.err);
    }

    let restore = |to: &str, extra: &[&str]| {
        let to = env.to(to);
        env.run(&[&["restore", "--date", "latest", "--to", &to][..], extra].concat())
    };
    let plain = restore("plain", &["--no-progress"]).exits(0);
    assert!(plain.err.is_empty(), "{}", plain.err);
    let shown = restore("shown", &[]).exits(0);
    assert_eq!(shown.out.replace("shown", "plain"), plain.out);
    assert!(shown.err.contains("[100%]") && shown.err.contains("docs/a.txt"), "{}", shown.err);
    // Skipped files still count, so the percentage ends where it should.
    let again = restore("shown", &[]).exits(2);
    assert!(again.err.contains("docs/a.txt  (skipped)") && again.err.contains("[100%]"), "{}", again.err);
}

#[test]
fn restore_stays_in_its_target() {
    let env = Env::new();
    env.write("docs/a.txt", "original");
    env.write("docs/sub/b.txt", "b");
    env.run(&["backup"]).exits(0);
    env.write("docs/a.txt", "changed since");

    let inside = env.run(&["restore", "--date", "latest", "--to", &env.to("docs/restored")]).exits(1);
    assert!(inside.err.contains("source docs"), "{}", inside.err);
    env.run(&["restore", "--date", "latest", "--to", &env.to("nas/repo/x")]).exits(1);
    // `<to>/docs` would be the source itself.
    env.run(&["restore", "--date", "latest", "--overwrite", "--to", &env.to("")]).exits(1);
    assert_eq!(env.read("docs/a.txt"), "changed since");

    let out = env.to("out");
    env.write("out/docs/a.txt", "already here");
    std::os::unix::fs::symlink(env.path("dev"), env.path("out/docs/sub")).unwrap();
    env.run(&["restore", "--date", "latest", "--to", &out]).exits(2);
    assert_eq!(env.read("out/docs/a.txt"), "already here");
    assert!(!env.exists("dev/b.txt"), "a symlink in the target is not followed");
    env.run(&["restore", "--date", "latest", "--overwrite", "--to", &out, "docs/a.txt"]).exits(0);
    assert_eq!(env.read("out/docs/a.txt"), "original");

    let dry = env.run(&["restore", "--date", "latest", "--dry-run", "--to", &env.to("dry")]).exits(0);
    assert!(dry.out.contains("Would restore 2 files"), "{}", dry.out);
    assert!(!env.exists("dry"));
}

#[test]
fn errors_say_what_to_do_and_use_the_documented_exit_codes() {
    let env = Env::new();
    env.write("docs/a.txt", "a");

    let usage = env.run(&["restore"]).exits(1);
    assert!(usage.err.contains("--to"));
    assert_eq!(env.run(&["--json", "frobnicate"]).exits(1).json()["code"], "usage");
    env.run(&["restore", "--to", &env.to("o")]).exits(1);
    env.run(&["cleanup", "--yes"]).exits(1);
    env.run(&["cleanup", "--keep-days", "1"]).exits(4);
    env.run(&["compress", "--yes"]).exits(1);
    env.run(&["compress", "--after-days", "1"]).exits(4);
    env.run(&["--version"]).exits(0);
    env.run(&["-v"]).exits(0);
    // Without a terminal there is no window to open, and nothing waits for a key.
    let ui = env.run(&["ui"]).exits(1);
    assert!(ui.err.contains("needs a terminal"), "{}", ui.err);
    assert_eq!(env.run(&["--json", "ui"]).exits(1).json()["code"], "usage");

    // A maintenance run of another Mac: not ours to call crashed, whatever its pid.
    let lock = "{\"host\":\"othermac\",\"pid\":1,\"started_at\":\"2026-12-20T00:00:00Z\"}";
    env.write("nas/repo/locks/repository.maintenance", lock);
    let locked = env.run(&["--json", "backup"]).exits(1).json();
    assert_eq!(locked["code"], "locked");
    assert!(locked["hint"].as_str().unwrap().contains("--break-lock"));
    env.run(&["diff"]).exits(0);
    env.run(&["backup", "--break-lock"]).exits(0);
    env.run(&["backup"]).exits(0);

    fs::remove_file(env.repo().join("repo.toml")).unwrap();
    let missing = env.run(&["--json", "backup"]).exits(1).json();
    assert_eq!(missing["code"], "repository");
}

#[test]
fn completion_scripts_need_no_config() {
    let env = Env::new();
    let missing = env.path("no-such-config.toml");
    let zsh = env.run_with(&missing, &["completions", "zsh"]).exits(0).out;
    assert!(zsh.starts_with("#compdef chronocopy\n") && zsh.contains("restore"), "{zsh}");
    // The shells that Homebrew asks for.
    for shell in ["bash", "fish"] {
        assert!(env.run_with(&missing, &["completions", shell]).exits(0).out.contains("chronocopy"));
    }
}

#[test]
fn config_init_writes_a_starter_and_never_overwrites() {
    let env = Env::new();
    let path = env.path("new/place/config.toml");

    let missing = env.run_with(&path, &["--json", "backup"]).exits(1).json();
    assert!(missing["hint"].as_str().unwrap().contains("config init"), "{missing}");

    let created = env.run_with(&path, &["config", "init"]).exits(0);
    assert!(created.out.contains("config check") && created.out.contains("--config"), "{}", created.out);
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(fs::read_to_string(&path).unwrap().contains("\nhost = \""));
    env.run_with(&path, &["config", "check"]).exits(0);

    fs::write(&path, "mine").unwrap();
    let again = env.run_with(&path, &["config", "init"]).exits(1);
    assert!(again.err.contains("already exists"), "{}", again.err);
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine");

    let json = env.run_with(&env.path("other.toml"), &["--json", "config", "init"]).exits(0).json();
    assert_eq!(json["schema"], "chronocopy.config-init/1");
}

/// Only dry runs: anything else would change what launchd runs on this Mac.
#[test]
fn schedule_install_shows_the_agent_it_would_write() {
    let env = Env::new();
    // A cargo-built program is unsigned or linker-signed, which macOS would ask about on every run.
    let signed = !cfg!(target_os = "macos");
    let report = env
        .run(&["--json", "--no-mount", "schedule", "install", "--every", "4", "--dry-run"])
        .exits(if signed { 0 } else { 2 })
        .json();
    assert_eq!(report["schema"], "chronocopy.schedule-install/1");
    let warnings = report["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), usize::from(!signed), "{warnings:?}");
    assert!(warnings.iter().all(|warning| warning.as_str().unwrap().contains("codesign --force --sign -")));
    assert_eq!(report["every_hours"], 4);
    let command: Vec<_> = report["command"].as_array().unwrap().iter().map(|part| part.as_str().unwrap()).collect();
    assert!(command[0].ends_with("chronocopy"), "{command:?}");
    assert_eq!(
        command[1..],
        ["--config", env.to("config.toml").as_str(), "--no-mount", "backup", "--timestamp", "--no-progress"]
    );
    assert!(report["agent"].as_str().unwrap().contains(command[0]));

    let wrong = env.run(&["schedule", "install", "--every", "5", "--dry-run"]).exits(1);
    assert!(wrong.err.contains("1, 2, 3, 4, 6, 8, 12 or 24"), "{}", wrong.err);

    // The stamp stays off stdout, so `--json` still prints one document.
    let stamped = env.run(&["--json", "backup", "--timestamp"]).exits(0);
    assert!(stamped.err.starts_with("--- "), "{}", stamped.err);
    stamped.json();

    // An agent installed before 0.0.7 has no `--no-progress`, and its log still gets no line per file.
    env.write("docs/a.txt", "small");
    let logged = env.run(&["backup", "--timestamp"]).exits(0);
    assert!(logged.err.starts_with("--- ") && logged.err.lines().count() == 1, "{}", logged.err);
}

/// `loaded` is not checked: it asks the real launchd of whoever runs the tests.
#[test]
fn schedule_status_reports_the_agent_file() {
    let env = Env::new();
    let plist = "Library/LaunchAgents/com.chronocopy.backup.plist";
    let report = env.run(&["--json", "schedule", "status"]).exits(0).json();
    assert_eq!(report["schema"], "chronocopy.schedule-status/1");
    assert_eq!(report["installed"], false);
    assert!(report["plist"].as_str().unwrap().ends_with(plist), "{report}");
    assert!(env.run(&["schedule", "status"]).exits(0).out.contains("Scheduler "));
    assert_eq!(env.run(&["--json", "status"]).exits(0).json()["scheduler"]["installed"], false);

    env.write(plist, "<plist/>");
    assert_eq!(env.run(&["--json", "schedule", "status"]).exits(0).json()["installed"], true);
    let status = env.run(&["--json", "status"]).exits(0).json();
    assert_eq!(status["scheduler"]["installed"], true);
}

/// Reads only: the log is in the test's own `HOME`.
#[test]
fn schedule_log_shows_the_runs() {
    let env = Env::new();
    let log = "Library/Logs/chronocopy.log";
    let missing = env.run(&["--json", "schedule", "log"]).exits(0).json();
    assert_eq!(missing["schema"], "chronocopy.schedule-log/1");
    assert_eq!((missing["exists"].as_bool(), missing["runs"].as_array().map(Vec::len)), (Some(false), Some(0)));
    assert!(env.run(&["schedule", "log"]).exits(0).out.contains("No scheduled run has written a log"));

    let runs: String = (1..=7)
        .map(|n| match n {
            3 => format!("--- 2026-12-2{n} 10:00:00\nerror: share not reachable\n"),
            5 => format!("--- 2026-12-2{n} 10:00:00\nwarning: skipped\nCopied: 1 file\n"),
            _ => format!("--- 2026-12-2{n} 10:00:00\nNothing changed {n}\n"),
        })
        .collect();
    env.write(log, &runs);

    let shown = env.run(&["schedule", "log"]).exits(0).out;
    assert!(!shown.contains("Nothing changed 2") && shown.contains("Nothing changed 4"), "{shown}");
    assert!(shown.contains("--- 2026-12-23 10:00:00  failed\nerror: share not reachable\n"), "{shown}");
    assert!(shown.contains("--- 2026-12-25 10:00:00  warnings\n"), "{shown}");

    let last = env.run(&["--json", "schedule", "log", "-n", "1"]).exits(0).json();
    assert_eq!((last["total_runs"].as_u64(), last["runs"].as_array().map(Vec::len)), (Some(7), Some(1)));
    assert_eq!(last["runs"][0]["output"], "Nothing changed 7");
    assert!(last["runs"][0]["started"].as_str().unwrap().starts_with("2026-12-27T10:00:00"), "{last}");

    let failed = env.run(&["--json", "schedule", "log", "--failed"]).exits(0).json();
    assert_eq!(failed["total_runs"], 7);
    assert_eq!(
        (failed["runs"].as_array().map(Vec::len), failed["runs"][0]["outcome"].as_str()),
        (Some(1), Some("failed"))
    );
    assert_eq!(env.run(&["--json", "schedule", "log", "--all"]).exits(0).json()["runs"].as_array().unwrap().len(), 7);

    for conflict in [&["-n", "2", "--all"][..], &["--follow", "--failed"], &["--follow", "--all"]] {
        env.run(&[&["schedule", "log"], conflict].concat()).exits(1);
    }
    env.run(&["--json", "schedule", "log", "--follow"]).exits(1);
}

/// The agent file says where the log is, also when it is not the default.
#[test]
fn schedule_log_reads_where_the_agent_writes() {
    let env = Env::new();
    env.write("Library/Logs/chronocopy.log", "--- 2026-12-21 09:00:00\ndefault\n");
    env.write("elsewhere.log", "--- 2026-12-21 09:00:00\nelsewhere\n");
    let plist = format!(
        "<plist><dict><key>StandardOutPath</key>\n  <string>{}</string></dict></plist>",
        env.to("elsewhere.log")
    );
    env.write("Library/LaunchAgents/com.chronocopy.backup.plist", &plist);
    let report = env.run(&["--json", "schedule", "log"]).exits(0).json();
    assert!(report["log"].as_str().unwrap().ends_with("elsewhere.log"), "{report}");
    assert_eq!(report["runs"][0]["output"], "elsewhere");
}

/// The list of local processes is not checked: other tests run chronocopy at the same time.
#[test]
fn ps_names_who_holds_a_lock() {
    let env = Env::new();
    let session = env.session();
    let other = HostName::parse("othermac").unwrap();
    let mine = session.repo.lock_for_backup(&session.config.host, false).unwrap();
    let theirs = session.repo.lock_for_backup(&other, false).unwrap();

    // This test binary is not called chronocopy, so the lock of its own host looks left behind.
    let report = env.run(&["--json", "ps"]).exits(0).json();
    assert_eq!(report["schema"], "chronocopy.ps/1");
    let locks: Vec<_> =
        report["repository"].as_array().unwrap().iter().map(|l| (l["host"].as_str(), l["stale"].as_bool())).collect();
    assert_eq!(locks, [(Some("othermac"), Some(false)), (Some("testmac"), Some(true))]);
    let text = env.run(&["ps"]).exits(0).out;
    assert!(text.contains("testmac") && text.contains("--break-lock"), "{text}");
    assert_eq!(env.count("locks"), 2, "ps leaves the locks alone");

    drop((mine, theirs));
    assert!(env.run(&["ps"]).exits(0).out.contains("No host holds a lock"));

    let lost = env.run_with(&env.path("no-such.toml"), &["--json", "ps"]).exits(2);
    assert!(lost.json()["repository"].is_null());
    assert!(lost.err.contains("repository locks were not checked"), "{}", lost.err);
}

#[test]
fn init_never_creates_a_missing_parent() {
    let env = Env::new();
    env.run(&["repo", "init"]).exits(1);
    fs::remove_dir_all(env.path("nas")).unwrap();
    // As with an unmounted share: nothing may appear on the local disk.
    env.run(&["repo", "init"]).exits(1);
    assert!(!env.exists("nas"));
}

#[cfg(target_os = "macos")]
#[test]
fn an_unreachable_share_fails_cleanly_without_showing_the_password() {
    use std::net::TcpListener;

    // Accepts connections and hangs up, so that NetFS itself is called and fails.
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    std::thread::spawn(move || server.incoming().for_each(drop));

    let env = Env::new();
    for host in [format!("127.0.0.1:{port}"), "127.0.0.1:1".into()] {
        let smb = format!(
            "[smb]\nhost = {host:?}\nshare = \"backup\"\nuser = \"tester\"\npassword = \"not-a-real-pw\"\n\
             mount_point = {:?}\nconnect_timeout = \"5s\"\nretries = 0\n",
            env.to("mnt")
        );
        env.configure(&smb);
        let text = env.read("config.toml");
        let without_repo: Vec<_> = text.lines().filter(|line| !line.starts_with("repo =")).collect();
        env.write("config.toml", &without_repo.join("\n"));

        let run = env.run(&["--json", "backup"]).exits(1);
        assert_eq!(run.json()["code"], "unreachable", "{}{}", run.out, run.err);
        assert!(!format!("{}{}", run.out, run.err).contains("not-a-real-pw"));
    }
}

#[cfg(target_os = "macos")]
#[test]
fn smb_verbose_prints_the_connection_on_stderr_only() {
    let env = Env::new();
    for verbose in [true, false] {
        let smb = format!(
            "[smb]\nhost = \"127.0.0.1:1\"\nshare = \"backup\"\nuser = \"tester\"\npassword = \"not-a-real-pw\"\n\
             mount_point = {:?}\nconnect_timeout = \"5s\"\nretries = 0\nverbose = {verbose}\n",
            env.to("mnt")
        );
        env.configure(&smb);
        let text = env.read("config.toml");
        let without_repo: Vec<_> = text.lines().filter(|line| !line.starts_with("repo =")).collect();
        env.write("config.toml", &without_repo.join("\n"));

        let run = env.run(&["--json", "backup"]).exits(1);
        assert_eq!(run.json()["code"], "unreachable", "{}{}", run.out, run.err);
        assert_eq!(run.err.contains("smb: connecting to smb://tester@127.0.0.1:1/backup"), verbose, "{}", run.err);
        assert!(!run.out.contains(" smb: ") && !format!("{}{}", run.out, run.err).contains("not-a-real-pw"));
    }
}

#[test]
fn config_edit_opens_the_file_and_checks_it_afterwards() {
    let env = Env::new();
    let editor = |text: &str| {
        let script = env.path("editor.sh");
        fs::write(&script, format!("#!/bin/sh\nprintf '%s\\n' '{text}' >> \"$1\"\n")).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        script.display().to_string()
    };

    let fine = env.run(&["--json", "config", "edit", "--editor", &editor("# edited")]).exits(0).json();
    assert_eq!(fine["schema"], "chronocopy.config-edit/1");
    assert_eq!(fine["path"], env.path("config.toml").display().to_string());
    assert!(env.read("config.toml").ends_with("# edited\n"));

    let broken = env.run(&["config", "edit", "--editor", &editor("not = [valid")]).exits(2);
    assert!(broken.err.contains("config check"), "{}", broken.err);

    let failing = env.run(&["config", "edit", "--editor", "false"]).exits(1);
    assert!(failing.err.contains("false ended with"), "{}", failing.err);
}

#[test]
fn config_edit_and_reveal_need_the_file_but_path_does_not() {
    let env = Env::new();
    let missing = env.path("none/config.toml");
    let run = |arguments: &[&str]| env.run_with(&missing, arguments);

    for arguments in [&["config", "edit", "--editor", "true"][..], &["config", "reveal"]] {
        let failed = run(arguments).exits(1);
        assert!(failed.err.contains("config init"), "{}", failed.err);
    }
    assert!(!env.exists("none"), "nothing is created");

    let path = run(&["--json", "config", "path"]).exits(0).json();
    assert_eq!(path["schema"], "chronocopy.config-path/1");
    assert_eq!(path["exists"], false);
    assert_eq!(run(&["config", "path"]).exits(0).out, format!("{}\n", missing.display()));
    let found = env.run(&["--json", "config", "path"]).exits(0).json();
    assert_eq!(found["exists"], true);
}

#[test]
fn plain_folders_are_backed_up_under_their_lowercase_name() {
    let env = Env::new();
    env.write("Pics/cat.jpg", "meow");
    env.write("Pics/.DS_Store", "junk");
    let text = format!(
        "repo = {:?}\nhost = \"testmac\"\nexclude = [\".DS_Store\"]\nfolders = [{:?}]\n",
        env.repo(),
        env.path("Pics")
    );
    fs::write(env.path("config.toml"), text).unwrap();

    env.run(&["backup"]).exits(0);
    env.run(&["restore", "--date", "~0", "--to", &env.to("back"), "pics/**"]).exits(0);
    assert_eq!(env.read("back/pics/cat.jpg"), "meow");
    assert!(!env.exists("back/pics/.DS_Store"), "the global exclude applies");
}

#[test]
fn files_are_found_by_real_path_and_in_either_accent_spelling() {
    let env = Env::new();
    // Decomposed, as some programs on a Mac name their files.
    env.write("docs/Ko\u{308}nyv/a.txt", "1234");
    env.write("dev/app/main.rs", "fn main() {}");
    env.run(&["backup"]).exits(0);

    for pattern in [env.to("docs/K\u{f6}nyv/a.txt"), "docs/K\u{f6}nyv".into()] {
        let found = env.run_json(&["ls", &pattern]).exits(0).json();
        assert_eq!(found["files"].as_array().unwrap().len(), 1, "{pattern}");
    }
    let real = env.to("dev/app/main.rs");
    env.run(&["restore", "--date", "latest", "--to", &env.to("out"), &real]).exits(0);
    assert_eq!(env.read("out/dev/app/main.rs"), "fn main() {}");

    let partly = env.run_json(&["restore", "--date", "latest", "--to", &env.to("partly"), &real, "dev/nothing"]);
    assert_eq!(partly.exits(2).json()["warnings"][0], "no file matches dev/nothing");
    assert!(env.exists("partly/dev/app/main.rs"));
    env.run(&["versions", "docs/nothing"]).exits(2);

    let folders = env.run_json(&["ls", "--level", "1"]).exits(0).json();
    assert!(folders["files"].as_array().unwrap().is_empty());
    let docs = &folders["sources"][1];
    assert_eq!((docs["name"].as_str(), docs["total"]["bytes"].as_u64()), (Some("docs"), Some(4)));
    assert_eq!(docs["folders"][0]["path"], "Ko\u{308}nyv");
    let text = env.run(&["ls", "--level", "1"]).exits(0).out;
    assert!(text.contains("2 files, 16 B in total"), "{text}");
}

#[test]
fn another_hosts_files_are_read_and_restored_with_host() {
    let env = Env::new();
    env.configure(SMALL_LIMIT);
    env.write("docs/a.txt", "first");
    env.write("docs/big.bin", "a large file here");
    fs::create_dir_all(env.path("docs/empty")).unwrap();
    symlink("a.txt", env.path("docs/link")).unwrap();
    tag(&env, "docs/a.txt", "colour", b"red");
    env.run(&["backup"]).exits(0);
    env.write("docs/a.txt", "second, longer");
    env.run(&["backup"]).exits(0);
    let backed_up = (tree(&env.path(""), &["docs"]), extras(&env.path(""), &["docs"]));

    // The new Mac: same sources, another name, nothing backed up yet.
    env.configure_as("newmac", SMALL_LIMIT);
    let mine = env.run_json(&["snapshots"]).exits(0).json();
    assert_eq!(mine["snapshots"].as_array().unwrap().len(), 0, "{mine}");
    let theirs = env.run_json(&["snapshots", "--host", "testmac"]).exits(0).json();
    assert_eq!(theirs["host"], "testmac");
    assert_eq!(theirs["snapshots"].as_array().unwrap().len(), 2, "{theirs}");
    let listed = env.run_json(&["ls", "--host", "testmac"]).exits(0).json();
    assert_eq!(listed["files"].as_array().unwrap().len(), 3, "{listed}");
    let versions = env.run_json(&["versions", "--host", "testmac", "docs/a.txt"]).exits(0).json();
    assert_eq!(versions["files"][0]["rows"].as_array().unwrap().len(), 2, "{versions}");
    let changes = env.run_json(&["changes", "--host", "testmac"]).exits(0).json();
    assert_eq!(changes["modified"][0]["path"], "a.txt", "{changes}");

    env.run(&["restore", "--host", "testmac", "--date", "latest", "--to", &env.to("out")]).exits(0);
    assert_eq!((tree(&env.path("out"), &["docs"]), extras(&env.path("out"), &["docs"])), backed_up);
    env.run(&["restore", "--host", "testmac", "--version", "~1", "--to", &env.to("older"), "docs/a.txt"]).exits(0);
    assert_eq!(env.read("older/docs/a.txt"), "first");
    env.run(&["restore", "--host", "testmac", "--version", "~0", "--to", &env.to("newest"), "docs/big.bin"]).exits(0);
    assert_eq!(env.read("newest/docs/big.bin"), "a large file here");
}

#[test]
fn hosts_are_listed_and_an_unknown_one_is_refused() {
    let env = Env::new();
    let none = env.run_json(&["repo", "hosts"]).exits(0).json();
    assert_eq!(none["schema"], "chronocopy.hosts/1");
    assert_eq!(none["hosts"].as_array().unwrap().len(), 0);
    let failure = env.run_json(&["ls", "--host", "testmac"]).exits(1).json();
    assert!(failure["hint"].as_str().unwrap().contains("no backups"), "{failure}");

    env.write("docs/a.txt", "content");
    env.run(&["backup"]).exits(0);
    env.configure_as("other", "");
    env.run(&["backup"]).exits(0);

    let hosts = env.run_json(&["repo", "hosts"]).exits(0).json();
    let rows: Vec<_> = hosts["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|host| (host["name"].as_str().unwrap(), host["this_mac"] == true, host["snapshots"].as_u64().unwrap()))
        .collect();
    assert_eq!(rows, [("other", true, 1), ("testmac", false, 1)], "{hosts}");
    assert!(env.run(&["repo", "hosts"]).exits(0).out.contains("(this Mac)"));

    let failure = env.run_json(&["snapshots", "--host", "testmca"]).exits(1).json();
    assert_eq!(failure["code"], "not_found");
    assert!(failure["hint"].as_str().unwrap().contains("other, testmac"), "{failure}");
    // Only the commands that read take a host.
    let usage = env.run_json(&["backup", "--host", "testmac"]).exits(1).json();
    assert_eq!(usage["code"], "usage");
}
