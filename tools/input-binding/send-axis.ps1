<#
.SYNOPSIS
    Moves one axis of the RoadPilot input plugin, to bind it in ATS or ETS2 and to check it.

.DESCRIPTION
    Writes protocol v2 messages (RoadPilot-SDK, docs/PROTOCOL.md) every 30 ms. It bypasses all
    of RoadPilot's safety checks: use it only with the truck standing and the parking brake on.
    Close RoadPilot first; the plugin accepts one client. Ends with a disarm.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File send-axis.ps1 -Axis steering
#>
param(
    [Parameter(Mandatory)][ValidateSet('steering', 'throttle', 'brake')][string]$Axis,
    [ValidateRange(3, 60)][int]$Seconds = 20,
    [ValidateRange(0.1, 1.0)][double]$Amount = 0.5,
    # Time to switch to the game before the axis moves.
    [ValidateRange(0, 30)][int]$Delay = 5
)

$ErrorActionPreference = 'Stop'

function New-Message([bool]$Enabled, [double]$Throttle, [double]$Brake, [double]$Steering) {
    $stream = New-Object System.IO.MemoryStream
    $writer = New-Object System.IO.BinaryWriter($stream)
    $writer.Write([System.Text.Encoding]::ASCII.GetBytes('RPIN'))
    $writer.Write([uint16]2)
    $writer.Write([byte]($(if ($Enabled) { 1 } else { 0 })))
    $writer.Write([byte]($(if ($Enabled -and $Axis -eq 'steering') { 1 } else { 0 })))
    $writer.Write([single]$Throttle)
    $writer.Write([single]$Brake)
    $writer.Write([single]$Steering)
    $writer.Flush()
    return , $stream.ToArray()
}

$pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', 'roadpilot-input-v1', [System.IO.Pipes.PipeDirection]::Out)
try {
    $pipe.Connect(3000)
} catch {
    throw 'The input plugin does not answer. Is the game running with roadpilot-input.dll, and RoadPilot closed?'
}

try {
    Write-Host "Switch to the game. $Axis starts moving in $Delay s, for $Seconds s. Ctrl+C stops."
    Start-Sleep -Seconds $Delay
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    while ($clock.Elapsed.TotalSeconds -lt $Seconds) {
        # Two seconds one way, two seconds back.
        $wave = [math]::Sin($clock.Elapsed.TotalSeconds * [math]::PI / 2)
        $steering = 0.0; $throttle = 0.0; $brake = 0.0
        switch ($Axis) {
            'steering' { $steering = $Amount * $wave }
            'throttle' { $throttle = $Amount * [math]::Abs($wave) }
            'brake' { $brake = $Amount * [math]::Abs($wave) }
        }
        $message = New-Message $true $throttle $brake $steering
        $pipe.Write($message, 0, $message.Length)
        Start-Sleep -Milliseconds 30
    }
} finally {
    if ($pipe.IsConnected) {
        $message = New-Message $false 0 0 0
        $pipe.Write($message, 0, $message.Length)
    }
    $pipe.Dispose()
    Write-Host 'Released.'
}
