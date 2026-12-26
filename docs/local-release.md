# Local release

Griddle Release runs alongside development on Windows 11 using Task Scheduler.
The task runs as your Windows user, so release can restore its own remembered
Schwab connection with Windows DPAPI. It needs the same build tools as
[development](toolchain.md). The installed app runs independently of your
checkout and terminal once the build completes.
[Windows task logon types](https://learn.microsoft.com/windows/win32/taskschd/principal-logontype)

| | Release | Development |
| --- | --- | --- |
| Open | `.\publish.cmd Open` | `.\run.cmd` |
| Address | `http://127.0.0.1:17346` | `http://127.0.0.1:17345` |
| Host process | `griddle-release.exe` | `griddle-host.exe` |
| Data | `%LOCALAPPDATA%\GriddleRelease\profile\Griddle` | `%LOCALAPPDATA%\Griddle` |

## Publish and update

```powershell
.\publish.cmd
.\publish.cmd Open
```

Publish builds a snapshot of committed local `main`. To publish another
commit that includes the release workflow, use
`.\publish.cmd Publish -Ref <commit-or-branch>`. The command builds the
host, CLI, and web assets while the current release keeps serving. It starts
the package once against an empty test profile on a temporary port, then asks
the installed supervisor to switch. The old host drains in-flight HTTP
requests before the new host opens the release data. An unfinished request
can delay the restart by up to four minutes. Wait for active order submissions
to settle before publishing. Browser sessions end when the host restarts, so
use `Open` again after an update.

The release data directory keeps the SQLite databases, API token, and
encrypted Schwab settings across builds, restarts, and upgrades. The first
publish starts with an empty profile. Connect Schwab from the release UI and
select **Remember this connection (encrypted)** to let it reconnect after a
restart. Keep development on Paper when exercising order workflows. If both
instances need a Schwab sign-in at the same time, give each its own registered
callback port. Use the exact callback URL registered with Schwab.

If a build or test boot fails, the current package keeps serving. After
activation, the supervisor retries a startup failure and `Status` shows it.
Griddle applies database migrations on startup. An older build can refuse a
database upgraded by a newer build, so recovery uses a compatible build and
the latest trading data. The release workflow never restores an older copy of
the trading database automatically.

## Daily operation

```powershell
.\publish.cmd Status
.\publish.cmd Stop
.\publish.cmd Start
```

The release starts when you sign in to Windows, and Task Scheduler runs it
while the screen is locked. The supervisor restarts an exited host and requests
that Windows stay awake while release is enabled. During market hours keep
the laptop powered, signed in, connected to the network, and out of sleep or
hibernation. Closing the lid or explicitly putting Windows to sleep can still
interrupt the app. A remembered Schwab grant still needs renewal when the
authorization expires.
[Windows idle sleep requests](https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-setthreadexecutionstate)

`Stop` drains and pauses release across sign-ins until `Start` or the next
publish. Development continues to use its own process and profile. If port
17346 is occupied, use `-Port <port>` consistently on every release command.
Each alternate port has its own fresh `GriddleRelease-<port>` profile.
