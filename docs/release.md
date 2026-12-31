# Releasing ChiBeChi

A release is one push of a version tag, such as `v0.1.0`. The tag starts `.github/workflows/release.yml` on Apple Silicon runners. It does not run on branch pushes or pull requests. The workflow has two jobs, so that no build code (the build scripts and procedural macros of every dependency) runs while the signing key is usable:

```
build (no secrets, read-only token)
  scripts/bundle-app.sh --build-only dist   build the app and the Helper in release mode for CHIBECHI_TEAM_ID
  check that the tag is v + the version in Cargo.toml
  pack dist/ as binaries.tar, pass its SHA-256 to the next job, upload it as an artifact

release (environment "release", needs build, runs no cargo)
  check the secrets; check out only scripts/, bundle/, packaging/ and crates/app/fonts/ of the tagged commit
  (a sparse checkout also brings the files directly in each folder above them, such as LICENSE)
  take the version from the tag, not from the build job
  download the artifact into a new temp folder outside the workspace; it must hold binaries.tar only
  check its SHA-256, unpack only chibechi, chibechi-helper and version into another new temp folder
  check that version is the tag's version
  import the Developer ID certificate into a temporary keychain
  scripts/bundle-app.sh --from-binaries <dir>  check both are plain Apple Silicon executables, bundle, sign both
                                               (Developer ID, hardened runtime, secure timestamp)
  scripts/notarize.sh <dir>/ChiBeChi.app       notarize, staple, check Gatekeeper
  scripts/make-dmg.sh                          pack ChiBeChi-<version>.dmg with a link to /Applications, sign it
  scripts/notarize.sh <dmg>                    notarize, staple, check Gatekeeper
  gh release create                            upload the disk image to the GitHub Release for the tag
  scripts/update-tap.sh                        write Casks/chibechi.rb (version, sha256) to mohokh67/homebrew-chibechi
  delete the temporary keychain and the API key file (always, also after a failure)
```

Every step is a script, so you can also do a release by hand (see "Release by hand").

## One-time setup

You need a paid Apple Developer Program membership, as the Account Holder (only the Account Holder can make a Developer ID certificate).

### 1. Developer ID certificate

1. Make a "Developer ID Application" certificate: Xcode > Settings > Accounts > Manage Certificates, or developer.apple.com > Certificates, Identifiers & Profiles. Its private key stays in your login keychain.
2. In Keychain Access, find "Developer ID Application: <name> (<Team ID>)", open it to show its private key, select both, and export them as a `.p12` file with a strong password.
3. Write down the Team ID: the 10 letters and digits in parentheses.

### 2. App Store Connect API key (for notarization)

1. In App Store Connect, go to Users and Access > Integrations > App Store Connect API > Team Keys.
2. Make a key with the Developer role. Download the `.p8` file (Apple lets you download it only once).
3. Write down its Key ID and the Issuer ID shown above the list.

### 3. Homebrew tap

1. Make a public GitHub repository named `mohokh67/homebrew-chibechi` (Homebrew finds a tap only by the `homebrew-` prefix). Add a README so it has a default branch. The first release adds `Casks/chibechi.rb`.
2. Make a fine-grained personal access token: GitHub > Settings > Developer settings > Fine-grained tokens. Resource owner: `mohokh67`. Repository access: only `homebrew-chibechi`. Repository permissions: Contents, read and write (Metadata, read-only, is added for you). Give it an expiry date, and make a new one before it expires.

### 4. The release environment, secrets and variable

1. In `mohokh67/chibechi`, go to Settings > Environments and make an environment named `release`. Under Deployment branches and tags, choose Selected branches and tags and add the tag rule `v*.*.*`. Then only a version tag can read its secrets. Under Deployment protection rules, turn on Required reviewers and add yourself. Do not skip this: anyone who can push to the repository can push a version tag, and the release job then hands the secrets to that commit's scripts. With a required reviewer, the release job waits for your approval before it gets any secret.
2. Add these secrets to the `release` environment. Never add them anywhere else, and never put them in a file in the repository.

   | Secret | What it holds |
   | --- | --- |
   | `APPLE_DEVELOPER_ID_P12_BASE64` | The `.p12` file from step 1 (certificate and private key), base64-encoded |
   | `APPLE_DEVELOPER_ID_P12_PASSWORD` | The password of that `.p12` file |
   | `APPLE_NOTARY_KEY_P8_BASE64` | The `.p8` file from step 2, base64-encoded |
   | `APPLE_NOTARY_KEY_ID` | The Key ID of that API key |
   | `APPLE_NOTARY_ISSUER_ID` | The Issuer ID of that API key |
   | `HOMEBREW_TAP_TOKEN` | The fine-grained token from step 3 |

