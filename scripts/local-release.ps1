[CmdletBinding()]
param(
    [ValidateSet('Publish', 'Open', 'Status', 'Start', 'Stop', 'Supervise')]
    [string]$Action = 'Publish',
    [string]$Ref = 'main',
    [ValidateRange(1024, 65535)]
    [int]$Port = 17346
)

$ErrorActionPreference = 'Stop'
if ($Port -in 17345, 5173, 8182) { throw "Port $Port is reserved for Griddle development or Schwab sign-in." }
if (-not $env:LOCALAPPDATA) { throw 'LOCALAPPDATA is not set.' }
$user = [Security.Principal.WindowsIdentity]::GetCurrent()
$taskName = "Griddle Release $Port ($($user.User.Value))"
$recordMutexName = "Global\GriddleReleaseRecords-$($user.User.Value)-$Port"
$folder = if ($Port -eq 17346) { 'GriddleRelease' } else { "GriddleRelease-$Port" }
$root = if ($Action -eq 'Supervise') { $PSScriptRoot } else { Join-Path $env:LOCALAPPDATA $folder }
$profileDir = Join-Path $root 'profile'
$versions = Join-Path $root 'versions'
$desiredPath = Join-Path $root 'desired.json'
$statusPath = Join-Path $root 'status.json'
$runner = Join-Path $root 'local-release.ps1'
$address = "127.0.0.1:$Port"
$powerShell = Join-Path $PSHOME 'powershell.exe'
$taskArgs = '-NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File "{0}" -Action Supervise -Port {1}' -f $runner, $Port

function Read-Record([string]$Path) {
    if (-not [IO.Directory]::Exists($root)) { return }
    $lock = Enter-RecordMutex
    try {
        if ([IO.File]::Exists($Path)) { [IO.File]::ReadAllText($Path) | ConvertFrom-Json }
    } finally { Exit-RecordMutex $lock }
}

function Write-AtomicText([string]$Path, [string]$Value) {
    $temporary = "$Path.$([guid]::NewGuid().ToString('N')).tmp"
    $lock = Enter-RecordMutex
    try {
        [IO.File]::WriteAllText($temporary, $Value)
        if ([IO.File]::Exists($Path)) {
            [IO.File]::Replace($temporary, $Path, [NullString]::Value)
        } else {
            [IO.File]::Move($temporary, $Path)
        }
    } finally {
        try { [IO.File]::Delete($temporary) }
        finally { Exit-RecordMutex $lock }
    }
}

function Enter-RecordMutex {
    $mutex = [Threading.Mutex]::new($false, $recordMutexName)
    try {
        if (-not $mutex.WaitOne(5000)) { throw 'Timed out waiting for the release state.' }
    } catch [Threading.AbandonedMutexException] {
        # Windows grants ownership when the previous process died holding it.
    } catch {
        $mutex.Dispose()
        throw
    }
    $mutex
}

function Exit-RecordMutex([Threading.Mutex]$Mutex) {
    try { $Mutex.ReleaseMutex() }
    finally { $Mutex.Dispose() }
}

function Lock-Release([string]$Name) {
    $path = Join-Path $root "$Name.lock"
    try { [IO.File]::Open($path, 'OpenOrCreate', 'ReadWrite', 'None') }
    catch [IO.IOException] { throw "Could not lock $path. Another release operation may be in progress." }
}

function Get-Package([string]$Package) {
    if ($Package -cnotmatch '^[a-f0-9]{40,64}-[a-f0-9]{32}$') { throw 'Invalid release package ID.' }
    Join-Path $versions $Package
}

# The child alone gets the isolated Windows profile path. Closing the pipe
# requests a drain, including when Windows ends the supervisor unexpectedly.
function Start-HostProcess([string]$PackageDir, [string]$HostAddress, [string]$DataRoot) {
    $info = [Diagnostics.ProcessStartInfo]::new((Join-Path $PackageDir 'griddle-release.exe'))
    $info.Arguments = '--host {0} --web-dir "{1}" --shutdown-on-stdin-close' -f $HostAddress, (Join-Path $PackageDir 'web')
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.EnvironmentVariables['LOCALAPPDATA'] = $DataRoot
    [Diagnostics.Process]::Start($info)
}

