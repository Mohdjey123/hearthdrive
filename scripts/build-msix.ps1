# Builds the package for the Microsoft Store: dist/store/HearthDrive_<version>_x64.msix
#
#   pwsh scripts/build-msix.ps1            for the Store
#   pwsh scripts/build-msix.ps1 -Test      with a made-up identity, to try here
#   pwsh scripts/build-msix.ps1 -SkipBuild packs what is already in target/release
#
# The Store signs the package itself, so it is not signed here. Who the app
# belongs to comes from apps/desktop/store/identity.json; its values are in
# Partner Center, on the app's "Product identity" page.
#
# Needs the Windows SDK (makeappx, makepri), and the app's usual build tools.
param([switch]$Test, [switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$root = Split-Path $PSScriptRoot
Set-Location $root
$store = Join-Path $root 'apps/desktop/store'

$id = Get-Content "$store/identity.json" -Raw | ConvertFrom-Json
if ($Test) {
    $id.name = 'HearthDrive.Test'
    $id.publisher = 'CN=HearthDrive Test'
    $id.publisherDisplayName = 'HearthDrive Test'
    $id.displayName = 'HearthDrive (test)'
}
if (-not ($id.name -and $id.publisher -and $id.publisherDisplayName)) {
    throw 'Fill in apps/desktop/store/identity.json from Partner Center (Product identity) first, or use -Test.'
}

# The Store refuses versions that start with 0 and keeps the fourth number
# for itself: 0.1.24 becomes 1.1.24.0, and 1.0.0 will become 2.0.0.0.
$version = (Get-Content 'apps/desktop/src-tauri/tauri.conf.json' -Raw | ConvertFrom-Json).version
$major, $minor, $patch = $version.Split('.') | ForEach-Object { [int]$_ }
$packageVersion = "$($major + 1).$minor.$patch.0"

$kits = 'C:\Program Files (x86)\Windows Kits\10\bin'
$sdk = Get-ChildItem $kits -Directory -Filter '10.*' |
    Where-Object { Test-Path "$($_.FullName)\x64\makeappx.exe" } |
    Sort-Object { [version]$_.Name } | Select-Object -Last 1
if (-not $sdk) { throw 'The Windows SDK was not found (makeappx.exe).' }
$makeappx = "$($sdk.FullName)\x64\makeappx.exe"
$makepri = "$($sdk.FullName)\x64\makepri.exe"

if (-not $SkipBuild) {
    # Keeps this computer's user name, which is in the paths of the compiled
    # sources, out of the programs. (Encoded, so that paths may have spaces.)
    $env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$HOME=home"
    cargo build -p nexus-core --release
    npm run tauri -w '@nexus/desktop' -- build --no-bundle
}

Write-Host "== Package $packageVersion"
$out = Join-Path $root 'dist/store'
$layout = Join-Path $out 'layout'
if (Test-Path $layout) { Remove-Item $layout -Recurse -Force }
New-Item -ItemType Directory -Force $layout | Out-Null
Copy-Item 'target/release/nexus-desktop.exe', 'target/release/nexus-service.exe' $layout
Copy-Item 'apps/desktop/dist' "$layout/ui" -Recurse
Copy-Item "$store/Assets" "$layout/Assets" -Recurse
Copy-Item 'LICENSE' $layout

$manifest = Get-Content "$store/AppxManifest.xml" -Raw
$values = @{
    '{NAME}' = $id.name; '{PUBLISHER}' = $id.publisher; '{VERSION}' = $packageVersion
    '{PUBLISHER_DISPLAY_NAME}' = $id.publisherDisplayName; '{DISPLAY_NAME}' = $id.displayName
}
foreach ($key in $values.Keys) {
    $manifest = $manifest.Replace($key, [System.Security.SecurityElement]::Escape($values[$key]))
}
Set-Content "$layout/AppxManifest.xml" $manifest -Encoding utf8NoBOM

# The index that lets Windows pick the right size of each icon.
$config = Join-Path $out 'priconfig.xml'
& $makepri createconfig /cf $config /dq en-US /o | Out-Null
# One index for all sizes: splitting it up is for app bundles.
[xml]$pri = Get-Content $config -Raw
$packaging = $pri.SelectSingleNode('/resources/packaging')
if ($packaging) { [void]$pri.DocumentElement.RemoveChild($packaging) }
$pri.Save($config)
& $makepri new /pr $layout /cf $config /mn "$layout/AppxManifest.xml" /of "$layout/resources.pri" /o | Out-Null

$suffix = if ($Test) { '_test' } else { '' }
$package = Join-Path $out "HearthDrive_${version}_x64$suffix.msix"
& $makeappx pack /d $layout /p $package /o | Out-Null
Write-Host "Done: $package ($([math]::Round((Get-Item $package).Length / 1MB, 1)) MB)"
