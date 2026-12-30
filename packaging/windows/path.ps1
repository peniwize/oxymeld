# Add a folder to the variable PATH of the user or of the computer, or remove it:
#   path.ps1 add|remove User|Machine FOLDER
param([string]$action, [string]$scope, [string]$folder)
$ErrorActionPreference = 'Stop'
$name = if ($scope -eq 'Machine') { 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment' } else { 'Environment' }
$hive = if ($scope -eq 'Machine') { [Microsoft.Win32.Registry]::LocalMachine } else { [Microsoft.Win32.Registry]::CurrentUser }
$key = $hive.OpenSubKey($name, $true)
# Variables in it, such as %SystemRoot%, must remain.
$old = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
$folders = @($old.Split(';') | Where-Object { $_ -ne '' -and $_.TrimEnd('\') -ne $folder.TrimEnd('\') })
if ($action -eq 'add') { $folders += $folder }
$new = $folders -join ';'
if ($new -ne $old) {
    $key.SetValue('Path', $new, 'ExpandString')
    # This tells running programs, such as Explorer, about the change.
    [Environment]::SetEnvironmentVariable('OxymeldInstaller', $null, $scope)
}
