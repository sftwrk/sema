# Install Sema on Windows from source and place `sema.exe` on PATH.
# Requires Rust (https://rustup.rs). Usage:
#   powershell -ExecutionPolicy Bypass -File scripts/install.ps1 [-Features "real-model"]
#     [-Prefix "C:\path\to\bin"] [-Target "x86_64-pc-windows-msvc"]
param(
  [string]$Features = "",
  [string]$Prefix = "$env:USERPROFILE\.sema\bin",
  [string]$Target = ""
)

$ErrorActionPreference = "Stop"
$script:SemaInstallDotSourced = $MyInvocation.InvocationName -eq "."
$script:SemaInstallExitCode = 1

function Stop-SemaInstall {
  param([int]$Code, [string]$Message)
  $script:SemaInstallExitCode = $Code
  throw [System.InvalidOperationException]::new($Message)
}

function Get-ExistingAttributes {
  param([string]$Path)
  try {
    return [System.IO.File]::GetAttributes($Path)
  } catch [System.IO.FileNotFoundException] {
    return $null
  } catch [System.IO.DirectoryNotFoundException] {
    return $null
  }
}

function Assert-RegularFile {
  param([string]$Path, [string]$Label, [int]$Code)
  $attributes = Get-ExistingAttributes $Path
  if ($null -eq $attributes -or
      ($attributes -band [System.IO.FileAttributes]::Directory) -ne 0 -or
      ($attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
    Stop-SemaInstall $Code "$Label must be a regular, non-reparse file: $Path"
  }
}

function Assert-NoReparsePath {
  param([string]$Path, [string]$Label)
  $attributes = Get-ExistingAttributes $Path
  if ($null -ne $attributes -and
      ($attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
    Stop-SemaInstall 6 "$Label must not be a reparse point: $Path"
  }
}

function Assert-SafePrefix {
  param([string]$Path)
  $current = [System.IO.DirectoryInfo]::new($Path)
  while ($null -ne $current) {
    Assert-NoReparsePath $current.FullName "install prefix ancestor"
    $current = $current.Parent
  }
  $attributes = Get-ExistingAttributes $Path
  if ($null -ne $attributes -and
      ($attributes -band [System.IO.FileAttributes]::Directory) -eq 0) {
    Stop-SemaInstall 6 "install prefix must be a directory: $Path"
  }
}

function Remove-SafeFile {
  param([string]$Path)
  $attributes = Get-ExistingAttributes $Path
  if ($null -eq $attributes) { return }
  if (($attributes -band [System.IO.FileAttributes]::Directory) -ne 0 -or
      ($attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
    Stop-SemaInstall 6 "refusing to remove unsafe installer path: $Path"
  }
  [System.IO.File]::Delete($Path)
}

function Read-PeMachine {
  param([string]$Path, [int]$Code = 5)
  Assert-RegularFile $Path "binary" $Code
  $stream = $null
  $reader = $null
  try {
    $stream = [System.IO.File]::Open(
      $Path,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    if ($stream.Length -lt 70) {
      Stop-SemaInstall $Code "binary is too short to contain a PE header: $Path"
    }
    $reader = [System.IO.BinaryReader]::new($stream)
    if ($reader.ReadUInt16() -ne 0x5A4D) {
      Stop-SemaInstall $Code "binary has no DOS/PE header: $Path"
    }
    $stream.Position = 0x3C
    $peOffset = $reader.ReadUInt32()
    if ($peOffset -gt 1048576 -or $peOffset + 6 -gt $stream.Length) {
      Stop-SemaInstall $Code "binary has an invalid PE header offset: $Path"
    }
    $stream.Position = $peOffset
    if ($reader.ReadUInt32() -ne 0x00004550) {
      Stop-SemaInstall $Code "binary has an invalid PE signature: $Path"
    }
    return $reader.ReadUInt16()
  } catch [System.IO.IOException] {
    Stop-SemaInstall $Code "cannot read binary for validation: $Path"
  } finally {
    if ($null -ne $reader) { $reader.Dispose() }
    elseif ($null -ne $stream) { $stream.Dispose() }
  }
}

function Get-HostMachine {
  $architecture = $env:PROCESSOR_ARCHITEW6432
  if ([string]::IsNullOrWhiteSpace($architecture)) {
    $architecture = $env:PROCESSOR_ARCHITECTURE
  }
  if ([string]::IsNullOrWhiteSpace($architecture)) {
    Stop-SemaInstall 2 "Windows host architecture is unavailable"
  }
  switch ($architecture.ToUpperInvariant()) {
    "AMD64" { return [uint16]0x8664 }
    "X86" { return [uint16]0x014C }
    "ARM64" { return [uint16]0xAA64 }
    default { Stop-SemaInstall 2 "unsupported Windows host architecture: $architecture" }
  }
}

function Get-TargetMachine {
  param([string]$SelectedTarget, [int]$Code = 2)
  $targetMachines = @{
    "x86_64-pc-windows-msvc" = [uint16]0x8664
    "x86_64-pc-windows-gnu" = [uint16]0x8664
    "x86_64-pc-windows-gnullvm" = [uint16]0x8664
    "i686-pc-windows-msvc" = [uint16]0x014C
    "i686-pc-windows-gnu" = [uint16]0x014C
    "aarch64-pc-windows-msvc" = [uint16]0xAA64
    "aarch64-pc-windows-gnullvm" = [uint16]0xAA64
  }
  if (-not $targetMachines.ContainsKey($SelectedTarget)) {
    Stop-SemaInstall $Code "unsupported Windows target: $SelectedTarget"
  }
  return $targetMachines[$SelectedTarget]
}

function Assert-PeMachine {
  param([string]$Path, [uint16]$ExpectedMachine)
  $machine = Read-PeMachine $Path
  if ($machine -ne $ExpectedMachine) {
    Stop-SemaInstall 5 (
      "PE machine mismatch for {0}: expected 0x{1:X4}, found 0x{2:X4}" -f
      $Path, $ExpectedMachine, $machine
    )
  }
}

function Get-FileSha256 {
  param([string]$Path, [int]$Code = 5)
  Assert-RegularFile $Path "digest input" $Code
  $stream = $null
  $hasher = $null
  try {
    $stream = [System.IO.File]::OpenRead($Path)
    $hasher = [System.Security.Cryptography.SHA256]::Create()
    return ([System.BitConverter]::ToString($hasher.ComputeHash($stream))).Replace("-", "").ToLowerInvariant()
  } finally {
    if ($null -ne $hasher) { $hasher.Dispose() }
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Get-PathLength {
  param([string]$Path)
  if (-not [System.IO.File]::Exists($Path)) { return [long]0 }
  return ([System.IO.FileInfo]::new($Path)).Length
}

function Invoke-BoundedProcess {
  param(
    [string]$FilePath,
    [string[]]$Arguments,
    [string]$WorkingDirectory,
    [int]$TimeoutMs,
    [int]$MaxOutputBytes,
    [int]$FailureCode,
    [string]$Label
  )
  $captureDirectory = Join-Path ([System.IO.Path]::GetTempPath()) (
    "sema-process-{0}" -f [System.Guid]::NewGuid().ToString("N")
  )
  [System.IO.Directory]::CreateDirectory($captureDirectory) | Out-Null
  $stdoutPath = Join-Path $captureDirectory "stdout.txt"
  $stderrPath = Join-Path $captureDirectory "stderr.txt"
  $process = $null
  try {
    try {
      $process = Start-Process -FilePath $FilePath -ArgumentList $Arguments `
        -WorkingDirectory $WorkingDirectory -NoNewWindow -PassThru `
        -RedirectStandardOutput $stdoutPath -RedirectStandardError $stderrPath
    } catch {
      Stop-SemaInstall $FailureCode "$Label could not be started"
    }
    # Start-Process -PassThru reports ExitCode as $null for a process that exits before its handle was
    # read (cargo -Vv can); reading Handle now keeps the exit code available.
    try { [void]$process.Handle } catch { }
    $timer = [System.Diagnostics.Stopwatch]::StartNew()
    while (-not $process.HasExited) {
      if ($timer.ElapsedMilliseconds -gt $TimeoutMs -or
          (Get-PathLength $stdoutPath) + (Get-PathLength $stderrPath) -gt $MaxOutputBytes) {
        try { $process.Kill(); [void]$process.WaitForExit(5000) } catch { }
        Stop-SemaInstall $FailureCode "$Label exceeded its time or output bound"
      }
      Start-Sleep -Milliseconds 25
    }
    $process.WaitForExit()
    if ((Get-PathLength $stdoutPath) + (Get-PathLength $stderrPath) -gt $MaxOutputBytes) {
      Stop-SemaInstall $FailureCode "$Label exceeded its output bound"
    }
    $output = ""
    $errorOutput = ""
    if ([System.IO.File]::Exists($stdoutPath)) {
      $output = [System.IO.File]::ReadAllText($stdoutPath)
    }
    if ([System.IO.File]::Exists($stderrPath)) {
      $errorOutput = [System.IO.File]::ReadAllText($stderrPath)
    }
    $exitCode = $process.ExitCode
    if ($null -eq $exitCode) {
      Stop-SemaInstall $FailureCode "$Label exit code is unavailable"
    }
    return [pscustomobject]@{
      ExitCode = $exitCode
      Output = $output
      Error = $errorOutput
    }
  } finally {
    if ($null -ne $process) { $process.Dispose() }
    if ([System.IO.Directory]::Exists($captureDirectory)) {
      Remove-Item -LiteralPath $captureDirectory -Recurse -Force
    }
  }
}

function Resolve-CargoApplication {
  $commands = @(
    Microsoft.PowerShell.Core\Get-Command cargo.exe -CommandType Application -All `
      -ErrorAction SilentlyContinue
  )
  if ($commands.Count -eq 0) {
    Stop-SemaInstall 3 "Rust cargo.exe application required: https://rustup.rs"
  }
  $source = $commands[0].Source
  if ([string]::IsNullOrWhiteSpace($source) -or
      [System.IO.Path]::GetExtension($source) -ine ".exe") {
    Stop-SemaInstall 3 "cargo.exe resolved without an executable application source"
  }
  Assert-RegularFile $source "cargo.exe application source" 3
  return [System.IO.Path]::GetFullPath($source)
}

function Get-CargoHostTarget {
  param([string]$CargoSource, [string]$RepositoryRoot)
  $result = Invoke-BoundedProcess $CargoSource @("-Vv") $RepositoryRoot 10000 16384 3 "cargo identity"
  if ($result.ExitCode -ne 0 -or $result.Error -ne "") {
    $detail = $result.Error.Trim()
    if ($detail.Length -gt 400) { $detail = $detail.Substring(0, 400) }
    Stop-SemaInstall 3 (
      "cargo.exe could not report a clean host identity (exit {0}): {1}" -f $result.ExitCode, $detail
    )
  }
  $hostTargets = @()
  foreach ($line in $result.Output.Replace("`r", "").Split("`n")) {
    if ($line.StartsWith("host: ")) { $hostTargets += $line.Substring(6) }
  }
  if ($hostTargets.Count -ne 1) {
    Stop-SemaInstall 3 "cargo.exe must report exactly one host identity"
  }
  $hostTarget = $hostTargets[0]
  [void](Get-TargetMachine $hostTarget 3)
  return $hostTarget
}

function Get-WorkspaceVersion {
  param([string]$RepositoryRoot)
  $manifest = Join-Path $RepositoryRoot "Cargo.toml"
  Assert-RegularFile $manifest "workspace manifest" 5
  if ((Get-PathLength $manifest) -gt 1048576) {
    Stop-SemaInstall 5 "workspace manifest exceeds the installer size bound"
  }
  $inWorkspacePackage = $false
  $versions = @()
  foreach ($line in [System.IO.File]::ReadAllLines($manifest)) {
    $trimmed = $line.Trim()
    if ($trimmed.StartsWith("[")) { $inWorkspacePackage = $trimmed -eq "[workspace.package]" }
    if ($inWorkspacePackage) {
      # This expression accepts one bounded Cargo package-version string in workspace.package.
      if ($trimmed -match '^version\s*=\s*"([0-9A-Za-z][0-9A-Za-z.+-]{0,63})"\s*$') {
        $versions += $Matches[1]
      }
    }
  }
  if ($versions.Count -ne 1) {
    Stop-SemaInstall 5 "workspace.package must contain exactly one bounded version"
  }
  return $versions[0]
}

function Get-SemaVersionOutput {
  param([string]$Path, [string]$WorkingDirectory, [int]$Code = 5)
  [void](Read-PeMachine $Path $Code)
  $result = Invoke-BoundedProcess $Path @("--version") $WorkingDirectory 10000 4096 $Code "sema --version"
  if ($result.ExitCode -ne 0 -or $result.Error -ne "") {
    Stop-SemaInstall $Code "sema --version did not exit cleanly"
  }
  $output = $result.Output
  if ($output.EndsWith("`r`n")) {
    $output = $output.Substring(0, $output.Length - 2)
  } elseif ($output.EndsWith("`n")) {
    $output = $output.Substring(0, $output.Length - 1)
  } else {
    Stop-SemaInstall $Code "sema --version must end with one LF or CRLF"
  }
  if ($output.Contains("`r") -or $output.Contains("`n")) {
    Stop-SemaInstall $Code "sema --version must contain exactly one identity line"
  }
  # This expression accepts exactly `sema ` followed by one bounded package-version token.
  if ($output -notmatch '^sema [0-9A-Za-z][0-9A-Za-z.+-]{0,63}$') {
    Stop-SemaInstall $Code "sema --version returned an invalid identity"
  }
  return $output
}

function Assert-SemaHealth {
  param(
    [string]$Path,
    [string]$ExpectedVersion,
    [string]$WorkingDirectory,
    [int]$Code = 5
  )
  $actual = Get-SemaVersionOutput $Path $WorkingDirectory $Code
  if ($actual -cne $ExpectedVersion) {
    Stop-SemaInstall $Code "sema version mismatch: expected $ExpectedVersion, found $actual"
  }
}

function Assert-Features {
  param([string]$SelectedFeatures)
  if ($SelectedFeatures -eq "") { return }
  foreach ($feature in $SelectedFeatures.Split(",")) {
    # A Cargo feature is restricted to ASCII letters, digits, underscore, and hyphen.
    if ($feature -notmatch '^[A-Za-z0-9_-]+$') {
      Stop-SemaInstall 2 "invalid Cargo feature list: $SelectedFeatures"
    }
  }
}

function Get-BuiltBinaryPath {
  param([string]$RepositoryRoot, [string]$SelectedTarget)
  $targetRoot = $env:CARGO_TARGET_DIR
  if ([string]::IsNullOrWhiteSpace($targetRoot)) {
    $targetRoot = Join-Path $RepositoryRoot "target"
  } elseif (-not [System.IO.Path]::IsPathRooted($targetRoot)) {
    $targetRoot = [System.IO.Path]::GetFullPath((Join-Path $RepositoryRoot $targetRoot))
  }
  return Join-Path (Join-Path (Join-Path $targetRoot $SelectedTarget) "release") "sema.exe"
}

function Invoke-SemaBuild {
  param(
    [string]$CargoSource,
    [string[]]$Arguments,
    [string]$RepositoryRoot,
    [string]$BuiltBinary,
    [string]$ExpectedVersion,
    [scriptblock]$BuildRunner
  )
  if ($null -ne $BuildRunner) {
    try {
      $runnerExitCode = & $BuildRunner $CargoSource $Arguments $RepositoryRoot `
        $BuiltBinary $ExpectedVersion
    } catch {
      Stop-SemaInstall 4 "injected build runner failed"
    }
    if ($runnerExitCode -ne 0) {
      Stop-SemaInstall 4 "injected build runner failed with exit code $runnerExitCode"
    }
    return
  }
  $result = Invoke-BoundedProcess $CargoSource $Arguments $RepositoryRoot 3600000 1048576 4 "Cargo build"
  if ($result.ExitCode -ne 0) {
    Stop-SemaInstall 4 "Cargo build failed with exit code $($result.ExitCode)"
  }
}

function Write-TransactionState {
  param(
    [string]$Path,
    [string]$OldSha256,
    [string]$OldVersion,
    [string]$CandidateSha256,
    [string]$CandidateVersion
  )
  if ($null -ne (Get-ExistingAttributes $Path)) {
    Stop-SemaInstall 7 "installer transaction state already exists"
  }
  $stream = $null
  $writer = $null
  try {
    $stream = [System.IO.File]::Open(
      $Path,
      [System.IO.FileMode]::CreateNew,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::None
    )
    $writer = [System.IO.StreamWriter]::new($stream, [System.Text.UTF8Encoding]::new($false))
    foreach ($line in @(
      "SEMA-INSTALL-STATE-1",
      "old_sha256=$OldSha256",
      "old_version=$OldVersion",
      "candidate_sha256=$CandidateSha256",
      "candidate_version=$CandidateVersion"
    )) { $writer.WriteLine($line) }
    $writer.Flush()
    $stream.Flush($true)
  } finally {
    if ($null -ne $writer) { $writer.Dispose() }
    elseif ($null -ne $stream) { $stream.Dispose() }
  }
}

function Write-FreshTransactionState {
  param(
    [string]$Path,
    [string]$CandidateSha256,
    [string]$CandidateVersion
  )
  if ($null -ne (Get-ExistingAttributes $Path)) {
    Stop-SemaInstall 7 "installer transaction state already exists"
  }
  $stream = $null
  $writer = $null
  try {
    $stream = [System.IO.File]::Open(
      $Path,
      [System.IO.FileMode]::CreateNew,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::None
    )
    $writer = [System.IO.StreamWriter]::new($stream, [System.Text.UTF8Encoding]::new($false))
    foreach ($line in @(
      "SEMA-INSTALL-STATE-2",
      "mode=fresh",
      "old_absent=true",
      "candidate_sha256=$CandidateSha256",
      "candidate_version=$CandidateVersion"
    )) { $writer.WriteLine($line) }
    $writer.Flush()
    $stream.Flush($true)
  } finally {
    if ($null -ne $writer) { $writer.Dispose() }
    elseif ($null -ne $stream) { $stream.Dispose() }
  }
}

function Read-TransactionState {
  param([string]$Path)
  Assert-RegularFile $Path "installer transaction state" 7
  if ((Get-PathLength $Path) -gt 1024) {
    Stop-SemaInstall 7 "installer transaction state exceeds its size bound"
  }
  $lines = [System.IO.File]::ReadAllLines($Path)
  if ($lines.Count -ne 5) {
    Stop-SemaInstall 7 "installer transaction state has an invalid shape"
  }
  if ($lines[0] -ceq "SEMA-INSTALL-STATE-2") {
    if ($lines[1] -cne "mode=fresh" -or $lines[2] -cne "old_absent=true" -or
        -not $lines[3].StartsWith("candidate_sha256=") -or
        -not $lines[4].StartsWith("candidate_version=")) {
      Stop-SemaInstall 7 "fresh installer transaction state has invalid keys"
    }
    $candidateSha256Prefix = "candidate_sha256="
    $candidateVersionPrefix = "candidate_version="
    $candidateSha256 = $lines[3].Substring($candidateSha256Prefix.Length)
    $candidateVersion = $lines[4].Substring($candidateVersionPrefix.Length)
    # These expressions require one lowercase SHA-256 digest and one bounded Sema identity.
    if ($candidateSha256 -notmatch '^[0-9a-f]{64}$' -or
        $candidateVersion -notmatch '^sema [0-9A-Za-z][0-9A-Za-z.+-]{0,63}$') {
      Stop-SemaInstall 7 "fresh installer transaction state contains invalid evidence"
    }
    return [pscustomobject]@{
      Mode = "fresh"
      CandidateSha256 = $candidateSha256
      CandidateVersion = $candidateVersion
    }
  }
  if ($lines[0] -cne "SEMA-INSTALL-STATE-1") {
    Stop-SemaInstall 7 "installer transaction state has an unsupported version"
  }
  $oldSha256 = $lines[1].Replace("old_sha256=", "")
  $oldVersion = $lines[2].Replace("old_version=", "")
  $candidateSha256 = $lines[3].Replace("candidate_sha256=", "")
  $candidateVersion = $lines[4].Replace("candidate_version=", "")
  if (-not $lines[1].StartsWith("old_sha256=") -or
      -not $lines[2].StartsWith("old_version=") -or
      -not $lines[3].StartsWith("candidate_sha256=") -or
      -not $lines[4].StartsWith("candidate_version=")) {
    Stop-SemaInstall 7 "installer transaction state has invalid keys"
  }
  # These expressions require exact lowercase SHA-256 digests and bounded Sema identities.
  if ($oldSha256 -notmatch '^[0-9a-f]{64}$' -or
      $candidateSha256 -notmatch '^[0-9a-f]{64}$' -or
      $oldVersion -notmatch '^sema [0-9A-Za-z][0-9A-Za-z.+-]{0,63}$' -or
      $candidateVersion -notmatch '^sema [0-9A-Za-z][0-9A-Za-z.+-]{0,63}$') {
    Stop-SemaInstall 7 "installer transaction state contains invalid evidence"
  }
  return [pscustomobject]@{
    Mode = "replace"
    OldSha256 = $oldSha256
    OldVersion = $oldVersion
    CandidateSha256 = $candidateSha256
    CandidateVersion = $candidateVersion
  }
}

function Assert-BoundBinary {
  param(
    [string]$Path,
    [string]$Sha256,
    [string]$Version,
    [string]$WorkingDirectory,
    [string]$Label
  )
  if ((Get-FileSha256 $Path 7) -cne $Sha256) {
    Stop-SemaInstall 7 "$Label digest does not match transaction state"
  }
  Assert-SemaHealth $Path $Version $WorkingDirectory 7
}

function Resolve-InterruptedTransaction {
  param(
    [string]$Destination,
    [string]$Backup,
    [string]$Recovery,
    [string]$StatePath,
    [string]$WorkingDirectory
  )
  $hasState = $null -ne (Get-ExistingAttributes $StatePath)
  $hasBackup = $null -ne (Get-ExistingAttributes $Backup)
  $hasRecovery = $null -ne (Get-ExistingAttributes $Recovery)
  if (-not $hasState) {
    if ($hasBackup -or $hasRecovery) {
      Stop-SemaInstall 7 "unbound installer recovery artifacts require manual review"
    }
    return "none"
  }

  $state = Read-TransactionState $StatePath
  if ($state.Mode -eq "fresh") {
    if ($hasBackup -or $hasRecovery) {
      Stop-SemaInstall 7 "fresh transaction must not have replacement recovery artifacts"
    }
    if ($null -eq (Get-ExistingAttributes $Destination)) {
      Remove-SafeFile $StatePath
      return "fresh-absent"
    }
    $destinationSha256 = Get-FileSha256 $Destination 7
    if ($destinationSha256 -cne $state.CandidateSha256) {
      Stop-SemaInstall 7 "fresh transaction destination contains foreign bytes"
    }
    try {
      Assert-SemaHealth $Destination $state.CandidateVersion $WorkingDirectory 7
    } catch {
      if ((Get-FileSha256 $Destination 7) -ceq $state.CandidateSha256) {
        Remove-SafeFile $Destination
        Remove-SafeFile $StatePath
        return "fresh-absent"
      }
      Stop-SemaInstall 7 "fresh transaction destination changed during recovery"
    }
    Remove-SafeFile $StatePath
    return "candidate"
  }
  if ($hasBackup) {
    Assert-BoundBinary $Backup $state.OldSha256 $state.OldVersion $WorkingDirectory "backup"
    if ($hasRecovery) {
      Assert-RegularFile $Recovery "non-authoritative rollback artifact" 7
      Remove-SafeFile $Recovery
    }
    if ($null -eq (Get-ExistingAttributes $Destination)) {
      [System.IO.File]::Move($Backup, $Destination)
    } else {
      Assert-RegularFile $Destination "install destination" 7
      [System.IO.File]::Replace($Backup, $Destination, $Recovery, $true)
      Remove-SafeFile $Recovery
    }
    Assert-BoundBinary $Destination $state.OldSha256 $state.OldVersion $WorkingDirectory "restored binary"
    Remove-SafeFile $StatePath
    return "old"
  }

  if ($hasRecovery) {
    Assert-RegularFile $Recovery "installer rollback artifact" 7
    if ((Get-FileSha256 $Recovery 7) -cne $state.CandidateSha256) {
      Stop-SemaInstall 7 "installer rollback artifact is not the bound candidate"
    }
    Remove-SafeFile $Recovery
  }

  if ($null -eq (Get-ExistingAttributes $Destination)) {
    Stop-SemaInstall 7 "transaction state has neither destination nor backup"
  }
  $destinationSha256 = Get-FileSha256 $Destination 7
  if ($destinationSha256 -ceq $state.OldSha256) {
    Assert-SemaHealth $Destination $state.OldVersion $WorkingDirectory 7
    Remove-SafeFile $StatePath
    return "old"
  }
  if ($destinationSha256 -ceq $state.CandidateSha256) {
    Assert-SemaHealth $Destination $state.CandidateVersion $WorkingDirectory 7
    Remove-SafeFile $StatePath
    return "candidate"
  }
  Stop-SemaInstall 7 "transaction destination is not bound to old or candidate evidence"
}

function Install-SemaBinary {
  param(
    [string]$BuiltBinary,
    [string]$Destination,
    [uint16]$ExpectedMachine,
    [string]$ExpectedVersion,
    [string]$WorkingDirectory,
    [scriptblock]$AfterReplace,
    [scriptblock]$BeforeFreshMove
  )
  $prefix = [System.IO.Path]::GetDirectoryName($Destination)
  $token = [System.Guid]::NewGuid().ToString("N")
  $staged = Join-Path $prefix ".sema.install.$token.exe"
  $backup = Join-Path $prefix ".sema.exe.backup"
  $recovery = Join-Path $prefix ".sema.exe.rollback"
  $statePath = Join-Path $prefix ".sema.install.state"
  if ($null -ne (Get-ExistingAttributes $staged)) {
    Stop-SemaInstall 6 "installer staging path unexpectedly exists"
  }

  try {
    [System.IO.File]::Copy($BuiltBinary, $staged, $false)
    Assert-PeMachine $staged $ExpectedMachine
    Assert-SemaHealth $staged $ExpectedVersion $WorkingDirectory
    $candidateSha256 = Get-FileSha256 $staged
    if ($null -eq (Get-ExistingAttributes $Destination)) {
      Write-FreshTransactionState $statePath $candidateSha256 $ExpectedVersion
      $movedCandidate = $false
      try {
        & $BeforeFreshMove
        [System.IO.File]::Move($staged, $Destination)
        $movedCandidate = $true
        & $AfterReplace
        if ((Get-FileSha256 $Destination) -cne $candidateSha256) {
          Stop-SemaInstall 7 "fresh destination no longer has candidate identity"
        }
        Assert-SemaHealth $Destination $ExpectedVersion $WorkingDirectory
        Remove-SafeFile $statePath
      } catch {
        $stillOwned = $false
        if ($movedCandidate -and $null -ne (Get-ExistingAttributes $Destination)) {
          try { $stillOwned = (Get-FileSha256 $Destination) -ceq $candidateSha256 } catch { }
        }
        if ($stillOwned) {
          Remove-SafeFile $Destination
          Remove-SafeFile $statePath
          Stop-SemaInstall 7 "fresh installation failed and the owned candidate was removed"
        }
        if (-not $movedCandidate -and $null -eq (Get-ExistingAttributes $Destination)) {
          Remove-SafeFile $statePath
        }
        Stop-SemaInstall 7 "fresh installation failed after destination ownership changed; left untouched"
      }
      return
    }

    $oldVersion = Get-SemaVersionOutput $Destination $WorkingDirectory
    $oldSha256 = Get-FileSha256 $Destination
    Write-TransactionState $statePath $oldSha256 $oldVersion $candidateSha256 $ExpectedVersion
    try {
      [System.IO.File]::Replace($staged, $Destination, $backup, $true)
      & $AfterReplace
      if ((Get-FileSha256 $Destination) -cne $candidateSha256) {
        Stop-SemaInstall 7 "replacement destination no longer has candidate identity"
      }
      Assert-SemaHealth $Destination $ExpectedVersion $WorkingDirectory
      Remove-SafeFile $backup
      Remove-SafeFile $statePath
    } catch {
      $recovered = Resolve-InterruptedTransaction $Destination $backup $recovery $statePath $WorkingDirectory
      if ($recovered -eq "old") {
        Stop-SemaInstall 7 "transactional replacement failed and the bound old binary was restored"
      }
      Stop-SemaInstall 7 "transactional replacement failed without a recoverable old binary"
    }
  } finally {
    Remove-SafeFile $staged
  }
}

function Invoke-SemaInstall {
  param(
    [string]$SelectedFeatures = "",
    [string]$InstallPrefix = "$env:USERPROFILE\.sema\bin",
    [string]$SelectedTarget = "",
    [scriptblock]$AfterReplace = {},
    [scriptblock]$BuildRunner = $null,
    [scriptblock]$BeforeFreshMove = {}
  )
  $script:SemaInstallExitCode = 1
  if ([string]::IsNullOrWhiteSpace($InstallPrefix)) {
    Stop-SemaInstall 2 "install prefix must not be empty"
  }
  Assert-Features $SelectedFeatures
  if ($SelectedTarget -ne "") { [void](Get-TargetMachine $SelectedTarget) }
  $cargoSource = Resolve-CargoApplication
  $repositoryRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot ".."))
  $cargoHostTarget = Get-CargoHostTarget $cargoSource $repositoryRoot
  $effectiveTarget = $SelectedTarget
  if ($effectiveTarget -eq "" -and
      -not [string]::IsNullOrWhiteSpace($env:CARGO_BUILD_TARGET)) {
    $effectiveTarget = $env:CARGO_BUILD_TARGET
  }
  if ($effectiveTarget -eq "") { $effectiveTarget = $cargoHostTarget }
  if ($effectiveTarget -cne $cargoHostTarget) {
    Stop-SemaInstall 2 "live install target must exactly match the cargo.exe host target"
  }
  $expectedMachine = Get-TargetMachine $effectiveTarget
  if ($expectedMachine -ne (Get-HostMachine)) {
    Stop-SemaInstall 2 "cross-architecture targets cannot be installed as the live Sema CLI"
  }
  $expectedVersion = "sema $(Get-WorkspaceVersion $repositoryRoot)"
  if ([System.IO.Path]::IsPathRooted($InstallPrefix)) {
    $fullPrefix = [System.IO.Path]::GetFullPath($InstallPrefix)
  } else {
    $fullPrefix = [System.IO.Path]::GetFullPath((Join-Path $repositoryRoot $InstallPrefix))
  }
  Assert-SafePrefix $fullPrefix
  [System.IO.Directory]::CreateDirectory($fullPrefix) | Out-Null
  Assert-SafePrefix $fullPrefix

  $destination = Join-Path $fullPrefix "sema.exe"
  $backup = Join-Path $fullPrefix ".sema.exe.backup"
  $recovery = Join-Path $fullPrefix ".sema.exe.rollback"
  $statePath = Join-Path $fullPrefix ".sema.install.state"
  $lockPath = Join-Path $fullPrefix ".sema.install.lock"
  foreach ($path in @($destination, $backup, $recovery, $statePath, $lockPath)) {
    Assert-NoReparsePath $path "installer path"
  }

  $lock = $null
  $ownsLock = $false
  $originalLocation = Get-Location
  try {
    try {
      $lock = [System.IO.File]::Open(
        $lockPath,
        [System.IO.FileMode]::OpenOrCreate,
        [System.IO.FileAccess]::ReadWrite,
        [System.IO.FileShare]::None
      )
      $ownsLock = $true
    } catch [System.IO.IOException] {
      Stop-SemaInstall 7 "another Sema installation is active or the install lock is unavailable"
    }
    Assert-NoReparsePath $lockPath "installer lock"
    [void](Resolve-InterruptedTransaction $destination $backup $recovery $statePath $repositoryRoot)
    Set-Location $repositoryRoot
    Write-Host "== building sema (release, locked, target $effectiveTarget) =="
    $arguments = @(
      "build", "--release", "--locked", "--quiet", "-p", "sema-cli",
      "--target", $effectiveTarget
    )
    if ($SelectedFeatures -ne "") { $arguments += @("--features", $SelectedFeatures) }
    $builtBinary = Get-BuiltBinaryPath $repositoryRoot $effectiveTarget
    Invoke-SemaBuild $cargoSource $arguments $repositoryRoot $builtBinary `
      $expectedVersion $BuildRunner
    Assert-PeMachine $builtBinary $expectedMachine
    Assert-SemaHealth $builtBinary $expectedVersion $repositoryRoot
    Install-SemaBinary $builtBinary $destination $expectedMachine $expectedVersion `
      $repositoryRoot $AfterReplace $BeforeFreshMove
  } finally {
    Set-Location $originalLocation
    if ($null -ne $lock) { $lock.Dispose() }
    if ($ownsLock) { Remove-SafeFile $lockPath }
  }

  Write-Host "installed: $destination"
  Write-Host "note: add $fullPrefix to your PATH (System > Environment Variables)."
  Write-Host "done. try:  sema run examples\graphrag"
}

if (-not $script:SemaInstallDotSourced) {
  try {
    Invoke-SemaInstall $Features $Prefix $Target
    exit 0
  } catch {
    $message = $_.Exception.Message.Replace("`r", " ").Replace("`n", " ")
    if ($message.Length -gt 512) { $message = $message.Substring(0, 512) }
    [Console]::Error.WriteLine("sema install failed: $message")
    exit $script:SemaInstallExitCode
  }
}
