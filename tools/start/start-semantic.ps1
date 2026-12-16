<#
Starts the release build of RoadPilot with the semantical input plugin selected.

Why this exists: the plugin is chosen by environment variables that are read once when the
application starts. A shortcut, `npm run desktop` or an already running RoadPilot does not carry
them, and then the generic plugin is used (the Driving page says "by default, ROADPILOT_INPUT is
not set"). This script sets both variables for this one start and nothing else. It sends
nothing to the game and does not enable live output.

It starts an existing build and builds nothing. It refuses a build that is older than the sources,
so that a change that was pulled or committed is not mistaken for running; -AllowStale starts it
anyway.

RoadPilot holds the plugin's pipe to ask for its status, and the plugin takes one client only.
-NoStatusQuery leaves the pipe free until live output is enabled, for roadpilot-input-measure.

    powershell -NoProfile -ExecutionPolicy Bypass -File tools\start\start-semantic.ps1 [-TurnRate 18] [-NoStatusQuery]
#>
param(
    [ValidateRange(10, 300)][int]$TurnRate = 18,
    [switch]$AllowStale,
    [switch]$NoStatusQuery
)

$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot '..\..\src-tauri\target\release\roadpilot.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    throw "Release build not found: $exe (build it with: npm run tauri -- build --no-bundle)"
}
$root = Join-Path $PSScriptRoot '..\..'
$sources = 'src-tauri\src', 'src-tauri\Cargo.toml', 'src-tauri\Cargo.lock', 'src', 'index.html', 'package.json' |
    ForEach-Object { Join-Path $root $_ } |
    Where-Object { Test-Path -LiteralPath $_ } |
    ForEach-Object { Get-ChildItem -LiteralPath $_ -Recurse -File } |
    # Tests and development pages are not part of the program.
    Where-Object { $_.FullName -notmatch '\.test\.|\\src\\(test|dev)\\' }
$built = (Get-Item -LiteralPath $exe).LastWriteTime
$newest = $sources | Sort-Object LastWriteTime -Descending | Select-Object -First 1
if ($newest.LastWriteTime -gt $built -and -not $AllowStale) {
    throw ("The release build is older than the sources: built {0:g}, {1} changed {2:g}. " -f
        $built, $newest.Name, $newest.LastWriteTime) +
        'Close RoadPilot and run: npm run tauri -- build --no-bundle'
}
if (Get-Process -Name roadpilot -ErrorAction SilentlyContinue) {
    throw 'RoadPilot is already running. Close it first: the plugin is chosen once, at the start.'
}

$env:ROADPILOT_INPUT = 'semantic'
$env:ROADPILOT_STEERING_TURN_RATE = "$TurnRate"
$env:ROADPILOT_PLUGIN_STATUS = if ($NoStatusQuery) { 'off' } else { 'on' }
Write-Host "ROADPILOT_INPUT=$env:ROADPILOT_INPUT  ROADPILOT_STEERING_TURN_RATE=$env:ROADPILOT_STEERING_TURN_RATE"
Write-Host 'Check the Driving page: "semantic plugin ... Selected by ROADPILOT_INPUT; protocol 3". Live output is off.'
if ($NoStatusQuery) { Write-Host 'Plugin status query without live output: off.' }
Start-Process -FilePath (Resolve-Path -LiteralPath $exe)
