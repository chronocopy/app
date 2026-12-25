# Config file

chronocopy looks for its config file at `~/.config/chronocopy/config.toml` unless you point it somewhere else. In that file you should set either `repo` or an `[smb]` section, but never both of them. The patterns follow the style of `.gitignore`, so a pattern without a `/` matches at any depth, a leading `/` anchors it to the top of the source folder, a `*` never crosses a `/`, and whenever an include and an exclude both match, the exclude wins. A source with `gitignore = true` also skips what the `.gitignore` files inside it ignore, except for what its `gitignore_keep` patterns name.

## Example

```toml
# A folder that is already mounted. To let chronocopy mount the share, remove this line
# and use the [smb] section below instead.
repo = "/Volumes/backup/chronocopy"
# host = "my-mac"   # set this: the machine's own host name can change with the network
# jobs = 4        # files copied, or snapshots read, at once, 1 to 16

exclude = ["**/.DS_Store", "**/.Trash/**"]   # applies to every source

# Plain folders, no [[source]] section needed: named after the last folder name, in lower case.
# folders = ["~/Pictures", "~/Music"]        # sources `pictures` and `music`

[[source]]
name = "dev"
path = "~/Development"
exclude = ["**/node_modules/**", "**/target/**", "**/.venv/**"]
# gitignore = true              # also skip what the .gitignore files inside ignore
# gitignore_keep = [".env*"]    # but back these up even so

[[source]]
name = "docs"
path = "~/Documents"
include = ["**"]   # optional; default is everything

[large_files]
default_limit = "100MB"   # larger files keep one current copy, without history
[large_files.by_extension]
mov = "50MB"
dmg = "0"                 # never keep history
iso = "0"

[retention]
keep_days = 90            # default for `cleanup`
compress_after_days = 7   # default for `compress`

# [smb]
# host = "nas.local"
# share = "backup"
# user = "me"
# password = "plain-text-password"   # the file must then be chmod 600
# path = "chronocopy"                # folder inside the share
# connect_timeout = "30s"
# retries = 3
# verbose = false                    # true: print connect and disconnect lines on stderr
```

## Schema

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "ConfigFile",
  "description": "The configuration file as written.",
  "type": "object",
  "properties": {
    "exclude": {
      "description": "Patterns excluded from every source.",
      "type": "array",
      "default": [],
      "items": {
        "type": "string"
      }
    },
    "folders": {
      "description": "Folders to back up without rules of their own; each is named after its last folder name, in lower case.",
      "type": "array",
      "default": [],
      "items": {
        "type": "string"
      }
    },
    "host": {
      "description": "Name of this Mac in the repository. Defaults to the machine's host name.",
      "type": [
        "string",
        "null"
      ]
    },
    "jobs": {
      "description": "How many files are copied by `backup`, or deleted by `cleanup`, `compress` and `purge`, at the same\ntime, from 1 to 16 (default: 4). Commands that need every snapshot, except `check`, read as many at once.",
      "type": [
        "integer",
        "null"
      ],
      "format": "uint32",
      "minimum": 0
    },
    "large_files": {
      "$ref": "#/$defs/LargeFilesFile"
    },
    "repo": {
      "description": "Folder of the repository on an already mounted share. Set this or `[smb]`.",
      "type": [
        "string",
        "null"
      ]
    },
    "retention": {
      "$ref": "#/$defs/RetentionFile"
    },
    "smb": {
      "description": "Let chronocopy mount the share itself. Set this or `repo`.",
      "anyOf": [
        {
          "$ref": "#/$defs/SmbFile"
        },
        {
          "type": "null"
        }
      ]
    },
    "source": {
      "description": "Folders to back up with their own name and rules.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/SourceFile"
      }
    }
  },
  "additionalProperties": false,
  "$defs": {
    "LargeFilesFile": {
      "type": "object",
      "properties": {
        "by_extension": {
          "description": "Limits per extension; `0` means never keep history.",
          "type": "object",
          "additionalProperties": {
            "type": "string"
          },
          "default": {}
        },
        "default_limit": {
          "description": "Files over this keep only one current copy (default: `100MB`).",
          "type": [
            "string",
            "null"
          ]
        }
      },
      "additionalProperties": false
    },
    "RetentionFile": {
      "type": "object",
      "properties": {
        "compress_after_days": {
          "description": "Default for `compress --after-days`.",
          "type": [
            "integer",
            "null"
          ],
          "format": "uint32",
          "minimum": 0
        },
        "keep_days": {
          "description": "Default for `cleanup --keep-days`.",
          "type": [
            "integer",
            "null"
          ],
          "format": "uint32",
          "minimum": 0
        }
      },
      "additionalProperties": false
    },
    "SmbFile": {
      "type": "object",
      "properties": {
        "connect_timeout": {
          "description": "Default: `30s`.",
          "type": [
            "string",
            "null"
          ]
        },
        "host": {
          "description": "Server name or address, optionally `host:port`.",
          "type": "string"
        },
        "mount_point": {
          "description": "Default: `~/.chronocopy/mnt/<share>`.",
          "type": [
            "string",
            "null"
          ]
        },
        "password": {
          "description": "Plain text; keep the file at mode 600.",
          "type": "string"
        },
        "path": {
          "description": "Folder inside the share that holds the repository (default: the share itself).",
          "type": "string",
          "default": ""
        },
        "retries": {
          "description": "Default: 3.",
          "type": [
            "integer",
            "null"
          ],
          "format": "uint32",
          "minimum": 0
        },
        "share": {
          "type": "string"
        },
        "user": {
          "type": "string"
        },
        "verbose": {
          "description": "Print connect and disconnect lines on stderr (default: false).",
          "type": "boolean",
          "default": false
        }
      },
      "additionalProperties": false,
      "required": [
        "host",
        "share",
        "user",
        "password"
      ]
    },
    "SourceFile": {
      "type": "object",
      "properties": {
        "exclude": {
          "description": "Never backed up; wins over `include`.",
          "type": "array",
          "default": [],
          "items": {
            "type": "string"
          }
        },
        "gitignore": {
          "description": "Also skip what the `.gitignore` files inside the folder ignore (default: false).",
          "type": "boolean",
          "default": false
        },
        "gitignore_keep": {
          "description": "Backed up even when a `.gitignore` ignores it; `exclude` still wins. Needs `gitignore = true`.",
          "type": "array",
          "default": [],
          "items": {
            "type": "string"
          }
        },
        "include": {
          "description": "Only these are backed up (default: everything).",
          "type": "array",
          "default": [],
          "items": {
            "type": "string"
          }
        },
        "name": {
          "description": "Unique name; used in restore patterns and as a folder name.",
          "type": "string"
        },
        "path": {
          "description": "Folder to back up; `~` is your home folder.",
          "type": "string"
        }
      },
      "additionalProperties": false,
      "required": [
        "name",
        "path"
      ]
    }
  }
}
```
