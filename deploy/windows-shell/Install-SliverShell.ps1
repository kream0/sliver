<#
.SYNOPSIS
    Provisions Windows Shell Launcher v2 so a dedicated Windows user account boots
    directly into SLIVER (Win32 + DX12 fullscreen) instead of explorer.exe.
#>
param(
    [string]$KioskUserName = "SliverAppliance",
    [string]$SliverBinaryPath = "C:\Program Files\Sliver\sliver.exe"
)

$ErrorActionPreference = "Stop"

Enable-WindowsOptionalFeature -Online -FeatureName Client-DeviceLockdown,Client-EmbeddedShellLauncher -All -NoRestart | Out-Null

$UserAccount = New-Object System.Security.Principal.NTAccount($KioskUserName)
$UserSid = $UserAccount.Translate([System.Security.Principal.SecurityIdentifier]).Value

$NamespaceName = "root\standardcimv2\embedded"
$ShellLauncherClass = [wmiclass]"\\localhost\${NamespaceName}:WESL_UserSetting"

# Action 0 = Restart shell immediately if process exits
$ShellLauncherClass.SetCustomShell($UserSid, "`"$SliverBinaryPath`" boot --kiosk", $null, $null, 0)
$ShellLauncherClass.SetEnabled($true)

Write-Host "SLIVER configured as native DX12 replacement shell for SID $UserSid ($KioskUserName)."
