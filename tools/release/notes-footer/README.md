# Release notes footers

`.github/workflows/release.yml` (the publish job's "Release notes" step) appends one of
these to `tools/release/notes/<tag>.md` when it publishes a release, so every release's
notes carry them without the tag's notes repeating them:

- `windows-unsigned.md` when the repository has no code-signing certificate in its secrets
  (the Windows programs ship unsigned; #6163),
- `windows-signed.md` when it has one and the package job signed them.

The secrets are described in `docs/releasing.md`.
