# Install the Ebe compiler from a GitHub release, on Windows.
#
#   irm https://raw.githubusercontent.com/ebe-lang/ebe/main/install.ps1 | iex
#
# It puts ebe.exe in $env:EBE_HOME\bin (by default ~\.ebe\bin) after checking the archive
# against the release's SHA256SUMS, and adds that folder to the user's PATH. Settings, all
# optional: EBE_VERSION (a version such as 0.2.0; the latest release when unset), EBE_HOME,
# EBE_REPO (ebe-lang/ebe when unset) and EBE_DIST_URL (where the archives are, in place of
# the GitHub release).
#
# Ebe programs are linked with clang and the Microsoft linker: install LLVM's clang and the
# Visual Studio Build Tools as well.

$ErrorActionPreference = 'Stop'

function Say($text) { Write-Host "ebe-install: $text" }

$repo = if ($env:EBE_REPO) { $env:EBE_REPO } else { 'ebe-lang/ebe' }
$home_dir = if ($env:EBE_HOME) { $env:EBE_HOME } else { Join-Path $HOME '.ebe' }

if ([Environment]::Is64BitOperatingSystem -eq $false -or $env:PROCESSOR_ARCHITECTURE -eq 'ARM64') {
    throw 'ebe-install: there is only a release for x86-64 Windows; build from source with: cargo install --path crates/ebe'
}
$target = 'x86_64-pc-windows-msvc'
$archive = "ebe-$target.zip"

if ($env:EBE_DIST_URL) {
    $base = $env:EBE_DIST_URL
} elseif ($env:EBE_VERSION) {
    $base = "https://github.com/$repo/releases/download/v$($env:EBE_VERSION.TrimStart('v'))"
} else {
    $base = "https://github.com/$repo/releases/latest/download"
}

$work = Join-Path ([IO.Path]::GetTempPath()) ("ebe-install-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $work | Out-Null
try {
    Say "downloading $archive from $base"
    Invoke-WebRequest -UseBasicParsing -Uri "$base/$archive" -OutFile (Join-Path $work $archive)
    Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS" -OutFile (Join-Path $work 'SHA256SUMS')

    $line = Get-Content (Join-Path $work 'SHA256SUMS') | Where-Object { $_ -match " $([regex]::Escape($archive))$" } | Select-Object -First 1
    if (-not $line) { throw "ebe-install: SHA256SUMS has no line for $archive" }
    $want = ($line -split ' ')[0].ToLower()
    $got = (Get-FileHash -Algorithm SHA256 (Join-Path $work $archive)).Hash.ToLower()
    if ($want -ne $got) { throw "ebe-install: the checksum of $archive is $got, where SHA256SUMS says $want" }

    Expand-Archive -Path (Join-Path $work $archive) -DestinationPath $work
    $bin = Join-Path $home_dir 'bin'
    New-Item -ItemType Directory -Force -Path $bin | Out-Null
    $exe = Join-Path $bin 'ebe.exe'
    # stop the daemons of an ebe being replaced; a running one keeps its file open
    if (Test-Path $exe) {
        try { & $exe daemon stop --all | Out-Null } catch { }
    }
    Copy-Item -Force (Join-Path $work "ebe-$target\ebe.exe") $exe

    $path = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (-not (($path -split ';') -contains $bin)) {
        [Environment]::SetEnvironmentVariable('Path', "$bin;$path", 'User')
        Say "added $bin to your PATH; open a new terminal to use it"
    }
    Say "installed $(& $exe --version) in $bin"
    if (-not (Get-Command clang -ErrorAction SilentlyContinue)) {
        Say 'Ebe links programs with clang, which was not found: install LLVM and the Visual Studio Build Tools'
    }
} finally {
    Remove-Item -Recurse -Force $work
}
