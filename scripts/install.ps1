param([string]$Prefix = "$HOME\.ebo", [string]$Build = "target\release")
$ErrorActionPreference = 'Stop'
$items = @{
    "$Build\ebo.exe" = "bin\ebo.exe"
    "$Build\ebo_ffi.dll" = "bin\ebo_ffi.dll"
    "$Build\ebo_ffi.dll.lib" = "lib\ebo_ffi.lib"
    "include\ebo.h" = "include\ebo.h"
}
foreach ($source in $items.Keys) {
    if (!(Test-Path -LiteralPath $source -PathType Leaf)) { throw "Missing $source" }
}
foreach ($source in $items.Keys) {
    $dest = Join-Path $Prefix $items[$source]
    New-Item -ItemType Directory -Path (Split-Path $dest) -Force | Out-Null
    Copy-Item -LiteralPath $source -Destination $dest -Force
}
