# ChiBeChi stays outside the Mac App Store

Status: Proposed. It records the options and a recommendation for #59; the user decides.

A Mac App Store app must run in the App Sandbox, may use only public APIs, may not ask for root, and must take its updates only from the store (App Review Guideline 2.4.5 and 2.5.1). Each rule removes a main ChiBeChi feature: the root Helper (ADR 0002), Process Actions on any Process ChiBeChi did not start (the sandbox blocks quit requests and signals to other apps), Sensors through the SMC and IOReport, per-Process network and the Ports page through private interfaces (ADR 0005 and ADR 0006), and the daily version check. So ChiBeChi ships only as a signed, notarized Developer ID build: the disk image on GitHub Releases and the Homebrew cask. The evidence and sources are in `docs/research/app-store.md`.

## Considered Options

- **A reduced App Store edition**: keeps system totals (CPU load, memory, disk, Network Interface speeds), Wi-Fi details, the battery, History and a Process list with data for the user's own Processes only. It is Limited Mode for good, with no Process Actions, Sensors, Ports page or Helper. Several store monitors already give that much. It costs a second build variant, a second signing setup (Mac App Distribution and Mac Installer Distribution certificates, a provisioning profile), an App Store Connect listing, App Review on every release, and a "can the store edition have this?" decision on every feature. Apple's store licence also clashes with the GPL (ADR 0001), and that is a legal question.
- **A store edition plus a separate download for the missing parts**: what iStat Menus, MONIT and System Dashboard Pro do for Sensors. The user who wants the features that make ChiBeChi different still installs the outside build, so the store edition adds a second install and a second support path, and still costs all of the above.
- **Stay outside the store** (recommended): one build, one signing setup, one release checklist. Discovery goes through GitHub and Homebrew only.

## Consequences

- The spec (#1) already lists the Mac App Store as out of scope. This keeps it there, now with the reasons written down.
- Nobody installs ChiBeChi from the Mac App Store, and the store's search does not find it.
- No code has to stay store-safe: new features may use private interfaces and the Helper, as long as each stays behind the Platform.
- Look at this again if Apple adds public interfaces or grantable entitlements for Sensor reads or other users' Process data, or if users ask for a store listing. The first step then is an ad hoc signed sandboxed build that shows which reads the sandbox blocks, before any listing work.