function Wait-AppReady([Diagnostics.Process]$App, [int]$ExpectedPort) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $line = $App.StandardOutput.ReadLineAsync()
    if (-not $line.Wait(30000) -or $line.Result -cnotmatch '^Griddle listening on 127\.0\.0\.1:([0-9]+)$') {
        if ($App.HasExited) { throw "Host exited during startup (code $($App.ExitCode))." }
        throw 'Host did not announce readiness.'
    }
    $boundPort = [int]$Matches[1]
    if ($boundPort -eq 0 -or ($ExpectedPort -ne 0 -and $boundPort -ne $ExpectedPort)) {
        throw 'Host reported an unexpected port.'
    }
    do {
        if ($App.HasExited) { throw "Host exited during startup (code $($App.ExitCode))." }
        $request = [Net.WebRequest]::CreateHttp("http://127.0.0.1:$boundPort/")
        $request.Proxy = $null
        $request.AllowAutoRedirect = $false
        $request.Timeout = 1000
        try {
            $response = $request.GetResponse()
            try {
                if ($response.StatusCode -eq 200 -and $response.ContentType -like 'text/html*') { return }
            } finally { $response.Dispose() }
        } catch [Net.WebException] {
            if ($_.Exception.Response) { $_.Exception.Response.Dispose() }
        }
        Start-Sleep -Milliseconds 250
    } while ($clock.Elapsed.TotalSeconds -lt 30)
    throw 'Host did not serve the release web app.'
}

function Stop-HostProcess([Diagnostics.Process]$App) {
    if (-not $App.HasExited) {
        $App.StandardInput.Close()
        $App.WaitForExit()
    }
    $App.Dispose()
}

function Set-ReleaseStatus($Target, [string]$Phase, [int]$HostPid = 0, [string]$Detail = '') {
    $state = [ordered]@{ Request = $Target.Request; Package = $Target.Package; Phase = $Phase; HostPid = $HostPid; Detail = $Detail }
    $json = $state | ConvertTo-Json -Compress
    if ($script:lastStatus -eq $json) { return }
    try {
        Write-AtomicText $statusPath $json
        $script:lastStatus = $json
    } catch { Write-Warning "Could not report release status. $($_.Exception.Message)" }
}

# Only the supervisor owns the running process. Wait for the old instance
# to drain and release SQLite before opening the profile in the replacement.
function Invoke-Supervisor {
    $lock = Lock-Release 'supervisor'
    $app = $null
    $running = ''
    $target = $null
    $detail = ''
    try {
        Add-Type -Name ReleasePower -Namespace Griddle -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("kernel32.dll")]
public static extern uint SetThreadExecutionState(uint flags);
'@
        $continuous = [uint32]2147483648
        $keepAwake = $continuous -bor 1
        while ($true) {
            try {
                $next = Read-Record $desiredPath
                if ($next) { $target = $next }
            } catch { Write-Warning "Could not read the release request. $($_.Exception.Message)" }
            if (-not $target) {
                Start-Sleep -Seconds 1
                continue
            }
            if ($app -and ($app.HasExited -or -not $target.Enabled -or $target.Package -ne $running)) {
                Set-ReleaseStatus @{ Request = $target.Request; Package = $running } 'Draining' $app.Id
                Stop-HostProcess $app
                $app = $null
            }
            if (-not $target.Enabled) {
                [void][Griddle.ReleasePower]::SetThreadExecutionState($continuous)
                Set-ReleaseStatus $target 'Stopped'
            } elseif (-not $app) {
                $running = $target.Package
                Set-ReleaseStatus $target 'Starting'
                $power = [Griddle.ReleasePower]::SetThreadExecutionState($keepAwake)
                $detail = if ($power -eq 0) { 'Windows did not grant the idle sleep request.' } else { '' }
                try {
                    $app = Start-HostProcess (Get-Package $running) $address $profileDir
                    Wait-AppReady $app $Port
                } catch {
                    Set-ReleaseStatus $target 'Failed' 0 $_.Exception.Message
                    if ($app) { Stop-HostProcess $app; $app = $null }
                    Start-Sleep -Seconds 5
                }
            }
            if ($app) { Set-ReleaseStatus $target 'Running' $app.Id $detail }
            Start-Sleep -Seconds 1
        }
    } finally {
        try { if ($app) { Stop-HostProcess $app } }
        finally { $lock.Dispose() }
    }
}

