<#
Release archives of cgd for Windows, in three phases that can run in
different jobs, and a candidate that runs them all on one machine.

  pwsh -File packaging/archive.ps1 build <target> <new directory>
  pwsh -File packaging/archive.ps1 pack <target> <directory> <output-directory>
  pwsh -File packaging/archive.ps1 smoke <archive> <version>
  pwsh -File packaging/archive.ps1 candidate <target> <output-directory>

build: compile the release executable for <target>, which must be the host,
  with the C runtime linked statically, check that it imports neither the
  Visual C++ nor the universal C runtime DLLs, and write cgd.exe,
  runtime.json (the floor facts) and THIRD-PARTY-LICENSES-rust.html (the
  build toolchain's notices of the Rust standard library) into <directory>.
  A machine with the C++ build tools has both runtimes installed, so only the
  import check shows what a clean machine needs.
pack: from <directory> holding cgd.exe, THIRD-PARTY-LICENSES.txt and
  THIRD-PARTY-LICENSES-rust.html, write cgd-vX.Y.Z-<target>.zip and its
  .sha256 into <output-directory>. The packed executable generates the
  PowerShell completions.
smoke: check an archive as a user receives it: its .sha256 when present,
  the member list, and the executable extracted into an empty directory.
candidate: build, generate the notices of the source package (see
  third_party_licenses.py), pack and smoke.

Needs PowerShell 7.3 or newer, Cargo with the MSVC toolchain, the Visual
Studio C++ tools (dumpbin.exe) and, for a candidate, Python 3.9 or newer.
#>
param(
  [string]$Phase,
  [string]$First,
  [string]$Second,
  [string]$Third
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
if ($PSVersionTable.PSVersion -lt [version]"7.3") {
  throw "PowerShell 7.3 or newer is required"
}
# A native command that exits non-zero stops the script.
$PSNativeCommandUseErrorActionPreference = $true

$PackageRoot = Split-Path -Parent $PSScriptRoot
$Manifest = Join-Path $PackageRoot "Cargo.toml"
$Targets = @("x86_64-pc-windows-msvc")
# DLL names of a dynamic C runtime, matched case-insensitively: the Visual C++
# runtimes (vcruntime*, msvcp*, msvcr* with msvcrt.dll) and the universal C
# runtime (ucrtbase.dll and its api-ms-win-crt-* forwarders).
$CRuntimeImports = '^(vcruntime|msvcp|msvcr|ucrtbase|api-ms-win-crt-)'

# Arguments are relative to the caller's directory; the phases run in the
# package root, where rustup finds a rust-toolchain.toml that pins Rust.
$CallerDirectory = (Get-Location).Path
function Get-Absolute([string]$Path) {
  [System.IO.Path]::GetFullPath($Path, $CallerDirectory)
}

function Assert-Target([string]$Target) {
  if ($Targets -cnotcontains $Target) {
    throw "unsupported Windows target: $Target"
  }
}

function Get-Metadata {
  cargo metadata --locked --no-deps --format-version 1 --manifest-path $Manifest | ConvertFrom-Json
}

function Get-PackageVersion {
  (Get-Metadata).packages | Where-Object { $_.name -eq "cgd" } | ForEach-Object { $_.version }
}

function New-WorkDirectory {
  $Path = Join-Path ([System.IO.Path]::GetTempPath()) "cgd-archive-$([guid]::NewGuid())"
  (New-Item -ItemType Directory -Path $Path).FullName
}

function Get-Sha256([string]$Path) {
  (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
}

# Runs an executable with stdin from an empty file and its stdout, byte for
# byte, in a file; returns the exit code.
function Invoke-ToFile([string]$Executable, [string[]]$Arguments, [string]$Output) {
  $Empty = "$Output.stdin"
  New-Item -ItemType File -Path $Empty | Out-Null
  $Options = @{
    FilePath               = $Executable
    RedirectStandardInput  = $Empty
    RedirectStandardOutput = $Output
    NoNewWindow            = $true
    Wait                   = $true
    PassThru               = $true
  }
  if ($Arguments) {
    $Options.ArgumentList = $Arguments
  }
  $Process = Start-Process @Options
  Remove-Item -LiteralPath $Empty
  $Process.ExitCode
}

function Get-Imports([string]$Binary) {
  $VsWhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
  $DumpBin = & $VsWhere -latest -products * -find "VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe" |
    Select-Object -First 1
  if (-not $DumpBin) {
    throw "dumpbin.exe of the Visual Studio C++ tools is required to read the imports"
  }
  [string[]]$Imports = & $DumpBin /nologo /dependents $Binary |
    ForEach-Object { if ($_ -match '^\s+(\S+\.dll)\s*$') { $Matches[1] } } |
    Sort-Object -Unique
  if (-not $Imports) {
    throw "dumpbin.exe listed no imports of $Binary"
  }
  $Imports
}

function Invoke-Build([string]$Target, [string]$Directory) {
  Assert-Target $Target
  $HostTriple = ((rustc -vV | Select-String '^host: ').Line -replace '^host: ', '').Trim()
  if ($HostTriple -ne $Target) {
    throw "refusing to label host $HostTriple as $Target"
  }
  New-Item -ItemType Directory -Path $Directory | Out-Null
  $TargetDirectory = (Get-Metadata).target_directory

  # Without the dynamic C runtime the executable needs no Visual C++
  # Redistributable and no universal C runtime installed on the machine.
  $Flags = $env:RUSTFLAGS
  $env:RUSTFLAGS = "-C target-feature=+crt-static"
  try {
    cargo build --locked --release --manifest-path $Manifest
  }
  finally {
    $env:RUSTFLAGS = $Flags
  }
  $Binary = Join-Path $TargetDirectory "release/cgd.exe"

  $Imports = Get-Imports $Binary
  $Runtime = @($Imports | Where-Object { $_ -match $CRuntimeImports })
  if ($Runtime) {
    throw "$Binary imports the C runtime: $($Runtime -join ', ')"
  }
  Write-Output "Verified the static C runtime; imports: $($Imports -join ', ')"
  $Facts = [ordered]@{ c_runtime = "static"; imports = $Imports }
  [System.IO.File]::WriteAllText((Join-Path $Directory "runtime.json"), (ConvertTo-Json $Facts) + "`n")

  $Licenses = Join-Path (rustc --print sysroot).Trim() "share/doc/rust/COPYRIGHT-library.html"
  if (-not (Test-Path -LiteralPath $Licenses -PathType Leaf)) {
    throw "the Rust toolchain has no $Licenses"
  }
  Copy-Item -LiteralPath $Binary -Destination (Join-Path $Directory "cgd.exe")
  Copy-Item -LiteralPath $Licenses -Destination (Join-Path $Directory "THIRD-PARTY-LICENSES-rust.html")
  Write-Output "Built cgd for ${Target}: $(Join-Path $Directory 'cgd.exe')"
}

function Invoke-Pack([string]$Target, [string]$Directory, [string]$Output) {
  Assert-Target $Target
  foreach ($Name in "cgd.exe", "THIRD-PARTY-LICENSES.txt", "THIRD-PARTY-LICENSES-rust.html") {
    if (-not (Test-Path -LiteralPath (Join-Path $Directory $Name) -PathType Leaf)) {
      throw "$Directory has no $Name"
    }
  }
  $Version = Get-PackageVersion
  $Base = "cgd-v$Version-$Target"
  $Work = New-WorkDirectory
  try {
    $Stage = Join-Path $Work $Base
    New-Item -ItemType Directory -Path (Join-Path $Stage "completions") | Out-Null
    New-Item -ItemType Directory -Force -Path $Output | Out-Null
    foreach ($Name in "cgd.exe", "THIRD-PARTY-LICENSES.txt", "THIRD-PARTY-LICENSES-rust.html") {
      Copy-Item -LiteralPath (Join-Path $Directory $Name) -Destination (Join-Path $Stage $Name)
    }
    foreach ($Name in "README.md", "LICENSE-MIT", "LICENSE-APACHE") {
      Copy-Item -LiteralPath (Join-Path $PackageRoot $Name) -Destination (Join-Path $Stage $Name)
    }
    $Code = Invoke-ToFile (Join-Path $Stage "cgd.exe") @("completions", "powershell") (Join-Path $Stage "completions/_cgd.ps1")
    if ($Code -ne 0) {
      throw "cgd completions powershell exited with $Code"
    }

    # Files only, in ordinal order, so the member list is the same on every host.
    [string[]]$Members = Get-ChildItem -LiteralPath $Stage -Recurse -File |
      ForEach-Object { [System.IO.Path]::GetRelativePath($Work, $_.FullName).Replace('\', '/') }
    [Array]::Sort($Members, [StringComparer]::Ordinal)
    $ArchivePath = Join-Path $Output "$Base.zip"
    $Zip = [System.IO.Compression.ZipFile]::Open($ArchivePath, [System.IO.Compression.ZipArchiveMode]::Create)
    try {
      foreach ($Member in $Members) {
        [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
          $Zip, (Join-Path $Work $Member), $Member, [System.IO.Compression.CompressionLevel]::Optimal)
      }
    }
    finally {
      $Zip.Dispose()
    }
    [System.IO.File]::WriteAllText("$ArchivePath.sha256", "$(Get-Sha256 $ArchivePath)  $Base.zip`n")
    Write-Output "Packed $ArchivePath"
  }
  finally {
    Remove-Item -Recurse -Force -LiteralPath $Work
  }
}

function Invoke-Smoke([string]$Archive, [string]$Version) {
  $Name = Split-Path -Leaf $Archive
  if (-not $Name.StartsWith("cgd-v$Version-", [StringComparison]::Ordinal) -or -not $Name.EndsWith(".zip", [StringComparison]::Ordinal)) {
    throw "$Name is not an archive of cgd $Version"
  }
  $Target = $Name.Substring("cgd-v$Version-".Length, $Name.Length - "cgd-v$Version-".Length - ".zip".Length)
  Assert-Target $Target
  $Base = "cgd-v$Version-$Target"
  if (Test-Path -LiteralPath "$Archive.sha256" -PathType Leaf) {
    if ([System.IO.File]::ReadAllText("$Archive.sha256") -cne "$(Get-Sha256 $Archive)  $Name`n") {
      throw "$Name does not match $Name.sha256"
    }
  }

  [string[]]$Expected = @(
    "cgd.exe", "README.md", "LICENSE-MIT", "LICENSE-APACHE", "THIRD-PARTY-LICENSES.txt",
    "THIRD-PARTY-LICENSES-rust.html", "completions/_cgd.ps1"
  ) | ForEach-Object { "$Base/$_" }
  [Array]::Sort($Expected, [StringComparer]::Ordinal)
  $Zip = [System.IO.Compression.ZipFile]::OpenRead($Archive)
  try {
    [string[]]$Actual = $Zip.Entries | Where-Object { -not $_.FullName.EndsWith("/") } | ForEach-Object { $_.FullName }
  }
  finally {
    $Zip.Dispose()
  }
  [Array]::Sort($Actual, [StringComparer]::Ordinal)
  if (($Expected -join "`n") -cne ($Actual -join "`n")) {
    throw "$Name holds [$($Actual -join ', ')], not [$($Expected -join ', ')]"
  }

  $Work = New-WorkDirectory
  try {
    $Extract = Join-Path $Work "extract"
    New-Item -ItemType Directory -Path $Extract | Out-Null
    [System.IO.Compression.ZipFile]::ExtractToDirectory($Archive, $Extract)
    $Binary = Join-Path $Extract "$Base/cgd.exe"
    & $Binary --help | Out-Null
    $Reported = (& $Binary --output json version | ConvertFrom-Json).version
    if ($Reported -ne $Version) {
      throw "$Base/cgd.exe reports version $Reported, not $Version"
    }
    & $Binary completions bash | Out-Null
    $Usage = Join-Path $Work "usage.txt"
    $Code = Invoke-ToFile $Binary @() $Usage
    if ($Code -ne 0 -or -not (Select-String -LiteralPath $Usage -SimpleMatch "Usage: cgd" -Quiet)) {
      throw "bare $Base/cgd.exe does not print its usage"
    }
    Write-Output "Smoke-tested $Name"
  }
  finally {
    Remove-Item -Recurse -Force -LiteralPath $Work
  }
}

function Invoke-Candidate([string]$Target, [string]$Output) {
  # `python` first: on Windows, `python3` can be the Microsoft Store stub.
  $Python = (Get-Command python, python3 -CommandType Application -ErrorAction SilentlyContinue |
      Select-Object -First 1).Source
  if (-not $Python) {
    throw "Python 3.9 or newer is required to generate the notices"
  }
  $Generator = Join-Path $PSScriptRoot "third_party_licenses.py"
  $Work = New-WorkDirectory
  try {
    $Build = Join-Path $Work "build"
    Invoke-Build $Target $Build
    $Source = (& $Python $Generator extract $PackageRoot (Join-Path $Work "source")).Trim()
    & $Python $Generator notices $Source $Target (Join-Path $Build "THIRD-PARTY-LICENSES.txt")
    Invoke-Pack $Target $Build $Output
    $Version = Get-PackageVersion
    Invoke-Smoke (Join-Path $Output "cgd-v$Version-$Target.zip") $Version
  }
  finally {
    Remove-Item -Recurse -Force -LiteralPath $Work
  }
}

Set-Location -LiteralPath $PackageRoot
switch ("$Phase $(@($First, $Second, $Third | Where-Object { $_ }).Count)") {
  "build 2" { Invoke-Build $First (Get-Absolute $Second) }
  "pack 3" { Invoke-Pack $First (Get-Absolute $Second) (Get-Absolute $Third) }
  "smoke 2" { Invoke-Smoke (Get-Absolute $First) $Second }
  "candidate 2" { Invoke-Candidate $First (Get-Absolute $Second) }
  default {
    Write-Error "usage: archive.ps1 build|pack|smoke|candidate ... (see the comment at the top)"
  }
}
