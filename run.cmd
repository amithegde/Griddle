@echo off
rem Builds what is needed, starts the Griddle host and opens the web app.
rem Usage: .\run.cmd [--live-orders] [--no-open]
setlocal EnableExtensions DisableDelayedExpansion

set "root=%~dp0"
set "port=17345"
set "address=127.0.0.1:%port%"
set "live=false"
set "open=yes"

:options
if [%1]==[] goto prepare
if "%~1"=="--live-orders" goto option_live
if "%~1"=="--no-open" goto option_no_open
>&2 echo griddle: unknown option "%~1". Use --live-orders or --no-open.
exit /b 1
:option_live
set "live=true"
shift
goto options
:option_no_open
set "open="
shift
goto options

:prepare
cd /d "%root%" || exit /b 1
where /q cargo || set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
where /q cargo || goto no_cargo

rem A connection to 127.0.0.1 reaches a listener on that address before a wildcard one.
set "owner_pid="
for /f "tokens=5" %%P in ('netstat -ano -p TCP ^| findstr /r /c:" 0\.0\.0\.0:%port%  *0\.0\.0\.0:0 "') do set "owner_pid=%%P"
for /f "tokens=5" %%P in ('netstat -ano -p TCP ^| findstr /r /c:" 127\.0\.0\.1:%port%  *0\.0\.0\.0:0 "') do set "owner_pid=%%P"
if not defined owner_pid goto start

rem The API token is only sent to a listener that is a Griddle host.
set "owner="
for /f "tokens=1 delims=," %%N in ('tasklist /fi "PID eq %owner_pid%" /fo csv /nh') do set "owner=%%~N"
if /i not "%owner%"=="griddle-host.exe" goto port_taken

cargo build -p griddle-cli || goto failed
set "health="
for /f "delims=" %%L in ('cargo run --quiet -p griddle-cli -- health') do set "health=%%L"
if not defined health goto failed
set health | findstr /l /c:"\"liveOrders\":%live%" >nul || goto other_mode
curl.exe --noproxy "*" --fail --silent --max-time 5 --output nul "http://%address%/" || goto no_web_app

echo A Griddle host is already running.
set "print="
if not defined open set "print=--print-url"
cargo run --quiet -p griddle-cli -- open %print%
exit /b %ERRORLEVEL%

:start
where /q node || goto no_node
where /q npm.cmd || goto no_node
call node -e "const [a,b,c]=process.versions.node.split('.').map(Number); process.exit(a>=26||(a===24&&b>=15)||(a===22&&(b>22||(b===22&&c>=2)))?0:1)" || goto old_node

rem npm ci runs again only when the lockfile changes.
cd web || goto failed
fc /b package-lock.json node_modules\.griddle-lock >nul 2>&1 && goto installed
call npm.cmd ci --no-audit --no-fund || goto failed
copy /y /b package-lock.json node_modules\.griddle-lock >nul || goto failed
:installed
call npm.cmd run build || goto failed
cd /d "%root%" || goto failed

set "options=--host %address%"
set "again=--no-open"
if "%live%"=="true" set "options=%options% --live-orders"
if "%live%"=="true" set "again=--live-orders --no-open"
if defined open set "options=%options% --open"
if not defined open echo For a login link, run this in another terminal: .\run.cmd %again%
cargo run -p griddle-host -- %options% --web-dir "%root%web\dist"
exit /b %ERRORLEVEL%

:no_cargo
>&2 echo griddle: cargo was not found. Install Rust with rustup, open a new terminal and run this again.
exit /b 1

:no_node
>&2 echo griddle: node and npm were not found. Install Node.js 24 or later, open a new terminal and run this again.
exit /b 1

:old_node
>&2 echo griddle: this Node.js is too old. Install Node.js 24.15 or later and run this again.
exit /b 1

:port_taken
>&2 echo griddle: port %port% is held by another program, "%owner%" with PID %owner_pid%. Close it and run this again.
exit /b 1

:other_mode
if "%live%"=="true" >&2 echo griddle: a host is already running in DRY RUN mode, not LIVE. Stop it with Ctrl+C in its window, then run this again.
if "%live%"=="false" >&2 echo griddle: a host is already running in LIVE mode, not DRY RUN. Stop it with Ctrl+C in its window, then run this again.
exit /b 1

:no_web_app
>&2 echo griddle: the running host does not serve the web app. Stop it and run this again.
exit /b 1

:failed
>&2 echo griddle: the step above failed.
exit /b 1
