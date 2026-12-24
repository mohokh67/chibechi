# The Helper runs Process Actions only for admins, after a confirmation

The Helper runs as root, so a Process Action through it can stop any Process on the Mac, including another user's work. The code-signing check (ADR 0002) proves only that the caller is ChiBeChi, not who uses it. So the Helper also asks XPC which user runs the caller (`xpc_connection_get_euid`) and runs a Process Action only when that user is root or in the `admin` group (`mbr_check_membership`). When macOS cannot say, the answer is no. The Helper decides on its own: it refuses PID 0 and PID 1 (the Critical Processes) as it reads the request, whatever the app checked, and signals by PID and PID version (ADR 0004). The app asks for a confirmation that names each Protected Process an action reaches before it sends anything to the Helper. In Limited Mode nothing is sent, and the app offers to install the Helper.

## Considered Options

- **Any caller that passes the code-signing check**: a standard user on a shared Mac could stop other users' Processes through ChiBeChi with no password, which macOS itself never allows.
- **An admin password prompt per action** (Authorization Services): safe, but the issue asks for no password prompt once an admin has installed the Helper.
- **Only the user's own Processes for App actions**: simpler, but a Process Action on an App would then miss its Protected Processes, such as an updater that runs as root.

## Consequences

- A standard user gets "the Helper gave an error (only an admin can act on Protected Processes ...)". Usage reads stay open to every signed caller (ADR 0006 limits Process Detail reads).
- The admin check runs on every request, so a user removed from `admin` loses access at once.
- The Helper's allowed jobs stay two: data reads and the five Process Actions. `Request::RunAction` carries a core `ProcessAction`, so Send Signal can name only a signal in core's `Signal` list, and the JSON accepts nothing else.
