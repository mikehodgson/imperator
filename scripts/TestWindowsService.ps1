param(
    [Parameter(Mandatory)]
    [string] $Bin
)

$ErrorActionPreference = 'Stop'
$binPath = (Resolve-Path -LiteralPath $Bin).Path
$maxctl = Join-Path $binPath 'maxctl.exe'
$maxd = Join-Path $binPath 'maxd.exe'
if (Get-Service -Name 'Maximus' -ErrorAction SilentlyContinue) {
    throw 'A Maximus service already exists; run this test on a clean Windows machine.'
}
$system = Join-Path $env:ProgramData "Maximus Service Test $([guid]::NewGuid().ToString('N'))"
$since = Get-Date
$registered = $false

function Assert-NativeSuccess($operation) {
    if ($LASTEXITCODE -ne 0) { throw "$operation exited with $LASTEXITCODE" }
}

try {
    "temporary $([guid]::NewGuid())" | & $maxctl init $system --non-interactive --password-stdin `
        --telnet '127.0.0.1:0' --rlogin off --ssh off
    Assert-NativeSuccess 'maxctl init'
    & icacls.exe $system /grant '*S-1-5-19:(OI)(CI)M'
    Assert-NativeSuccess 'grant LocalService access'
    & $maxd service install --system $system --grace 1
    Assert-NativeSuccess 'maxd service install'
    $registered = $true

    Start-Service -Name 'Maximus'
    (Get-Service -Name 'Maximus').WaitForStatus('Running', [TimeSpan]::FromSeconds(30))
    Stop-Service -Name 'Maximus'
    (Get-Service -Name 'Maximus').WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
    $messages = (Get-WinEvent -FilterHashtable @{
        LogName = 'Application'; ProviderName = 'Maximus'; StartTime = $since
    }).Message -join "`n"
    if ($messages -notmatch 'Maximus service ready' -or $messages -notmatch 'Maximus service stopped') {
        throw 'Missing service lifecycle messages in the Application log.'
    }

    & $maxd service uninstall
    Assert-NativeSuccess 'maxd service uninstall'
    $registered = $false
    if (Get-Service -Name 'Maximus' -ErrorAction SilentlyContinue) {
        throw 'Uninstall did not remove the service registration.'
    }
    if (!(Test-Path -LiteralPath (Join-Path $system 'max.ctl')) -or
        !(Test-Path -LiteralPath (Join-Path $system 'Maximus.db'))) {
        throw 'Uninstall did not preserve the board.'
    }
    Write-Output "Windows Service verified. Test system retained at $system"
} finally {
    if ($registered) {
        & $maxd service uninstall
        Assert-NativeSuccess 'service cleanup'
    }
}
