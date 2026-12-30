<#
.SYNOPSIS
  Screenshots of the launcher UI in a plain browser: starts `vite --mode mock` (src/dev-mock), takes headless Edge
  screenshots of the given scenarios / views, stops vite.

.PARAMETER Shots
  URL queries, one per screenshot. "default" -> "?scenario=default"; a bare scenario name ("empty") -> "?scenario=empty";
  anything with "=" is used as the query as is ("scenario=offline&view=versions", "view=addons").

.PARAMETER OutDir
  Folder of the PNG files and of the console logs (<name>.console.txt).

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\ui-shots.ps1 -Shots default,empty,"view=addons" -OutDir C:\temp\shots
#>
param(
  [string[]]$Shots = @("default"),
  [string]$OutDir = (Join-Path $env:TEMP "gw-ui-shots"),
  [int]$Port = 1430,
  [int]$Width = 1600,
  [int]$Height = 940,
  [int]$Budget = 8000,
  [string]$Edge = "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
  [int]$StartTimeoutSec = 90
)

$ErrorActionPreference = "Stop"
# `-File ... -Shots a,b` passes one string "a,b": split it (a JSON ?params= with commas is kept whole).
$Shots = @($Shots | ForEach-Object { if ($_ -match "\{") { $_ } else { $_ -split "," } } | Where-Object { $_.Trim() })
$root = Split-Path -Parent $PSScriptRoot
if (-not (Test-Path $Edge)) { throw "Edge not found: $Edge" }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path

# Vite (npx.cmd -> node): its own process tree, killed with taskkill /T at the end.
$viteLog = Join-Path $OutDir "vite.log"
$viteErr = Join-Path $OutDir "vite.err.log"
$vite = Start-Process -FilePath "npx.cmd" -ArgumentList @("vite", "--mode", "mock", "--port", "$Port", "--strictPort") `
  -WorkingDirectory $root -PassThru -WindowStyle Hidden -RedirectStandardOutput $viteLog -RedirectStandardError $viteErr

$base = "http://localhost:$Port/"
$failed = 0
try {
  $deadline = (Get-Date).AddSeconds($StartTimeoutSec)
  $ready = $false
  while ((Get-Date) -lt $deadline) {
    if ($vite.HasExited) { throw "vite exited early, see $viteLog / $viteErr" }
    try {
      # The dev server is local even when a corporate proxy handles all HTTP.
      $request = [System.Net.WebRequest]::Create($base)
      $request.Proxy = $null
      $request.Timeout = 3000
      $r = $request.GetResponse()
      try {
        if ([int]$r.StatusCode -eq 200) { $ready = $true; break }
      } finally { $r.Dispose() }
    } catch { Start-Sleep -Milliseconds 500 }
  }
  if (-not $ready) { throw "vite did not answer on $base in $StartTimeoutSec s" }
  # Warm up: one headless load makes vite transform / pre-bundle every module (a cold first shot may be blank).
  $warmProfile = Join-Path $env:TEMP ("gw-ui-shots-edge-" + [guid]::NewGuid().ToString("N"))
  $warm = Start-Process -FilePath $Edge -PassThru -WindowStyle Hidden `
    -ArgumentList @("--headless=new", "--disable-gpu", "--user-data-dir=`"$warmProfile`"", "--virtual-time-budget=$Budget", "--dump-dom", "`"$base`"") `
    -RedirectStandardOutput (Join-Path $OutDir "warmup.dom.html") -RedirectStandardError (Join-Path $OutDir "warmup.console.txt")
  if (-not $warm.WaitForExit(180000)) { try { $warm.Kill() } catch { } }
  Remove-Item -Recurse -Force $warmProfile -ErrorAction SilentlyContinue
  Write-Host "vite ready on $base"

  foreach ($shot in $Shots) {
    $q = $shot.Trim().TrimStart("?")
    if ($q -notmatch "=") { $q = "scenario=$q" }
    $name = ($q -replace "[^A-Za-z0-9_.-]+", "_").Trim("_")
    if (-not $name) { $name = "shot" }
    $png = Join-Path $OutDir "$name.png"
    $consoleLog = Join-Path $OutDir "$name.console.txt"
    $edgeProfile = Join-Path $env:TEMP ("gw-ui-shots-edge-" + [guid]::NewGuid().ToString("N"))
    $url = $base + "?" + $q
    if (Test-Path $png) { Remove-Item $png -Force }

    $edgeArgs = @(
      "--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run", "--no-default-browser-check",
      "--user-data-dir=`"$edgeProfile`"", "--window-size=$Width,$Height", "--virtual-time-budget=$Budget",
      "--enable-logging=stderr", "--log-level=0", "--v=0",
      "--screenshot=`"$png`"", "`"$url`""
    )
    $p = Start-Process -FilePath $Edge -ArgumentList $edgeArgs -PassThru -WindowStyle Hidden `
      -RedirectStandardError $consoleLog -RedirectStandardOutput (Join-Path $OutDir "$name.edge.out.txt")
    if (-not $p.WaitForExit(120000)) { try { $p.Kill() } catch { } }
    Start-Sleep -Milliseconds 1500  # Edge children may still hold the log / png for a moment
    Remove-Item -Recurse -Force $edgeProfile -ErrorAction SilentlyContinue

    # Console of the page: CONSOLE lines of the Edge log (errors, uncaught, [mock] warnings).
    $lines = @()
    if (Test-Path $consoleLog) {
      $lines = @(Select-String -Path $consoleLog -Pattern "CONSOLE" | ForEach-Object { $_.Line })
    }
    $bad = @($lines | Where-Object { $_ -match "Uncaught|TypeError|ReferenceError|SyntaxError|unhandled|log_error|unknown command" })
    if (Test-Path $png) {
      Write-Host ("OK   {0,-40} -> {1}  (console: {2} lines, {3} suspicious)" -f $q, $png, $lines.Count, $bad.Count)
    } else {
      Write-Host ("FAIL {0,-40} -> no screenshot" -f $q)
      $failed++
    }
    foreach ($b in $bad) { Write-Host ("     ! " + $b) }
  }
} finally {
  if ($vite -and -not $vite.HasExited) {
    & taskkill.exe /PID $vite.Id /T /F 2>&1 | Out-Null
  }
  # A node child that outlived the tree (npx): free the port.
  $conn = Get-NetTCPConnection -LocalPort $Port -State Listen -ErrorAction SilentlyContinue
  foreach ($c in $conn) { Stop-Process -Id $c.OwningProcess -Force -ErrorAction SilentlyContinue }
  Write-Host "vite stopped"
}

if ($failed -gt 0) { exit 1 }
