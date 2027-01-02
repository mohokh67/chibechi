# Release checklist

Do these checks by hand on a signed build of the branch before you merge a pull request that changes the Helper, the signing or the bundle, and before a release by hand. Such a pull request says so. Automatic tests cannot do them: they need a Developer ID signature, an admin's approval in System Settings and a root launch daemon. The merge then publishes the release (`docs/release.md`). Section 8 is for what the workflow published.

Use a Mac with an admin account. Write down the macOS version and the result of each step.

## 0. Repository settings (once, before the first release by the workflow)

`scripts/setup-release.sh --check` says "ok" on every line: only `main` can use the `release` environment and its secrets, `main` takes changes only through a pull request with a green `ci` check, and nobody can change a published release. The check stops when somebody else can write to the repository and the environment has no required reviewer (`docs/release.md`, "When somebody else gets write access").

Settings > Secrets and variables > Actions lists none of the six release secrets as a repository secret, because every branch could read those.

## 1. Build and sign

1. Find the signing identity of the team: `security find-identity -v -p codesigning`. Use a "Developer ID Application: <name> (<Team ID>)" identity.
2. Build the app with the Helper inside:

   ```sh
   CHIBECHI_TEAM_ID=<Team ID> \
   CHIBECHI_SIGN_IDENTITY="Developer ID Application: <name> (<Team ID>)" \
   scripts/bundle-app.sh --release
   ```

3. Make sure that the script ends with "valid on disk" and "satisfies its Designated Requirement". Signing gets a secure timestamp from Apple, so the Mac must be online.
4. Make sure that both parts have the Team ID: `codesign -dvv target/release/ChiBeChi.app` and `codesign -dvv target/release/ChiBeChi.app/Contents/MacOS/chibechi-helper` show `TeamIdentifier=<Team ID>`, `flags=0x10000(runtime)` and a `Timestamp=` line. The Helper shows `Identifier=io.github.mohokh67.chibechi.helper`.
5. Make sure that the app may ask for Location: `codesign -d --entitlements - target/release/ChiBeChi.app` shows `com.apple.security.personal-information.location`. The Helper has no entitlements.
6. In Finder, the app has the Che icon (a cream letter on dark violet), also in a list with small icons, and with no grey frame around it.
7. Copy the app to `/Applications` (`ditto target/release/ChiBeChi.app /Applications/ChiBeChi.app`) and open it from there.

## 2. Limited Mode (no Helper)

1. On the Processes page, search for `launchd`, `mds` and `WindowServer`. CPU, Memory, Disk Read, Disk Write and Threads show "Unavailable". The tooltip says "Unavailable: needs the Helper". No value shows as 0.
2. Your own Processes show all values.
3. Disk Read, Disk Write, Download and Upload of `launchd`, `mds` and `WindowServer` show "Unavailable", with "needs the Helper" in the tooltip, and are links to the install step. In the Process Detail of `launchd`, under Network, Download and Upload are the same links.
4. Start a Protected Process to test on: run `sudo sleep 600` in a Terminal window of its own, and leave that window open. Do not put `&` after it: `sudo` then stops in the background when it has to ask for your password. Search for `sleep`, select the row named exactly `sleep` of the user `root` (`sleepd` is a Process of macOS) and click Suspend. ChiBeChi says "Suspend needs the Helper" and offers Install Helper. Click Not Now. `ps -o stat= -p <PID>` does not show `T`: nothing was sent.
5. Select `launchd`. Every Process Action button is off, and its tooltip says that it is a Critical Process.

## 3. Install the Helper

1. In the ChiBeChi menu, click Install Helper.
2. ChiBeChi says "Allow the Helper in System Settings", and System Settings opens Login Items & Extensions.
3. Under Allow in the Background, turn on ChiBeChi. macOS asks for an admin password.
4. Within 10 seconds, launchd starts the Helper, and the bottom of the sidebar changes from Limited Mode to Full data. Make sure that it runs as root: `ps -o user=,pid=,command= -p "$(pgrep -x chibechi-helper)"` shows `root`.
5. `sudo launchctl print system/io.github.mohokh67.chibechi.helper` shows the service, with the program inside `/Applications/ChiBeChi.app`.

## 4. Full data with the Helper

