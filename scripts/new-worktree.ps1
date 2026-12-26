# Creates a task worktree and branch under .claude/worktrees/.
# Usage: powershell -ExecutionPolicy Bypass -File scripts/new-worktree.ps1 -TaskName <name>
# Forks from local main, which holds landed work that may not be pushed yet.
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidatePattern('^[a-z0-9]+(-[a-z0-9]+)*$')]
    [string]$TaskName,

    [string]$BaseBranch = 'main'
)

# Git reports progress on stderr, so exit codes are checked instead.
$ErrorActionPreference = 'Continue'

function Stop-Script([string]$Message) {
    Write-Host "new-worktree: $Message" -ForegroundColor Red
    exit 1
}

# The primary checkout, also when this runs from a worktree's copy.
$common = git -C $PSScriptRoot rev-parse --path-format=absolute --git-common-dir
if ($LASTEXITCODE -ne 0) { Stop-Script 'not in a git repository.' }
$primary = (Get-Item -LiteralPath $common -Force).Parent.FullName
$path = Join-Path $primary ".claude\worktrees\$TaskName"

if (Test-Path -LiteralPath $path) { Stop-Script "'$path' already exists. Reuse it or pick another name." }
git -C $primary show-ref --verify --quiet "refs/heads/$TaskName"
if ($LASTEXITCODE -eq 0) { Stop-Script "branch '$TaskName' already exists. Pick another name." }
git -C $primary show-ref --verify --quiet "refs/heads/$BaseBranch"
if ($LASTEXITCODE -ne 0) { Stop-Script "there is no local branch '$BaseBranch'." }

# Build output nests deeper than the 260 characters Windows allows by default.
git -C $primary config core.longpaths true
if ($LASTEXITCODE -ne 0) { Stop-Script 'git config failed.' }

git -C $primary worktree add $path -b $TaskName $BaseBranch
if ($LASTEXITCODE -ne 0) { Stop-Script 'git worktree add failed.' }

$templates = Join-Path $path '.claude\templates'
$handoff = Join-Path $path '.agent\handoff.md'
$cards = Join-Path $primary '.claude\agent-coordination'
$card = Join-Path $cards "$TaskName.md"
New-Item -ItemType Directory -Force -Path (Split-Path $handoff), $cards | Out-Null
Copy-Item -LiteralPath (Join-Path $templates 'task-handoff.md') -Destination $handoff
Copy-Item -LiteralPath (Join-Path $templates 'agent-coordination.md') -Destination $card -Force

Write-Host "Worktree:     $path"
Write-Host "Branch:       $TaskName (from local $BaseBranch)"
Write-Host "Handoff:      $handoff"
Write-Host "Coordination: $card"
Write-Host "Land with:    powershell -ExecutionPolicy Bypass -File scripts/land-branch.ps1 -TaskName $TaskName"
