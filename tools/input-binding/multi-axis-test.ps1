<#
.SYNOPSIS
    Integration test: steering together with one pedal, through one input plugin connection.

.DESCRIPTION
    Runs fixed phases on a standing truck and writes protocol v2 messages (RoadPilot-SDK,
    docs/PROTOCOL.md) every 30 ms:

      SteerThrottle: neutral, left + throttle, neutral, right + throttle, neutral
      SteerBrake:    neutral, left + brake,    neutral, right + brake,    neutral

    Throttle and brake are never sent together. The run always ends with a disarm, which puts
    all axes to zero: after the last phase, on an error and on Ctrl+C. If this process is
    killed, the plugin releases the axes by itself (disconnect and timeouts).

    It bypasses all of RoadPilot's safety checks. Before starting: truck standing, engine
    running, gearbox in neutral, parking brake on. Close RoadPilot; the plugin accepts one
    client. It needs a plugin that answers status queries.

    The script shows what it sends and what the plugin handed to the game. It cannot see the
    truck: watch the wheel, the tachometer and the pedal indication yourself.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File multi-axis-test.ps1 -Phases SteerThrottle

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File multi-axis-test.ps1 -SteeringAmount 0.2 -PhaseSeconds 4
#>
param(
    [ValidateSet('SteerThrottle', 'SteerBrake')][string[]]$Phases = @('SteerThrottle', 'SteerBrake'),
    [ValidateRange(0.05, 0.5)][double]$SteeringAmount = 0.25,
    [ValidateRange(0.05, 0.5)][double]$ThrottleAmount = 0.3,
    [ValidateRange(0.05, 0.5)][double]$BrakeAmount = 0.3,
    # Length of a phase with input, and of each neutral phase.
    [ValidateRange(1, 10)][double]$PhaseSeconds = 3,
    [ValidateRange(1, 10)][double]$NeutralSeconds = 2,
    # Time to switch to the game before anything is sent.
    [ValidateRange(0, 30)][int]$Delay = 10,
    # Only for trying the script against a test host.
    [string]$PipeName = 'roadpilot-input-v1'
)

$ErrorActionPreference = 'Stop'

# Protocol v2: 'RPIN', version, enabled, flags (bit 0 = steering), throttle, brake, steering.
# Positive steering is left. A disarm carries only zeros.
function New-Message([bool]$Armed, [double]$Steering, [double]$Throttle, [double]$Brake) {
    if ($Throttle -gt 0 -and $Brake -gt 0) { throw 'Refusing to send throttle and brake together.' }
    $message = New-Object byte[] 20
    [System.Text.Encoding]::ASCII.GetBytes('RPIN').CopyTo($message, 0)
    $message[4] = 2
    if ($Armed) {
        $message[6] = 1
        $message[7] = 1
        [System.BitConverter]::GetBytes([single]$Throttle).CopyTo($message, 8)
        [System.BitConverter]::GetBytes([single]$Brake).CopyTo($message, 12)
        [System.BitConverter]::GetBytes([single]$Steering).CopyTo($message, 16)
    }
    return , $message
}

# Asks the plugin what it received and what it handed to the game.
function Get-PluginStatus {
    $query = [byte[]](0x52, 0x50, 0x49, 0x51, 1, 0, 0, 0)  # 'RPIQ', version 1
    $pipe.Write($query, 0, $query.Length)
    $reply = New-Object byte[] 32
    $read = $pipe.ReadAsync($reply, 0, $reply.Length)
    if (-not $read.Wait(1000) -or $read.Result -ne 32 -or
        [System.Text.Encoding]::ASCII.GetString($reply, 0, 4) -ne 'RPIA') {
        throw 'The plugin did not answer the status query.'
    }
    return [pscustomobject]@{
        GamePolling = [bool]($reply[6] -band 1)
        Accepted    = [System.BitConverter]::ToUInt32($reply, 8)
        Rejected    = [System.BitConverter]::ToUInt32($reply, 12)
        Steering    = [System.BitConverter]::ToSingle($reply, 20)
        Throttle    = [System.BitConverter]::ToSingle($reply, 24)
        Brake       = [System.BitConverter]::ToSingle($reply, 28)
    }
}

function Format-Axes($Steering, $Throttle, $Brake) {
    return 'steering {0,6:0.00}  throttle {1,4:0.00}  brake {2,4:0.00}' -f $Steering, $Throttle, $Brake
}

function New-Phase([string]$Name, [double]$Seconds, [double]$Steering = 0, [double]$Throttle = 0, [double]$Brake = 0) {
    return [pscustomobject]@{
        Name = $Name; Seconds = $Seconds; Steering = $Steering; Throttle = $Throttle; Brake = $Brake
    }
}

