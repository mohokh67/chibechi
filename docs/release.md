# Releasing ChiBeChi

A merge into `main` that raises the version in `Cargo.toml` publishes a release. Nothing else is needed: the merge is the approval. A merge that leaves the version alone publishes nothing. A version tag pushed by hand publishes nothing either.

Each merge into `main` starts `.github/workflows/release.yml`. Its first job compares the version in `Cargo.toml` with what is published, and the other jobs run only for what is missing. The build and the signing are two jobs, so that no build code (the build scripts and procedural macros of every dependency) runs while the signing key is usable:

```
plan (every merge, about 10 seconds on Linux, read-only token)
  scripts/release-plan.sh                   is the disk image of this version on GitHub Releases?
                                            does the cask in the tap have that disk image?

build (only if the disk image is not published; no secrets, read-only token)
  scripts/bundle-app.sh --build-only dist   build the app and the Helper in release mode for CHIBECHI_TEAM_ID
  check that the build has the planned version
  pack dist/ as binaries.tar, pass its SHA-256 to the next job, upload it as an artifact

release (after build; environment "release", runs no cargo)
  check the secrets; check out only scripts/, bundle/, packaging/ and crates/app/fonts/ of the merged commit
  (a sparse checkout also brings the files directly in each folder above them, such as LICENSE)
  take the version from the plan job, not from the build job
  download the artifact into a new temp folder outside the workspace; it must hold binaries.tar only
  check its SHA-256, unpack only chibechi, chibechi-helper and version into another new temp folder
  check that version is the planned version
  import the Developer ID certificate into a temporary keychain
  scripts/bundle-app.sh --from-binaries <dir>  check both are plain Apple Silicon executables, bundle, sign both
                                               (Developer ID, hardened runtime, secure timestamp)
  scripts/notarize.sh <dir>/ChiBeChi.app       notarize, staple, check Gatekeeper
  scripts/make-dmg.sh                          pack ChiBeChi-<version>.dmg with a link to /Applications, sign it
  scripts/notarize.sh <dmg>                    notarize, staple, check Gatekeeper
  scripts/release-plan.sh                      check that nobody published this version in the meantime
  scripts/publish-release.sh                   publish the GitHub Release with the disk image; this also makes
                                               the tag v<version>, on the commit that was built
  delete the temporary keychain and the API key file (always, also after a failure)

cask (only if the cask does not have this version, not for a prerelease; environment "release", runs no cargo)
  download the disk image from the GitHub Release
  scripts/check-dmg.sh                         check that it is the file that the release job signed (SHA-256), signed
                                               for this version by the team, and notarized
  scripts/update-tap.sh                        write Casks/chibechi.rb (version, sha256) to mohokh67/homebrew-chibechi
```

Every step is a script, so you can also do a release by hand (see "Release by hand").

## One-time setup

You need a paid Apple Developer Program membership, as the Account Holder (only the Account Holder can make a Developer ID certificate). The script in step 4 goes through steps 1 to 3 with you, so you can start there.

### 1. Developer ID certificate

1. Make a "Developer ID Application" certificate: Xcode > Settings > Accounts > Manage Certificates, or developer.apple.com > Certificates, Identifiers & Profiles. Its private key stays in your login keychain.
2. In Keychain Access, under login > My Certificates, find "Developer ID Application: <name> (<Team ID>)" and export it as a `.p12` file with a strong password. Its private key goes with it. The Team ID is the 10 letters and digits in parentheses.

### 2. App Store Connect API key (for notarization)

1. In App Store Connect, go to Users and Access > Integrations > App Store Connect API > Team Keys.
2. Make a key with the Developer role. Download the `.p8` file (Apple lets you download it only once).
3. Write down its Key ID and the Issuer ID shown above the list.

### 3. Homebrew tap

1. Make a public GitHub repository named `mohokh67/homebrew-chibechi` (Homebrew finds a tap only by the `homebrew-` prefix). Add a README so it has a default branch. The first release adds `Casks/chibechi.rb`.
2. Make a fine-grained personal access token: GitHub > Settings > Developer settings > Fine-grained tokens. Resource owner: `mohokh67`. Repository access: only `homebrew-chibechi`. Repository permissions: Contents, read and write (Metadata, read-only, is added for you). Choose an expiry date of up to 366 days, or No expiration. A token with no expiry date stays valid as long as releases use it, so a leaked one works until you delete it. The setup script prints a link that fills in all of this but the repository, with 366 days.

