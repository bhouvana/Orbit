# winget manifest — status

A real, schema-correct winget manifest for `bhouvana.Orbit` lives under
[`manifests/b/bhouvana/Orbit/0.1.0/`](manifests/b/bhouvana/Orbit/0.1.0/) — the exact
directory layout `microsoft/winget-pkgs` expects. **Not submitted yet** — by design
(see `CLAUDE.md`'s post-roadmap log): an external PR to Microsoft's own repository is a
real, outward-facing action that shouldn't go out without the repo owner's own final
review, so it's prepared here rather than opened automatically.

## What's real here

- `bhouvana.Orbit.yaml` — version manifest.
- `bhouvana.Orbit.installer.yaml` — installer manifest, `InstallerType: zip` +
  `NestedInstallerType: portable` (no MSI — this dev machine has no WiX/MSBuild
  toolset installed, and a zip of portable binaries is a real, winget-supported
  installer type that doesn't need one). `InstallerSha256` is the real SHA256 of the
  actual `orbit-v0.1.0-x64.zip` built via `cargo build --workspace --release` from
  this exact commit — not a placeholder.
- `bhouvana.Orbit.locale.en-US.yaml` — default locale manifest (publisher, license,
  description).

## To actually submit

1. Confirm the `v0.1.0` GitHub Release exists with `orbit-v0.1.0-x64.zip` attached at
   the URL the installer manifest already points to.
2. Validate locally if you have the `winget` client: `winget validate --manifest
   packaging/winget/manifests/b/bhouvana/Orbit/0.1.0/`.
3. Fork `microsoft/winget-pkgs`, copy this directory to the same relative path there,
   open a PR. Microsoft's own contributor docs:
   <https://github.com/microsoft/winget-pkgs/blob/master/CONTRIBUTING.md>.

If a future release changes the zip's contents without bumping `PackageVersion`,
`InstallerSha256` above must be recomputed (`Get-FileHash -Algorithm SHA256`) — winget
verifies it at install time and will correctly refuse a mismatch.
