# Builds the program in release mode and installs it into dist\ – that folder is the installed program: the exe,
# dist\program.json, and dist\data\ with your settings (never touched by a build). Works while the program is running: the
# running exe is put aside (see below) and the new one starts next time.
#
# Requirement: Rust (https://rustup.rs). Nothing pops up; the first build takes a few minutes.
#
# For release.ps1: -Into <folder> installs there instead of into dist\, and -ForRelease stops if the exe holds the path of
# your user folder, and so your Windows name – without it that is only a warning.
#
# The same file in every program's repo: what differs, it reads from Cargo.toml.
param([string]$Into = 'dist', [switch]$ForRelease)
$ErrorActionPreference = 'Stop'
if ($PSScriptRoot) { Set-Location $PSScriptRoot }

$cargo = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
$package = $cargo.packages[0].name
$exe = $cargo.packages[0].metadata.toolbox.exe
$release = Join-Path $cargo.target_directory 'release'

# The exe names the source file of every possible panic, and the libraries lie in the user folder (.cargo\registry): the
# compiler writes ~ instead, or everybody who gets the exe could read your Windows name in it. With --config, which adds to
# a .cargo\config.toml; the single quotes make it a TOML text in which a backslash is just a backslash.
$remap = @()
if ($env:USERPROFILE -and -not $env:USERPROFILE.Contains("'")) {
    $remap = @('--config', "target.x86_64-pc-windows-msvc.rustflags=['--remap-path-prefix=$($env:USERPROFILE)=~']")
}
cargo build --release @remap
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE } # stop here, so that no old exe is installed after a failed build
$built = Join-Path $release "$package.exe"

# Is the path of the user folder in the exe all the same? As UTF-8 and as UTF-16, which may begin at an odd place.
if ($env:USERPROFILE) {
    $folder = (Split-Path $env:USERPROFILE -NoQualifier).Trim('\')
    $pattern = ($folder -split '\\' | ForEach-Object { [regex]::Escape($_) }) -join '[\\/]+'
    $bytes = [IO.File]::ReadAllBytes($built)
    $texts = [Text.Encoding]::UTF8.GetString($bytes), [Text.Encoding]::Unicode.GetString($bytes), [Text.Encoding]::Unicode.GetString($bytes, 1, $bytes.Length - 1)
    if ($texts | Where-Object { [regex]::IsMatch($_, $pattern, 'IgnoreCase, CultureInvariant') }) {
        $found = "$built holds the path of your user folder, and so your Windows name. Is this clone below it? Then make the release from one outside."
        if ($ForRelease) { throw $found }
        Write-Warning $found
    }
}

New-Item -ItemType Directory -Force $Into | Out-Null # only ever created, never deleted: dist\data\ is yours

# Windows locks a running exe: it cannot be overwritten or deleted, but it can be renamed. So the old one becomes
# "<name>.<time>.old.exe" – it keeps running – and the new one takes its place. The program removes such files itself at
# its next start.
$installed = Join-Path $Into $exe
try {
    Copy-Item $built $installed -Force # the usual case: the program is not running
} catch {
    $old = [IO.Path]::GetFileNameWithoutExtension($exe) + '.' + (Get-Date -Format 'HHmmss') + '.old.exe'
    Rename-Item $installed $old
    Write-Host "$exe is running - the running version is now called $old, the new one starts next time."
    Copy-Item $built $installed -Force
}
# What the Toolbox reads; written by the build script from Cargo.toml.
Copy-Item (Join-Path $release "$package.program.json") (Join-Path $Into 'program.json') -Force
Copy-Item 'README.md' (Join-Path $Into 'README.md') -Force
Write-Host "Done: $installed"
