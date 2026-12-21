<#
Installs a new GlassFolders over an old one and checks the result, the way the in-app updater does it.
It installs, runs and removes the real app for the current user, so it only runs on a build machine.
#>
param(
    [Parameter(Mandatory)] [string] $OldInstaller,
    [Parameter(Mandatory)] [string] $NewInstaller
)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'This replaces the installed GlassFolders. Run it on GitHub Actions only.' }

$app = "$env:LOCALAPPDATA\Programs\GlassFolders"
$exe = "$app\GlassFolders.exe"
$data = "$env:APPDATA\GlassFolders"
$log = "$env:LOCALAPPDATA\GlassFolders\logs\glassfolders.log"
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$uninstall = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*'

function Check([string] $What, [bool] $Passed) {
    if (-not $Passed) { throw "FAILED: $What" }
    Write-Host "ok: $What"
}

function Wait-Until([scriptblock] $Condition, [int] $Seconds = 60) {
    $end = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $end) {
        if (& $Condition) { return $true }
        Start-Sleep -Milliseconds 250
    }
    return $false
}

function Install([string] $Path, [string[]] $Options) {
    $setup = Start-Process $Path -ArgumentList $Options -PassThru
    # Not -Wait: that also waits for the app the installer starts.
    $null = $setup.Handle
    if (-not $setup.WaitForExit(120000)) { throw "$Path did not finish." }
    Check "$(Split-Path $Path -Leaf) finished without an error" ($setup.ExitCode -eq 0)
}

function Test-Mutex {
    $mutex = $null
    $found = [Threading.Mutex]::TryOpenExisting('Local\GlassFolders.SingleInstance', [ref] $mutex)
    if ($mutex) { $mutex.Dispose() }
    return $found
}

function Get-App { @(Get-Process GlassFolders -ErrorAction SilentlyContinue) }
function Get-Entries {
    @(Get-ItemProperty $uninstall, 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*' -ErrorAction SilentlyContinue |
        Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -like 'GlassFolders*' })
}

$newVersion = [regex]::Match((Split-Path $NewInstaller -Leaf), 'v(\d+\.\d+\.\d+)').Groups[1].Value
$updateOptions = '/SILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/relaunch=1'

Write-Host '--- the old version, in use'
Install $OldInstaller @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
New-Item -ItemType Directory -Force $data | Out-Null
$folders = '{"folders":[{"id":"mine","name":"Kept Folder","items":[{"id":"n1","displayName":"Kept Notepad","targetPath":"C:\\Windows\\System32\\notepad.exe"}]}]}'
[IO.File]::WriteAllText("$data\folders.json", $folders)
Start-Process $exe
Check 'the old version runs' (Wait-Until { Test-Mutex })
Start-Sleep 5
$oldId = (Get-App)[0].Id

Write-Host '--- update'
Install $NewInstaller $updateOptions
Check 'the old version was closed' (-not (Get-Process -Id $oldId -ErrorAction SilentlyContinue))
Check 'the new version was started' (Wait-Until { (Get-App).Count -eq 1 -and (Test-Mutex) })
Check 'it runs from the same place' ((Get-App)[0].Path -eq $exe)
Check "the exe is version $newVersion" ((Get-Item $exe).VersionInfo.ProductVersion -eq $newVersion)
Check 'no files of the old version are left' (-not (Get-ChildItem $app | Where-Object { $_.Name -notmatch '^(GlassFolders\.exe|unins\d+\.(exe|dat|msg))$' }))
Check 'the exe needs no Visual C++ runtime' (-not [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe)).Contains('VCRUNTIME140'))
Get-Entries | ForEach-Object { Write-Host "entry: $($_.PSPath) | $($_.DisplayName) | $($_.DisplayVersion)" }
$entries = @(Get-Entries)
$versions = @($entries | ForEach-Object { [string] $_.DisplayVersion })
Write-Host "entries: $($entries.Count), versions: $($versions -join ', ')"
Check 'it is listed once in Installed apps, with the new version' (($entries.Count -eq 1) -and ($versions[0] -eq $newVersion))
Check 'it still starts with Windows' ((Get-ItemProperty $run).GlassFolders -eq "`"$exe`" --tray")
Check 'it shows the folder made in the old version' (Wait-Until { (Test-Path $log) -and (Select-String -Path $log -SimpleMatch "Created desktop folder tile 'Kept Folder'" -Quiet) })
Check 'the folder file is kept' ((Get-Content "$data\folders.json" -Raw) -match 'Kept Folder' -and (Get-Content "$data\folders.json" -Raw) -match 'Kept Notepad')

Write-Host '--- install again while it runs'
$firstId = (Get-App)[0].Id
Install $NewInstaller $updateOptions
Check 'it was closed and started again' (Wait-Until { (Get-App).Count -eq 1 -and (Get-App)[0].Id -ne $firstId -and (Test-Mutex) })

Write-Host '--- uninstall while it runs'
Start-Process "$app\unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'
Check 'the app is gone' (Wait-Until { -not (Test-Path $exe) -and (Get-App).Count -eq 0 })
Check 'it no longer starts with Windows' (Wait-Until { -not (Get-ItemProperty $run).PSObject.Properties['GlassFolders'] })
Check 'the folders are kept' (Test-Path "$data\folders.json")
Write-Host 'All upgrade checks passed.'
