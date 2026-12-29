param(
    [Parameter(Mandatory)]
    [string] $Bin
)

$ErrorActionPreference = 'Stop'
$binPath = (Resolve-Path -LiteralPath $Bin).Path
$impctl = Join-Path $binPath 'impctl.exe'
$impd = Join-Path $binPath 'impd.exe'
if (Get-Service -Name 'Imperator' -ErrorAction SilentlyContinue) {
    throw 'An Imperator service already exists; run this test on a clean Windows machine.'
}
$system = Join-Path $env:ProgramData "Imperator Service Test $([guid]::NewGuid().ToString('N'))"
$since = Get-Date
$registered = $false

function Assert-NativeSuccess($operation) {
    if ($LASTEXITCODE -ne 0) { throw "$operation exited with $LASTEXITCODE" }
}

try {
    "temporary $([guid]::NewGuid())" | & $impctl init $system --non-interactive --password-stdin `
        --telnet '127.0.0.1:0' --rlogin off --ssh off
    Assert-NativeSuccess 'impctl init'
    & icacls.exe $system /grant '*S-1-5-19:(OI)(CI)M'
    Assert-NativeSuccess 'grant LocalService access'
    & $impd service install --system $system --grace 1
    Assert-NativeSuccess 'impd service install'
    $registered = $true

    Start-Service -Name 'Imperator'
    (Get-Service -Name 'Imperator').WaitForStatus('Running', [TimeSpan]::FromSeconds(30))
    & $impctl --system $system status
    Assert-NativeSuccess 'connect to the service admin pipe from elevated PowerShell'
    & $impctl --system $system nodes
    Assert-NativeSuccess 'reconnect to the service admin pipe'
    Stop-Service -Name 'Imperator'
    (Get-Service -Name 'Imperator').WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
    $messages = (Get-WinEvent -FilterHashtable @{
        LogName = 'Application'; ProviderName = 'Imperator'; StartTime = $since
    }).Message -join "`n"
    if ($messages -notmatch 'Imperator service ready' -or $messages -notmatch 'Imperator service stopped') {
        throw 'Missing service lifecycle messages in the Application log.'
    }

    & $impd service uninstall
    Assert-NativeSuccess 'impd service uninstall'
    $registered = $false
    if (Get-Service -Name 'Imperator' -ErrorAction SilentlyContinue) {
        throw 'Uninstall did not remove the service registration.'
    }
    if (!(Test-Path -LiteralPath (Join-Path $system 'max.ctl')) -or
        !(Test-Path -LiteralPath (Join-Path $system 'Imperator.db'))) {
        throw 'Uninstall did not preserve the board.'
    }
    Write-Output "Windows Service verified. Test system retained at $system"
} catch {
    $failure = $_
    & sc.exe queryex Imperator
    Get-WinEvent -FilterHashtable @{
        LogName = 'Application'; ProviderName = 'Imperator'; StartTime = $since
    } -ErrorAction SilentlyContinue | Format-List TimeCreated, LevelDisplayName, Message | Out-String | Write-Output
    throw $failure
} finally {
    if ($registered) {
        & $impd service uninstall
        Assert-NativeSuccess 'service cleanup'
    }
}
