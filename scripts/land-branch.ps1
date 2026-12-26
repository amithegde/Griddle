# Lands a task branch on local main without a merge commit, then removes its
# worktree if it is under .claude/worktrees/. Never pushes, and never stashes or switches the primary checkout,
# where someone else may be working.
# Usage, from the primary checkout:
#   powershell -ExecutionPolicy Bypass -File scripts/land-branch.ps1 -TaskName <name>
#     [-Mode squash -MessageFile <path>] [-SkipChecks] [-NoCleanup]
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidatePattern('^[A-Za-z0-9][A-Za-z0-9._/-]*$')]
    [string]$TaskName,

    [ValidateSet('ff', 'squash')]
    [string]$Mode = 'ff',

    # The squashed commit's message, UTF-8 without a BOM.
    [string]$MessageFile,

    [string]$MainBranch = 'main',

    # Only when `check.cmd --full` already passed on this commit, rebased.
    [switch]$SkipChecks,

    [switch]$NoCleanup
)

# Git reports progress on stderr, so exit codes are checked instead.
$ErrorActionPreference = 'Continue'

function Stop-Script([string]$Message) {
    Write-Host "land-branch: $Message" -ForegroundColor Red
    exit 1
}

function Assert-Clean([string]$Path) {
    $changes = @(git -C $Path status --porcelain --untracked-files=all)
    if ($LASTEXITCODE -ne 0) { Stop-Script 'git status failed.' }
    if ($changes.Count -gt 0) {
        Stop-Script "commit or remove these in the worktree first:`n$($changes -join "`n")"
    }
}

$common = git -C $PSScriptRoot rev-parse --path-format=absolute --git-common-dir
if ($LASTEXITCODE -ne 0) { Stop-Script 'not in a git repository.' }
$primary = (Get-Item -LiteralPath $common -Force).Parent.FullName
if ($TaskName -eq $MainBranch) { Stop-Script "'$TaskName' is the branch landed on." }

if ($Mode -eq 'squash') {
    if (-not $MessageFile) { Stop-Script '-Mode squash needs -MessageFile.' }
    if (-not (Test-Path -LiteralPath $MessageFile -PathType Leaf)) { Stop-Script "no message file '$MessageFile'." }
    $MessageFile = (Resolve-Path -LiteralPath $MessageFile).ProviderPath
}

# The worktree holding the branch, wherever another tool may have put it.
$path = $null
$listed = $null
foreach ($line in @(git -C $primary worktree list --porcelain)) {
    if ($line -like 'worktree *') { $listed = [IO.Path]::GetFullPath($line.Substring(9)) }
    elseif ($line -ceq "branch refs/heads/$TaskName") { $path = $listed }
}
if (-not $path) { Stop-Script "no worktree has branch '$TaskName' checked out." }
if ($path -eq $primary) { Stop-Script "'$TaskName' is checked out in the primary checkout, not in a worktree." }
# Only worktrees under .claude/worktrees/ are removed afterwards.
$managed = $path.StartsWith((Join-Path $primary '.claude\worktrees\'), [StringComparison]::OrdinalIgnoreCase)
if (((Get-Location).ProviderPath + '\').StartsWith("$path\", [StringComparison]::OrdinalIgnoreCase)) {
    Stop-Script "run this from '$primary', not from inside the worktree."
}

function Assert-PrimaryOnMain {
    $current = git -C $primary branch --show-current
    if ($current -ne $MainBranch) { Stop-Script "the primary checkout is on '$current', not '$MainBranch'." }
}

# One landing at a time. The file stays; holding it open is the lock.
try {
    $lock = [IO.File]::Open((Join-Path $common 'land.lock'), 'OpenOrCreate', 'ReadWrite', 'None')
}
catch {
    Stop-Script 'another landing is running. Try again when it finishes.'
}

try {
    Assert-PrimaryOnMain
    Assert-Clean $path

    git -C $primary fetch --quiet origin $MainBranch
    if ($LASTEXITCODE -ne 0) {
        Write-Warning "Could not fetch origin. Landing on local $MainBranch only."
    }
    else {
        git -C $primary merge-base --is-ancestor "origin/$MainBranch" $MainBranch
        if ($LASTEXITCODE -ne 0) {
            Stop-Script "origin/$MainBranch has commits local $MainBranch lacks. Update $MainBranch in the primary checkout first."
        }
    }

    $base = git -C $primary rev-parse "refs/heads/$MainBranch"
    git -C $path rebase --quiet --no-autostash $base
    if ($LASTEXITCODE -ne 0) {
        git -C $path rebase --abort
        Stop-Script "rebase conflicts. Run 'git rebase $MainBranch' in '$path', resolve them, then land again."
    }
    # What is checked is what lands, so everything below names this commit.
    $tip = git -C $path rev-parse HEAD
    $commits = [int](git -C $path rev-list --count "$base..$tip")
    if ($commits -eq 0) { Stop-Script "'$TaskName' has no commits to land." }

    if (-not $SkipChecks) {
        powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $path 'check.ps1') --full --base $base
        if ($LASTEXITCODE -ne 0) { Stop-Script 'checks failed. Nothing was landed.' }
        Assert-Clean $path
        if ((git -C $path rev-parse HEAD) -ne $tip) {
            Stop-Script 'the branch changed while it was checked. Nothing was landed. Land again.'
        }
    }

    $target = $tip
    if ($Mode -eq 'squash') {
        # Builds the commit without touching the branch or its files.
        $target = git -C $path commit-tree "$tip^{tree}" -p $base -F $MessageFile
        if ($LASTEXITCODE -ne 0) { Stop-Script 'the squash commit failed. Nothing was landed.' }
    }

    # The checks take minutes: the primary checkout may have switched since.
    Assert-PrimaryOnMain
    # Git refuses, changing nothing, if this would overwrite uncommitted work
    # or an ignored file.
    git -C $primary merge --quiet --ff-only --no-autostash --no-overwrite-ignore $target
    if ($LASTEXITCODE -ne 0) {
        Stop-Script "could not fast-forward $MainBranch. If it moved, land again. If files in the primary checkout would be overwritten, leave them to their owner."
    }
    git -C $primary merge-base --is-ancestor $target "refs/heads/$MainBranch"
    if ($LASTEXITCODE -ne 0) {
        Stop-Script "$MainBranch does not contain $target. The primary checkout switched branches during the merge; the worktree is kept."
    }
    $landed = git -C $primary rev-parse --short $target

    if ($managed -and -not $NoCleanup) {
        Remove-Item -LiteralPath (Join-Path $primary ".claude\agent-coordination\$(Split-Path $path -Leaf).md") -ErrorAction SilentlyContinue
        if ((git -C $path rev-parse HEAD) -ne $tip) {
            Write-Warning "'$TaskName' has commits made after the check. Its worktree is kept."
        }
        else {
            git -C $primary worktree remove $path
            if ($LASTEXITCODE -ne 0) {
                Write-Warning "Landed, but '$path' could not be removed. Close what uses it, delete the folder, then run 'git worktree prune' and 'git branch -D $TaskName'."
            }
            else {
                # Deletes the branch only if it has not moved.
                git -C $primary update-ref -d "refs/heads/$TaskName" $tip
            }
        }
    }

    Write-Host "Landed '$TaskName' on $MainBranch at $landed. Not pushed." -ForegroundColor Green
}
finally {
    $lock.Dispose()
}
