<#
.SYNOPSIS
    Checks multi-axis-test.ps1 against a fake plugin pipe. No game and no plugin needed.
#>
$ErrorActionPreference = 'Stop'
$script = Join-Path $PSScriptRoot 'multi-axis-test.ps1'
$failures = 0
function Assert-That([bool]$Condition, [string]$What) {
    if ($Condition) { "ok   $What" } else { "FAIL $What"; $script:failures++ }
}

# Records every message and answers status queries with the last command's values. After
# $SilentAfter queries it stops answering once.
function Start-FakePlugin([string]$Name, [int]$SilentAfter = 100000) {
    $log = [System.Collections.ArrayList]::Synchronized((New-Object System.Collections.ArrayList))
    $server = New-Object System.IO.Pipes.NamedPipeServerStream($Name, [System.IO.Pipes.PipeDirection]::InOut, 1,
        [System.IO.Pipes.PipeTransmissionMode]::Message, [System.IO.Pipes.PipeOptions]::Asynchronous)
    $worker = [powershell]::Create()
    [void]$worker.AddScript({
            param($server, $log, $silentAfter)
            $server.WaitForConnection()
            $buffer = New-Object byte[] 64
            $last = New-Object byte[] 20
            $accepted = 0
            $queries = 0
            while (($n = $server.Read($buffer, 0, 64)) -gt 0) {
                $message = [byte[]]$buffer[0..($n - 1)]
                [void]$log.Add($message)
                if ($n -eq 20) { $last = $message; $accepted++; continue }
                $queries++
                if ($queries -eq $silentAfter) { continue }
                $reply = New-Object byte[] 32
                [System.Text.Encoding]::ASCII.GetBytes('RPIA').CopyTo($reply, 0)
                $reply[4] = 1
                $reply[6] = 1
                [System.BitConverter]::GetBytes([uint32]$accepted).CopyTo($reply, 8)
                [System.Array]::Copy($last, 16, $reply, 20, 4)
                [System.Array]::Copy($last, 8, $reply, 24, 8)
                $server.Write($reply, 0, 32)
            }
        }).AddArgument($server).AddArgument($log).AddArgument($SilentAfter)
    $handle = $worker.BeginInvoke()
    return [pscustomobject]@{ Server = $server; Worker = $worker; Handle = $handle; Log = $log }
}

function Stop-FakePlugin($Fake) {
    [void]$Fake.Handle.AsyncWaitHandle.WaitOne(3000)
    $Fake.Server.Dispose()
    $Fake.Worker.Dispose()
}

function Get-Commands($Fake) {
    foreach ($m in @($Fake.Log) | Where-Object { $_.Length -eq 20 }) {
        [pscustomobject]@{
            Header   = [System.Text.Encoding]::ASCII.GetString($m, 0, 4) + $m[4]
            Armed    = $m[6]
            Flags    = $m[7]
            Throttle = [System.BitConverter]::ToSingle($m, 8)
            Brake    = [System.BitConverter]::ToSingle($m, 12)
            Steering = [System.BitConverter]::ToSingle($m, 16)
        }
    }
}

function Test-Released($Command) {
    return $Command.Armed -eq 0 -and $Command.Flags -eq 0 -and $Command.Throttle -eq 0 -and
        $Command.Brake -eq 0 -and $Command.Steering -eq 0
}

'--- full run'
$name = "roadpilot-input-check-$PID-a"
$fake = Start-FakePlugin $name
$failed = $null
try { & $script -PipeName $name -Delay 0 -PhaseSeconds 1 -NeutralSeconds 1 | Out-Null } catch { $failed = $_ }
Stop-FakePlugin $fake
$c = @(Get-Commands $fake)
Assert-That ($null -eq $failed) "the run succeeds $failed"
Assert-That (@($c | Where-Object { $_.Header -ne 'RPIN2' }).Count -eq 0) 'every command is protocol v2'
Assert-That (@($c | Where-Object { $_.Throttle -gt 0 -and $_.Brake -gt 0 }).Count -eq 0) 'never throttle and brake together'
# Collapse the stream into the sequence of distinct commands.
$sequence = @()
foreach ($x in $c) {
    $key = '{0}:{1:0.00}/{2:0.00}/{3:0.00}' -f $x.Armed, $x.Steering, $x.Throttle, $x.Brake
    $key = $key.Replace(',', '.')
    if ($sequence.Count -eq 0 -or $sequence[-1] -ne $key) { $sequence += $key }
}
$n = '1:0.00/0.00/0.00'
$expected = @($n, '1:0.25/0.30/0.00', $n, '1:-0.25/0.30/0.00', $n, '1:0.25/0.00/0.30', $n, '1:-0.25/0.00/0.30', $n,
    '0:0.00/0.00/0.00')
Assert-That (($sequence -join ' ') -eq ($expected -join ' ')) "phase order: $($sequence -join ' ')"
Assert-That (Test-Released $c[-1]) 'ends with a disarm'

'--- plugin stops answering during a throttle phase'
$name = "roadpilot-input-check-$PID-b"
$fake = Start-FakePlugin $name -SilentAfter 5
$failed = $null
try { & $script -PipeName $name -Delay 0 -PhaseSeconds 2 -NeutralSeconds 1 | Out-Null } catch { $failed = $_ }
Stop-FakePlugin $fake
$c = @(Get-Commands $fake)
Assert-That ($null -ne $failed) 'the run fails'
Assert-That (@($c | Where-Object { $_.Throttle -gt 0 }).Count -gt 0) 'throttle had been sent'
Assert-That (Test-Released $c[-1]) 'still ends with a disarm'

'--- interrupted like Ctrl+C during a throttle phase'
$name = "roadpilot-input-check-$PID-c"
$fake = Start-FakePlugin $name
$run = [powershell]::Create()
[void]$run.AddCommand($script).AddParameter('PipeName', $name).AddParameter('Delay', 0).AddParameter('PhaseSeconds', 10).AddParameter('NeutralSeconds', 1)
[void]$run.BeginInvoke()
$deadline = (Get-Date).AddSeconds(10)
while ((Get-Date) -lt $deadline -and @(Get-Commands $fake | Where-Object { $_.Throttle -gt 0 }).Count -eq 0) {
    Start-Sleep -Milliseconds 100
}
$run.Stop()
$run.Dispose()
Stop-FakePlugin $fake
$c = @(Get-Commands $fake)
Assert-That (@($c | Where-Object { $_.Throttle -gt 0 }).Count -gt 0) 'was interrupted while throttle was sent'
Assert-That (Test-Released $c[-1]) 'still ends with a disarm'

if ($failures) { throw "$failures check(s) failed" }
'all checks passed'
