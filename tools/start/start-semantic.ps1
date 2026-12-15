<#
Starts the release build of RoadPilot with the semantical input plugin selected.

Why this exists: the plugin is chosen by environment variables that are read once when the
application starts. A shortcut, `npm run desktop` or an already running RoadPilot does not carry
them, and then the generic plugin is used (the Driving page says "by default, ROADPILOT_INPUT is
not set"). This script sets both variables for this one start and nothing else. It sends
nothing to the game and does not enable live output.

    powershell -NoProfile -ExecutionPolicy Bypass -File tools\start\start-semantic.ps1 [-TurnRate 18]
#>
param(
    [ValidateRange(10, 300)][int]$TurnRate = 18
)

$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot '..\..\src-tauri\target\release\roadpilot.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    throw "Release build not found: $exe (build it with: npm run tauri -- build --no-bundle)"
}
if (Get-Process -Name roadpilot -ErrorAction SilentlyContinue) {
    throw 'RoadPilot is already running. Close it first: the plugin is chosen once, at the start.'
}

$env:ROADPILOT_INPUT = 'semantic'
$env:ROADPILOT_STEERING_TURN_RATE = "$TurnRate"
Write-Host "ROADPILOT_INPUT=$env:ROADPILOT_INPUT  ROADPILOT_STEERING_TURN_RATE=$env:ROADPILOT_STEERING_TURN_RATE"
Write-Host 'Check the Driving page: "semantic plugin ... Selected by ROADPILOT_INPUT; protocol 3". Live output is off.'
Start-Process -FilePath (Resolve-Path -LiteralPath $exe)