### 4. The release environment, secrets, variable and the protection of main

Run this in Terminal, with the `gh` CLI logged in as the owner of the repository:

```sh
scripts/setup-release.sh
```

It asks for each value, tries it (does the certificate open, does Apple accept the key, can the token write to the tap) and stores it. It prints no secret. At the end it offers to delete the `.p12` file. You can stop at any time and run it again: it skips what is done and says what is missing. `scripts/setup-release.sh --check` only says what is missing.

This is what it sets up:

- The environment `release`. Only the branch `main` can use it, so no other branch, no tag and no pull request can read its secrets. The script adds no required reviewer, because your merge is the approval, but it keeps a reviewer or a wait time that is already there.
- A ruleset, "Protect main": `main` takes changes only through a pull request with a green `ci` check (no approval needed, because you cannot approve your own), and nobody can force push to it or delete it. Without it, a push to `main` would be enough to get a build signed.
- Immutable releases. GitHub then lets nobody change or replace a file of a published release, or move its tag, not even you. It counts for releases published after you turn it on. You can still edit the notes.
- These secrets, in the `release` environment. Never add them anywhere else, and never put them in a file in the repository.

   | Secret | What it holds |
   | --- | --- |
   | `APPLE_DEVELOPER_ID_P12_BASE64` | The `.p12` file from step 1 (certificate and private key), base64-encoded |
   | `APPLE_DEVELOPER_ID_P12_PASSWORD` | The password of that `.p12` file |
   | `APPLE_NOTARY_KEY_P8_BASE64` | The `.p8` file from step 2, base64-encoded |
   | `APPLE_NOTARY_KEY_ID` | The Key ID of that API key |
   | `APPLE_NOTARY_ISSUER_ID` | The Issuer ID of that API key |
   | `HOMEBREW_TAP_TOKEN` | The fine-grained token from step 3 |

- One repository variable. It is not a secret: the Team ID is in every signature. It must be a repository variable, not an environment variable, because the build job, which has no access to the `release` environment, builds the Helper for it. That is safe, because only people with write access can change it, the setup script checks that you are the only one, and the scripts refuse a value that is not 10 capital letters and digits.

   | Variable | What it holds |
   | --- | --- |
   | `CHIBECHI_TEAM_ID` | The Team ID from step 1, for example `ABCDE12345` |

If the variable is missing, the build job stops at its first step. If a secret is missing, the release job stops at its first step, after the build, and names what is missing.

### 5. Make the repository public

The cask downloads the disk image from the GitHub Release, and nobody can download from a private repository without a token. Make `mohokh67/chibechi` public before the first release.

### When something expires

The setup script prints both dates when it stores the values ("never" for a token with No expiration). Put them in your calendar.

| What | Valid for | What fails after that | How to renew |
| --- | --- | --- | --- |
| Token for the tap | Up to 366 days, or no limit with No expiration. GitHub sends you an email before it expires. It also removes a token that nobody used for a year. | The `cask` job: the release is on GitHub, but Homebrew users do not get it. | Run `scripts/setup-release.sh`, answer y at step 5 and make a new token. Then re-run the failed job. |
| Developer ID certificate | Look at its date in Keychain Access. It can be short: the certificate made in December 2026 is valid for 13 months. | The `release` job, when it imports the certificate or signs. Versions that are already out keep working, because their signatures have a secure timestamp. | Make a new certificate (step 1), run `scripts/setup-release.sh` and answer y at step 6. |

The key for the notary service does not expire. If you revoke it, make a new one and answer y at step 4. Apple also refuses to notarize when the yearly membership has ended or a new agreement waits for you on developer.apple.com.

### When somebody else gets write access

