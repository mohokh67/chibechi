# Submitting the cask to homebrew/cask

A note for #59, written on 2026-12-24 from Homebrew's own documentation. It answers whether and when to move the ChiBeChi cask from our tap (`mohokh67/homebrew-chibechi`, filled by the release workflow from #29) to Homebrew's main cask repository, `homebrew/cask`.

## Why it matters

- Since Homebrew 6.0.0, "Non-official taps require explicit trust by default", and official taps are always trusted [5][6]. Installing a fully qualified name, such as `brew install --cask mohokh67/chibechi/chibechi`, "trusts only that item" [6]. So our tap works, but users meet a trust step that a `homebrew/cask` cask does not have.
- In `homebrew/cask` the install command is shorter (`brew install --cask chibechi`), and people find ChiBeChi with `brew search`.

## Homebrew's rules for a new cask

- **Notability**: "A new package must demonstrate public interest beyond its author." The usual bar is "at least 30 forks, 30 watchers or 75 stars", and "at least 90 forks, 90 watchers or 225 stars for a self-submission by the repository owner or by a commit author" [2]. A submission by the ChiBeChi author is a self-submission.
- **Age**: "A code repository less than 30 days old is normally not eligible." [2]
- **Maintained**: "The software must be actively maintained upstream", and a new package needs "a working livecheck" [2].
- **Exceptions**: "A recently released application may receive further consideration when there is substantial, independently verifiable public interest and multiple requests for inclusion." These "permit further review but do not guarantee inclusion." [1]
- **macOS**: "A cask must work on every operating system and architecture it declares", and "A cask that supports macOS must work on the latest major version of macOS." It "must not require System Integrity Protection or Gatekeeper to be disabled or bypassed." [1]
- **Gatekeeper**: "We will disable all Homebrew/homebrew-cask casks that fail Gatekeeper checks in September 2026." [4] Homebrew 6.0.0 kept that plan [5]. ChiBeChi's disk image is signed with Developer ID, notarized and stapled (`docs/release.md` in #58), so it passes.
- **Download**: "A cask must use a download published by the developer" [1]. Our GitHub Release disk image is that.
- **Stanzas**: "Casks in `homebrew/cask` also require a `zap` stanza." `caveats` "should be used sparingly and exclusively for installation-related matters." `uninstall` has `launchctl:` ("IDs of `launchd` jobs to remove") and `quit:` (the "standard macOS quit Apple Event"). `auto_updates true` is for apps with a real updater, "not if it only opens a webpage". [3]
- **Checks before the pull request**: `HOMEBREW_NO_INSTALL_FROM_API=1 brew install --cask chibechi`, `brew uninstall --cask chibechi`, `brew audit --new --cask chibechi`, `brew style --fix --cask chibechi`, and `brew lgtm --online`. The pull request must "disclose AI assistance when applicable." [7]

## What ChiBeChi needs first

1. **A public repository.** Done: `mohokh67/chibechi` was private on 2026-12-24 and is public since (checked with `gh repo view` on 2026-12-25). The cask can download from it, and Homebrew counts stars, forks and watchers on the public repository [2].
2. **A first stable release through our tap.** A version tag without a hyphen, notarized, with the cask in our tap installing on a clean Mac with no Gatekeeper warning (the #59 criteria).
3. **Age.** The repository was created on 2026-12-21, so it is normally not eligible before 2027-01-20.
4. **Notability.** Today it has 1 star, 0 forks and 0 watchers. A self-submission needs 225 stars, 90 forks or 90 watchers. A submission by someone else (not the owner and not a commit author) needs 75 stars, 30 forks or 30 watchers.
5. **Cask changes for review.** Our template (`packaging/homebrew/chibechi.rb.template` in #58) already has `zap`, `livecheck`, `depends_on arch: :arm64` and `depends_on macos: :sonoma`, and no `auto_updates` (the version check only opens a web page, so that is right). Its `caveats` tells users to uninstall the Helper first. That is about uninstalling, not installing, so expect a reviewer to ask for `uninstall launchctl: "io.github.mohokh67.chibechi.helper"` and `quit: "io.github.mohokh67.chibechi"` instead. Before that change, test on a clean Mac that `brew uninstall` with those keys removes a Helper that SMAppService registered, and that System Settings no longer lists it. This was not tested.

## When to submit

Submit when all of these are true:

- the repository is public and at least 30 days old,
- at least one stable, notarized release installs from our tap on a clean Mac,
- the repository has 225 stars, 90 forks or 90 watchers (or, from someone other than the author, 75, 30 or 30).

Check the numbers at each release with `gh repo view mohokh67/chibechi --json stargazerCount,forkCount,watchers`. If many users ask for the cask before the numbers are met, the exception rule [1] allows a request with that evidence, but Homebrew does not promise to accept it.

Until then, keep the tap. After `homebrew/cask` accepts the cask, change the README's install command to `brew install --cask chibechi`.

## Sources

1. Acceptable Casks: https://docs.brew.sh/Acceptable-Casks
2. Package Acceptance Policy, Notability: https://docs.brew.sh/Package-Acceptance-Policy#notability
3. Cask Cookbook: https://docs.brew.sh/Cask-Cookbook
4. Homebrew 5.0.0 (2025-11-12): https://brew.sh/2025/11/12/homebrew-5.0.0/
5. Homebrew 6.0.0 (2026-06-11): https://brew.sh/2026/06/11/homebrew-6.0.0/
6. Tap Trust: https://docs.brew.sh/Tap-Trust
7. Adding Software to Homebrew: https://docs.brew.sh/Adding-Software-to-Homebrew
