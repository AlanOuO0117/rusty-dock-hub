<#
.SYNOPSIS
  Installs Dock Hub for the current user and starts it at every sign-in. No administrator rights are needed.
.DESCRIPTION
  Copies the release build to %LOCALAPPDATA%\rusty-dock-hub, adds a Start menu shortcut, and registers a logon task without a
  delay. Running it again updates the installed copy. -WhatIf shows what it would do.
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [string]$Source,
    # Do not start the program after installing it.
    [switch]$NoStart
)
$ErrorActionPreference = 'Stop'
# (not a default of the parameter: Windows PowerShell 5.1 has no $PSScriptRoot there)
if (-not $Source) { $Source = Join-Path $PSScriptRoot '..\target\release\rusty-dock-hub.exe' }

$task = 'Rusty Dock Hub instant start'
$dir = Join-Path $env:LOCALAPPDATA 'rusty-dock-hub'
$exe = Join-Path $dir 'rusty-dock-hub.exe'
$link = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Rusty Dock Hub.lnk'

if (-not (Test-Path -LiteralPath $Source -PathType Leaf)) {
    throw "There is no release build at $Source. Run 'cargo build --release' first."
}
$Source = (Resolve-Path -LiteralPath $Source).Path

# End a running copy, so that the file can be replaced.
$running = @(Get-Process -Name 'rusty-dock-hub' -ErrorAction SilentlyContinue)
if ($running.Count -gt 0 -and $PSCmdlet.ShouldProcess('rusty-dock-hub', 'Quit the running copy')) {
    Start-Process -FilePath $Source -ArgumentList '--quit' -Wait
    $running | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
    if (Get-Process -Name 'rusty-dock-hub' -ErrorAction SilentlyContinue) {
        throw 'Dock Hub is still running. Quit it from the right-click menu of its capsule, then run this again.'
    }
}

if ($PSCmdlet.ShouldProcess($exe, 'Copy the program')) {
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    Copy-Item -LiteralPath $Source -Destination $exe -Force
}

if ($PSCmdlet.ShouldProcess($link, 'Create the Start menu shortcut')) {
    New-Item -ItemType Directory -Force -Path (Split-Path $link) | Out-Null
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
    $shortcut.TargetPath = $exe
    $shortcut.WorkingDirectory = $dir
    $shortcut.Description = 'Calendar and WhatsApp beside the RustyFiles Dock'
    $shortcut.Save()
}

if ($PSCmdlet.ShouldProcess($task, 'Register the logon task')) {
    $user = "$env:USERDOMAIN\$env:USERNAME"
    $action = New-ScheduledTaskAction -Execute $exe -WorkingDirectory $dir
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
    $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Limited
    # (priority 4 is that of a program the user starts; a task's default, 7, starts it behind everything else)
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -Priority 4 -MultipleInstances IgnoreNew
    Register-ScheduledTask -TaskName $task -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Description 'Starts Dock Hub when you sign in, without a delay.' -Force | Out-Null
}

# (through the task, so that it does not belong to this console)
if (-not $NoStart -and $PSCmdlet.ShouldProcess($task, 'Start Dock Hub now')) {
    Start-ScheduledTask -TaskName $task
}

if (-not $WhatIfPreference) { Write-Host "Dock Hub is installed in $dir and starts when you sign in." }
