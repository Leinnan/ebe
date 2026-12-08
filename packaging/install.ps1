# Install the Ebe compiler, with the vendor packages and licences that come with it, from a
# GitHub release, on Windows.
#
#   irm https://ebe.mevlyshkin.com/install.ps1 | iex
#
# It installs the latest nightly into $env:EBE_HOME (by default ~\.ebe): bin\ebe.exe,
# vendor\, LICENSES\ and toolchain.json, after checking the archive against the release's
# SHA256SUMS, and adds bin\ to the user's PATH. Running it again updates the install in
# place. Settings, all optional:
#   EBE_CHANNEL   nightly (the default) or stable (the latest tagged release)
#   EBE_VERSION   a release to pin: nightly-2026-12-05, or a version such as 0.2.0
#   EBE_HOME      where to install; ~\.ebe when unset
#   EBE_REPO      the GitHub repository to install from; Leinnan/ebe when unset
#   EBE_DIST_URL  where the archives are, in place of the GitHub release (a file:/// URL works)
#   EBE_NO_MODIFY_PATH  set to leave the user's PATH alone
#
# Ebe programs are linked with clang and the Microsoft linker: install LLVM's clang and the
# Visual Studio Build Tools as well.

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

# Windows PowerShell started from PowerShell 7 inherits 7's module folders, whose modules it
# cannot load, and then has no Invoke-WebRequest, Get-FileHash or Expand-Archive: leave
# those folders to PowerShell 7.
if ($PSVersionTable.PSVersion.Major -lt 6 -and $env:PSModulePath) {
    $env:PSModulePath = (($env:PSModulePath -split ';') | Where-Object { $_ -and $_ -notmatch '\\PowerShell\\' }) -join ';'
}

function Say($text) { Write-Host "ebe-install: $text" }
function Fail($text) { throw "ebe-install: error: $text" }

$repo = if ($env:EBE_REPO) { $env:EBE_REPO } else { 'Leinnan/ebe' }
$home_dir = if ($env:EBE_HOME) { $env:EBE_HOME } else { Join-Path $HOME '.ebe' }
$channel = if ($env:EBE_CHANNEL) { $env:EBE_CHANNEL } else { 'nightly' }

if ([Environment]::Is64BitOperatingSystem -eq $false -or $env:PROCESSOR_ARCHITECTURE -eq 'ARM64') {
    Fail 'there is only a release for x86-64 Windows; build from source with: cargo install --path crates/ebe'
}
$target = 'x86_64-pc-windows-msvc'
$archive = "ebe-$target.zip"

# Download a URL to a file; file:/// URLs are copied (for EBE_DIST_URL in tests).
function Fetch($url, $out) {
    if ($url.StartsWith('file:')) {
        Copy-Item -LiteralPath ([Uri]$url).LocalPath -Destination $out
    } else {
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $out
    }
}

New-Item -ItemType Directory -Force -Path $home_dir | Out-Null
$home_dir = (Resolve-Path $home_dir).Path

# What an earlier update could not delete because it was in use: delete it now.
Get-ChildItem -Force -LiteralPath $home_dir -Filter '*.old-*' -ErrorAction SilentlyContinue |
    ForEach-Object { Remove-Item -Recurse -Force -LiteralPath $_.FullName -ErrorAction SilentlyContinue }
Get-ChildItem -Force -LiteralPath (Join-Path $home_dir 'bin') -Filter '*.old-*' -ErrorAction SilentlyContinue |
    ForEach-Object { Remove-Item -Force -LiteralPath $_.FullName -ErrorAction SilentlyContinue }

