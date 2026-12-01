# Builds minuto.exe and copies it next to this script. Close Minuto first.
# The remap keeps your user folder out of the exe (Rust stores source paths in it).
$ErrorActionPreference = 'Stop'
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix$([char]0x1f)$env:USERPROFILE=~"
cargo build --release --manifest-path "$PSScriptRoot\Cargo.toml" --target-dir "$PSScriptRoot\target"
$built = $LASTEXITCODE
Remove-Item Env:CARGO_ENCODED_RUSTFLAGS
if ($built -ne 0) { exit $built }
Copy-Item "$PSScriptRoot\target\release\minuto.exe" "$PSScriptRoot\minuto.exe"
