param([switch]$Test, [switch]$BuildOnly)
$ErrorActionPreference = 'Stop'
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $PSScriptRoot
try {
    $cargo = if (Get-Command cargo.exe -ErrorAction SilentlyContinue) {
        (Get-Command cargo.exe).Source
    } else { Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe' }
    # Cargo's encoded flags replace the target flags in .cargo/config.toml.
    $flags = @('-C', 'target-feature=+crt-static')
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    $prefixes = @($env:USERPROFILE, $cargoHome, $env:RUSTUP_HOME, $PSScriptRoot)
    foreach ($prefix in $prefixes) {
        if ($prefix) { $flags += "--remap-path-prefix=$prefix=." }
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    $triple = 'x86_64-pc-windows-msvc'
    $options = @('--release', '--locked', '--target', $triple, '--target-dir', 'target\share', '--message-format', 'short')
    if ($Test) {
        & $cargo test @options
        if ($LASTEXITCODE) { throw 'Tests failed' }
    }
    & $cargo build @options
    if ($LASTEXITCODE) { throw 'Build failed' }
    if ($BuildOnly) { return }
    $exe = "target\share\$triple\release\app-presence.exe"
    $bytes = [IO.File]::ReadAllBytes((Resolve-Path $exe).Path)
    $ascii = [Text.Encoding]::ASCII.GetString($bytes)
    $wide = [Text.Encoding]::Unicode.GetString($bytes)
    foreach ($prefix in $prefixes + @('\.cargo\registry\', 'ap-stack-test-', 'ap-heart-test-', 'AppPresenceIsolatedCheck_', '\Users\')) {
        if (!$prefix) { continue }
        $utf8 = [Text.Encoding]::ASCII.GetString([Text.Encoding]::UTF8.GetBytes($prefix))
        if ($ascii.IndexOf($utf8, [StringComparison]::OrdinalIgnoreCase) -ge 0 -or
            $wide.IndexOf($prefix, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
            throw 'Build path or test endpoint found in the executable'
        }
    }
    if (!$ascii.Contains('https://discord.com/developers/applications?new_application=true') -or
        !$ascii.Contains('AppPresence') -or !$ascii.Contains('HeartImagePath')) {
        throw 'Missing release features'
    }
    New-Item -ItemType Directory -Force dist | Out-Null
    Copy-Item $exe 'dist\AppPresence.exe' -Force
    $hash = (Get-FileHash 'dist\AppPresence.exe' -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  AppPresence.exe" | Set-Content 'AppPresence.exe.sha256' -Encoding ASCII
    Write-Output "AppPresence.exe SHA-256: $hash"
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    Pop-Location
}
