<#
.SYNOPSIS
    Moves one axis of the RoadPilot input plugin, to bind it in ATS or ETS2 and to check it.

.DESCRIPTION
    Writes protocol v2 messages (RoadPilot-SDK, docs/PROTOCOL.md) every 30 ms. It bypasses all
    of RoadPilot's safety checks: use it only with the truck standing and the parking brake on.
    Close RoadPilot first; the plugin accepts one client. Ends with a disarm.

    Steering alternates by default: 2 s left, then 2 s right. -Direction holds one side or
    neutral instead, so that each can be checked on its own.

    With a plugin that answers status queries, the script shows what the plugin accepted and
    what it handed to the game, and fails if that did not happen. An older plugin only
    receives; the script says so and cannot confirm delivery.

    The game reads the plugin only after RoadPilot Input is selected as a controller, and the
    truck reacts only to a bound axis. No script can do either. The game may not read the
    plugin while it is paused or in the background.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File send-axis.ps1 -Axis steering

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File send-axis.ps1 -Axis steering -Direction Right -Seconds 8
#>
param(
    [Parameter(Mandatory)][ValidateSet('steering', 'throttle', 'brake')][string]$Axis,
    [ValidateRange(3, 60)][int]$Seconds = 20,
    [ValidateRange(0.1, 1.0)][double]$Amount = 0.5,
    # Steering only.
    [ValidateSet('Both', 'Left', 'Right', 'Neutral')][string]$Direction = 'Both',
    # Time to switch to the game before the axis moves.
    [ValidateRange(0, 30)][int]$Delay = 5,
    # Only for trying the script against the SDK's test host.
    [string]$PipeName = 'roadpilot-input-v1'
)

$ErrorActionPreference = 'Stop'
if ($Axis -ne 'steering' -and $Direction -ne 'Both') { throw '-Direction applies to -Axis steering only.' }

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

function Open-Pipe([System.IO.Pipes.PipeDirection]$Direction) {
    $client = New-Object System.IO.Pipes.NamedPipeClientStream('.', $PipeName, $Direction,
        [System.IO.Pipes.PipeOptions]::Asynchronous)
    try { $client.Connect(3000) } catch { $client.Dispose(); throw }
    return $client
}

