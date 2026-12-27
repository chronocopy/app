# JSON output

When you add `--json` to a command, it prints a single document on stdout, while warnings and progress information go to stderr. Every document carries a `schema` field that tells you what kind of document it is, and within one schema version fields are only ever added. Sizes are given in bytes, and times are written in ISO 8601 format including the offset.

The `diff` command prints the same document as `backup` does, but with the schema `chronocopy.diff/1`. When something goes wrong, you receive an error document of the form `{"schema": "chronocopy.error/1", "code", "message", "hint"}`.

## `chronocopy.backup/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "BackupReport",
  "type": "object",
  "properties": {
    "dry_run": {
      "type": "boolean"
    },
    "snapshot": {
      "description": "The snapshot written; absent for a dry run or when nothing changed.",
      "anyOf": [
        {
          "$ref": "#/$defs/SnapshotId"
        },
        {
          "type": "null"
        }
      ]
    },
    "sources": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SourceChanges"
      }
    },
    "transfer": {
      "description": "Bytes to copy for a dry run, bytes copied otherwise.",
      "$ref": "#/$defs/Transferred"
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "dry_run",
    "sources",
    "transfer",
    "warnings"
  ],
  "$defs": {
    "Count": {
      "type": "object",
      "properties": {
        "bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "files": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        }
      },
      "required": [
        "files",
        "bytes"
      ]
    },
    "FileChange": {
      "type": "object",
      "properties": {
        "path": {
          "$ref": "#/$defs/RelPath"
        },
        "size": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "store": {
          "$ref": "#/$defs/Store"
        }
      },
      "required": [
        "path",
        "size",
        "store"
      ]
    },
    "RelPath": {
      "type": "string"
    },
    "SnapshotId": {
      "type": "string"
    },
    "SourceChanges": {
      "type": "object",
      "properties": {
        "added": {
          "type": "array",
          "items": {
            "$ref": "#/$defs/FileChange"
          }
        },
        "attributes_changed": {
          "description": "Same content, other extended attributes, such as Finder tags.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/FileChange"
          }
        },
        "deleted": {
          "type": "array",
          "items": {
            "$ref": "#/$defs/FileChange"
          }
        },
        "modified": {
          "type": "array",
          "items": {
            "$ref": "#/$defs/FileChange"
          }
        },
        "name": {
          "$ref": "#/$defs/SourceName"
        },
        "no_longer_backed_up": {
          "type": "array",
          "items": {
            "$ref": "#/$defs/FileChange"
          }
        },
        "permissions_changed": {
          "description": "Same content, other permissions; nothing is copied.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/FileChange"
          }
        }
      },
      "required": [
        "name",
        "added",
        "modified",
        "deleted",
        "permissions_changed",
        "attributes_changed",
        "no_longer_backed_up"
      ]
    },
    "SourceName": {
      "type": "string"
    },
    "Store": {
      "description": "Where a file's content lives in the repository.",
      "oneOf": [
        {
          "description": "Content-addressed, keeps history.",
          "type": "string",
          "const": "object"
        },
        {
          "description": "Large file: one current copy, no history.",
          "type": "string",
          "const": "current"
        },
        {
          "description": "A symbolic link: its target is in the manifest, nothing is stored.",
          "type": "string",
          "const": "link"
        }
      ]
    },
    "Transferred": {
      "type": "object",
      "properties": {
        "current_only": {
          "description": "Large files with one current copy.",
          "$ref": "#/$defs/Count"
        },
        "history": {
          "description": "Files that keep history.",
          "$ref": "#/$defs/Count"
        }
      },
      "required": [
        "history",
        "current_only"
      ]
    }
  }
}
```


## `chronocopy.status/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "StatusReport",
  "type": "object",
  "properties": {
    "freshness": {
      "$ref": "#/$defs/Freshness"
    },
    "local_total": {
      "$ref": "#/$defs/Count"
    },
    "nas": {
      "$ref": "#/$defs/NasStatus"
    },
    "scheduler": {
      "$ref": "#/$defs/Scheduler"
    },
    "sources": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SourceStatus"
      }
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "sources",
    "local_total",
    "nas",
    "scheduler",
    "freshness",
    "warnings"
  ],
  "$defs": {
    "Count": {
      "type": "object",
      "properties": {
        "bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "files": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        }
      },
      "required": [
        "files",
        "bytes"
      ]
    },
    "Dedup": {
      "description": "How much history files share content, over one host's snapshots. Only files that keep history count:\nlarge current-only files have none to share.\n\n`logical_bytes` is what the snapshots add up to if each were a full copy, `unique_bytes` what is stored.",
      "type": "object",
      "properties": {
        "logical_bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "ratio": {
          "description": "`logical_bytes / unique_bytes`; absent when nothing is stored.",
          "type": [
            "number",
            "null"
          ],
          "format": "double"
        },
        "unique_bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        }
      },
      "required": [
        "logical_bytes",
        "unique_bytes"
      ]
    },
    "Freshness": {
      "description": "How old the newest snapshot is. A backup that finds nothing to change writes no snapshot, so this is the\nlast time something was written, which can be later than the last successful run.",
      "type": "object",
      "properties": {
        "age_seconds": {
          "type": [
            "integer",
            "null"
          ],
          "format": "int64"
        },
        "latest": {
          "type": [
            "string",
            "null"
          ],
          "format": "date-time"
        },
        "max_age_seconds": {
          "description": "The `--max-age` that was asked for.",
          "type": [
            "integer",
            "null"
          ],
          "format": "uint64",
          "minimum": 0
        },
        "stale": {
          "description": "`--max-age` was given and the newest snapshot is older, or there is none.",
          "type": "boolean"
        }
      },
      "required": [
        "stale"
      ]
    },
    "Hour": {
      "description": "A full hour of the day in local time, before which there is no [`Upkeep`].",
      "type": "integer",
      "format": "uint8",
      "maximum": 255,
      "minimum": 0
    },
    "NasStatus": {
      "type": "object",
      "properties": {
        "dedup": {
          "$ref": "#/$defs/Dedup"
        },
        "deleted_bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "free_bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "history_bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "host": {
          "type": "string"
        },
        "latest_bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "latest_snapshot": {
          "type": [
            "string",
            "null"
          ],
          "format": "date-time"
        },
        "oldest_snapshot": {
          "type": [
            "string",
            "null"
          ],
          "format": "date-time"
        },
        "oldest_snapshot_age_days": {
          "type": [
            "integer",
            "null"
          ],
          "format": "int64"
        },
        "other_hosts_bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "repository": {
          "type": "string"
        },
        "total_bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        }
      },
      "required": [
        "repository",
        "host",
        "latest_bytes",
        "history_bytes",
        "deleted_bytes",
        "other_hosts_bytes",
        "total_bytes",
        "free_bytes",
        "dedup"
      ]
    },
    "Scheduler": {
      "description": "What launchd and the disk say about the agent.",
      "type": "object",
      "properties": {
        "installed": {
          "description": "The agent file exists.",
          "type": "boolean"
        },
        "loaded": {
          "description": "launchd has the agent loaded, so it will run.",
          "type": "boolean"
        },
        "maintain_hour": {
          "description": "The local hour from which the runs also `compress` and `cleanup`; `null` if they never do.",
          "anyOf": [
            {
              "$ref": "#/$defs/Hour"
            },
            {
              "type": "null"
            }
          ]
        },
        "plist": {
          "description": "The agent file.",
          "type": "string"
        }
      },
      "required": [
        "plist",
        "installed",
        "loaded"
      ]
    },
    "SourceStatus": {
      "type": "object",
      "properties": {
        "local": {
          "$ref": "#/$defs/Count"
        },
        "name": {
          "type": "string"
        },
        "path": {
          "type": "string"
        },
        "pending": {
          "description": "New and changed files the next backup would look at.",
          "$ref": "#/$defs/Count"
        },
        "skipped": {
          "type": "boolean"
        }
      },
      "required": [
        "name",
        "path",
        "local",
        "pending",
        "skipped"
      ]
    }
  }
}
```


## `chronocopy.check/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "CheckReport",
  "type": "object",
  "properties": {
    "checked": {
      "$ref": "#/$defs/Count"
    },
    "damaged": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/Problem"
      }
    },
    "manifests": {
      "description": "Snapshot manifests and inventories that were read and verified.",
      "type": "integer",
      "format": "uint64",
      "minimum": 0
    },
    "missing": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/Problem"
      }
    },
    "quick": {
      "description": "Only existence and size were checked.",
      "type": "boolean"
    },
    "repaired": {
      "description": "Were missing or damaged, and `--repair` has written them again.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/Problem"
      }
    },
    "unreadable": {
      "description": "Manifests that cannot be read.",
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "quick",
    "checked",
    "manifests",
    "missing",
    "damaged",
    "repaired",
    "unreadable",
    "warnings"
  ],
  "$defs": {
    "Count": {
      "type": "object",
      "properties": {
        "bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "files": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        }
      },
      "required": [
        "files",
        "bytes"
      ]
    },
    "Problem": {
      "type": "object",
      "properties": {
        "stored": {
          "description": "Path inside the repository.",
          "type": "string"
        },
        "used_by": {
          "description": "The backed-up files that need it, as `host: source/path`.",
          "type": "array",
          "items": {
            "type": "string"
          }
        }
      },
      "required": [
        "stored",
        "used_by"
      ]
    }
  }
}
```


## `chronocopy.cleanup/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "CleanupReport",
  "type": "object",
  "properties": {
    "deleted_files_expired": {
      "description": "Deleted files whose kept version expires.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/FileKey"
      }
    },
    "dry_run": {
      "type": "boolean"
    },
    "freed": {
      "description": "Stored files removed, and the space that frees.",
      "$ref": "#/$defs/Count"
    },
    "keep_days": {
      "type": "integer",
      "format": "uint32",
      "minimum": 0
    },
    "snapshots_removed": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SnapshotId"
      }
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "dry_run",
    "keep_days",
    "snapshots_removed",
    "deleted_files_expired",
    "freed",
    "warnings"
  ],
  "$defs": {
    "Count": {
      "type": "object",
      "properties": {
        "bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "files": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        }
      },
      "required": [
        "files",
        "bytes"
      ]
    },
    "FileKey": {
      "description": "Identity of a backed-up file.",
      "type": "object",
      "properties": {
        "path": {
          "$ref": "#/$defs/RelPath"
        },
        "source": {
          "$ref": "#/$defs/SourceName"
        }
      },
      "required": [
        "source",
        "path"
      ]
    },
    "RelPath": {
      "type": "string"
    },
    "SnapshotId": {
      "type": "string"
    },
    "SourceName": {
      "type": "string"
    }
  }
}
```


## `chronocopy.compress/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "CompressReport",
  "type": "object",
  "properties": {
    "after_days": {
      "type": "integer",
      "format": "uint32",
      "minimum": 0
    },
    "dry_run": {
      "type": "boolean"
    },
    "files": {
      "description": "The files that lose such a version.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/FileKey"
      }
    },
    "freed": {
      "description": "Stored files removed, and the space that frees.",
      "$ref": "#/$defs/Count"
    },
    "snapshots_removed": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SnapshotId"
      }
    },
    "versions_removed": {
      "description": "File versions that no remaining snapshot holds, so they cannot be restored any more.",
      "type": "integer",
      "format": "uint",
      "minimum": 0
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "dry_run",
    "after_days",
    "snapshots_removed",
    "versions_removed",
    "files",
    "freed",
    "warnings"
  ],
  "$defs": {
    "Count": {
      "type": "object",
      "properties": {
        "bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "files": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        }
      },
      "required": [
        "files",
        "bytes"
      ]
    },
    "FileKey": {
      "description": "Identity of a backed-up file.",
      "type": "object",
      "properties": {
        "path": {
          "$ref": "#/$defs/RelPath"
        },
        "source": {
          "$ref": "#/$defs/SourceName"
        }
      },
      "required": [
        "source",
        "path"
      ]
    },
    "RelPath": {
      "type": "string"
    },
    "SnapshotId": {
      "type": "string"
    },
    "SourceName": {
      "type": "string"
    }
  }
}
```


## `chronocopy.purge/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "PurgeReport",
  "type": "object",
  "properties": {
    "dry_run": {
      "type": "boolean"
    },
    "files": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/FileKey"
      }
    },
    "freed": {
      "$ref": "#/$defs/Count"
    },
    "snapshots_touched": {
      "type": "integer",
      "format": "uint",
      "minimum": 0
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "dry_run",
    "files",
    "snapshots_touched",
    "freed",
    "warnings"
  ],
  "$defs": {
    "Count": {
      "type": "object",
      "properties": {
        "bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "files": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        }
      },
      "required": [
        "files",
        "bytes"
      ]
    },
    "FileKey": {
      "description": "Identity of a backed-up file.",
      "type": "object",
      "properties": {
        "path": {
          "$ref": "#/$defs/RelPath"
        },
        "source": {
          "$ref": "#/$defs/SourceName"
        }
      },
      "required": [
        "source",
        "path"
      ]
    },
    "RelPath": {
      "type": "string"
    },
    "SourceName": {
      "type": "string"
    }
  }
}
```


## `chronocopy.list/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "ListReport",
  "type": "object",
  "properties": {
    "dedup": {
      "$ref": "#/$defs/Dedup"
    },
    "freshness": {
      "$ref": "#/$defs/Freshness"
    },
    "host": {
      "type": "string"
    },
    "snapshots": {
      "description": "Oldest first.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/SnapshotInfo"
      }
    },
    "stored_bytes": {
      "description": "Every stored byte that this host's snapshots refer to, each counted once.",
      "type": "integer",
      "format": "uint64",
      "minimum": 0
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "host",
    "snapshots",
    "stored_bytes",
    "dedup",
    "freshness",
    "warnings"
  ],
  "$defs": {
    "Dedup": {
      "description": "How much history files share content, over one host's snapshots. Only files that keep history count:\nlarge current-only files have none to share.\n\n`logical_bytes` is what the snapshots add up to if each were a full copy, `unique_bytes` what is stored.",
      "type": "object",
      "properties": {
        "logical_bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "ratio": {
          "description": "`logical_bytes / unique_bytes`; absent when nothing is stored.",
          "type": [
            "number",
            "null"
          ],
          "format": "double"
        },
        "unique_bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        }
      },
      "required": [
        "logical_bytes",
        "unique_bytes"
      ]
    },
    "Freshness": {
      "description": "How old the newest snapshot is. A backup that finds nothing to change writes no snapshot, so this is the\nlast time something was written, which can be later than the last successful run.",
      "type": "object",
      "properties": {
        "age_seconds": {
          "type": [
            "integer",
            "null"
          ],
          "format": "int64"
        },
        "latest": {
          "type": [
            "string",
            "null"
          ],
          "format": "date-time"
        },
        "max_age_seconds": {
          "description": "The `--max-age` that was asked for.",
          "type": [
            "integer",
            "null"
          ],
          "format": "uint64",
          "minimum": 0
        },
        "stale": {
          "description": "`--max-age` was given and the newest snapshot is older, or there is none.",
          "type": "boolean"
        }
      },
      "required": [
        "stale"
      ]
    },
    "SnapshotId": {
      "type": "string"
    },
    "SnapshotInfo": {
      "type": "object",
      "properties": {
        "bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "files": {
          "type": "integer",
          "format": "uint",
          "minimum": 0
        },
        "id": {
          "$ref": "#/$defs/SnapshotId"
        },
        "index": {
          "description": "`~0` is the newest.",
          "type": "string"
        },
        "new_bytes": {
          "description": "Content that the snapshot before did not have.",
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "time": {
          "type": "string",
          "format": "date-time"
        }
      },
      "required": [
        "id",
        "time",
        "index",
        "files",
        "bytes",
        "new_bytes"
      ]
    }
  }
}
```


## `chronocopy.ls/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "LsReport",
  "type": "object",
  "properties": {
    "files": {
      "description": "Empty with `--level`.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/LsFile"
      }
    },
    "snapshot": {
      "description": "Absent with `--version`, where each file has its own.",
      "anyOf": [
        {
          "$ref": "#/$defs/SnapshotId"
        },
        {
          "type": "null"
        }
      ]
    },
    "sources": {
      "description": "Only with `--level`: the files added up by source and folder.",
      "type": [
        "array",
        "null"
      ],
      "items": {
        "$ref": "#/$defs/LsSource"
      }
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "files",
    "warnings"
  ],
  "$defs": {
    "Count": {
      "type": "object",
      "properties": {
        "bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "files": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        }
      },
      "required": [
        "files",
        "bytes"
      ]
    },
    "FolderTotal": {
      "description": "A folder and the files counted in it, in place of those files.",
      "type": "object",
      "properties": {
        "bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "direct_only": {
          "description": "Only the files directly in the folder are counted: it is above the level, so its subfolders have\nentries of their own.",
          "type": "boolean"
        },
        "files": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "path": {
          "description": "Below the source; `null` is the source itself.",
          "anyOf": [
            {
              "$ref": "#/$defs/RelPath"
            },
            {
              "type": "null"
            }
          ]
        }
      },
      "required": [
        "direct_only",
        "files",
        "bytes"
      ]
    },
    "LsFile": {
      "description": "A backed-up file as reports show it.",
      "type": "object",
      "properties": {
        "deleted_at": {
          "description": "Only with `--deleted`.",
          "type": [
            "string",
            "null"
          ],
          "format": "date-time"
        },
        "hash": {
          "type": "string"
        },
        "link_target": {
          "description": "Where a symbolic link points.",
          "type": [
            "string",
            "null"
          ]
        },
        "modified": {
          "type": "string",
          "format": "date-time"
        },
        "path": {
          "$ref": "#/$defs/RelPath"
        },
        "permissions": {
          "description": "Octal, such as `755`; absent for a symbolic link.",
          "type": [
            "string",
            "null"
          ]
        },
        "size": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "source": {
          "$ref": "#/$defs/SourceName"
        },
        "store": {
          "$ref": "#/$defs/Store"
        }
      },
      "required": [
        "source",
        "path",
        "size",
        "modified",
        "hash",
        "store"
      ]
    },
    "LsSource": {
      "type": "object",
      "properties": {
        "folders": {
          "description": "In path order, the source itself last. Empty at level 0.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/FolderTotal"
          }
        },
        "name": {
          "$ref": "#/$defs/SourceName"
        },
        "total": {
          "$ref": "#/$defs/Count"
        }
      },
      "required": [
        "name",
        "folders",
        "total"
      ]
    },
    "RelPath": {
      "type": "string"
    },
    "SnapshotId": {
      "type": "string"
    },
    "SourceName": {
      "type": "string"
    },
    "Store": {
      "description": "Where a file's content lives in the repository.",
      "oneOf": [
        {
          "description": "Content-addressed, keeps history.",
          "type": "string",
          "const": "object"
        },
        {
          "description": "Large file: one current copy, no history.",
          "type": "string",
          "const": "current"
        },
        {
          "description": "A symbolic link: its target is in the manifest, nothing is stored.",
          "type": "string",
          "const": "link"
        }
      ]
    }
  }
}
```


## `chronocopy.versions/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "VersionsReport",
  "type": "object",
  "properties": {
    "files": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/FileVersions"
      }
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "files",
    "warnings"
  ],
  "$defs": {
    "Event": {
      "type": "string",
      "enum": [
        "added",
        "modified",
        "unchanged",
        "deleted",
        "no_longer_backed_up"
      ]
    },
    "FileInfo": {
      "description": "A backed-up file as reports show it.",
      "type": "object",
      "properties": {
        "hash": {
          "type": "string"
        },
        "link_target": {
          "description": "Where a symbolic link points.",
          "type": [
            "string",
            "null"
          ]
        },
        "modified": {
          "type": "string",
          "format": "date-time"
        },
        "path": {
          "$ref": "#/$defs/RelPath"
        },
        "permissions": {
          "description": "Octal, such as `755`; absent for a symbolic link.",
          "type": [
            "string",
            "null"
          ]
        },
        "size": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "source": {
          "$ref": "#/$defs/SourceName"
        },
        "store": {
          "$ref": "#/$defs/Store"
        }
      },
      "required": [
        "source",
        "path",
        "size",
        "modified",
        "hash",
        "store"
      ]
    },
    "FileVersions": {
      "description": "Identity of a backed-up file.",
      "type": "object",
      "properties": {
        "path": {
          "$ref": "#/$defs/RelPath"
        },
        "rows": {
          "description": "Oldest first.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/VersionRow"
          }
        },
        "source": {
          "$ref": "#/$defs/SourceName"
        }
      },
      "required": [
        "source",
        "path",
        "rows"
      ]
    },
    "RelPath": {
      "type": "string"
    },
    "SnapshotId": {
      "type": "string"
    },
    "SourceName": {
      "type": "string"
    },
    "Store": {
      "description": "Where a file's content lives in the repository.",
      "oneOf": [
        {
          "description": "Content-addressed, keeps history.",
          "type": "string",
          "const": "object"
        },
        {
          "description": "Large file: one current copy, no history.",
          "type": "string",
          "const": "current"
        },
        {
          "description": "A symbolic link: its target is in the manifest, nothing is stored.",
          "type": "string",
          "const": "link"
        }
      ]
    },
    "VersionRow": {
      "type": "object",
      "properties": {
        "change": {
          "$ref": "#/$defs/Event"
        },
        "file": {
          "description": "Absent once the file is gone.",
          "anyOf": [
            {
              "$ref": "#/$defs/FileInfo"
            },
            {
              "type": "null"
            }
          ]
        },
        "restorable": {
          "description": "False for an overwritten version of a large file.",
          "type": "boolean"
        },
        "snapshot": {
          "$ref": "#/$defs/SnapshotId"
        },
        "time": {
          "type": "string",
          "format": "date-time"
        },
        "ver": {
          "description": "The `~N` that `restore --version` takes; absent once the file is gone.",
          "type": [
            "integer",
            "null"
          ],
          "format": "uint",
          "minimum": 0
        }
      },
      "required": [
        "snapshot",
        "time",
        "change",
        "restorable"
      ]
    }
  }
}
```


## `chronocopy.changes/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "ChangesReport",
  "type": "object",
  "properties": {
    "added": {
      "description": "As they are in `to`.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/FileInfo"
      }
    },
    "deleted": {
      "description": "As they were in `from`.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/FileInfo"
      }
    },
    "from": {
      "description": "Absent if there is no snapshot before `to`: everything counts as added then.",
      "anyOf": [
        {
          "$ref": "#/$defs/SnapshotId"
        },
        {
          "type": "null"
        }
      ]
    },
    "modified": {
      "description": "As they are in `to`.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/FileInfo"
      }
    },
    "no_longer_backed_up": {
      "description": "As they were in `from`.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/FileInfo"
      }
    },
    "to": {
      "$ref": "#/$defs/SnapshotId"
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "to",
    "added",
    "modified",
    "deleted",
    "no_longer_backed_up",
    "warnings"
  ],
  "$defs": {
    "FileInfo": {
      "description": "A backed-up file as reports show it.",
      "type": "object",
      "properties": {
        "hash": {
          "type": "string"
        },
        "link_target": {
          "description": "Where a symbolic link points.",
          "type": [
            "string",
            "null"
          ]
        },
        "modified": {
          "type": "string",
          "format": "date-time"
        },
        "path": {
          "$ref": "#/$defs/RelPath"
        },
        "permissions": {
          "description": "Octal, such as `755`; absent for a symbolic link.",
          "type": [
            "string",
            "null"
          ]
        },
        "size": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "source": {
          "$ref": "#/$defs/SourceName"
        },
        "store": {
          "$ref": "#/$defs/Store"
        }
      },
      "required": [
        "source",
        "path",
        "size",
        "modified",
        "hash",
        "store"
      ]
    },
    "RelPath": {
      "type": "string"
    },
    "SnapshotId": {
      "type": "string"
    },
    "SourceName": {
      "type": "string"
    },
    "Store": {
      "description": "Where a file's content lives in the repository.",
      "oneOf": [
        {
          "description": "Content-addressed, keeps history.",
          "type": "string",
          "const": "object"
        },
        {
          "description": "Large file: one current copy, no history.",
          "type": "string",
          "const": "current"
        },
        {
          "description": "A symbolic link: its target is in the manifest, nothing is stored.",
          "type": "string",
          "const": "link"
        }
      ]
    }
  }
}
```


## `chronocopy.restore/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "RestoreReport",
  "type": "object",
  "properties": {
    "bytes": {
      "type": "integer",
      "format": "uint64",
      "minimum": 0
    },
    "dry_run": {
      "type": "boolean"
    },
    "files": {
      "description": "Restored, or for a dry run what would be.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/FileInfo"
      }
    },
    "folders": {
      "description": "Empty folders and folders with extended attributes, likewise.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/FileKey"
      }
    },
    "latest_copy_only": {
      "description": "Large files, of which only the latest copy exists, whatever date was asked for.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/FileKey"
      }
    },
    "snapshot": {
      "anyOf": [
        {
          "$ref": "#/$defs/SnapshotId"
        },
        {
          "type": "null"
        }
      ]
    },
    "to": {
      "type": "string"
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "dry_run",
    "to",
    "files",
    "folders",
    "bytes",
    "latest_copy_only",
    "warnings"
  ],
  "$defs": {
    "FileInfo": {
      "description": "A backed-up file as reports show it.",
      "type": "object",
      "properties": {
        "hash": {
          "type": "string"
        },
        "link_target": {
          "description": "Where a symbolic link points.",
          "type": [
            "string",
            "null"
          ]
        },
        "modified": {
          "type": "string",
          "format": "date-time"
        },
        "path": {
          "$ref": "#/$defs/RelPath"
        },
        "permissions": {
          "description": "Octal, such as `755`; absent for a symbolic link.",
          "type": [
            "string",
            "null"
          ]
        },
        "size": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "source": {
          "$ref": "#/$defs/SourceName"
        },
        "store": {
          "$ref": "#/$defs/Store"
        }
      },
      "required": [
        "source",
        "path",
        "size",
        "modified",
        "hash",
        "store"
      ]
    },
    "FileKey": {
      "description": "Identity of a backed-up file.",
      "type": "object",
      "properties": {
        "path": {
          "$ref": "#/$defs/RelPath"
        },
        "source": {
          "$ref": "#/$defs/SourceName"
        }
      },
      "required": [
        "source",
        "path"
      ]
    },
    "RelPath": {
      "type": "string"
    },
    "SnapshotId": {
      "type": "string"
    },
    "SourceName": {
      "type": "string"
    },
    "Store": {
      "description": "Where a file's content lives in the repository.",
      "oneOf": [
        {
          "description": "Content-addressed, keeps history.",
          "type": "string",
          "const": "object"
        },
        {
          "description": "Large file: one current copy, no history.",
          "type": "string",
          "const": "current"
        },
        {
          "description": "A symbolic link: its target is in the manifest, nothing is stored.",
          "type": "string",
          "const": "link"
        }
      ]
    }
  }
}
```


## `chronocopy.ps/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "PsReport",
  "type": "object",
  "properties": {
    "local": {
      "description": "The other chronocopy processes of this machine.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/LocalRun"
      }
    },
    "repository": {
      "description": "`null` if the repository could not be looked at.",
      "type": [
        "array",
        "null"
      ],
      "items": {
        "$ref": "#/$defs/RepositoryLock"
      }
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "local",
    "warnings"
  ],
  "$defs": {
    "LocalRun": {
      "type": "object",
      "properties": {
        "command": {
          "description": "The program and its arguments.",
          "type": "string"
        },
        "pid": {
          "type": "integer",
          "format": "uint32",
          "minimum": 0
        },
        "started_at": {
          "type": "string",
          "format": "date-time"
        }
      },
      "required": [
        "pid",
        "started_at",
        "command"
      ]
    },
    "Operation": {
      "description": "What a lock is held for.",
      "oneOf": [
        {
          "type": "string",
          "enum": [
            "backup"
          ]
        },
        {
          "description": "`cleanup`, `compress` or `purge`.",
          "type": "string",
          "const": "maintenance"
        }
      ]
    },
    "RepositoryLock": {
      "type": "object",
      "properties": {
        "host": {
          "type": [
            "string",
            "null"
          ]
        },
        "operation": {
          "$ref": "#/$defs/Operation"
        },
        "pid": {
          "type": [
            "integer",
            "null"
          ],
          "format": "uint32",
          "minimum": 0
        },
        "since": {
          "type": [
            "string",
            "null"
          ],
          "format": "date-time"
        },
        "stale": {
          "description": "A lock of this host whose process is gone.",
          "type": "boolean"
        }
      },
      "required": [
        "operation",
        "stale"
      ]
    }
  }
}
```


## `chronocopy.init/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "InitReport",
  "type": "object",
  "properties": {
    "repository": {
      "type": "string"
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "repository",
    "warnings"
  ]
}
```


## `chronocopy.hosts/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "HostsReport",
  "type": "object",
  "properties": {
    "hosts": {
      "description": "In name order.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/HostInfo"
      }
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "hosts",
    "warnings"
  ],
  "$defs": {
    "HostInfo": {
      "type": "object",
      "properties": {
        "latest": {
          "type": [
            "string",
            "null"
          ],
          "format": "date-time"
        },
        "name": {
          "type": "string"
        },
        "snapshots": {
          "type": "integer",
          "format": "uint",
          "minimum": 0
        },
        "this_mac": {
          "description": "The `host` of this config.",
          "type": "boolean"
        }
      },
      "required": [
        "name",
        "this_mac",
        "snapshots"
      ]
    }
  }
}
```


## `chronocopy.speedtest/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "SpeedtestReport",
  "type": "object",
  "properties": {
    "jobs": {
      "description": "How many small files were written and read at a time.",
      "type": "integer",
      "format": "uint32",
      "minimum": 0
    },
    "large": {
      "$ref": "#/$defs/Measured"
    },
    "repository": {
      "type": "string"
    },
    "small": {
      "$ref": "#/$defs/Measured"
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "repository",
    "jobs",
    "large",
    "small",
    "warnings"
  ],
  "$defs": {
    "Measured": {
      "type": "object",
      "properties": {
        "average": {
          "description": "All bytes of all rounds over all their time; the seconds are those of an average round.",
          "$ref": "#/$defs/Speed"
        },
        "file_size": {
          "description": "Bytes in each file.",
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "files": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "runs": {
          "description": "One for each round.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Speed"
          }
        }
      },
      "required": [
        "files",
        "file_size",
        "runs",
        "average"
      ]
    },
    "Speed": {
      "type": "object",
      "properties": {
        "read_bytes_per_second": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "read_seconds": {
          "type": "number",
          "format": "double"
        },
        "write_bytes_per_second": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "write_seconds": {
          "type": "number",
          "format": "double"
        }
      },
      "required": [
        "write_seconds",
        "write_bytes_per_second",
        "read_seconds",
        "read_bytes_per_second"
      ]
    }
  }
}
```


## `chronocopy.config-check/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "ConfigReport",
  "type": "object",
  "properties": {
    "compress_after_days": {
      "type": [
        "integer",
        "null"
      ],
      "format": "uint32",
      "minimum": 0
    },
    "connected": {
      "description": "Whether `--connect` mounted the share and found a writable repository.",
      "type": "boolean"
    },
    "default_limit": {
      "type": "integer",
      "format": "uint64",
      "minimum": 0
    },
    "host": {
      "type": "string"
    },
    "jobs": {
      "description": "How many files `backup` copies at the same time.",
      "type": "integer",
      "format": "uint32",
      "minimum": 0
    },
    "keep_days": {
      "type": [
        "integer",
        "null"
      ],
      "format": "uint32",
      "minimum": 0
    },
    "limits_by_extension": {
      "type": "object",
      "additionalProperties": {
        "type": "integer",
        "format": "uint64",
        "minimum": 0
      }
    },
    "repository": {
      "description": "A path, or the SMB address without the password.",
      "type": "string"
    },
    "sources": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SourceSummary"
      }
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "repository",
    "host",
    "jobs",
    "sources",
    "default_limit",
    "limits_by_extension",
    "connected",
    "warnings"
  ],
  "$defs": {
    "SourceSummary": {
      "type": "object",
      "properties": {
        "exclude": {
          "type": "array",
          "items": {
            "type": "string"
          }
        },
        "gitignore": {
          "description": "Whether `.gitignore` files inside the folder are obeyed.",
          "type": "boolean"
        },
        "gitignore_keep": {
          "type": "array",
          "items": {
            "type": "string"
          }
        },
        "include": {
          "type": "array",
          "items": {
            "type": "string"
          }
        },
        "name": {
          "type": "string"
        },
        "path": {
          "type": "string"
        }
      },
      "required": [
        "name",
        "path",
        "include",
        "exclude",
        "gitignore",
        "gitignore_keep"
      ]
    }
  }
}
```


## `chronocopy.config-init/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "ConfigInitReport",
  "type": "object",
  "properties": {
    "path": {
      "description": "The file that was written.",
      "type": "string"
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "path",
    "warnings"
  ]
}
```


## `chronocopy.config-path/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "ConfigPathReport",
  "description": "Where the config file is, for `config path` and `config reveal`.",
  "type": "object",
  "properties": {
    "exists": {
      "description": "Whether the file is there.",
      "type": "boolean"
    },
    "path": {
      "type": "string"
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "path",
    "exists",
    "warnings"
  ]
}
```


## `chronocopy.config-edit/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "ConfigEditReport",
  "type": "object",
  "properties": {
    "editor": {
      "description": "The editor command that was run.",
      "type": "string"
    },
    "path": {
      "type": "string"
    },
    "warnings": {
      "description": "Problems the config has after the edit.",
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "path",
    "editor",
    "warnings"
  ]
}
```


## `chronocopy.config-evaluate/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "EvaluateReport",
  "type": "object",
  "properties": {
    "sources": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EvaluatedSource"
      }
    },
    "total": {
      "$ref": "#/$defs/Count"
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "sources",
    "total",
    "warnings"
  ],
  "$defs": {
    "Count": {
      "type": "object",
      "properties": {
        "bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "files": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        }
      },
      "required": [
        "files",
        "bytes"
      ]
    },
    "EvaluatedSource": {
      "type": "object",
      "properties": {
        "files": {
          "description": "In path order. Empty when the source was skipped, or with `--level`.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/FileChange"
          }
        },
        "folders": {
          "description": "Only with `--level`: in path order, the source itself last. Empty at level 0.",
          "type": [
            "array",
            "null"
          ],
          "items": {
            "$ref": "#/$defs/FolderTotal"
          }
        },
        "name": {
          "$ref": "#/$defs/SourceName"
        },
        "path": {
          "type": "string"
        },
        "skipped": {
          "description": "Why the source could not be scanned.",
          "type": [
            "string",
            "null"
          ]
        },
        "total": {
          "$ref": "#/$defs/Count"
        }
      },
      "required": [
        "name",
        "path",
        "files",
        "total"
      ]
    },
    "FileChange": {
      "type": "object",
      "properties": {
        "path": {
          "$ref": "#/$defs/RelPath"
        },
        "size": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "store": {
          "$ref": "#/$defs/Store"
        }
      },
      "required": [
        "path",
        "size",
        "store"
      ]
    },
    "FolderTotal": {
      "description": "A folder and the files counted in it, in place of those files.",
      "type": "object",
      "properties": {
        "bytes": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "direct_only": {
          "description": "Only the files directly in the folder are counted: it is above the level, so its subfolders have\nentries of their own.",
          "type": "boolean"
        },
        "files": {
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "path": {
          "description": "Below the source; `null` is the source itself.",
          "anyOf": [
            {
              "$ref": "#/$defs/RelPath"
            },
            {
              "type": "null"
            }
          ]
        }
      },
      "required": [
        "direct_only",
        "files",
        "bytes"
      ]
    },
    "RelPath": {
      "type": "string"
    },
    "SourceName": {
      "type": "string"
    },
    "Store": {
      "description": "Where a file's content lives in the repository.",
      "oneOf": [
        {
          "description": "Content-addressed, keeps history.",
          "type": "string",
          "const": "object"
        },
        {
          "description": "Large file: one current copy, no history.",
          "type": "string",
          "const": "current"
        },
        {
          "description": "A symbolic link: its target is in the manifest, nothing is stored.",
          "type": "string",
          "const": "link"
        }
      ]
    }
  }
}
```


## `chronocopy.schedule-install/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "ScheduleInstallReport",
  "type": "object",
  "properties": {
    "agent": {
      "description": "The content of the agent file.",
      "type": "string"
    },
    "command": {
      "description": "What the agent runs, the program first.",
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "dry_run": {
      "type": "boolean"
    },
    "every_hours": {
      "type": "integer",
      "format": "uint8",
      "maximum": 255,
      "minimum": 0
    },
    "log": {
      "description": "Where the output of the runs goes.",
      "type": "string"
    },
    "maintain": {
      "description": "What the runs do after the backup, deleting from the NAS without asking; empty without `--maintain`.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/Upkeep"
      }
    },
    "maintain_hour": {
      "description": "The local hour before which they do not; `null` without `--maintain`.",
      "anyOf": [
        {
          "$ref": "#/$defs/Hour"
        },
        {
          "type": "null"
        }
      ]
    },
    "plist": {
      "description": "The agent file.",
      "type": "string"
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "dry_run",
    "plist",
    "command",
    "log",
    "every_hours",
    "maintain",
    "agent",
    "warnings"
  ],
  "$defs": {
    "Hour": {
      "description": "A full hour of the day in local time, before which there is no [`Upkeep`].",
      "type": "integer",
      "format": "uint8",
      "maximum": 255,
      "minimum": 0
    },
    "Upkeep": {
      "description": "What `backup --maintain` does after the backup, to keep the history in bounds.",
      "type": "string",
      "enum": [
        "compress",
        "cleanup"
      ]
    }
  }
}
```


## `chronocopy.schedule-uninstall/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "ScheduleUninstallReport",
  "type": "object",
  "properties": {
    "plist": {
      "description": "The agent file.",
      "type": "string"
    },
    "removed": {
      "description": "`false` if nothing was scheduled.",
      "type": "boolean"
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "plist",
    "removed",
    "warnings"
  ]
}
```


## `chronocopy.schedule-status/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "ScheduleStatusReport",
  "description": "What launchd and the disk say about the agent.",
  "type": "object",
  "properties": {
    "installed": {
      "description": "The agent file exists.",
      "type": "boolean"
    },
    "loaded": {
      "description": "launchd has the agent loaded, so it will run.",
      "type": "boolean"
    },
    "maintain_hour": {
      "description": "The local hour from which the runs also `compress` and `cleanup`; `null` if they never do.",
      "anyOf": [
        {
          "$ref": "#/$defs/Hour"
        },
        {
          "type": "null"
        }
      ]
    },
    "plist": {
      "description": "The agent file.",
      "type": "string"
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "plist",
    "installed",
    "loaded",
    "warnings"
  ],
  "$defs": {
    "Hour": {
      "description": "A full hour of the day in local time, before which there is no [`Upkeep`].",
      "type": "integer",
      "format": "uint8",
      "maximum": 255,
      "minimum": 0
    }
  }
}
```


## `chronocopy.schedule-log/1`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "ScheduleLogReport",
  "type": "object",
  "properties": {
    "exists": {
      "description": "The file exists; if not, no scheduled run has written anything yet.",
      "type": "boolean"
    },
    "log": {
      "description": "The file that was read.",
      "type": "string"
    },
    "runs": {
      "description": "The runs shown, oldest first.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/LogRun"
      }
    },
    "total_runs": {
      "description": "All runs in the file, before `--failed` and `-n`.",
      "type": "integer",
      "format": "uint",
      "minimum": 0
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "log",
    "exists",
    "total_runs",
    "runs",
    "warnings"
  ],
  "$defs": {
    "LogRun": {
      "description": "One scheduled run, as the log has it.",
      "type": "object",
      "properties": {
        "outcome": {
          "$ref": "#/$defs/RunOutcome"
        },
        "output": {
          "description": "Everything the run wrote, without the start line.",
          "type": "string"
        },
        "started": {
          "description": "When the run started, in local time; `null` for output that has no start line.",
          "type": [
            "string",
            "null"
          ],
          "format": "date-time"
        }
      },
      "required": [
        "outcome",
        "output"
      ]
    },
    "RunOutcome": {
      "description": "How a scheduled run ended, by what it wrote.",
      "oneOf": [
        {
          "type": "string",
          "enum": [
            "ok"
          ]
        },
        {
          "description": "A line starts with `warning:`.",
          "type": "string",
          "const": "warnings"
        },
        {
          "description": "A line starts with `error:`.",
          "type": "string",
          "const": "failed"
        }
      ]
    }
  }
}
```

