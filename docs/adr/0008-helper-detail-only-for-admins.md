# The Helper gives another user's Process Detail only to an admin

Process Detail through the Helper (`Request::ReadDetail`) includes the environment variables of the Process, and those often hold passwords, tokens and keys. The Helper runs as root, so without a rule any user of the Mac who can run a signed copy of ChiBeChi could read the secrets of every other user, root included. So the Helper answers `ReadDetail` for a Process of another user only when the caller is root or a member of the `admin` group, checked from the XPC peer's effective user ID with `mbr_check_membership`. For the caller's own Processes it always answers. Any other caller gets `Refused(NotYourProcess)`, and Process Detail stays "needs the Helper". `ReadUsage` (CPU, memory, disk totals, threads) has no such rule: those numbers are what Activity Monitor shows every user.

The Helper keeps nothing between requests: no cache of a Process's detail, so an environment lives in its memory only while one reply is built. It re-checks the PID version before and after each read and answers nothing if it changed.

## Considered Options

- **No rule**: an admin user already can read every environment with `sudo`, but a standard user cannot, and the Helper would give them that.
- **Leave the environment out of `ReadDetail`**: would protect the secrets, but the issue asks for the environment of Protected Processes, and admins are the users who debug them.
- **Ask for an admin password each time**: a prompt every second while Process Detail is open, or a stored right to manage; too much for a read.

## Consequences

- On a Mac with a standard account, Process Detail of other users' Processes stays "needs the Helper" for that account even with the Helper installed.
- A user removed from `admin` loses access at the next request; nothing is cached.
- The rule sits in the Helper, the only part that runs as root, so it holds whatever the app asks.