Everyone who can merge into `main` can publish a signed release, because the merge is the only approval. That is fine while you are the only person who can write to the repository. Before a second person, or an app, gets write access, open Settings > Environments > `release`, turn on Required reviewers and add yourself. Each release then waits until you approve its run, twice: once for the `release` job and once for the `cask` job.

`scripts/setup-release.sh` checks this at the start and again at the end, also with `--check`. It stops when it finds another person who can write or is invited to, and no required reviewer. It cannot see apps.

## Cut a release

1. In the pull request, set the new version in the root `Cargo.toml` (`[workspace.package] version`), then run `cargo update --workspace` so `Cargo.lock` has it too (the release builds with `--locked`). `docs/agents/release.md` says when a pull request raises the version.
2. If the pull request says that it changes the Helper, the signing or the bundle, do the checks in `docs/release-checklist.md` on a signed build of its branch.
3. Merge it. The Release workflow in the Actions tab then takes about 20 to 40 minutes, most of it the release build and Apple's notary service. The GitHub Release gets `ChiBeChi-<version>.dmg` and its notes, and the tap gets a commit "chore: update chibechi to <version>". GitHub sends you an email if the workflow fails.

The notes start with how to install or update ChiBeChi. That text is in `packaging/release-notes.md`, and nowhere else: change it there, and the next release has the new text. `scripts/publish-release.sh` puts it above the list that GitHub makes from the merged pull requests. It writes the notes again when it finishes a draft that a failed run left, so the text is there once and the list is complete. Do not edit that draft by hand, because the edit is lost.

A version with a hyphen, such as `0.2.0-beta.1`, becomes a GitHub prerelease, and the workflow does not change the cask, so Homebrew users do not get it.

When two merges come close together, the second waits until the first is done. If a third comes, it takes the place of the second. Each run publishes the version of its own commit, so a version that waited can be skipped, and its changes are in the next one. A version older than the latest release is never published.

## When the workflow fails

A release is public only when its disk image is there, and its tag is made in the same moment. So a run that failed before that has published nothing, and you can try as often as you like:

- **The cause is outside the repository** (Apple's notary service, the network, a missing or expired secret or token): fix it and choose Re-run failed jobs. The build job's artifact is kept for 1 day, so after that choose Re-run all jobs.
- **The fix is a change in the repository** (a script, the workflow or the code): merge the fix. That merge publishes the same version, from the new commit. A re-run of the old run would fail the same way, because it uses the workflow and the scripts of its own commit.
- **Only the `cask` job failed**: the GitHub Release is complete. Re-run the failed job, or merge a fix. Either way, only the cask is updated. A re-run of the failed job checks the disk image against the checksum of the image that was signed. A new run, also one that any later merge into `main` starts, does not know that checksum. It asks for the signature of this version by your team and for Apple's notarization ticket.
- **"is not the disk image that was signed" or "is not signed as ChiBeChi"**: the file on the GitHub Release is not the one the workflow made. Do not update the cask. Find out who changed it, then raise the version.
- **"the cask has version ..., but not with the checksum ..."**: the cask or the disk image was changed after the release, or somebody wrote the cask by hand. The workflow does not choose for you. Compare the cask with the disk image on the GitHub Release, and raise the version if you are not sure.
- **"the release v<version> has no disk image"**: somebody made this release by hand. Raise the version: GitHub takes no more files for a release that is published and immutable.
- **"tag v<version> is on commit ..."**: somebody pushed this tag by hand, on other code. Delete the tag if it was a mistake, or raise the version.

A disk image that is published is never replaced, also not by a re-run, because the cask and the people who downloaded it know its checksum. To fix a release that is out, raise the version.

## Release by hand

This is the fallback for when the workflow cannot run. Use the commit on `main` that has the version, and make sure that no Release workflow is running. A later run finds the release and changes nothing. Do the last command too: the workflow finishes a missing cask only for a disk image that `scripts/make-dmg.sh` named `ChiBeChi-<version>.dmg`, because the version in its signature comes from that name.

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
git tag -a v0.1.0 -m "ChiBeChi 0.1.0"
git push origin v0.1.0
scripts/publish-release.sh 0.1.0 target/release/ChiBeChi-0.1.0.dmg "$(git rev-parse HEAD)" false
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
