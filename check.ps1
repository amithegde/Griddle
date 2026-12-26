# Checks the work in progress.
# Usage: .\check.cmd [--full] [--base <ref>]
# Default: unit tests for what has uncommitted changes. --full: the pre-commit gate.
# --base: also count what is committed since <ref>, for a task branch.

# Cargo and npm report progress on stderr, so exit codes are checked instead.
$ErrorActionPreference = 'Continue'

function Stop-Check([string]$Message) {
    Write-Host "check: $Message" -ForegroundColor Red
    exit 1
}

function Invoke-Step([string]$Name, [scriptblock]$Command) {
    Write-Host "== $Name" -ForegroundColor Cyan
    $timer = [Diagnostics.Stopwatch]::StartNew()
    & $Command
    if ($LASTEXITCODE -ne 0) { Stop-Check "$Name failed with exit code $LASTEXITCODE." }
    Write-Host ('== {0}: {1:N0}s' -f $Name, $timer.Elapsed.TotalSeconds) -ForegroundColor Cyan
}

$full = $false
$base = $null
for ($i = 0; $i -lt $args.Count; $i++) {
    switch -CaseSensitive ($args[$i]) {
        '--full' { $full = $true }
        '--base' {
            $base = $args[++$i]
            if (-not $base) { Stop-Check '--base needs a ref.' }
        }
        default { Stop-Check "unknown option '$($args[$i])'. Use --full or --base <ref>." }
    }
}

# Vitest finds no tests under a lowercase drive letter.
$root = $PSScriptRoot.Substring(0, 1).ToUpper() + $PSScriptRoot.Substring(1)
Set-Location -LiteralPath $root -ErrorAction Stop

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $env:PATH = "$(Join-Path $env:USERPROFILE '.cargo\bin');$env:PATH"
}

$changed = @(git status --porcelain --untracked-files=all --no-renames | ForEach-Object { $_.Substring(3).Trim('"') })
if ($LASTEXITCODE -ne 0) { Stop-Check 'git status failed.' }
if ($base) {
    $changed += @(git diff --name-only --no-renames "$base...HEAD" --)
    if ($LASTEXITCODE -ne 0) { Stop-Check "git diff against '$base' failed." }
}

# Each crate and the crates that depend on it.
$affects = @{
    core    = 'core', 'pricing', 'host'
    pricing = 'pricing', 'host'
    schwab  = 'schwab', 'host'
    api     = 'api', 'host', 'cli'
    host    = 'host'
    cli     = 'cli'
}
$workspace = [bool]($changed -match '^(Cargo\.(toml|lock)|rust-toolchain\.toml)$')
$packages = @($changed |
    ForEach-Object { if ($_ -match '^crates/([^/]+)/') { $affects[$Matches[1]] } } |
    Sort-Object -Unique |
    ForEach-Object { "griddle-$_" })
$web = [bool]($changed -match '^(web|crates/api)/')
$core = [bool]($changed -match '^crates/core/')
$rust = $workspace -or $packages.Count -gt 0

if ($full -and $rust) {
    Invoke-Step 'format' { cargo fmt --all --check }
    Invoke-Step 'clippy' { cargo clippy --workspace --all-targets --quiet -- -D warnings }
    Invoke-Step 'rust tests' { cargo test --workspace --quiet }
}
elseif ($rust) {
    # Integration tests are left to --full. griddle-cli has no library target.
    $selected = @(if ($workspace) { '--workspace' } else { $packages | ForEach-Object { '-p'; $_ } })
    $targets = @(if ($workspace -or ($packages -ne 'griddle-cli')) { '--lib' }) + '--bins'
    Invoke-Step 'rust unit tests' { cargo test @selected @targets --quiet }
}

if ($web) {
    Push-Location -LiteralPath (Join-Path $root 'web')
    try {
        if (-not (Test-Path -LiteralPath 'node_modules')) { Invoke-Step 'npm ci' { npm.cmd ci --no-audit --no-fund } }
        Invoke-Step 'web types' { npm.cmd run --silent typecheck }
        Invoke-Step 'web tests' { npm.cmd test --silent }
        if ($full) {
            Invoke-Step 'web lint' { npm.cmd run --silent lint }
            Invoke-Step 'web build' { npm.cmd run --silent build }
        }
    }
    finally {
        Pop-Location
    }
}

# Proofs are slow, so they run only when the verified crate changed.
if ($full -and $core) {
    $verus = Join-Path $env:LOCALAPPDATA 'Programs\verus'
    if (-not $env:VERUS_Z3_PATH) { $env:VERUS_Z3_PATH = Join-Path $verus 'z3.exe' }
    $env:PATH = "$verus;$env:PATH"
    Invoke-Step 'verus format' { cargo verus fmt --check }
    Invoke-Step 'verus proofs' { cargo verus verify -p griddle-core }
}
elseif ($core) {
    Write-Host 'griddle-core changed: run .\check.cmd --full before committing.' -ForegroundColor Yellow
}

if (-not $web -and -not $rust) {
    Write-Host 'Nothing to check.'
}
Write-Host 'check: passed' -ForegroundColor Green
