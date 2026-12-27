# Mac App Store edition: research

Research for #59, done on 2026-12-24 against Apple's developer documentation, the App Review Guidelines (last updated October 16, 2026 [1]) and the public store pages of other system monitors. The question: can ChiBeChi ship in the Mac App Store, what would a store edition keep, and is it worth it? The decision is the user's. ADR 0009 records the options and the recommendation.

Numbers in brackets point to the sources at the end. "Repo" means a fact from this repository (an ADR, `AGENTS.md`, an area file in `docs/agents/` or the code).

## Summary

A Mac App Store app must run in the App Sandbox, may use only public APIs, may not ask for root, and must take its updates only from the store [1][2]. Each rule removes a main ChiBeChi feature:

- The Helper is a root launch daemon, so it cannot ship (guideline 2.4.5(v) [1]). Without it, every Protected Process stays without CPU, memory and disk data for good. That is about half the Process table (Repo: ADR 0002).
- A sandboxed app cannot Quit, Force Kill, Suspend, Resume or Send Signal to a Process it did not start [3][4][5].
- Sensors (SMC), CPU and GPU clock speeds and power (IOReport), per-Process network (NetworkStatistics) and the Ports page (the network statistics kernel control) use private interfaces, which guideline 2.5.1 rules out [1]. Other store monitors confirm that the store does not allow Sensor and NVMe SMART reads [27].
- The daily version check is an update mechanism outside the store, which guideline 2.4.5(vii) does not allow [1].

A store edition could keep system totals (CPU load, memory, disk space and speed, network speed per Network Interface), Wi-Fi details, the battery, History, and a Process list with data for the user's own Processes only. Several store monitors already give that. They send users to a separate download for Sensors [24][25][26][27][28].

The recommendation is to stay outside the Mac App Store (see "Recommendation").

## The rules that matter

### App Sandbox and the App Review Guidelines

- "To distribute a macOS app through the Mac App Store, you must enable the App Sandbox capability." [2] Guideline 2.4.5(i) says the same: Mac App Store apps "must be appropriately sandboxed" [1].
- 2.4.5(ii): apps "must be packaged and submitted using technologies provided in Xcode; no third-party installers allowed", and "cannot install code or resources in shared locations" [1].
- 2.4.5(iii): apps "may not auto-launch or have other code run automatically at startup or login without consent nor spawn processes that continue to run without consent after a user has quit the app" [1].
- 2.4.5(iv): apps "may not download or install standalone apps, kexts, additional code, or resources to add functionality" [1].
- 2.4.5(v): apps "may not request escalation to root privileges or use setuid attributes" [1].
- 2.4.5(vii): apps "must use the Mac App Store to distribute updates; other update mechanisms are not allowed" [1].
- 2.5.1: "Apps may only use public APIs and must run on the currently shipping OS." [1]
- 2.5.2: apps "may not read or write data outside the designated container area" [1].

### What the sandbox forbids

Apple's list of "restricted activities" in a sandbox includes "Use of Authorization Services API", "Sending Apple Events to arbitrary apps", "Loading kernel extensions", "Accessing or modifying preferences in other apps", "Configuring network settings" and "Terminating other running apps" [3].

The AppKit reference says the same for both quit calls: "Sandboxed applications can't use this method to terminate other applications. This method returns false when called from a sandboxed application." [4][5]

On this Mac (macOS 27.3), the App Sandbox profile `/System/Library/Sandbox/Profiles/application.sb` has the rule `(allow signal (target same-sandbox))`: a sandboxed app can signal only Processes in its own sandbox. Only that line was checked; the rest of the profile was not read.

### Temporary exceptions

An app can ask for a temporary exception entitlement, for example `com.apple.security.temporary-exception.iokit-user-client-class` ("Ability to specify additional `IOUserClient` subclasses to open"), `...apple-events` (Apple events to named destination apps), `...mach-lookup.global-name` and `...files.absolute-path.read-only` [6]. The App Store Connect submission must name each one and "explain why your app needs the exception" [6]. That page is in Apple's documentation archive and was last updated 2017-03-27, so it may be out of date. The apple-events exception names fixed destination apps, so it cannot cover "any App the user picks".

### Notarization

"You aren't required to notarize software that you distribute through the Mac App Store because the App Store submission process already includes equivalent security checks." [16] The Developer ID edition keeps notarization.