3. Add one repository variable (Settings > Secrets and variables > Actions > Variables > Repository variables). It is not a secret: the Team ID is in every signature. It must be a repository variable, not an environment variable, because the build job, which has no access to the `release` environment, builds the Helper for it.

   | Variable | What it holds |
   | --- | --- |
   | `CHIBECHI_TEAM_ID` | The Team ID from step 1, for example `ABCDE12345` |

With the `gh` CLI, from a terminal (the files never leave your Mac except to GitHub):

```sh
base64 -i DeveloperIDApplication.p12 | gh secret set APPLE_DEVELOPER_ID_P12_BASE64 --env release --repo mohokh67/chibechi
gh secret set APPLE_DEVELOPER_ID_P12_PASSWORD --env release --repo mohokh67/chibechi
base64 -i AuthKey_XXXXXXXXXX.p8 | gh secret set APPLE_NOTARY_KEY_P8_BASE64 --env release --repo mohokh67/chibechi
gh secret set APPLE_NOTARY_KEY_ID --env release --repo mohokh67/chibechi
gh secret set APPLE_NOTARY_ISSUER_ID --env release --repo mohokh67/chibechi
gh secret set HOMEBREW_TAP_TOKEN --env release --repo mohokh67/chibechi
gh variable set CHIBECHI_TEAM_ID --body ABCDE12345 --repo mohokh67/chibechi
```

`gh secret set` without a value asks for it, so it does not go into your shell history. Delete the `.p12` file when you are done. Keep the `.p8` file somewhere safe, or delete it too and make a new key when you need one.

If the variable is missing, the build job stops at its first step. If a secret is missing, the release job stops at its first step, after the build, and names what is missing.

### 5. Make the repository public

The cask downloads the disk image from the GitHub Release, and nobody can download from a private repository without a token. Make `mohokh67/chibechi` public before the first release.

## Cut a release

1. Set the new version in the root `Cargo.toml` (`[workspace.package] version`), then run `cargo update --workspace` so `Cargo.lock` has it too (the release builds with `--locked`). Merge that to `main` with a green CI.
2. Do the checks in `docs/release-checklist.md` on a signed build of that commit.
3. Tag the commit and push the tag:

   ```sh
   git tag -a v0.1.0 -m "ChiBeChi 0.1.0"
   git push origin v0.1.0
   ```

   The tag must be `v` plus the version in `Cargo.toml`, or the workflow stops.
4. Watch the Release workflow in the Actions tab. When the build job is done, the release job waits for you: click Review deployments, select `release` and approve. Approve only a run for a tag you pushed yourself. The whole run takes about 20 to 40 minutes, most of it the release build and Apple's notary service.
5. When it is done, the GitHub Release has `ChiBeChi-<version>.dmg` and notes made from the merged pull requests, and the tap has a commit "chore: update chibechi to <version>".
6. Do "After the release" in `docs/release-checklist.md`.

A version with a hyphen, such as `0.2.0-beta.1`, becomes a GitHub prerelease, and the workflow does not change the cask, so Homebrew users do not get it.

If the workflow fails, first find where the cause is. A re-run (Re-run failed jobs) runs the same tagged commit again, with its workflow and scripts as they were when you tagged it:

