# Lazy-webview spike measurement (Windows). Untested draft - run from the repo root
# after: bun run build; cargo build --release -p balanze --features tauri/custom-protocol
# Usage: pwsh spike\measure-windows.ps1 -Runs 3
param([int]$Runs = 3)
$ErrorActionPreference = 'Stop'
$Bin = Join-Path (Get-Location) 'target\release\balanze.exe'
$Out = Join-Path $env:TEMP 'balanze-spike'
New-Item -ItemType Directory -Force $Out | Out-Null
# Copy real settings with network providers disabled (local JSONL + Codex only).
$src = Join-Path $env:APPDATA 'me.oszkar.Balanze\settings.json'
$s = Get-Content $src -Raw | ConvertFrom-Json
$s.providers.openai_enabled = $false; $s.providers.anthropic_enabled = $false; $s.seen_welcome = $true
"mode,run,phase,app_private_bytes,tree_private_bytes,webview_procs" | Set-Content "$Out\results.csv"
"" | Set-Content "$Out\timings.txt"

function Get-Tree([int]$root) {
  $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name
  $ids = @($root); $frontier = @($root)
  while ($frontier.Count) {
    $kids = @($all | Where-Object { $frontier -contains $_.ParentProcessId } | ForEach-Object { [int]$_.ProcessId })
    $ids += $kids; $frontier = $kids
  }
  $ids
}
function Measure-Mem($mode, $run, $phase, [int]$appId) {
  $ids = Get-Tree $appId
  $procs = Get-Process -Id $ids -ErrorAction SilentlyContinue
  $app = ($procs | Where-Object Id -eq $appId).PrivateMemorySize64
  $tot = ($procs | Measure-Object PrivateMemorySize64 -Sum).Sum
  $wv = @($procs | Where-Object ProcessName -like 'msedgewebview2*').Count
  "$mode,$run,$phase,$app,$tot,$wv" | Add-Content "$Out\results.csv"
}

foreach ($run in 1..$Runs) {
  foreach ($mode in 'eager', 'lazy') {
    $d = Join-Path $Out "run-$mode-$run"; Remove-Item -Recurse -Force $d -ErrorAction SilentlyContinue
    foreach ($sub in 'cfg', 'data', 'cache') { New-Item -ItemType Directory -Force "$d\$sub" | Out-Null }
    $s | ConvertTo-Json -Depth 20 | Set-Content "$d\cfg\settings.json"
    $env:BALANZE_CONFIG_DIR_OVERRIDE = "$d\cfg"; $env:BALANZE_DATA_DIR_OVERRIDE = "$d\data"; $env:BALANZE_CACHE_DIR_OVERRIDE = "$d\cache"
    $env:BALANZE_LOG = 'info'; $env:NO_COLOR = '1'
    if ($mode -eq 'eager') { $env:BALANZE_SPIKE_EAGER = '1' } else { Remove-Item Env:BALANZE_SPIKE_EAGER -ErrorAction SilentlyContinue }
    $p = Start-Process $Bin -PassThru -RedirectStandardError "$d\stderr.log" -RedirectStandardOutput "$d\stdout.log"
    Start-Sleep 25; Measure-Mem $mode $run 'hidden' $p.Id
    Start-Process $Bin -Wait -RedirectStandardError "$d\second.log" -RedirectStandardOutput "$d\second-out.log" # single-instance -> opens popover
    Start-Sleep 4; Measure-Mem $mode $run 'open1' $p.Id
    Start-Sleep 10; Measure-Mem $mode $run 'open_settled' $p.Id
    Select-String 'SPIKE' "$d\stderr.log" | ForEach-Object { "$mode,${run}: $($_.Line)" } | Add-Content "$Out\timings.txt"
    Stop-Process -Id (Get-Tree $p.Id) -Force -ErrorAction SilentlyContinue; Start-Sleep 3
  }
}
Get-Content "$Out\results.csv"; Get-Content "$Out\timings.txt"
