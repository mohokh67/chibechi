# Release checklist

Do these checks by hand on a signed build before each release. Automatic tests cannot do them: they need a Developer ID signature, an admin's approval in System Settings and a root launch daemon.

Use a Mac with an admin account. Write down the macOS version and the result of each step.

## 1. Build and sign

1. Find the signing identity of the team: `security find-identity -v -p codesigning`. Use a "Developer ID Application: <name> (<Team ID>)" identity.
2. Build the app with the Helper inside:

   ```sh
   CHIBECHI_TEAM_ID=<Team ID> \
   CHIBECHI_SIGN_IDENTITY="Developer ID Application: <name> (<Team ID>)" \
   scripts/bundle-app.sh --release
   ```

3. Make sure that the script ends with "valid on disk" and "satisfies its Designated Requirement".
4. Make sure that both parts have the Team ID: `codesign -dv target/release/ChiBeChi.app` and `codesign -dv target/release/ChiBeChi.app/Contents/MacOS/chibechi-helper` show `TeamIdentifier=<Team ID>`. The Helper shows `Identifier=io.github.mohokh67.chibechi.helper`.
5. Copy the app to `/Applications` (`ditto target/release/ChiBeChi.app /Applications/ChiBeChi.app`) and open it from there.

## 2. Limited Mode (no Helper)

1. On the Processes page, search for `launchd`, `mds` and `WindowServer`. CPU, Memory and Threads show "Unavailable". The tooltip says "Unavailable: needs the Helper". No value shows as 0.
2. Your own Processes show all values.
3. Start a Protected Process to test on: `sudo sleep 600 &`. Select its `sleep` row and click Suspend. ChiBeChi says "Suspend needs the Helper" and offers Install Helper. Click Not Now. `ps -o stat= -p <PID>` does not show `T`: nothing was sent.
4. Select `launchd`. Every Process Action button is off, and its tooltip says that it is a Critical Process.

## 3. Install the Helper

1. In the ChiBeChi menu, click Install Helper.
2. ChiBeChi says "Allow the Helper in System Settings", and System Settings opens Login Items & Extensions.
3. Under Allow in the Background, turn on ChiBeChi. macOS asks for an admin password.
4. Within 10 seconds, launchd starts the Helper. Make sure that it runs as root: `ps -o user=,pid=,command= -p "$(pgrep -x chibechi-helper)"` shows `root`.
5. `sudo launchctl print system/io.github.mohokh67.chibechi.helper` shows the service, with the program inside `/Applications/ChiBeChi.app`.

## 4. Full data with the Helper

1. On the Processes page, search for `launchd`, `mds` and `WindowServer`. CPU, Memory and Threads show values, not "Unavailable".
2. Sort by CPU. Protected Processes rank among your own Processes.

## 4a. Process Actions with the Helper

Act only on the `sleep` Process you started as root for this check (`sudo sleep 600 &`), never on a Process of macOS.

1. Select its `sleep` row and click Suspend. A confirmation says that it runs as root, not as you. Click Suspend in it. No password prompt appears. The result line says "Done", the row is tagged Suspended, and `ps -o stat= -p <PID>` shows `T`.
2. Click Resume and confirm. The tag goes away.
3. Send Signal > SIGHUP and confirm. The Process ends (`ps -p <PID>` lists nothing). Start a new one with `sudo sleep 600 &`.
4. Click Quit and confirm. The result goes from "Waiting" to "Done".
5. Start one more, then click Force Kill. The confirmation says that the Process stops at once with no cleanup, and that it runs as root. Confirm. The result says "Done".
6. Select `launchd`. Every Process Action button stays off, with the Helper installed too.
7. Non-admin refusal: log in as a standard (not admin) user, open ChiBeChi from `/Applications` and do step 1 on a `sudo sleep 600 &` started by an admin. The result says that the Helper gave an error: only an admin can act on Protected Processes. The Process is not suspended.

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
2. `pgrep -x chibechi-helper` prints nothing, and `sudo launchctl print system/io.github.mohokh67.chibechi.helper` says that it cannot find the service.
3. System Settings no longer lists ChiBeChi under Allow in the Background.
4. On the Processes page, `launchd`, `mds` and `WindowServer` show "Unavailable" again, with "needs the Helper" in the tooltip.
5. Do step 3 (Install) again, to make sure that the Helper installs again after an uninstall. Then uninstall it.