function Get-ReleaseTask {
    $task = Get-ScheduledTask -TaskName $taskName -TaskPath '\' -ErrorAction SilentlyContinue
    if ($task -and ($task.Actions.Count -ne 1 -or $task.Actions[0].Execute -ne $powerShell -or
            $task.Actions[0].Arguments -cne $taskArgs)) {
        throw "The scheduled task $taskName belongs to a different installation."
    }
    $task
}

function Register-ReleaseTask {
    $taskAction = New-ScheduledTaskAction -Execute $powerShell -Argument $taskArgs
    $triggers = @(
        New-ScheduledTaskTrigger -AtLogOn -User $user.Name
        New-ScheduledTaskTrigger -Once -At (Get-Date).AddMinutes(1) -RepetitionInterval (New-TimeSpan -Minutes 1)
    )
    $principal = New-ScheduledTaskPrincipal -UserId $user.Name -LogonType Interactive -RunLevel Limited
    $options = @{
        MultipleInstances = 'IgnoreNew'
        ExecutionTimeLimit = [TimeSpan]::Zero
        AllowStartIfOnBatteries = $true
        DontStopIfGoingOnBatteries = $true
        RestartCount = 5
        RestartInterval = New-TimeSpan -Minutes 1
        Priority = 4
    }
    $settings = New-ScheduledTaskSettingsSet @options
    Register-ScheduledTask -TaskName $taskName -TaskPath '\' -Action $taskAction -Trigger $triggers -Principal $principal -Settings $settings -Description "Griddle's published instance on $address" -Force | Out-Null
}

function Wait-ReleaseStatus([string]$Request, [string]$Phase) {
    $task = Get-ReleaseTask
    if ($task.State -eq 'Disabled') { Enable-ScheduledTask -TaskName $taskName -TaskPath '\' | Out-Null }
    if ($task.State -ne 'Running') { Start-ScheduledTask -TaskName $taskName -TaskPath '\' }
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        $state = $null
        try { $state = Read-Record $statusPath }
        catch { Write-Warning "Could not read release status. $($_.Exception.Message)" }
        if ($state.Request -eq $Request -and $state.Phase -eq $Phase) { return }
        if ($Phase -eq 'Running' -and $state.Request -eq $Request -and $state.Phase -eq 'Failed') {
            throw "Release startup failed and will retry. $($state.Detail)"
        }
        Start-Sleep -Milliseconds 500
    } while ($clock.Elapsed.TotalMinutes -lt 5)
    throw "Timed out waiting for release status $Phase. Run publish.cmd Status to check progress."
}

function Invoke-BuildStep([string]$Name, [scriptblock]$Command) {
    $ErrorActionPreference = 'Continue'
    & $Command | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "$Name failed (exit code $LASTEXITCODE)." }
}

function Remove-BuildDirectory([string]$Parent, [string]$Child) {
    $path = [IO.Path]::GetFullPath($Child)
    if ([IO.Path]::GetDirectoryName($path) -ne [IO.Path]::GetFullPath($Parent)) {
        throw "Unexpected release build path $path"
    }
    if (Test-Path -LiteralPath $path) {
        if ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Cannot remove a redirected release directory: $path"
        }
        Remove-Item -LiteralPath $path -Recurse -Force
    }
}

