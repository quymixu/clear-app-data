$ErrorActionPreference = 'Stop'
$flags = $env:CARGO_ENCODED_RUSTFLAGS
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
Push-Location -LiteralPath $PSScriptRoot
try {
    $sysroot = rustc --print sysroot
    if ($LASTEXITCODE -or !$sysroot) { throw 'Unable to locate the Rust toolchain' }
    $env:CARGO_ENCODED_RUSTFLAGS = @(
        '-C', 'target-feature=+crt-static',
        "--remap-path-prefix=$sysroot=rust",
        "--remap-path-prefix=$cargoHome\registry\src=crates",
        "--remap-path-prefix=$PSScriptRoot=."
    ) -join [char]31
    cargo build --release --locked --bin clear-app-data
    if ($LASTEXITCODE) { throw 'Cargo build failed' }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $binary = Join-Path $target 'release\clear-app-data.exe'
    Copy-Item -LiteralPath $binary -Destination (Join-Path $target 'release\Clear App Data.exe') -Force
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $flags
    Pop-Location
}
