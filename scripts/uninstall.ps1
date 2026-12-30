<#
.SYNOPSIS
  Removes what install.ps1 made, for the current user.
.DESCRIPTION
  Quits Dock Hub, removes its logon task, its Start menu shortcut and %LOCALAPPDATA%\rusty-dock-hub (the program and the web
  views' data, so the Google and WhatsApp sign-ins go with it). -PurgeData also deletes %APPDATA%\rusty-dock-hub, where
  earlier versions kept files. -WhatIf shows what it would do.
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [switch]$PurgeData
)
$ErrorActionPreference = 'Stop'

$task = 'Rusty Dock Hub instant start'
$dir = Join-Path $env:LOCALAPPDATA 'rusty-dock-hub'
$exe = Join-Path $dir 'rusty-dock-hub.exe'
$link = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Rusty Dock Hub.lnk'
$data = Join-Path $env:APPDATA 'rusty-dock-hub'

$running = @(Get-Process -Name 'rusty-dock-hub' -ErrorAction SilentlyContinue)
if ($running.Count -gt 0 -and $PSCmdlet.ShouldProcess('rusty-dock-hub', 'Quit the running copy')) {
    # (a copy that was not installed has the same single instance, and can be told by its own file)
    $program = if (Test-Path -LiteralPath $exe) { $exe } else { $running[0].Path }
    Start-Process -FilePath $program -ArgumentList '--quit' -Wait
    $running | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
    if (Get-Process -Name 'rusty-dock-hub' -ErrorAction SilentlyContinue) {
        throw 'Dock Hub is still running. Quit it from the right-click menu of its capsule, then run this again.'
    }
}

if ((Get-ScheduledTask -TaskName $task -ErrorAction SilentlyContinue) -and $PSCmdlet.ShouldProcess($task, 'Remove the logon task')) {
    Unregister-ScheduledTask -TaskName $task -Confirm:$false
}

if ((Test-Path -LiteralPath $link) -and $PSCmdlet.ShouldProcess($link, 'Remove the Start menu shortcut')) {
    Remove-Item -LiteralPath $link -Force
}

# (the name the program's notifications are shown under)
$toasts = 'HKCU:\Software\Classes\AppUserModelId\RustyDockHub'
if ((Test-Path -LiteralPath $toasts) -and $PSCmdlet.ShouldProcess($toasts, 'Remove the notification name')) {
    Remove-Item -LiteralPath $toasts -Recurse -Force
}

$folders = @($dir)
if ($PurgeData) { $folders += $data }
foreach ($folder in $folders) {
    if ((Test-Path -LiteralPath $folder) -and $PSCmdlet.ShouldProcess($folder, 'Delete the folder')) {
        # (the web view's processes hold their files for a moment after the program has gone)
        for ($try = 1; ; $try++) {
            try {
                Remove-Item -LiteralPath $folder -Recurse -Force
                break
            } catch {
                if ($try -ge 10) { throw }
                Start-Sleep -Milliseconds 500
            }
        }
    }
}

if (-not $WhatIfPreference) { Write-Host 'Dock Hub is uninstalled.' }
