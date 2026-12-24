# Compiles TbtWake.c into a 32-bit PEI module (PE32) with the Visual Studio C++ build tools.
# Usage: pwsh -File build.ps1 <output folder>
param([Parameter(Mandatory)][string]$Out)
$cl = Get-ChildItem 'C:\Program Files*\Microsoft Visual Studio\*\*\VC\Tools\MSVC\*\bin\Hostx64\x86\cl.exe' | Select-Object -Last 1
if (-not $cl) { throw 'cl.exe (x86 target) not found: install the Visual Studio C++ build tools' }
$link = Join-Path $cl.DirectoryName 'link.exe'
$src = Join-Path $PSScriptRoot 'TbtWake.c'
$null = New-Item -ItemType Directory -Force $Out
& $cl /nologo /c /O1 /Oi- /GS- /W4 /WX /Gs1000000 /arch:IA32 /Zl /Gy /X "/Fo$Out\TbtWake.obj" $src
if ($LASTEXITCODE) { exit 1 }
& $link /nologo /nodefaultlib /machine:x86 /dll /driver /subsystem:efi_boot_service_driver /entry:Entry /base:0 /align:32 /filealign:32 `
  /safeseh:no /opt:ref /opt:icf /merge:.rdata=.data /ignore:4108,4254 /brepro "/out:$Out\TbtWake.pe" "$Out\TbtWake.obj"
exit $LASTEXITCODE
