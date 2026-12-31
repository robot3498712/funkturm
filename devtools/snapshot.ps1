$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $env:FUNKTURM_SNAPSHOT = 'devtools/local/unicode.png'
    $tracks = 0..6 | ForEach-Object { "devtools/local/$_.flac" }
    cargo run -p funkturm --features png -- @tracks
    if ($LASTEXITCODE) { throw 'Snapshot failed' }
} finally {
    Remove-Item Env:FUNKTURM_SNAPSHOT -ErrorAction SilentlyContinue
    Pop-Location
}