$plan = @(New-Phase 'neutral' $NeutralSeconds)
# Steering with throttle always runs before steering with brake.
foreach ($pedal in @('SteerThrottle', 'SteerBrake') | Where-Object { $Phases -contains $_ }) {
    $throttle = if ($pedal -eq 'SteerThrottle') { $ThrottleAmount } else { 0 }
    $brake = if ($pedal -eq 'SteerBrake') { $BrakeAmount } else { 0 }
    $with = if ($pedal -eq 'SteerThrottle') { 'throttle' } else { 'brake' }
    foreach ($side in @('left', 'right')) {
        $steering = if ($side -eq 'left') { $SteeringAmount } else { - $SteeringAmount }
        $plan += New-Phase "$side + $with" $PhaseSeconds $steering $throttle $brake
        $plan += New-Phase 'neutral' $NeutralSeconds
    }
}

$pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', $PipeName,
    [System.IO.Pipes.PipeDirection]::InOut, [System.IO.Pipes.PipeOptions]::Asynchronous)
try {
    $pipe.Connect(3000)
} catch {
    $pipe.Dispose()
    throw ("Cannot connect to \\.\pipe\$PipeName. Is the game running with the current " +
        "roadpilot-input.dll, and RoadPilot and other test scripts closed? ($($_.Exception.Message))")
}

$results = @()
$status = $null
try {
    $status = Get-PluginStatus
    Write-Host 'Connected. Truck standing, engine running, neutral gear, parking brake on?'
    Write-Host "Switch to the game. The test starts in $Delay s. Ctrl+C stops and releases all axes."
    Start-Sleep -Seconds $Delay

    foreach ($phase in $plan) {
        Write-Host ('{0,-16} sending  {1}' -f $phase.Name, (Format-Axes $phase.Steering $phase.Throttle $phase.Brake))
        $clock = [System.Diagnostics.Stopwatch]::StartNew()
        $lastQuery = 0.0
        $polled = $false
        while ($clock.Elapsed.TotalSeconds -lt $phase.Seconds) {
            $message = New-Message $true $phase.Steering $phase.Throttle $phase.Brake
            $pipe.Write($message, 0, $message.Length)
            # Half a second in, the plugin's steering rate limit has been passed.
            if ($clock.Elapsed.TotalSeconds -ge 0.5 -and $clock.Elapsed.TotalSeconds - $lastQuery -ge 0.25) {
                $lastQuery = $clock.Elapsed.TotalSeconds
                $status = Get-PluginStatus
                if ($status.Rejected -gt 0) { throw 'The plugin rejected a message; stopping.' }
                if ($status.GamePolling) { $polled = $true; $handed = $status }
            }
            Start-Sleep -Milliseconds 30
        }
        if (-not $polled) { throw 'The game did not ask the device for input. Click into the game and run again.' }
        $ok = [math]::Abs($handed.Steering - $phase.Steering) -lt 0.01 -and
            [math]::Abs($handed.Throttle - $phase.Throttle) -lt 0.01 -and
            [math]::Abs($handed.Brake - $phase.Brake) -lt 0.01
        Write-Host ('{0,-16} handed   {1}  accepted {2}  rejected {3}' -f '',
            (Format-Axes $handed.Steering $handed.Throttle $handed.Brake), $handed.Accepted, $handed.Rejected)
        $results += [pscustomobject]@{ Phase = $phase.Name; AsSent = $ok }
    }
} finally {
    # Runs after the last phase, on errors and on Ctrl+C.
    try {
        $message = New-Message $false 0 0 0
        $pipe.Write($message, 0, $message.Length)
        Start-Sleep -Milliseconds 200
        $status = Get-PluginStatus
        Write-Host ('Released.        handed   {0}  accepted {1}  rejected {2}' -f
            (Format-Axes $status.Steering $status.Throttle $status.Brake), $status.Accepted, $status.Rejected)
        if (-not $status.GamePolling) {
            Write-Warning 'The game is not asking for input, so these values are from its last frame.'
        }
    } catch {
        Write-Warning "Could not confirm the release ($($_.Exception.Message)). Closing the connection releases all axes."
    } finally {
        $pipe.Dispose()
    }
}

$wrong = @($results | Where-Object { -not $_.AsSent })
if ($wrong.Count -gt 0) { throw "The plugin did not hand over the sent values in: $($wrong.Phase -join ', ')" }
Write-Host "All $($results.Count) phases reached the game's input interface as sent. Confirm in the game what moved."
