# Builds what is needed, starts the Griddle host and opens the web app.
# Usage: .\run.cmd [--live-orders] [--no-open]

# Cargo and npm report progress on stderr, so exit codes are checked instead.
$ErrorActionPreference = 'Continue'

function Stop-Run([string]$Message) {
    Write-Host "griddle: $Message" -ForegroundColor Red
    exit 1
}

function Assert-Success([string]$Step) {
    if ($LASTEXITCODE -ne 0) { Stop-Run "$Step failed with exit code $LASTEXITCODE." }
}

$live = $false
$open = $true
foreach ($argument in $args) {
    switch -CaseSensitive ($argument) {
        '--live-orders' { $live = $true }
        '--no-open' { $open = $false }
        default { Stop-Run "unknown option '$argument'. Use --live-orders or --no-open." }
    }
}

$port = 17345
$address = "127.0.0.1:$port"
$web = Join-Path $PSScriptRoot 'web'
Set-Location -LiteralPath $PSScriptRoot -ErrorAction Stop

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
    if (-not (Test-Path -LiteralPath (Join-Path $cargoBin 'cargo.exe'))) {
        Stop-Run 'cargo was not found. Install Rust with rustup, open a new terminal and run this again.'
    }
    $env:PATH = "$cargoBin;$env:PATH"
}
$metadata = cargo metadata --format-version 1 --no-deps
Assert-Success 'cargo metadata'
$binaries = Join-Path ($metadata | ConvertFrom-Json).target_directory 'debug'
$cli = Join-Path $binaries 'griddle.exe'

$listener = Get-NetTCPConnection -LocalPort $port -State Listen -ErrorAction SilentlyContinue |
    Where-Object { $_.LocalAddress -in '127.0.0.1', '0.0.0.0' } |
    Select-Object -First 1

if ($listener) {
    # The API token is only sent to a listener that is a Griddle host.
    $owner = Get-Process -Id $listener.OwningProcess -ErrorAction SilentlyContinue
    if ($owner.ProcessName -ne 'griddle-host') {
        Stop-Run "port $port is held by another program ($($owner.ProcessName), PID $($listener.OwningProcess)). Close it and run this again."
    }
    cargo build -p griddle-cli
    Assert-Success 'Building the griddle CLI'
    $health = & $cli health
    Assert-Success 'Asking the running host for its status'
    $running = ($health | ConvertFrom-Json).liveOrders
    if ($running -ne $live) {
        $mode = @{ $true = 'LIVE'; $false = 'DRY RUN' }
        Stop-Run "a host is already running in $($mode[$running]) mode, not $($mode[$live]). Stop it (Ctrl+C in its window), then run this again."
    }
    try {
        $null = Invoke-WebRequest -Uri "http://$address/" -UseBasicParsing -TimeoutSec 5 -ErrorAction Stop
    }
    catch {
        Stop-Run 'the running host does not serve the web app. Stop it and run this again.'
    }
    Write-Host 'A Griddle host is already running.'
    if ($open) {
        & $cli open
    }
    else {
        & $cli open --print-url
    }
    Assert-Success 'Opening a session'
    exit 0
}

if (-not (Get-Command node -ErrorAction SilentlyContinue) -or
    -not (Get-Command npm.cmd -ErrorAction SilentlyContinue)) {
    Stop-Run 'node and npm were not found. Install Node.js 24 or later, open a new terminal and run this again.'
}
$node = [version](node -p 'process.versions.node')
$supported = ($node.Major -eq 22 -and $node -ge [version]'22.22.2') -or
    ($node.Major -eq 24 -and $node -ge [version]'24.15.0') -or
    $node.Major -ge 26
if (-not $supported) {
    Stop-Run "Node.js $node is too old. Install Node.js 24.15 or later and run this again."
}

# npm ci runs again only when the lockfile changes.
$locked = (Get-FileHash -LiteralPath (Join-Path $web 'package-lock.json') -ErrorAction Stop).Hash
$marker = Join-Path $web 'node_modules\.griddle-lock'
$installed = Get-Content -LiteralPath $marker -ErrorAction SilentlyContinue
Push-Location -LiteralPath $web
try {
    if ($installed -ne $locked) {
        npm.cmd ci --no-audit --no-fund
        Assert-Success 'npm ci'
        Set-Content -LiteralPath $marker -Value $locked -Encoding ascii
    }
    npm.cmd run build
    Assert-Success 'Building the web app'
}
finally {
    Pop-Location
}

cargo build -p griddle-host -p griddle-cli
Assert-Success 'Building the host'

$options = @('--host', $address, '--web-dir', (Join-Path $web 'dist'))
if ($live) { $options += '--live-orders' }
if ($open) {
    $options += '--open'
}
else {
    Write-Host "For a login link: & '$cli' open --print-url"
}
& (Join-Path $binaries 'griddle-host.exe') @options
exit $LASTEXITCODE