# The work directory is inside EBE_HOME, so that what is unpacked moves into place by rename.
$work = Join-Path $home_dir (".install-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
try {
    $releases = "https://github.com/$repo/releases"
    if ($env:EBE_DIST_URL) {
        $base = $env:EBE_DIST_URL
    } elseif ($env:EBE_VERSION) {
        if ($env:EBE_VERSION -match '^nightly-\d{4}-\d{2}-\d{2}$') {
            $base = "$releases/download/$($env:EBE_VERSION)"
        } elseif ($env:EBE_VERSION -eq 'nightly') {
            Fail 'EBE_VERSION names a release, such as nightly-2026-12-05; for the latest nightly leave it unset'
        } else {
            $base = "$releases/download/v$($env:EBE_VERSION.TrimStart('v'))"
        }
    } elseif ($channel -eq 'nightly') {
        # the rolling nightly release names the dated release that holds the archives
        Fetch "$releases/download/nightly/NIGHTLY" (Join-Path $work 'NIGHTLY')
        $tag = (Get-Content -Raw (Join-Path $work 'NIGHTLY')).Trim()
        if ($tag -notmatch '^nightly-\d{4}-\d{2}-\d{2}$') { Fail "the latest nightly is named '$tag', which is not a nightly release" }
        $base = "$releases/download/$tag"
    } elseif ($channel -eq 'stable') {
        $base = "$releases/latest/download"
    } else {
        Fail "EBE_CHANNEL is nightly or stable, not $channel"
    }

    Say "downloading $archive from $base"
    $zip = Join-Path $work $archive
    Fetch "$base/$archive" $zip
    Fetch "$base/SHA256SUMS" (Join-Path $work 'SHA256SUMS')

    $line = Get-Content (Join-Path $work 'SHA256SUMS') | Where-Object { $_ -match " $([regex]::Escape($archive))$" } | Select-Object -First 1
    if (-not $line) { Fail "SHA256SUMS has no line for $archive" }
    $want = ($line -split ' ')[0].ToLower()
    $got = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
    if ($want -ne $got) { Fail "the checksum of $archive is $got, where SHA256SUMS says $want" }

    # tar.exe (Windows 10 1803 and later) unpacks a zip much faster than Expand-Archive
    $tar = Join-Path $env:SystemRoot 'System32\tar.exe'
    if (Test-Path $tar) {
        & $tar -xf $zip -C $work
        if ($LASTEXITCODE -ne 0) { Fail "could not unpack $archive" }
    } else {
        Expand-Archive -Path $zip -DestinationPath $work
    }
    $new = Join-Path $work "ebe-$target"
    $new_exe = Join-Path $new 'bin\ebe.exe'
    if (-not ((Test-Path $new_exe) -and (Test-Path (Join-Path $new 'vendor')) -and (Test-Path (Join-Path $new 'toolchain.json')))) {
        Fail "$archive does not hold an Ebe toolchain"
    }
    & $new_exe --version | Out-Null
    if ($LASTEXITCODE -ne 0) { Fail 'the downloaded ebe.exe does not run on this machine' }

    # stop the daemons of every ebe build, the one being replaced among them: a running one
    # keeps its executable open
    try { & $new_exe daemon stop --everywhere | Out-Null } catch { }

    # Move each part into place by rename. What is in use (an ebe.exe still running) is moved
    # aside as *.old-<id> and deleted by the next run.
    $stamp = [Guid]::NewGuid().ToString('N').Substring(0, 8)
    function Replace($from, $to) {
        if (Test-Path -LiteralPath $to) {
            $aside = "$to.old-$stamp"
            Move-Item -Force -LiteralPath $to -Destination $aside
            Remove-Item -Recurse -Force -LiteralPath $aside -ErrorAction SilentlyContinue
        }
        Move-Item -LiteralPath $from -Destination $to
    }
    Replace (Join-Path $new 'vendor') (Join-Path $home_dir 'vendor')
    Replace (Join-Path $new 'LICENSES') (Join-Path $home_dir 'LICENSES')
    $bin = Join-Path $home_dir 'bin'
    New-Item -ItemType Directory -Force -Path $bin | Out-Null
    $exe = Join-Path $bin 'ebe.exe'
    Replace $new_exe $exe
    foreach ($file in 'README.md', 'CHANGELOG.md', 'toolchain.json') {
        Replace (Join-Path $new $file) (Join-Path $home_dir $file)
    }

    if (-not $env:EBE_NO_MODIFY_PATH) {
        $path = [Environment]::GetEnvironmentVariable('Path', 'User')
        if (-not (($path -split ';') -contains $bin)) {
            [Environment]::SetEnvironmentVariable('Path', "$bin;$path", 'User')
            Say "added $bin to your PATH; open a new terminal to use it"
        }
    }
    Say "installed $(& $exe --version) in $home_dir"
    if (-not (Get-Command clang -ErrorAction SilentlyContinue)) {
        Say 'Ebe links programs with clang, which was not found: install LLVM and the Visual Studio Build Tools'
    }
} finally {
    Remove-Item -Recurse -Force -LiteralPath $work -ErrorAction SilentlyContinue
}