## Feature by feature

Status words: **Blocked** (an Apple document or store rule rules it out), **Blocked in practice** (only an exception Apple is unlikely to grant would allow it, and other store apps do without it), **Unknown** (no Apple document says; a sandboxed test build must show it), **Keep** (allowed, with the change named).

| Feature | What ChiBeChi uses today (Repo) | Store edition | Why |
| --- | --- | --- | --- |
| Listing every Process | libproc: `proc_listallpids`, `PROC_PIDT_SHORTBSDINFO`, `proc_pidpath`, `proc_pid_rusage`, `PROC_PIDTASKALLINFO` | Unknown | No Apple document covers libproc in the sandbox. iStat Menus, MONIT and System Dashboard Pro show top-Process lists in their store editions [24][27][28], so some listing works. HagimiMonitor's release note says its store build's top-Process lists (CPU, memory, storage, network) showed no data "because of sandbox limits" [29]. MONIT lists "Detailed process resource usage" as a feature of its outside helper [27]. |
| PID version and App grouping | private `proc_pidinfo` flavor 17 (`PROC_PIDUNIQIDENTIFIERINFO`) and private `responsibility_get_pid_responsible_for_pid` | Blocked | Private interfaces, so 2.5.1 [1]. App grouping would fall back to the `.app` bundle of each program. |
| Process Detail: arguments, open files, environment, threads | `KERN_PROCARGS2`, `PROC_PIDLISTFDS` and other libproc flavors; other users' Processes need the Helper (ADR 0002) | Unknown, own Processes only | No Apple document covers these calls in the sandbox. Without the Helper they already work only for the user's own Processes (ADR 0002). |
| Process Detail: Listening Ports and Connections | the network statistics kernel control | Blocked | Same private source as the Ports page (below). |
| Process Actions on Processes ChiBeChi did not start | `proc_signal_with_audittoken` (Force Kill, Suspend, Resume, Send Signal); `NSRunningApplication::terminate` (Quit an App) | Blocked | "Terminating other running apps" and "Sending Apple Events to arbitrary apps" are restricted [3]. `terminate()` and `forceTerminate()` return false in a sandbox [4][5]. The local sandbox profile allows signals only to the same sandbox. |
| The Helper (SMAppService launch daemon plus XPC) | `SMAppService.daemon(plistName:)` with the plist in `Contents/Library/LaunchDaemons` [7][8], running as root | Blocked | 2.4.5(v): no escalation to root [1]. "Use of Authorization Services API" is restricted [3]. Apple calls a launch daemon "a system level-process" that the user must approve [9]. The store edition would be Limited Mode for good. |
| Sensors: temperatures and fans | the AppleSMC driver through `IOServiceOpen` (`platform/smc.rs`) | Blocked in practice | Opening that `IOUserClient` needs the `iokit-user-client-class` temporary exception [6]. MONIT: "an AppStore App is not allowed to read sensor data which means we cannot show detailed temperatures" [27]. HagimiMonitor removed CPU temperature from its store build because the sandbox cannot read the SMC [29]. iStat Menus and System Dashboard Pro need a separate download for Sensors [25][26][28]. |
| Sensors: power, and CPU and GPU clock speed, GPU load | IOReport, private `/usr/lib/libIOReport.dylib` | Blocked | Private interface, so 2.5.1 [1]. |
| SSD health | NVMe SMART plug-in (`NVMeSMARTLib`) | Blocked in practice | MONIT: "Apple does not allow an App Store App to read the SMART status of an NVMe disk." [27] |
| Battery | `IOPowerSources` | Unknown, probably Keep | Public IOKit power-source calls. Not checked in a sandbox. A Mac without a battery gets nothing from it. |
| Per-Process network | private NetworkStatistics framework (ADR 0005) | Blocked | Private framework, so 2.5.1 [1]. Even outside the sandbox it sees only the user's own sockets without Apple's private `com.apple.private.network.statistics` entitlement (ADR 0005). |
| Ports page: Listening Ports and Connections of other Processes | the `com.apple.network.statistics` kernel control, which has no public header (Ports ADR in #48) | Blocked | Private interface, so 2.5.1 [1]. Outside the sandbox it already sees only the user's own sockets. |
| Ports page: launchd definitions | reads the plists in `/System/Library/LaunchDaemons`, `/Library/LaunchDaemons` and the LaunchAgents folders (#60) | Unknown, moot | Files outside the container. A `files.absolute-path.read-only` exception could cover them [6], but without the socket list there is nothing to match them to. |
| Wi-Fi details with Location | CoreWLAN, CoreLocation, `com.apple.security.personal-information.location` | Keep, needs a test | The Location entitlement is a normal App Sandbox entitlement: "first enable the App Sandbox or Hardened Runtime capability in Xcode, and then select Location" [12]. Apple's pages do not say how CoreWLAN behaves in a sandbox. |
| Daily version check | `latest_release::fetch` to GitHub Releases | Remove | Outgoing connections need `com.apple.security.network.client` [11], which any app can have, but 2.4.5(vii) allows no update mechanism outside the store [1]. A notice that links to GitHub would point store users to the other edition. The store edition would make no network request at all. |
| History in SQLite | `~/Library/Application Support/ChiBeChi/history.sqlite` | Keep | The app "has full read and write access to its sandbox container" in `~/Library/Containers` [13]. The file moves into the container, so the two editions do not share History. |
| Open at login (hidden) | writes `~/Library/LaunchAgents/io.github.mohokh67.chibechi.plist` | Change | That folder is outside the container [13]. `SMAppService.mainApp` is the API for "the main application as a login item" [10]. It must stay opt-in (2.4.5(iii) [1]). |
| CPU load per core, memory, disk speed and volumes, Network Interface counters, per-Process GPU time, CPU clusters | `host_processor_info`, `host_statistics64`, sysctls, `getfsstat`, IORegistry properties (`AGXDeviceUserClient`, `IOBlockStorageDriver`, the device tree) | Unknown, probably Keep | Public Mach, BSD and IOKit calls. No Apple document says if the sandbox allows each one. Store monitors show CPU, memory, disk and network totals [24][28]. |

To settle the Unknown rows, build an ad hoc signed copy with only `com.apple.security.app-sandbox` and watch Console for sandbox violations (`subsystem:com.apple.sandbox.reporting`, `category:violation`) while each page is open [14]. No such build was made for this research.

## What a reduced App Store edition could keep

If the Unknown rows turn out well:

- **Overview**: the tiles for what is left.
- **Diagnosis**: CPU at its limit, memory pressure and swap, and a disk under 10% free. No thermal throttling Finding (no Sensors or clock speeds), no GPU at its limit (no GPU load), and no heavy disk use by a Protected Process. A Finding can link to System Settings, but it cannot offer a Process Action button.
- **CPU**: load per core and per cluster, the user/system split, load average. No clock speed, no CPU power.
- **Memory**: all of it.
- **GPU**: maybe the top Processes by GPU time. No load, clock speed or power.
- **Disk**: read and write speed, and volumes. No SSD health.
- **Network**: speed and totals per Network Interface, Wi-Fi details. No top Processes by network.
- **Sensors**: the battery on a laptop. No temperatures, fans or power. Empty on a Mac mini or iMac.
- **Processes**: the list, with full data for the user's own Processes only. No Process Actions, and no data at all for Protected Processes. "Needs the Helper" would be the wrong reason there, so the store edition needs its own Unavailable reason.
- **Process Detail**: the user's own Processes only, without Listening Ports and Connections.
- **History**: yes, inside the container.
- **Ports**: no page.

What is left is close to what the store monitors below already offer. The features that make ChiBeChi different in the spec (#1) are gone: Process Actions on any Process, the Helper and full data, Sensors, the Ports page, and most of Diagnosis.

## Precedent: system monitors in the Mac App Store

From their public store pages and their makers' help pages only:

| App | What the store page or docs say | What the store edition leaves out |
| --- | --- | --- |
| iStat Menus 7 (Bjango) [24][25][26] | Store page: "a list of the apps using the most CPU", "a list of the apps using the most memory", "per app disk usage", "a bandwidth breakdown for the top apps", "A realtime listing of the sensors in your Mac". Requires macOS 14.0 or later. | Bjango's help: the store version "can not control fan speeds", and "The iStat Menus Helper is needed to view some stats". The Helper page: to view "temperatures, fan speeds, and view other stats" you download and run the Helper, from Bjango's site. The store page also says "Fan speeds can be controlled", which disagrees with the help page. The store page does not mention Process Actions. |
| MONIT (Tildeslash) [27] | "Top 25 memory-consuming processes". Requires macOS 14.6 or later. | Release note 1.1.1 (2016): "an AppStore App is not allowed to read sensor data which means we cannot show detailed temperatures". Release note 2.0.2 (2020): "Apple does not allow an App Store App to read the SMART status of an NVMe disk." Temperatures, fan speeds and "Detailed process resource usage" need a free helper app from the maker's web pages. |
| System Dashboard Pro (Sascha Simon) [28] | "a list names the processes using the most processor time", and the Processes "holding on to the most" memory. Requires macOS 15.6 or later and Apple Silicon. | The temperature and fan panel "needs a small free plugin, and the app links you straight to it." The store page does not mention Process Actions or per-Process network. |
| HagimiMonitor [29] | Top 5 Process lists for CPU, memory, storage and network. Requires macOS 15.0 or later and Apple Silicon. | Release notes (in Chinese, translated here): the store build's top-Process lists showed empty placeholders because of sandbox limits, and "沙盒无法读取 SMC，选项不再展示" (the sandbox cannot read the SMC, so the CPU temperature option is no longer shown). |

The pattern: store editions keep system totals and top-Process lists, and they leave Sensors to a separate download from outside the store. None of these store pages promises data for other users' Processes, per-Process Connections or a list of Listening Ports.

## The cost

- **Apple Developer Program**: "$99 annual membership" [17]. ChiBeChi needs it for Developer ID and notarization anyway (spec #1, `docs/release.md` in #58), so the store adds no fee.
- **A second signing setup**: "Mac App Distribution" signs "a Mac app before submitting it to the Mac App Store", and "Mac Installer Distribution" signs "a Mac Installer Package, containing your signed app" for the store [18]. Developer ID certificates are only for distribution outside the store [18]. The store build also needs a "Mac App Store Connect" provisioning profile for its App ID [19]. That is another set of secrets and another job in the release workflow.
- **Packaging and upload**: 2.4.5(ii) asks for "technologies provided in Xcode" [1]. A build goes up through Xcode, Transporter, `xcrun altool` ("included with Xcode") or the App Store Connect API [20]. ChiBeChi has no Xcode project (it is built with cargo and `scripts/bundle-app.sh`), and the development Mac has only the Command Line Tools. Notarization is not needed for the store build [16].
- **A separate build**: a build variant that leaves out the Helper crate, Process Actions on other Processes, every private-interface reader (IOReport, NetworkStatistics, the network statistics kernel control, SMC, NVMe SMART, PID version, responsible PID), the Ports page and the version check. It needs its own entitlements file (`com.apple.security.app-sandbox`, `com.apple.security.personal-information.location`; the hardened runtime "isn't required for App Store apps" [15]), `SMAppService.mainApp` for Open at login, UI that hides what is missing, and a new Unavailable reason.
- **App Store Connect**: a listing, screenshots, privacy details ("required to submit new apps and app updates" [21]; ChiBeChi collects nothing, and "Data that is processed only on device is not 'collected'" [21]), and a written reason for each temporary exception [6].
- **App Review**: every release waits for review, and a private interface left in by mistake can get it rejected (2.5.1 [1]). The guidelines change (the last update was October 16, 2026 [1]).
- **Two editions in step**: every new feature needs a "can the store edition have this?" decision, and every release needs two builds, two release checklists and two sets of instructions. One iStat Menus review on its store page asks "why is the app store version so far behind?" [24].
- **The license**: Apple's standard licence for store apps says "You may not transfer, redistribute or sublicense the Licensed Application" and forbids copying and modifying it, unless the developer gives a custom licence [22]. The FSF says the store's usage rules are "further restrictions" that the GPL forbids, and that this holds "no matter how the software is licensed" [23]. The FSF post does not cover a copyright holder who publishes their own code. Once outside contributions arrive, they are GPL-3.0-or-later, and ADR 0001 says changing the licence then needs every contributor's consent. Whether a custom licence solves this is a legal question that this research does not answer.

## Recommendation

Stay outside the Mac App Store. Ship ChiBeChi only as the signed, notarized Developer ID build: the disk image on GitHub Releases and the Homebrew cask.

- A store edition would be Limited Mode for good, with no Process Actions, Sensors, Ports page or Helper. Those are what make ChiBeChi different, and the store already has monitors that do the rest.
- The other store monitors keep their Sensor features by sending users to a separate download from outside the store. ChiBeChi would end up with two installs for the same user.
- The cost is lasting: a second build, signing setup, review queue and release checklist on every release, plus the GPL question.

Look at this again if Apple adds public interfaces or grantable entitlements for Sensor reads or other users' Process data, or if users ask for a store listing. Then start with the sandboxed test build described above, before any listing work.

## Not verified

- Apple Developer Forums threads by Apple DTS engineers on sandboxed SMAppService daemons and on signals from a sandboxed app (for example threads 855050, 843622, 664479, 721211 and 776609) returned HTTP 429 during this research. Nothing here relies on them.
- No sandboxed build was made, so every Unknown row is open.
- Only one rule of the local sandbox profile was checked.
- The store pages were read on 2026-12-24 and can change with any app update.

## Sources

1. App Review Guidelines (sections 2.4.5, 2.5.1, 2.5.2; "Last Updated: October 16, 2026"): https://developer.apple.com/app-store/review/guidelines/
2. App Sandbox: https://developer.apple.com/documentation/security/app-sandbox
3. Protecting user data with App Sandbox: https://developer.apple.com/documentation/security/protecting-user-data-with-app-sandbox
4. `NSRunningApplication.terminate()`: https://developer.apple.com/documentation/appkit/nsrunningapplication/terminate()
5. `NSRunningApplication.forceTerminate()`: https://developer.apple.com/documentation/appkit/nsrunningapplication/forceterminate()
6. App Sandbox Temporary Exception Entitlements (documentation archive, updated 2017-03-27): https://developer.apple.com/library/archive/documentation/Miscellaneous/Reference/EntitlementKeyReference/Chapters/AppSandboxTemporaryExceptionEntitlements.html
7. `SMAppService`: https://developer.apple.com/documentation/servicemanagement/smappservice
8. `SMAppService.daemon(plistName:)`: https://developer.apple.com/documentation/servicemanagement/smappservice/daemon(plistname:)
9. Updating helper executables from earlier versions of macOS: https://developer.apple.com/documentation/servicemanagement/updating-helper-executables-from-earlier-versions-of-macos
10. `SMAppService.mainApp`: https://developer.apple.com/documentation/servicemanagement/smappservice/mainapp
11. `com.apple.security.network.client`: https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.network.client
12. Location entitlement: https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.personal-information.location
13. Accessing files from the macOS App Sandbox: https://developer.apple.com/documentation/security/accessing-files-from-the-macos-app-sandbox
14. Discovering and diagnosing App Sandbox violations: https://developer.apple.com/documentation/security/discovering-and-diagnosing-app-sandbox-violations
15. Embedding a command-line tool in a sandboxed app: https://developer.apple.com/documentation/xcode/embedding-a-helper-tool-in-a-sandboxed-app
16. Notarizing macOS software before distribution: https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution
17. Apple Developer Program: https://developer.apple.com/programs/
18. Certificate types: https://developer.apple.com/help/account/reference/certificate-types/
19. Create an App Store provisioning profile: https://developer.apple.com/help/account/provisioning-profiles/create-an-app-store-provisioning-profile
20. Upload builds: https://developer.apple.com/help/app-store-connect/manage-builds/upload-builds
21. App privacy details on the App Store: https://developer.apple.com/app-store/app-privacy-details/
22. Licensed Application End User License Agreement: https://www.apple.com/legal/internet-services/itunes/dev/stdeula/
23. FSF, "More about the App Store GPL Enforcement" (2010-05-26): https://www.fsf.org/blogs/licensing/more-about-the-app-store-gpl-enforcement
24. iStat Menus 7 on the Mac App Store: https://apps.apple.com/us/app/istat-menus-7/id6499559693?mt=12
25. Bjango, iStat Menus 7, Mac App Store version differences: https://bjango.com/help/istatmenus7/macappstore/
26. Bjango, iStat Menus Helper: https://bjango.com/help/istatmenus7/helper/
27. MONIT on the Mac App Store: https://apps.apple.com/us/app/monit/id1014850245?mt=12
28. System Dashboard Pro on the Mac App Store: https://apps.apple.com/us/app/system-dashboard-pro/id1672838414?mt=12
29. HagimiMonitor on the Mac App Store: https://apps.apple.com/us/app/hagimimonitor/id6792169908?mt=12