function New-ReleasePackage {
    $repo = Split-Path -Parent $PSScriptRoot
    $sha = git -C $repo rev-parse --verify --end-of-options "$Ref^{commit}"
    if ($LASTEXITCODE -ne 0 -or $sha -cnotmatch '^[a-f0-9]{40,64}$') { throw "Could not resolve Git ref $Ref." }
    Write-Host "Building release from $sha."
    $buildRoot = Join-Path $root 'build'
    $buildId = [guid]::NewGuid().ToString('N')
    $package = "$sha-$buildId"
    $work = Join-Path $buildRoot $buildId
    $source = Join-Path $work 'src'
    $archive = Join-Path $work 'source.tar'
    $stage = Join-Path $work 'app'
    $targetDir = Join-Path $buildRoot 'cargo'
    $tar = Join-Path $env:SystemRoot 'System32\tar.exe'
    New-Item -ItemType Directory -Path $source, $stage, $versions -Force | Out-Null
    try {
        Invoke-BuildStep 'git archive' { git -C $repo archive --format=tar -o $archive $sha }
        # Git archives use commit times. Fresh mtimes make Cargo recheck the
        # workspace crates even when publishing a commit older than the cache.
        Invoke-BuildStep 'Extract release source' { & $tar -xmf $archive -C $source }
        Push-Location -LiteralPath $source
        try {
            Invoke-BuildStep 'Build host and CLI' {
                cargo build --locked --release --target-dir $targetDir -p griddle-host -p griddle-cli
            }
            Push-Location -LiteralPath (Join-Path $source 'web')
            try {
                Invoke-BuildStep 'Install web packages' { npm.cmd ci --no-audit --no-fund }
                Invoke-BuildStep 'Build web app' { npm.cmd run build }
            } finally { Pop-Location }
        } finally { Pop-Location }
        Copy-Item -LiteralPath (Join-Path $targetDir 'release\griddle-host.exe') -Destination (Join-Path $stage 'griddle-release.exe')
        Copy-Item -LiteralPath (Join-Path $targetDir 'release\griddle.exe') -Destination (Join-Path $stage 'griddle-release-cli.exe')
        Copy-Item -LiteralPath (Join-Path $source 'scripts\local-release.ps1') -Destination (Join-Path $stage 'local-release.ps1')
        Move-Item -LiteralPath (Join-Path $source 'web\dist') -Destination (Join-Path $stage 'web')

        # Boot the exact package with a new profile and OS-assigned port.
        $probe = Start-HostProcess $stage '127.0.0.1:0' (Join-Path $work 'probe')
        try { Wait-AppReady $probe 0 }
        finally { Stop-HostProcess $probe }

        [IO.Directory]::Move($stage, (Get-Package $package))
        $package
    } finally {
        try { Remove-BuildDirectory $buildRoot $work }
        catch { Write-Warning "Could not remove the build staging directory. $($_.Exception.Message)" }
    }
}

function Set-DesiredRelease([string]$Package, [bool]$Enabled) {
    $request = [guid]::NewGuid().ToString('N')
    $value = @{ Request = $request; Package = $Package; Enabled = $Enabled }
    Write-AtomicText $desiredPath ($value | ConvertTo-Json -Compress)
    $request
}