1. On the Processes page, search for `launchd`, `mds` and `WindowServer`. CPU, Memory and Threads show values, not "Unavailable".
2. Sort by CPU. Protected Processes rank among your own Processes.
3. Network use, on the Processes page: within 2 seconds after you open the page, Download and Upload of `launchd`, `mds` and `mDNSResponder` show values, not "Unavailable". This checks in the real Helper that root sees the sockets of Protected Processes through the network statistics kernel control (ADR 0005). To check only that read, with no signed Helper, build `cargo build -p chibechi --example root_probe`, then run `sudo target/debug/examples/root_probe` from your own account: the answer of part 2 must be YES. If they stay "Unavailable" or every one stays at 0, do not release.
4. In Terminal, run `sudo curl -o /dev/null --limit-rate 2M <address of a large file>`. The `curl` row of `root` shows a Download near 2 MB/s, and `sudo nettop -P -d -L 2 -p <PID>` agrees. The Network page ranks it in the top 5 by download. Its Process Detail, under Network, shows the same speed.
5. Stop `curl` with Ctrl-C while the Network page shows. No Process shows a negative speed or a sudden very high one.
6. Only while it shows: go to the Overview, then run `sudo fs_usage -w -f network chibechi-helper` for 10 seconds. It shows no `socket` or `connect` call. Go to the Processes page: it shows them about once a second.
7. Standard user: log in as a standard (not admin) user and open ChiBeChi from `/Applications`. CPU, Memory, Disk Read and Disk Write of `launchd` show values. Download and Upload show "Unavailable" with "needs the Helper", never 0, as plain text with no link.
8. Older Helper: with a ChiBeChi from before this version open and its Helper running, open the new build next to it (`open -n`). While the old Helper runs, the new app says Limited Mode, and Disk Read, Disk Write, Download and Upload of `launchd` show "Unavailable", never 0. Quit both and open the new one: it has full data.
9. Disk use, on the Processes page: within 2 seconds after you open the page, Disk Read and Disk Write of `launchd`, `mds` and `WindowServer` show values, not "Unavailable". This checks in the real Helper that root gets the disk totals of Protected Processes (`proc_pid_rusage` with `RUSAGE_INFO_V2`). To check only that read, with no signed Helper, use `root_probe` as in step 3: the answer of part 4 must be YES. If they stay "Unavailable" or every one stays at 0, do not release.
10. In Terminal, start a Process of root that writes 20 MB each second:

    ```sh
    sudo perl -MIO::Handle -e 'open(F, ">", "/var/root/chibechi-disk-check") or die; $d = "x" x 20_000_000; while (1) { seek(F, 0, 0); print F $d; F->flush; F->sync; sleep 1 }'
    ```

    The `perl` row of `root` shows a Disk Write near 20 MB/s, and the Disk page ranks it in the top 5 by disk write. Stop it with Ctrl-C while the Disk page shows: no Process shows a negative speed or a sudden very high one. Then run `sudo rm /var/root/chibechi-disk-check`.

## 4a. Process Actions with the Helper

Act only on the `sleep` Process you started as root for this check (`sudo sleep 600` in a Terminal window of its own, as in section 2), never on a Process of macOS.

1. Select its `sleep` row and click Suspend. A confirmation says that it runs as root, not as you. Click Suspend in it. No password prompt appears. The result line says "Done", the row is tagged Suspended, and `ps -o stat= -p <PID>` shows `T`.
2. Click Resume and confirm. The tag goes away.
3. Send Signal > SIGHUP and confirm. The Process ends (`ps -p <PID>` lists nothing). Start a new one with `sudo sleep 600`.
4. Click Quit and confirm. The result goes from "Waiting" to "Done".
5. Start one more, then click Force Kill. The confirmation says that the Process stops at once with no cleanup, and that it runs as root. Confirm. The result says "Done".
6. Select `launchd`. Every Process Action button stays off, with the Helper installed too.
7. Non-admin refusal: log in as a standard (not admin) user, open ChiBeChi from `/Applications` and do step 1 on a `sudo sleep 600` started by an admin. The result says that the Helper gave an error: only an admin can act on Protected Processes. The Process is not suspended.

## 4b. Ports and Process Detail with the Helper

Turn on File Sharing or Screen Sharing in System Settings first, so that `launchd` holds a Listening Port that is Open to network (445 for File Sharing, 5900 for Screen Sharing).

