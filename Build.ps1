$ErrorActionPreference = 'Stop'
$base = "$env:LOCALAPPDATA\Temp\opencode\rust"
$tool = "$base\rustup\toolchains\stable-x86_64-pc-windows-gnu"
if (!(Get-Command cargo -ErrorAction SilentlyContinue) -and (Test-Path "$tool\bin\cargo.exe")) {
    $env:CARGO_HOME = "$base\cargo"
    $env:PATH = "$tool\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained;$tool\bin;$env:PATH"
}
$flags = @('-C', 'target-feature=+crt-static', "--remap-path-prefix=$env:USERPROFILE=/user",
    "--remap-path-prefix=$PSScriptRoot=/ComfyTray")
if ($env:CARGO_HOME) { $flags += "--remap-path-prefix=$env:CARGO_HOME=/cargo" }
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
$manifest = "$PSScriptRoot\native\Cargo.toml"
$env:CARGO_TARGET_DIR = "$env:TEMP\ComfyTray-build"
$app = "$env:CARGO_TARGET_DIR\x86_64-pc-windows-gnu\release\ComfyTray.exe"
# Public checkouts do not include the optional Ryzen module.
$hasSensor = Test-Path -LiteralPath "$PSScriptRoot\native\resources\AMDFamily17.bin" -PathType Leaf
if ($args.Count) {
    $features = @()
    if ($hasSensor -and $args[0] -in 'test','build','check' -and
        ($args -notcontains '--bin' -or $args -contains 'ComfyTraySensor')) {
        $features = @('--features', 'ryzen-sensor')
    }
    & cargo $args[0] --manifest-path $manifest --locked --release --target x86_64-pc-windows-gnu @features @($args | Select-Object -Skip 1)
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    if ($args[0] -eq 'build' -and (Test-Path -LiteralPath $app) -and
        ($args -notcontains '--bin' -or $args -contains 'ComfyTray')) {
        & "$PSScriptRoot\native\Set-Icon.ps1" -Path $app
    }
} else {
    $bins = @('ComfyTray')
    if ($hasSensor) { $bins += 'ComfyTraySensor' }
    $binArgs = foreach ($bin in $bins) { '--bin'; $bin }
    if ($hasSensor) { $binArgs += '--features','ryzen-sensor' }
    & cargo build --manifest-path $manifest --locked --release --target x86_64-pc-windows-gnu @binArgs
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    & "$PSScriptRoot\native\Set-Icon.ps1" -Path $app
    foreach ($bin in $bins) {
        Copy-Item -LiteralPath "$env:CARGO_TARGET_DIR\x86_64-pc-windows-gnu\release\$bin.exe" -Destination $PSScriptRoot -Force
    }
}
exit $LASTEXITCODE