# The reason a connection failed, as far as it can be told without guessing.
function Get-ConnectFailure($ErrorRecord) {
    $error_ = $ErrorRecord.Exception
    while ($error_.InnerException) { $error_ = $error_.InnerException }
    $exists = @([System.IO.Directory]::GetFiles('\\.\pipe\')) -contains "\\.\pipe\$PipeName"
    $hint = if ($exists) {
        'The pipe exists, so the plugin is loaded. It accepts one client: close RoadPilot and other ' +
        'send-axis windows (an elevated one too).'
    } else {
        'The pipe does not exist: the game is not running, or roadpilot-input.dll is not loaded ' +
        '(look for [roadpilot-input] in game.log.txt and accept the SDK activation prompt).'
    }
    return "Cannot connect to \\.\pipe\$PipeName ($($error_.GetType().Name): $($error_.Message)) $hint"
}

# Asks the plugin for its status. $null if no complete reply arrives within a second.
function Get-PluginStatus($Client) {
    $query = [byte[]](0x52, 0x50, 0x49, 0x51, 1, 0, 0, 0)  # 'RPIQ', version 1
    $Client.Write($query, 0, $query.Length)
    $reply = New-Object byte[] 32
    $read = $Client.ReadAsync($reply, 0, $reply.Length)
    if (-not $read.Wait(1000) -or $read.Result -ne 32) { return $null }
    if ([System.Text.Encoding]::ASCII.GetString($reply, 0, 4) -ne 'RPIA') { return $null }
    return [pscustomobject]@{
        GamePolling = [bool]($reply[6] -band 1)
        Armed       = [bool]($reply[6] -band 2)
        Accepted    = [System.BitConverter]::ToUInt32($reply, 8)
        Rejected    = [System.BitConverter]::ToUInt32($reply, 12)
        Steering    = [System.BitConverter]::ToSingle($reply, 20)
        Throttle    = [System.BitConverter]::ToSingle($reply, 24)
        Brake       = [System.BitConverter]::ToSingle($reply, 28)
    }
}

$acknowledged = $true
try {
    try {
        $pipe = Open-Pipe ([System.IO.Pipes.PipeDirection]::InOut)
    } catch [System.UnauthorizedAccessException] {
        # A plugin without status replies creates the pipe inbound only.
        $acknowledged = $false
        $pipe = Open-Pipe ([System.IO.Pipes.PipeDirection]::Out)
    }
} catch {
    throw (Get-ConnectFailure $_)
}

$delivered = 0.0
$mostLeft = 0.0
$mostRight = 0.0
$polled = $false
$status = $null
try {
    if ($acknowledged) {
        $status = Get-PluginStatus $pipe
        if (-not $status) { throw 'Connected, but the plugin did not answer the status query.' }
        Write-Host 'Connected. The plugin answered.'
    } else {
        Write-Warning ('Connected to an older plugin without status replies: delivery cannot be confirmed. ' +
            'Build and install the current roadpilot-input.dll, then restart the game.')
    }
    Write-Host "Switch to the game. $Axis$(if ($Axis -eq 'steering') { " ($Direction)" }) starts moving in $Delay s, for $Seconds s. Ctrl+C stops."
    Start-Sleep -Seconds $Delay
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $count = 0
    while ($clock.Elapsed.TotalSeconds -lt $Seconds) {
        # Two seconds one way (steering: left, positive), two seconds the other.
        $wave = [math]::Sin($clock.Elapsed.TotalSeconds * [math]::PI / 2)
        $steering = 0.0; $throttle = 0.0; $brake = 0.0
        switch ($Axis) {
            'steering' {
                $steering = switch ($Direction) {
                    'Both' { $Amount * $wave }
                    'Left' { $Amount }
                    'Right' { - $Amount }
                    'Neutral' { 0.0 }
                }
            }
            'throttle' { $throttle = $Amount * [math]::Abs($wave) }
            'brake' { $brake = $Amount * [math]::Abs($wave) }
        }
        $message = New-Message $true $throttle $brake $steering
        $pipe.Write($message, 0, $message.Length)
        $count++
        if ($acknowledged -and $count % 5 -eq 0) {
            $status = Get-PluginStatus $pipe
            if (-not $status) { throw 'The plugin stopped answering; stopping.' }
            if ($status.GamePolling) {
                $polled = $true
                $value = switch ($Axis) {
                    'steering' { $status.Steering }
                    'throttle' { $status.Throttle }
                    'brake' { $status.Brake }
                }
                $delivered = [math]::Max($delivered, [math]::Abs($value))
                if ($Axis -eq 'steering') {
                    $mostLeft = [math]::Max($mostLeft, [double]$value)
                    $mostRight = [math]::Max($mostRight, - [double]$value)
                }
            }
        }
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

if ($acknowledged) {
    Write-Host ('Plugin accepted {0} messages, rejected {1}. Largest {2} handed to the game: {3:0.00}.' -f
        $status.Accepted, $status.Rejected, $Axis, $delivered)
    if ($status.Accepted -eq 0) { throw 'The plugin accepted no command.' }
    if (-not $polled) {
        throw ('The game never asked the device for input while the script ran. Select RoadPilot Input ' +
            'as a controller in the controls options, click into the game window and run again. If ' +
            'it still happens, restart the game.')
    }
    if ($Axis -eq 'steering') {
        Write-Host ('Handed to the game: left up to {0:0.00}, right up to {1:0.00}.' -f $mostLeft, $mostRight)
    }
    if ($delivered -eq 0 -and $Direction -ne 'Neutral') { throw "The plugin handed no $Axis to the game." }
    Write-Host ("The values reached the game's input interface. If nothing moved, the $Axis axis is not " +
        'bound: Options > Controls, assign it while this script runs.')
}
