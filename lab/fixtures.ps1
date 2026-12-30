# Build known open-source gain examples only. Run from Windows PowerShell 7.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $revision = '27ca28391b57a61bad4bb5099288a7bf9247350d'
    $source = 'target/fixture-clack'
    if (!(Test-Path -LiteralPath $source)) {
        git clone --no-checkout https://github.com/prokopyl/clack.git $source
        git -C $source checkout --detach $revision
    }
    if ((git -C $source rev-parse HEAD) -ne $revision -or (git -C $source status --porcelain)) {
        throw 'Expected a clean checkout of the pinned Clack example.'
    }
    cargo build --manifest-path "$source/Cargo.toml" --release -p clack-plugin-gain
    $metadata = cargo metadata --manifest-path lab/Cargo.toml --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
    $vst = $metadata.packages | Where-Object { $_.name -eq 'vst3' -and $_.version -eq '0.3.0' }
    if (!$vst) { throw 'The pinned vst3 example is missing.' }
    cargo build --release --example gain --manifest-path $vst.manifest_path --target-dir target/fixtures
    Copy-Item -LiteralPath "$source/target/release/clack_plugin_gain.dll" -Destination target/gain.clap
    Copy-Item -LiteralPath target/fixtures/release/examples/gain.dll -Destination target/gain.vst3
    Get-FileHash -LiteralPath target/gain.clap, target/gain.vst3
} finally {
    Pop-Location
}
