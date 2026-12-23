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
if ($args.Count) {
    & cargo $args[0] --manifest-path $manifest --locked --release --target x86_64-pc-windows-gnu @($args | Select-Object -Skip 1)
} else {
    $bins = @('ComfyTray')
    if (Test-Path -LiteralPath "$PSScriptRoot\native\resources\AMDFamily17.bin") {
        $bins += 'ComfyTraySensor'
    }
    $binArgs = foreach ($bin in $bins) { '--bin'; $bin }
    & cargo build --manifest-path $manifest --locked --release --target x86_64-pc-windows-gnu @binArgs
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    foreach ($bin in $bins) {
        Copy-Item -LiteralPath "$env:CARGO_TARGET_DIR\x86_64-pc-windows-gnu\release\$bin.exe" -Destination $PSScriptRoot -Force
    }
}
exit $LASTEXITCODE
