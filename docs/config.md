# Config file

Default place: `~/.config/chronocopy/config.toml`. Set `repo` or `[smb]`, not both. Patterns are gitignore-style: without `/` they match at any depth, a leading `/` anchors them to the source, `*` does not cross `/`, and excludes win.

## Example

```toml
# A folder that is already mounted. To let chronocopy mount the share, remove this line
# and use the [smb] section below instead.
repo = "/Volumes/backup/chronocopy"
# host = "my-mac"   # set this: the machine's own host name can change with the network

exclude = ["**/.DS_Store", "**/.Trash/**"]   # applies to every source

[[source]]
name = "dev"
path = "~/Development"
exclude = ["**/node_modules/**", "**/target/**", "**/.venv/**"]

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

# [smb]
# host = "nas.local"
# share = "backup"
# user = "me"
# password = "plain-text-password"   # the file must then be chmod 600
# path = "chronocopy"                # folder inside the share
# connect_timeout = "30s"
# retries = 3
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
    "host": {
      "description": "Name of this Mac in the repository. Defaults to the machine's host name.",
      "type": [
        "string",
        "null"
      ]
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
      "description": "The folders to back up.",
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