- **The cause is outside the repository** (Apple's notary service, the network, a missing or expired secret or token): fix it and re-run the failed jobs. A re-run replaces the disk image on the Release and writes the cask again, so the cask always matches the disk image. The build job's artifact is kept for 1 day, so after that choose Re-run all jobs.
- **The fix is a change in the repository** (a script, the workflow or the code): a re-run would fail the same way. Merge the fix to `main`, bump the patch version (for example to 0.1.1) and cut a new release from that commit. Do not move or push again a tag that you already pushed.
- **Only the last step, "Update the Homebrew cask", failed because of a script**: the GitHub Release is complete. Merge the fix to `main`, download the disk image from the Release, and run `scripts/update-tap.sh <version> <dmg>` from `main`, as in "Release by hand".

## Release by hand

On a Mac with the Developer ID certificate in the login keychain and the `gh` CLI logged in. Build with the Rust version in `RUST_TOOLCHAIN` (`.github/workflows/ci.yml`), because the app's notices for the Rust standard library are for that version (`rustc --version` shows yours):

```sh
export CHIBECHI_TEAM_ID=ABCDE12345
export CHIBECHI_SIGN_IDENTITY="Developer ID Application: Your Name (ABCDE12345)"
export CHIBECHI_NOTARY_KEY=/path/to/AuthKey_XXXXXXXXXX.p8
export CHIBECHI_NOTARY_KEY_ID=XXXXXXXXXX
export CHIBECHI_NOTARY_ISSUER=01234567-89ab-cdef-0123-456789abcdef

scripts/bundle-app.sh --release
scripts/notarize.sh target/release/ChiBeChi.app
scripts/make-dmg.sh target/release/ChiBeChi.app target/release/ChiBeChi-0.1.0.dmg
scripts/notarize.sh target/release/ChiBeChi-0.1.0.dmg
gh release create v0.1.0 target/release/ChiBeChi-0.1.0.dmg --verify-tag --generate-notes --title "ChiBeChi 0.1.0"
scripts/update-tap.sh 0.1.0 target/release/ChiBeChi-0.1.0.dmg
```

The workflow splits the first command in two (`--build-only <dir>`, then `--from-binaries <dir>`), so that the signing job runs no build code. You can do the same by hand: `CHIBECHI_TEAM_ID=ABCDE12345 scripts/bundle-app.sh --build-only dist` puts the two programs and their version in `dist/`, and `scripts/bundle-app.sh --from-binaries dist` makes and signs `dist/ChiBeChi.app` without running cargo.

To try the packaging without a Developer ID, sign ad hoc and skip notarization: `CHIBECHI_TEAM_ID=ABCDE12345 CHIBECHI_SIGN_IDENTITY=- scripts/bundle-app.sh`, then `CHIBECHI_SIGN_IDENTITY=- scripts/make-dmg.sh target/debug/ChiBeChi.app ChiBeChi-test.dmg`. Gatekeeper rejects such a copy. `scripts/render-cask.sh 0.1.0 ChiBeChi-test.dmg` prints the cask without changing the tap.

## What is signed, and how

- The Helper (`Contents/MacOS/chibechi-helper`): Developer ID, hardened runtime, secure timestamp, identifier `io.github.mohokh67.chibechi.helper`, no entitlements.
- The app: Developer ID, hardened runtime, secure timestamp, and the entitlements in `bundle/chibechi.entitlements`:
  - `com.apple.security.personal-information.location`: with the hardened runtime, macOS shows the Location dialog only to an app with this entitlement. ChiBeChi needs Location permission to show the Wi-Fi network name.
  - `bundle/Info.plist` has the text of that dialog in `NSLocationUsageDescription` and `NSLocationWhenInUseUsageDescription` (macOS 11 and later read the second one when the app asks with `requestWhenInUseAuthorization`).
- The disk image: Developer ID and secure timestamp. Apple notarizes it, and the ticket is stapled to it and to the app inside.

The Developer ID certificate lives only in the `release` environment's secrets and, during a release, in a keychain that only the release job has, that only `codesign` may use, and that the job deletes at the end. The release job runs no cargo and no build code: it signs the programs that the build job, which has no secrets, built.

## Follow-ups

- Tighten the Helper's code-signing requirement (`PeerRequirement`) to Developer ID certificates only (certificate OIDs `1.2.840.113635.100.6.2.6` and `1.2.840.113635.100.6.1.13`), and add a launchd SpawnConstraint to the Helper, as the Process Actions ticket (#10) suggests.
- Keep the cask's `uninstall` and `zap` stanzas in step with the files ChiBeChi writes. Today `uninstall launchctl:` removes the "Open at login (hidden)" LaunchAgent (`~/Library/LaunchAgents/io.github.mohokh67.chibechi.plist`, on `main`), and `zap` trashes `~/Library/Application Support/ChiBeChi` (settings, the version check and History, on `main`). Add new files when ChiBeChi writes them elsewhere.
- Apply to the official Homebrew cask list when ChiBeChi meets its popularity rules.
- `hdiutil create` prints a deprecation warning on macOS 27 (it suggests `diskutil image create from`), but it still works on every macOS that ChiBeChi supports.
