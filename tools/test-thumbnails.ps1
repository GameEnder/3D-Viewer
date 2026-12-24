param(
    [Parameter(ParameterSetName='Direct')]
    [string]$Dll = "$PSScriptRoot\..\target\debug\viewer_thumbnail.dll",
    [Parameter(Mandatory,ParameterSetName='Offline')]
    [string]$Msi
)
$ErrorActionPreference = 'Stop'
if (![Environment]::Is64BitProcess) { throw 'Use x64 PowerShell' }
if ($Msi) {
    # OpenDatabase mode 0 is read-only. Never start an install session.
    $installer = New-Object -ComObject WindowsInstaller.Installer
    $db = $installer.OpenDatabase((Resolve-Path $Msi).Path, 0)
    function Rows($table, $columns) {
        $query = 'SELECT `' + ($columns -join '`,`') + '` FROM `' + $table + '`'
        $view = $db.OpenView($query)
        $view.Execute()
        while ($record = $view.Fetch()) {
            $row = @{}
            for ($i=0; $i -lt $columns.Count; $i++) {
                $row[$columns[$i]] = $record.StringData($i+1)
            }
            [pscustomobject]$row
        }
        $view.Close()
    }
    function Require($ok,$message) { if (!$ok) { throw $message } }
    $cls = '{3F510E75-87DB-45ED-98D3-A4001B9D6C43}'
    $iid = '{E357FCCD-A995-4576-B01F-234630154E96}'
    $reg = Rows Registry @('Root','Key','Name','Value','Component_')
    $file = Rows File @('File','FileName','Component_') | Where-Object FileName -like '*viewer_thumbnail.dll'
    Require $file 'Missing thumbnail handler DLL'
    $server = $reg | Where-Object { $_.Root -eq '2' -and $_.Key -eq "Software\Classes\CLSID\$cls\InprocServer32" }
    Require ($server.Value -contains "[#$($file.File)]") 'Missing InprocServer32'
    Require ($server | Where-Object { $_.Name -eq 'ThreadingModel' -and $_.Value -eq 'Apartment' }) 'Threading model'
    Require (!($reg | Where-Object Name -eq DisableProcessIsolation)) 'Isolation disabled'
    $components = Rows Component @('Component','Attributes','Condition')
    # Forced repair may have redirected a write before the competitor left.
    # Cleanup must not depend on an extension's current owner or condition.
    $private = 'Software\3DViewer.Rust\Preserved'
    $cleanup = $reg | Where-Object {
        $_.Root -eq '2' -and $_.Key -eq $private -and $_.Name -eq '-' -and !$_.Value
    }
    Require ($cleanup -and $cleanup.Component_ -eq $file.Component_) 'Missing unconditional private repair cleanup'
    $owner = $components | Where-Object Component -eq $cleanup.Component_
    Require ($owner -and !$owner.Condition -and ($owner.Attributes -band 256) -and !($owner.Attributes -band 16)) 'Cleanup component must be unconditional x64 and removable'
    $searches = Rows RegLocator @('Root','Key','Name','Type','Signature_')
    $properties = Rows AppSearch @('Property','Signature_')
    $actions = Rows CustomAction @('Action','Type','Source','Target')
    $sequence = Rows InstallExecuteSequence @('Action','Condition','Sequence')
    function Order($action) { [int]($sequence | Where-Object Action -eq $action).Sequence }
    Require ((Order RemoveExistingProducts) -gt 0) 'Missing major upgrade'
    $upgrades = Rows Upgrade @('UpgradeCode','VersionMin','VersionMax','Attributes')
    foreach ($previous in '0.1.0','0.1.1') {
        Require ($upgrades | Where-Object {
            $_.UpgradeCode -eq '{BA523D5F-0C43-41E4-9984-CCDC42D490DF}' -and
            !($_.Attributes -band 2) -and # exclude detection-only rows
            (!$_.VersionMin -or [version]$_.VersionMin -lt [version]$previous) -and
            $_.VersionMax -and [version]$_.VersionMax -gt [version]$previous
        }) "Missing upgrade from $previous"
    }
    foreach ($ext in 'glb','gltf','obj','stl','ply','3mf','fbx','nif','ma') {
        $key = "Software\Classes\.$ext\ShellEx\$iid"
        $search = $searches | Where-Object { $_.Root -eq '2' -and $_.Key -eq $key -and !$_.Name -and $_.Type -eq '18' }
        $prop = ($properties | Where-Object Signature_ -eq $search.Signature_).Property
        Require $prop "Missing x64 default-value search for $ext"
        $entry = $reg | Where-Object { $_.Root -eq '2' -and $_.Value -eq $cls -and !$_.Name -and $_.Key -like "*\.$ext\ShellEx\$iid" }
        $component = $components | Where-Object Component -eq $entry.Component_
        Require (($component.Attributes -band 256) -and $component.Condition -eq "NOT $prop OR $prop ~= `"$cls`"") "Vacancy or upgrade ownership for $ext"
        $guard = $actions | Where-Object { $_.Type -eq '51' -and $_.Source -and $entry.Key.Contains("[$($_.Source)]") }
        $step = $sequence | Where-Object Action -eq $guard.Action
        Require ($step.Condition -eq "$prop AND NOT ($prop ~= `"$cls`")") "Missing replacement guard for $ext"
        Require ((Order AppSearch) -lt (Order $guard.Action) -and (Order $guard.Action) -lt (Order CostFinalize)) "Guard order for $ext"
        Require ($entry.Key.Replace("[$($guard.Source)]",'') -eq $key -and "Software\$($guard.Target)" -eq "$private\") "Guard path for $ext"
    }
    'PASS: offline MSI upgrade, provider, isolation, nine conditional x64 handlers, uninstall guards and private cleanup'
    return
}
$Dll = (Resolve-Path $Dll).Path
# Invoke the exports and vtables directly. Avoid COM registration and RCW lifetimes.
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.IO;
using System.Text;
public static class ThumbnailSmoke {
    [DllImport("advapi32",CharSet=CharSet.Unicode)] static extern int RegLoadAppKey(string file,out IntPtr key,uint access,uint options,uint reserved);
    [DllImport("advapi32")] static extern int RegOverridePredefKey(IntPtr predefined,IntPtr key);
    [DllImport("advapi32",CharSet=CharSet.Unicode)] static extern int RegSetKeyValue(IntPtr key,string subkey,string name,uint type,ref int data,uint size);
    [DllImport("advapi32")] static extern int RegCloseKey(IntPtr key);
    static void Preference(IntPtr hive,int enabled) {
        Check(RegSetKeyValue(hive,@"Software\3DViewer.Rust","ThumbnailsEnabled",4,ref enabled,4)==0,"private preference");
    }
    [DllImport("kernel32", CharSet=CharSet.Unicode)] static extern IntPtr LoadLibrary(string path);
    [DllImport("kernel32", ExactSpelling=true)] static extern IntPtr GetProcAddress(IntPtr module,string name);
    [DllImport("kernel32")] static extern bool FreeLibrary(IntPtr module);
    [DllImport("shlwapi",CharSet=CharSet.Unicode)] static extern int SHCreateStreamOnFileEx(string path,uint mode,uint attr,bool create,IntPtr template,out IntPtr stream);
    [DllImport("shlwapi")] static extern IntPtr SHCreateMemStream(byte[] bytes,uint size);
    [DllImport("gdi32")] static extern bool DeleteObject(IntPtr bitmap);
    [DllImport("gdi32")] static extern IntPtr CreateCompatibleDC(IntPtr source);
    [DllImport("gdi32")] static extern bool DeleteDC(IntPtr dc);
    [DllImport("gdi32")] static extern IntPtr SelectObject(IntPtr dc,IntPtr bitmap);
    [DllImport("gdi32")] static extern uint GetPixel(IntPtr dc,int x,int y);
    [DllImport("gdi32")] static extern int GetObjectW(IntPtr bitmap,int size,IntPtr result);
    delegate int GetClass(ref Guid cls,ref Guid iid,out IntPtr result);
    delegate int Unload();
    delegate int Query(IntPtr self,ref Guid iid,out IntPtr result);
    delegate int Create(IntPtr self,IntPtr outer,ref Guid iid,out IntPtr result);
    delegate int Lock(IntPtr self,int value);
    delegate int Init(IntPtr self,IntPtr stream,uint mode);
    delegate int Thumb(IntPtr self,uint size,out IntPtr bitmap,out int alpha);
    static T Fn<T>(IntPtr p) { return (T)(object)Marshal.GetDelegateForFunctionPointer(p,typeof(T)); }
    static T Slot<T>(IntPtr p,int n) { return Fn<T>(Marshal.ReadIntPtr(Marshal.ReadIntPtr(p),n*IntPtr.Size)); }
    static void Check(bool ok,string message) { if(!ok) throw new Exception(message); }
    static void WriteGlb(string path) {
        string json = "{\"asset\":{\"version\":\"2.0\"},\"buffers\":[{\"byteLength\":36}],\"bufferViews\":[{\"buffer\":0,\"byteLength\":36}],\"accessors\":[{\"bufferView\":0,\"componentType\":5126,\"count\":3,\"type\":\"VEC3\",\"min\":[0,0,0],\"max\":[1,1,0]}],\"meshes\":[{\"primitives\":[{\"attributes\":{\"POSITION\":0}}]}],\"nodes\":[{\"mesh\":0}],\"scenes\":[{\"nodes\":[0]}],\"scene\":0}";
        while(json.Length%4!=0) json+=" ";
        using(var w=new BinaryWriter(File.Create(path))) {
            w.Write(0x46546C67); w.Write(2); w.Write(28+json.Length+36);
            w.Write(json.Length);w.Write(0x4E4F534A);w.Write(Encoding.ASCII.GetBytes(json));
            w.Write(36);w.Write(0x004E4942);
            foreach(float f in new float[]{0,0,0,1,0,0,0,1,0}) w.Write(f);
        }
    }
    public static void Run(string dll,string path) {
        // Only this process sees the temporary application hive as HKCU.
        // Write via its explicit handle, never through a predefined key.
        IntPtr hive, hkcu=new IntPtr(unchecked((int)0x80000001));
        Check(RegLoadAppKey(path+".hive",out hive,0x2001F,1,0)==0,"private hive");
        try {
            Check(RegOverridePredefKey(hkcu,hive)==0,"redirect HKCU");
            try { Test(dll,path,hive); }
            finally { Check(RegOverridePredefKey(hkcu,IntPtr.Zero)==0,"restore HKCU"); }
        } finally { RegCloseKey(hive); }
    }
    static void Test(string dll,string path,IntPtr hive) {
        WriteGlb(path);
        IntPtr module=LoadLibrary(dll);
        Check(module!=IntPtr.Zero,"LoadLibrary");
        var get=Fn<GetClass>(GetProcAddress(module,"DllGetClassObject"));
        var unload=Fn<Unload>(GetProcAddress(module,"DllCanUnloadNow"));
        Guid cls=new Guid("3F510E75-87DB-45ED-98D3-A4001B9D6C43"),
             factory=new Guid("00000001-0000-0000-C000-000000000046"),
             init=new Guid("B824B49D-22AC-4161-AC8A-9916E8FA3F7F"),
             thumb=new Guid("E357FCCD-A995-4576-B01F-234630154E96");
        IntPtr f=IntPtr.Zero,i=IntPtr.Zero,t=IntPtr.Zero,s=IntPtr.Zero,b=IntPtr.Zero;
        IntPtr info=Marshal.AllocHGlobal(104);
        try {
            Check(unload()==0 && get(ref factory,ref factory,out f)<0 && f==IntPtr.Zero,"unknown CLSID");
            Marshal.ThrowExceptionForHR(get(ref cls,ref factory,out f));
            Check(unload()==1,"factory lifetime");
            var server=Slot<Lock>(f,4);
            Marshal.ThrowExceptionForHR(server(f,1));
            Marshal.Release(f);f=IntPtr.Zero;
            Check(unload()==1,"server lock");
            Marshal.ThrowExceptionForHR(get(ref cls,ref factory,out f));
            Marshal.ThrowExceptionForHR(Slot<Lock>(f,4)(f,0));
            Marshal.ThrowExceptionForHR(Slot<Create>(f,3)(f,IntPtr.Zero,ref init,out i));
            Marshal.Release(f);f=IntPtr.Zero;
            Check(unload()==1,"provider lifetime");
            Marshal.ThrowExceptionForHR(Slot<Query>(i,0)(i,ref thumb,out t));
            var render=Slot<Thumb>(t,3);
            int alpha;
            Check(render(t,128,out b,out alpha)<0 && b==IntPtr.Zero,"before Initialize");
            Marshal.ThrowExceptionForHR(SHCreateStreamOnFileEx(path,0x20,0,false,IntPtr.Zero,out s));
            var initialize=Slot<Init>(i,3);
            Preference(hive,0);
            Check(initialize(i,s,0)==unchecked((int)0x80004005),"disabled Initialize");
            Preference(hive,1);
            Marshal.ThrowExceptionForHR(initialize(i,s,0));
            Preference(hive,0);
            Check(render(t,128,out b,out alpha)<0 && b==IntPtr.Zero,"disabled after Initialize");
            Preference(hive,1);
            Check(initialize(i,s,0)<0,"double initialization");
            Marshal.Release(s);s=IntPtr.Zero;
            Marshal.Release(i);i=IntPtr.Zero;
            Check(render(t,0,out b,out alpha)<0 && b==IntPtr.Zero,"zero size");
            Marshal.ThrowExceptionForHR(render(t,128,out b,out alpha));
            Check(alpha==2 && GetObjectW(b,104,info)==104,"WTSAT_ARGB / DIBSECTION");
            // GetObject reports the absolute height even for a top-down DIB.
            Check(Marshal.ReadInt32(info,36)==128 && Math.Abs(Marshal.ReadInt32(info,40))==128 && Marshal.ReadInt16(info,46)==32,"128x128 BGRA");
            IntPtr pixels=Marshal.ReadIntPtr(info,24);
            int visible=0;
            IntPtr dc=CreateCompatibleDC(IntPtr.Zero);
            IntPtr old=SelectObject(dc,b);
            try {
                for(int k=0;k<128*128;k++) {
                    bool opaque=Marshal.ReadByte(pixels,k*4+3)>0;
                    if(opaque) visible++;
                    // Compare GDI's top-left addressing against the memory row order.
                    Check((GetPixel(dc,k%128,k/128)!=0)==opaque,"top-down orientation");
                }
            } finally { SelectObject(dc,old);DeleteDC(dc); }
            Check(visible>0 && visible<128*128,"alpha coverage");
            Check(DeleteObject(b),"bitmap ownership");b=IntPtr.Zero;
            Marshal.Release(t);t=IntPtr.Zero;
            Marshal.ThrowExceptionForHR(get(ref cls,ref factory,out f));
            foreach(bool corrupt in new[]{false,true}) {
                Marshal.ThrowExceptionForHR(Slot<Create>(f,3)(f,IntPtr.Zero,ref init,out i));
                Marshal.ThrowExceptionForHR(Slot<Query>(i,0)(i,ref thumb,out t));
                var data=corrupt ? Encoding.ASCII.GetBytes("glTFbroken") : File.ReadAllBytes(path);
                s=SHCreateMemStream(data,(uint)data.Length);
                Marshal.ThrowExceptionForHR(Slot<Init>(i,3)(i,s,0));
                Marshal.Release(s);s=IntPtr.Zero;
                int hr=Slot<Thumb>(t,3)(t,1024,out b,out alpha);
                if(corrupt) Check(hr<0 && b==IntPtr.Zero && alpha==0,"corrupt stream fallback");
                else {
                    Marshal.ThrowExceptionForHR(hr);
                    Check(GetObjectW(b,104,info)==104 && Marshal.ReadInt32(info,36)==512,"unnamed stream and size cap");
                    Check(DeleteObject(b),"bitmap ownership");b=IntPtr.Zero;
                }
                Marshal.Release(i);i=IntPtr.Zero;
                Marshal.Release(t);t=IntPtr.Zero;
            }
        } finally {
            Marshal.FreeHGlobal(info);
            if(b!=IntPtr.Zero) DeleteObject(b);
            foreach(var p in new[]{s,t,i,f}) if(p!=IntPtr.Zero) Marshal.Release(p);
            Check(unload()==0,"final unload");
            FreeLibrary(module);
        }
    }
}
'@
$dir = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ("thumbnail-" + [guid]::NewGuid()))
$path = Join-Path $dir.FullName "model.glb"
try {
    [ThumbnailSmoke]::Run($Dll,$path)
    'PASS: private-hive opt-out, both DLL exports, COM lifetimes, GLB file stream, 128x128 top-down WTSAT_ARGB DIB, unnamed stream, 512 cap and corrupt input'
} finally { Remove-Item -LiteralPath $dir.FullName -Recurse -Force }