1. On the Ports page, turn off "Hide System Processes". The list shows ports of Protected Processes, such as 445 or 5900 of `launchd`, and no note about Limited Mode.
2. Select that row of `launchd`. It has no Quit or Force Kill, but a button, Open System Settings. Its tooltip says "Opens File Sharing in System Settings." for 445, and Screen Sharing for 5900. A click opens that pane.
3. On the Processes page, open the Process Detail of `launchd`. The command line, memory, page faults, context switches, threads and open files show values, not "Unavailable". Network shows its Listening Ports. The environment says that macOS did not give it, which is right for a program of macOS.
4. Standard user: log in as a standard (not admin) user and open ChiBeChi from `/Applications`. In the Process Detail of `launchd`, the command line, memory, page faults, context switches, open files and the list of threads say "needs the Helper" and show no data. Network lists no ports. It says "Unavailable: needs an admin account" and "Only an admin account can see the ports of Protected Processes. ChiBeChi shows you the ports of your own Processes." CPU and the number of threads do show, because the Helper gives those to every user. The Ports page lists only the ports of this user's own Processes, under that same note, with no mention of Limited Mode and no Install Helper link. The sidebar says Full data, because it does not count ports.

Then turn off the sharing that you turned on for this check.

## 5. The signature check

The Helper must answer only a program signed with ChiBeChi's Team ID and bundle identifier.

1. Unsigned client: run `CHIBECHI_TEAM_ID=<Team ID> cargo run -p chibechi-helper --example unsigned_client`. It must print "OK: the Helper turned this program away." and exit 0.
2. Ad hoc signed copy of ChiBeChi: build one with `CHIBECHI_TEAM_ID=<Team ID> CHIBECHI_SIGN_IDENTITY=- scripts/bundle-app.sh`, then run `target/debug/ChiBeChi.app/Contents/MacOS/chibechi`. Do not click Install Helper in it. Its Processes page must still show "Unavailable" for `launchd`. Quit it.

## 6. No UI, no network, no files

While ChiBeChi runs with the Helper:

1. No UI: the Helper has no window and no Dock icon. `swift scripts/list-windows.swift chibechi-helper` prints nothing.
2. No network: `sudo lsof -nP -a -i -p "$(pgrep -x chibechi-helper)"` prints nothing.
3. No files written: run `sudo fs_usage -w -f filesys chibechi-helper` for 30 seconds. It shows no write, create, rename or delete calls (for example `write`, `WrData`, `open` with `W`, `mkdir`, `rename`, `unlink`). `sudo lsof -nP -p "$(pgrep -x chibechi-helper)"` shows no regular file open for writing.

## 7. Uninstall the Helper

1. In the ChiBeChi menu, click Uninstall Helper. ChiBeChi says "The Helper is removed".
2. The bottom of the sidebar changes from Full data to Limited Mode. `pgrep -x chibechi-helper` prints nothing, and `sudo launchctl print system/io.github.mohokh67.chibechi.helper` says that it cannot find the service.
3. System Settings no longer lists ChiBeChi under Allow in the Background.
4. On the Processes page, `launchd`, `mds` and `WindowServer` show "Unavailable" again, with "needs the Helper" in the tooltip, for Disk Read, Disk Write, Download and Upload too.
5. Do step 3 (Install) again, to make sure that the Helper installs again after an uninstall. Then uninstall it.

## 8. After the release

Do these after the first release by the workflow, and after a release that changes the Helper, the signing or the bundle. Use a Mac (or a new macOS user account or virtual machine) that never had ChiBeChi, so nothing from your own builds is trusted already.

1. Download `ChiBeChi-<version>.dmg` from the GitHub Release with a web browser, so macOS marks it as downloaded.
2. Open the disk image and drag ChiBeChi to Applications. Open ChiBeChi from Applications. macOS shows no warning about the developer or about malware. At most, it asks once whether to open an app downloaded from the internet.
3. `spctl --assess --type execute --verbose=2 /Applications/ChiBeChi.app` says `accepted` and `source=Notarized Developer ID`. `xcrun stapler validate /Applications/ChiBeChi.app` says "The validate action worked!".
4. Do section 3 (Install the Helper) on this copy, then section 7 (Uninstall the Helper).
5. Remove the app. Then install it with Homebrew: `brew install --cask mohokh67/chibechi/chibechi`. It installs the new version and opens with no warning.
6. In ChiBeChi's Settings, turn on "Open at login (hidden)". `~/Library/LaunchAgents/io.github.mohokh67.chibechi.plist` exists. Quit ChiBeChi.
7. `brew uninstall --cask chibechi` removes the app, and `~/Library/LaunchAgents/io.github.mohokh67.chibechi.plist` is gone. `~/Library/Application Support/ChiBeChi` is still there. `brew uninstall --zap --cask chibechi` (after installing again) moves that folder to the Trash too.
