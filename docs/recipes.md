# Recipes

Quote patterns, so the shell does not expand them. A pattern is `<source>/<glob>`.

## Get back the previous version of a file

```bash
chronocopy versions 'dev/project/src/main.rs'
chronocopy restore --version '~1' --to ~/Restore 'dev/project/src/main.rs'
```

## Restore a folder as it was on a date

```bash
chronocopy restore --date 2026-12-01 --to ~/Restore 'docs/reports'
```

## Restore every PDF

```bash
chronocopy restore --date latest --to ~/Restore 'docs/**/*.pdf'
```

## Get back deleted files

```bash
chronocopy ls --deleted
chronocopy restore --deleted --to ~/Restore 'docs/old-notes.md'
```

## Restore a whole Mac

Put the same `host` in the new Mac's config, then:

```bash
chronocopy restore --date latest --to ~/Restore
```

## See what changed since the last backup

```bash
chronocopy diff
```

## Find when a file changed

```bash
chronocopy versions '*/**/budget.xlsx'
```

## Free space on the NAS

```bash
chronocopy status
chronocopy cleanup --keep-days 60 --dry-run
chronocopy cleanup --keep-days 60
```

## Remove something from all history

```bash
chronocopy purge 'dev/**/*.log' --dry-run
chronocopy purge 'dev/**/*.log'
```

## Check that the backup is healthy

```bash
chronocopy check --quick
chronocopy check
```
