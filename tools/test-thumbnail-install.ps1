# Run ONLY in a fresh, disposable x64 Windows VM, elevated, with no Viewer installed.
# Example: .\test-thumbnail-install.ps1 -DisposableVM -Msi C:\new.msi -Previous C:\old.msi
# Add -PreviousHasProvider for a previous MSI that already ships this provider.
# Leaves test fixtures and seeded registrations behind. Discard the VM afterwards.
param(
    [Parameter(Mandatory)][string]$Msi,
    [string]$Previous,
    [switch]$PreviousHasProvider,
    [switch]$DisposableVM
)
$ErrorActionPreference = 'Stop'
if ($PreviousHasProvider -and !$Previous) { throw '-PreviousHasProvider requires -Previous' }
if (!$DisposableVM -or ![Environment]::Is64BitProcess -or
    !([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrator')) {
    throw 'Requires -DisposableVM in elevated x64 PowerShell on a disposable VM.'
}
if ((Read-Host 'This modifies machine registrations. Type DISCARD VM to confirm') -cne 'DISCARD VM') { throw 'Cancelled' }
$Msi = (Resolve-Path $Msi).Path
if ($Previous) { $Previous = (Resolve-Path $Previous).Path }
& "$PSScriptRoot\test-thumbnails.ps1" -Msi $Msi
$cls = '{3F510E75-87DB-45ED-98D3-A4001B9D6C43}'
$classes = 'HKEY_LOCAL_MACHINE\Software\Classes'
$private = 'HKEY_LOCAL_MACHINE\Software\3DViewer.Rust\Preserved'
$server = "$classes\CLSID\$cls\InprocServer32"
$pref = 'HKEY_CURRENT_USER\Software\3DViewer.Rust'
$extensions = 'glb','gltf','obj','stl','ply','3mf','fbx','nif','ma'
function Slot($ext) { "$classes\.$ext\ShellEx\{E357FCCD-A995-4576-B01F-234630154E96}" }
function Value($path,$name='') { [Microsoft.Win32.Registry]::GetValue($path,$name,$null) }
function Require($ok,$message) { if (!$ok) { throw $message } }
function Package($verb,$path) {
    $p = Start-Process msiexec.exe -ArgumentList "$verb `"$path`" /qn /norestart" -Wait -PassThru
    Require ($p.ExitCode -eq 0) "msiexec $verb returned $($p.ExitCode)"
}
function Associations {
    foreach ($ext in $extensions) {
        Value "$classes\.$ext"
        Value "HKEY_CURRENT_USER\Software\Classes\.$ext"
        Value "HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.$ext\UserChoice" ProgId
    }
    Value "$classes\Fixture.Model\shell\open\command"
}
function Inspect($state,$expect) {
    $folder = New-Item -ItemType Directory -Path "$env:TEMP\preview-$state-$(New-Guid)"
    $name = New-Guid
    "v 0 0 0`nv 1 0 0`nv 0 1 0`nv 0 0 1`nf 1 3 2`nf 1 2 4`nf 2 3 4`nf 3 1 4" |
        Set-Content "$folder\$name.obj" -Encoding ascii
    'invalid' | Set-Content "$folder\corrupt.obj" -Encoding ascii
    Start-Process explorer.exe -ArgumentList "`"$folder`""
    Require ((Read-Host "With Viewer closed, Large icons: $expect for $name and icon for corrupt.obj? Type YES") -ceq 'YES') "Explorer $state"
}
Require (!(Value $server) -and $null -eq (Value $pref ThumbnailsEnabled)) 'Use a fresh profile'
Require (!(Test-Path "Registry::$private")) 'Private repair namespace already exists'
$vacant = 'obj','ma','nif','ply'
if ($PreviousHasProvider) { $vacant += 'fbx' }
foreach ($ext in $vacant) {
    Require (!(Value (Slot $ext)) -and !(Value ((Slot $ext).Replace($classes,'HKEY_CLASSES_ROOT')))) "Need vacant .$ext"
}
Require (!(Value "$classes\.obj")) 'Need vacant .obj default'
[Microsoft.Win32.Registry]::SetValue("$classes\.obj",'','Fixture.Model')
[Microsoft.Win32.Registry]::SetValue("$classes\Fixture.Model\shell\open\command",'','"notepad.exe" "%1"')
[Microsoft.Win32.Registry]::SetValue((Slot ma),'',(New-Guid).ToString('B'))
$before = @{}
foreach ($ext in $extensions) { $before[$ext] = Value (Slot $ext) }
$defaults = @(Associations) | ConvertTo-Json
if ($Previous) {
    $installer = New-Object -ComObject WindowsInstaller.Installer
    $db = $installer.OpenDatabase($Previous,0)
    $view = $db.OpenView("SELECT ``Value`` FROM ``Property`` WHERE ``Property`` = 'ProductCode'")
    $view.Execute()
    $oldProduct = $view.Fetch().StringData(1)
    $view.Close()
    Package /i $Previous
    Require ($installer.ProductState($oldProduct) -eq 5) 'Previous product was not installed'
    if ($PreviousHasProvider) {
        Require ((Value $server) -and (Value (Slot obj)) -eq $cls -and (Value (Slot fbx)) -eq $cls) 'Previous provider must own OBJ and FBX'
        Require ((Value (Slot ma)) -eq $before.ma) 'Previous provider replaced competitor'
        $before.fbx = (New-Guid).ToString('B')
        [Microsoft.Win32.Registry]::SetValue((Slot fbx),'',$before.fbx)
    } else {
        Require (!(Value $server)) 'Unexpected provider in previous MSI'
    }
}
Package /i $Msi
try {
    if ($Previous) { Require ($installer.ProductState($oldProduct) -ne 5) 'Old product survived upgrade' }
    if ($PreviousHasProvider) {
        Require ((Value (Slot obj)) -eq $cls) 'Upgrade lost retained OBJ handler'
        Require ((Value (Slot fbx)) -eq $before.fbx) 'Upgrade clobbered FBX replacement'
    }
    $dll = Value $server
    Require ($dll -and (Test-Path -LiteralPath $dll)) 'Missing provider'
    foreach ($ext in $extensions) {
        $expected = if ($before[$ext]) { $before[$ext] } else { $cls }
        Require ((Value (Slot $ext)) -eq $expected) "Installed .$ext"
    }
    Require ((@(Associations) | ConvertTo-Json) -eq $defaults) 'Install changed defaults'
    Inspect enabled preview
    foreach ($enabled in 0,1) {
        $state = if ($enabled) { 'on' } else { 'off' }
        Start-Process (Join-Path (Split-Path $dll) viewer.exe)
        Read-Host "Edit > Preferences: turn previews $state, close Viewer, press Enter"
        Require ((Value $pref ThumbnailsEnabled) -is [int] -and (Value $pref ThumbnailsEnabled) -eq $enabled) 'Preference DWORD'
        Require ((@(Associations) | ConvertTo-Json) -eq $defaults) 'Toggle changed defaults'
        Require ((Value (Slot ma)) -eq $before.ma) 'Toggle replaced competitor'
        if ($enabled) { Inspect reenabled preview } else { Inspect disabled icon }
    }
    $replacement = (New-Guid).ToString('B')
    [Microsoft.Win32.Registry]::SetValue((Slot nif),'',$replacement)
    $transient = (New-Guid).ToString('B')
    [Microsoft.Win32.Registry]::SetValue((Slot ply),'',$transient)
    Package /famus $Msi
    Require ((Value (Slot nif)) -eq $replacement) 'Repair replaced competitor'
    Require ((Value (Slot ply)) -eq $transient) 'Repair replaced transient competitor'
    $shadow = (Slot ply).Replace($classes,"$private\Classes")
    # Some maintenance paths skip the component. Still exercise stale data
    # from an earlier forced repair before the transient provider disappears.
    if (!(Value $shadow)) {
        Write-Warning 'Repair skipped shadow write; seeding equivalent private fixture'
        [Microsoft.Win32.Registry]::SetValue($shadow,'',$cls)
    }
    Require ((Value $shadow) -eq $cls) 'Missing private repair fixture'
    $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey((Slot ply).Substring('HKEY_LOCAL_MACHINE\'.Length),$true)
    try { $key.DeleteValue('') } finally { $key.Dispose() }
    Require (!(Value (Slot ply))) 'Transient competitor still present'
} finally {
    Package /x $Msi
}
Require (!(Value $server)) 'Provider left registered'
Require (!(Test-Path "Registry::$private")) 'Private repair entries survived uninstall'
foreach ($ext in $extensions) {
    $expected = if ($ext -eq 'nif') { $replacement } else { $before[$ext] }
    $after = Value (Slot $ext)
    Require ($after -eq $expected) "Cleanup .$ext"
}
Require ((@(Associations) | ConvertTo-Json) -eq $defaults) 'Removal changed defaults'
'PASS: registration, preferences, Explorer, repair and cleanup. Discard VM now.'
