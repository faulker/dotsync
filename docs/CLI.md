# CLI reference

Every `dotsync` command.

[Back to README](../README.md)

## CLI

`cargo run -p dotsync-cli --` or the built `dotsync` binary. `--root DIR` puts every dotsync file under that directory instead of your home. `--dry-run` on the state-changing commands prints what would happen and changes nothing.

```text
dotsync install [--dry-run] [TOOL]
dotsync link [--dry-run] [TOOL]
dotsync adopt TOOL [--force] [--dry-run]
dotsync unlink [--dry-run] [TOOL]
dotsync import FOLDER [--dry-run]
dotsync setup TOOL [--keep-local|--use-synced]
dotsync profile TOOL [PROFILE] [--local | --from PROFILE]
dotsync run-setup TOOL
dotsync update [--check] [TOOL]
dotsync status
dotsync sync
dotsync conflicts
dotsync resolve TARGET PATH --keep local|remote|both
dotsync logs [--limit N] [--level info|warn|error]
dotsync target add folder ID PATH
dotsync target add s3 ID --endpoint URL --region R --bucket B --access-key KEY [--prefix P] [--path-style]
dotsync target test ID
dotsync target list
dotsync target remove ID
```

`target add s3` reads the secret key from `DOTSYNC_SECRET_KEY`.

`adopt` moves the live file into the store and links it back. If the live path is already a symlink somewhere else (an old backup folder, say), adopt follows it, copies what it points at into the store, and repoints the live path at the store. The old target is left untouched. A symlink that points at nothing, or into the dotsync store, is refused. It refuses when the store already has that file, unless you pass `--force` (the existing store file is backed up first). `link` renames a real file that is in the way to `*.dotsync-bak-<timestamp>` and does not delete it. `unlink` leaves a real copy behind.

`import` seeds the store once from an existing backup folder, matching each entry's `import_from` name.
