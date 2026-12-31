# Builds the release and packs it: dist/Funkturm-<version>-windows.zip
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    # Statically linked C runtime: runs on a fresh Windows without extra downloads.
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    cargo build --profile dist -p funkturm
    if ($LASTEXITCODE) { throw 'The build failed' }
    $version = (Select-String -Path crates/app/Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
    New-Item -ItemType Directory -Force dist | Out-Null
    $zip = "dist/Funkturm-$version-windows.zip"
    # The heading font is inside the program and wants its licence along.
    Copy-Item crates/app/assets/fonts/OFL.txt 'target/dist/LICENSE Fraunces.txt'
    Compress-Archive -Force -DestinationPath $zip -Path target/dist/funkturm.exe, README.md, LICENSE, 'target/dist/LICENSE Fraunces.txt'
    Get-Item $zip | Select-Object FullName, Length
} finally {
    Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
    Pop-Location
}
