# Refreshes the addon template built into the launcher (src-tauri/resources/addon_template) from the catalog template
# (GW workspace: catalog/template). Plan: plans/addon_workshop/impl.md section 2, plan.md section 13.
#
# The launcher embeds the folder at compile time (src-tauri/build.rs). Besides the copy of the template it keeps:
#   TEMPLATE_VERSION   - the version of the template (an integer); raised by the developer with -Bump;
#   gitignore.card     - the "card only" .gitignore (whitelist) written into a new addon instead of the template's one;
#   history/v<N>/      - the service files of every version (.github/**, .gitattributes, gitignore.card): the launcher
#                        tells "an older template version" from "changed by the author" with them.
#
# Usage (from launcher-new):
#   powershell -File scripts/sync-addon-template.ps1            # copy; refused if the service files changed
#   powershell -File scripts/sync-addon-template.ps1 -Bump      # copy, TEMPLATE_VERSION + 1, history/v<new>
#   powershell -File scripts/sync-addon-template.ps1 -Force     # copy and overwrite history/v<current> (no bump)
param(
  [string]$Source = (Join-Path $PSScriptRoot '..\..\catalog\template'),
  [switch]$Bump,
  [switch]$Force
)

$ErrorActionPreference = 'Stop'
$dest = Join-Path $PSScriptRoot '..\src-tauri\resources\addon_template'
$Source = (Resolve-Path $Source).Path
New-Item -ItemType Directory -Force -Path $dest | Out-Null
$dest = (Resolve-Path $dest).Path

# Files of the launcher in the resource folder: never replaced by the copy
$own = @('TEMPLATE_VERSION', 'gitignore.card', 'history')

function Get-ServiceFiles([string]$root) {
  # The service files of the template (plan.md section 13); .gitignore is versioned as gitignore.card
  $list = @()
  $wf = Join-Path $root '.github\workflows'
  if (Test-Path $wf) { $list += Get-ChildItem -File -Path $wf | ForEach-Object { ".github/workflows/$($_.Name)" } }
  foreach ($f in @('.github/dependabot.yml', '.gitattributes', 'gitignore.card')) {
    if (Test-Path (Join-Path $root $f)) { $list += $f }
  }
  return $list
}

function Test-SameBytes([string]$a, [string]$b) {
  if (-not (Test-Path $a) -or -not (Test-Path $b)) { return $false }
  return (Get-FileHash $a).Hash -eq (Get-FileHash $b).Hash
}

# 1. Replace the copy of the template (everything but the launcher's own files)
Get-ChildItem -Force -Path $dest | Where-Object { $own -notcontains $_.Name } | Remove-Item -Recurse -Force
# The standalone shell release helper is not part of Workshop addons.
Get-ChildItem -Force -Path $Source | Where-Object { $_.Name -notin @('.git', 'bump.sh') } | ForEach-Object {
  Copy-Item -Recurse -Force -Path $_.FullName -Destination $dest
}

# 2. The version and its history
$versionFile = Join-Path $dest 'TEMPLATE_VERSION'
$version = 1
if (Test-Path $versionFile) { $version = [int]((Get-Content -Raw $versionFile).Trim()) }
$history = Join-Path $dest "history\v$version"
$service = Get-ServiceFiles $dest
$changed = @()
if (Test-Path $history) {
  foreach ($f in $service) {
    if (-not (Test-SameBytes (Join-Path $dest $f) (Join-Path $history $f))) { $changed += $f }
  }
  $old = Get-ChildItem -Recurse -File -Force -Path $history | ForEach-Object { $_.FullName.Substring($history.Length + 1).Replace('\', '/') }
  foreach ($f in $old) { if ($service -notcontains $f) { $changed += "$f (removed)" } }
}

if ($Bump) {
  $version += 1
  [IO.File]::WriteAllText($versionFile, "$version`n")
  $history = Join-Path $dest "history\v$version"
} elseif ($changed.Count -gt 0 -and -not $Force) {
  Write-Host "The service files differ from history/v${version}:" -ForegroundColor Yellow
  $changed | ForEach-Object { Write-Host "  $_" }
  Write-Host 'Run again with -Bump (a new template version) or -Force (rewrite this version).' -ForegroundColor Yellow
  exit 1
}

if (Test-Path $history) { Remove-Item -Recurse -Force $history }
foreach ($f in $service) {
  $to = Join-Path $history $f
  New-Item -ItemType Directory -Force -Path (Split-Path $to) | Out-Null
  Copy-Item -Force -Path (Join-Path $dest $f) -Destination $to
}
Write-Host "Addon template synced into $dest (TEMPLATE_VERSION = $version)."

# 3. The ids the official catalog refuses (the check of an id without the network): catalog/index/reserved_ids.ltx
$reserved = Join-Path $Source '..\index\reserved_ids.ltx'
if (Test-Path $reserved) {
  Copy-Item -Force -Path $reserved -Destination (Join-Path $PSScriptRoot '..\src-tauri\resources\reserved_ids.ltx')
  Write-Host 'reserved_ids.ltx synced.'
} else {
  Write-Host "No ${reserved}: src-tauri/resources/reserved_ids.ltx is left as it is." -ForegroundColor Yellow
}