# Changes to the installed supervisor take effect only after the previous
# supervisor has finished draining its host.
function Update-Supervisor([string]$Package, $Previous) {
    $source = Join-Path (Get-Package $Package) 'local-release.ps1'
    $scriptText = [IO.File]::ReadAllText($source)
    $task = Get-ReleaseTask
    $installed = if ([IO.File]::Exists($runner)) { [IO.File]::ReadAllText($runner) }
    if ($task -and $installed -ceq $scriptText) { return }

    try {
        if ($task -and $Previous) {
            $request = Set-DesiredRelease $Previous.Package $false
            Wait-ReleaseStatus $request 'Stopped'
            Disable-ScheduledTask -TaskName $taskName -TaskPath '\' | Out-Null
            Stop-ScheduledTask -TaskName $taskName -TaskPath '\'
        }
        Write-AtomicText $runner $scriptText
        Register-ReleaseTask
    } catch {
        # The candidate has not opened the database. It is safe to resume
        # the previous package if installing the replacement task failed.
        if ($task -and $Previous -and $installed) {
            try {
                Write-AtomicText $runner $installed
                $request = Set-DesiredRelease $Previous.Package $Previous.Enabled
                $phase = if ($Previous.Enabled) { 'Running' } else { 'Stopped' }
                Wait-ReleaseStatus $request $phase
            } catch { Write-Warning "Could not resume the previous release. $($_.Exception.Message)" }
        }
        throw
    }
}

if ($Action -eq 'Supervise') {
    Invoke-Supervisor
    exit
}

if ($Action -eq 'Status') {
    $target = Read-Record $desiredPath
    $task = Get-ReleaseTask
    $state = if ($task.State -eq 'Running') { Read-Record $statusPath }
    [pscustomobject]@{
        Address = "http://$address/"
        Data = Join-Path $profileDir 'Griddle'
        Task = $task.State
        Requested = $target.Package
        Current = $state.Package
        Phase = $state.Phase
        HostPid = $state.HostPid
        Detail = $state.Detail
    } | Format-List
    exit
}

if ($Action -eq 'Open') {
    $task = Get-ReleaseTask
    $state = Read-Record $statusPath
    if ($task.State -ne 'Running' -or $state.Phase -ne 'Running') { throw 'The published Griddle is not ready.' }
    $packageDir = Get-Package $state.Package
    $owner = Get-Process -Id $state.HostPid -ErrorAction SilentlyContinue
    $listener = Get-NetTCPConnection -LocalAddress 127.0.0.1 -LocalPort $Port -State Listen -OwningProcess $state.HostPid -ErrorAction SilentlyContinue
    if (-not $listener -or $owner.Path -ne (Join-Path $packageDir 'griddle-release.exe')) {
        throw 'The published Griddle does not own the release port.'
    }
    $env:LOCALAPPDATA = $profileDir
    & (Join-Path $packageDir 'griddle-release-cli.exe') --host $address open
    exit $LASTEXITCODE
}

New-Item -ItemType Directory -Path $root -Force | Out-Null
$commandLock = Lock-Release 'command'
try {
    $target = Read-Record $desiredPath
    if ($Action -eq 'Publish') {
        # Build and preflight before changing the version the supervisor runs.
        $package = New-ReleasePackage
        Update-Supervisor $package $target
        $request = Set-DesiredRelease $package $true
        Wait-ReleaseStatus $request 'Running'
        Get-ChildItem -LiteralPath $versions -Directory | Where-Object {
            $_.Name -cmatch '^[a-f0-9]{40,64}-[a-f0-9]{32}$' -and $_.Name -notin $package, $target.Package
        } | ForEach-Object {
            try { Remove-BuildDirectory $versions $_.FullName }
            catch { Write-Warning "Could not remove an older package. $($_.Exception.Message)" }
        }
        Write-Host "Griddle Release is running at http://$address/. Run publish.cmd Open to sign in."
    } else {
        if (-not $target -or -not (Get-ReleaseTask)) { throw 'Publish Griddle before starting or stopping it.' }
        $enable = $Action -eq 'Start'
        $request = Set-DesiredRelease $target.Package $enable
        $phase = if ($enable) { 'Running' } else { 'Stopped' }
        Wait-ReleaseStatus $request $phase
        Write-Host "Griddle Release is $($phase.ToLowerInvariant())."
    }
} finally {
    $commandLock.Dispose()
}
