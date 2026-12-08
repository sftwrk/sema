param(
  [string]$Installer = (Join-Path $PSScriptRoot "install.ps1")
)

$ErrorActionPreference = "Stop"
if ($env:OS -ne "Windows_NT") { throw "test_install_windows.ps1 requires Windows" }
. $Installer

function Assert-True {
  param([bool]$Condition, [string]$Message)
  if (-not $Condition) { throw $Message }
}

function Assert-InstallFailure {
  param([int]$ExpectedCode, [scriptblock]$Action)
  try { & $Action } catch {
    Assert-True ($script:SemaInstallExitCode -eq $ExpectedCode) (
      "expected installer exit code $ExpectedCode, found $script:SemaInstallExitCode"
    )
    return
  }
  throw "expected installer failure with exit code $ExpectedCode"
}

function Compile-TestRustProgram {
  param([string]$Source, [string]$Output, [string]$Target)
  [System.IO.Directory]::CreateDirectory([System.IO.Path]::GetDirectoryName($Output)) | Out-Null
  $sourcePath = Join-Path $script:TestRoot (
    "fixture-{0}.rs" -f [System.Guid]::NewGuid().ToString("N")
  )
  try {
    [System.IO.File]::WriteAllText($sourcePath, $Source)
    $global:LASTEXITCODE = 0
    & $script:RustcSource --edition=2021 --target $Target -C opt-level=0 `
      -o $Output $sourcePath
    if ($LASTEXITCODE -ne 0) { throw "rustc fixture build failed: $LASTEXITCODE" }
  } finally {
    if ([System.IO.File]::Exists($sourcePath)) { [System.IO.File]::Delete($sourcePath) }
  }
}

function Write-TestSemaExecutable {
  param(
    [string]$Output,
    [string]$Version,
    [int]$Marker,
    [string]$Target,
    [bool]$ExtraVersionBlank = $false
  )
  $extraVersionLine = if ($ExtraVersionBlank) { "        println!();" } else { "" }
  $source = @"
use std::{env, process};
fn main() {
    let argument = env::args().nth(1).unwrap_or_default();
    if argument == "--version" {
        if env::var("SEMA_TEST_FAIL_LIVE").ok().as_deref() == Some("1") {
            let executable = env::current_exe().unwrap();
            if executable.file_name().and_then(|name| name.to_str()) == Some("sema.exe") {
                process::exit(31);
            }
        }
        println!("$Version");
$extraVersionLine
    } else if argument == "--installer-marker" {
        println!("$Marker");
    } else {
        process::exit(64);
    }
}
"@
  Compile-TestRustProgram $source $Output $Target
}

function Write-FakePeHeader {
  param([string]$Path, [uint16]$Machine)
  [System.IO.Directory]::CreateDirectory([System.IO.Path]::GetDirectoryName($Path)) | Out-Null
  $bytes = [byte[]]::new(512)
  $bytes[0] = 0x4D
  $bytes[1] = 0x5A
  [System.Array]::Copy([System.BitConverter]::GetBytes([uint32]128), 0, $bytes, 60, 4)
  [System.Array]::Copy([System.BitConverter]::GetBytes([uint32]0x00004550), 0, $bytes, 128, 4)
  [System.Array]::Copy([System.BitConverter]::GetBytes($Machine), 0, $bytes, 132, 2)
  [System.IO.File]::WriteAllBytes($Path, $bytes)
}

$script:TestRoot = Join-Path ([System.IO.Path]::GetTempPath()) (
  "sema-install-windows-{0}" -f [System.Guid]::NewGuid().ToString("N")
)
$repositoryRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot ".."))
$cargoCommands = @(
  Microsoft.PowerShell.Core\Get-Command cargo.exe -CommandType Application -All `
    -ErrorAction SilentlyContinue
)
$rustcCommands = @(
  Microsoft.PowerShell.Core\Get-Command rustc.exe -CommandType Application -All `
    -ErrorAction SilentlyContinue
)
if ($cargoCommands.Count -eq 0 -or $rustcCommands.Count -eq 0) {
  throw "Windows installer lifecycle tests require native cargo.exe and rustc.exe"
}
$nativeCargoSource = $cargoCommands[0].Source
$script:RustcSource = $rustcCommands[0].Source
$nativeTarget = Get-CargoHostTarget $nativeCargoSource $repositoryRoot
$hostMachine = Get-HostMachine
$expectedVersion = "sema $(Get-WorkspaceVersion $repositoryRoot)"
$oldCargoTargetDir = $env:CARGO_TARGET_DIR
$oldCargoBuildTarget = $env:CARGO_BUILD_TARGET
$oldPath = $env:PATH
$oldFailLive = $env:SEMA_TEST_FAIL_LIVE
$oldNativePreferenceVariable = Get-Variable PSNativeCommandUseErrorActionPreference `
  -ErrorAction SilentlyContinue
$hadNativePreference = $null -ne $oldNativePreferenceVariable
$oldNativePreference = if ($hadNativePreference) {
  $oldNativePreferenceVariable.Value
} else { $null }
$global:SemaFixtureMode = "healthy"
$global:SemaFixtureMarker = 1
$global:SemaFixtureVersion = ""
$global:SemaFixtureExtraBlank = $false
$global:SemaFakeBuildExitCode = 0

$script:BuildRunner = {
  param($CargoSource, $Arguments, $RepositoryRoot, $BuiltBinary, $ExpectedVersion)
  $global:SemaResolvedCargoSource = $CargoSource
  $global:SemaCapturedCargoArguments = @($Arguments)
  if ($global:SemaFakeBuildExitCode -ne 0) { return $global:SemaFakeBuildExitCode }
  $targetIndex = [System.Array]::IndexOf($Arguments, "--target")
  if ($targetIndex -lt 0) { throw "build runner did not receive explicit --target" }
  $buildTarget = $Arguments[$targetIndex + 1]
  if ($global:SemaFixtureMode -eq "header-only") {
    Write-FakePeHeader $BuiltBinary (Get-TargetMachine $buildTarget)
  } else {
    $version = $global:SemaFixtureVersion
    if ($version -eq "") { $version = $ExpectedVersion }
    Write-TestSemaExecutable $BuiltBinary $version $global:SemaFixtureMarker `
      $buildTarget $global:SemaFixtureExtraBlank
  }
  return 0
}

function Invoke-TestInstall {
  param(
    [string]$InstallPrefix,
    [string]$SelectedTarget = "",
    [scriptblock]$AfterReplace = {},
    [scriptblock]$BeforeFreshMove = {}
  )
  Invoke-SemaInstall -InstallPrefix $InstallPrefix -SelectedTarget $SelectedTarget `
    -AfterReplace $AfterReplace -BuildRunner $script:BuildRunner `
    -BeforeFreshMove $BeforeFreshMove
}

function global:cargo { throw "a cargo function must never be invoked" }

try {
  [System.IO.Directory]::CreateDirectory($script:TestRoot) | Out-Null
  $env:CARGO_TARGET_DIR = Join-Path $script:TestRoot "target"
  $env:CARGO_BUILD_TARGET = ""
  $env:SEMA_TEST_FAIL_LIVE = ""

  $prefix = Join-Path $script:TestRoot "prefix"
  $destination = Join-Path $prefix "sema.exe"
  Invoke-TestInstall $prefix
  Assert-True ([System.IO.File]::Exists($destination)) "fresh install did not create sema.exe"
  Assert-True ($global:SemaResolvedCargoSource -ieq $nativeCargoSource) (
    "build injection masked strict cargo.exe application resolution"
  )
  Assert-True ($global:SemaCapturedCargoArguments -contains "--locked") (
    "Cargo build did not use --locked"
  )
  $targetIndex = [System.Array]::IndexOf($global:SemaCapturedCargoArguments, "--target")
  Assert-True ($targetIndex -ge 0) "Cargo build did not force an explicit --target"
  Assert-True ($global:SemaCapturedCargoArguments[$targetIndex + 1] -ceq $nativeTarget) (
    "Cargo build target did not match the resolved native target"
  )
  Assert-SemaHealth $destination $expectedVersion $repositoryRoot

  $global:SemaFixtureMarker = 2
  $global:SemaSawAtomicLiveAndBackup = $false
  Invoke-TestInstall $prefix "" {
    $global:SemaSawAtomicLiveAndBackup =
      [System.IO.File]::Exists($destination) -and
      [System.IO.File]::Exists((Join-Path $prefix ".sema.exe.backup"))
  }
  Assert-True $global:SemaSawAtomicLiveAndBackup (
    "replacement did not preserve live and backup paths during post-check"
  )
  Assert-True (-not [System.IO.File]::Exists((Join-Path $prefix ".sema.install.state"))) (
    "successful replacement left transaction state"
  )

  $oldSha256 = Get-FileSha256 $destination
  $global:SemaFixtureMarker = 3
  Assert-InstallFailure 7 {
    Invoke-TestInstall $prefix "" { $env:SEMA_TEST_FAIL_LIVE = "1" }
  }
  $env:SEMA_TEST_FAIL_LIVE = ""
  Assert-True ((Get-FileSha256 $destination) -ceq $oldSha256) (
    "post-replacement live health failure did not restore the old binary"
  )

  $freshRollbackPrefix = Join-Path $script:TestRoot "fresh-rollback"
  Assert-InstallFailure 7 {
    Invoke-TestInstall $freshRollbackPrefix "" { throw "injected fresh failure" }
  }
  Assert-True (-not [System.IO.File]::Exists((Join-Path $freshRollbackPrefix "sema.exe"))) (
    "failed fresh install left its owned candidate behind"
  )
  Assert-True (-not [System.IO.File]::Exists((Join-Path $freshRollbackPrefix ".sema.install.state"))) (
    "failed owned fresh install left transaction state"
  )

  $foreign = Join-Path $script:TestRoot "foreign.exe"
  Write-TestSemaExecutable $foreign $expectedVersion 99 $nativeTarget
  $foreignSha256 = Get-FileSha256 $foreign
  $unownedPrefix = Join-Path $script:TestRoot "unowned-prefix"
  $unownedDestination = Join-Path $unownedPrefix "sema.exe"
  Assert-InstallFailure 7 {
    Invoke-TestInstall $unownedPrefix "" {
      [System.IO.File]::Delete($unownedDestination)
      [System.IO.File]::Copy($foreign, $unownedDestination)
    }
  }
  Assert-True ((Get-FileSha256 $unownedDestination) -ceq $foreignSha256) (
    "fresh failure deleted or changed an unowned replacement destination"
  )

  $moveFailurePrefix = Join-Path $script:TestRoot "move-failure-prefix"
  $moveFailureDestination = Join-Path $moveFailurePrefix "sema.exe"
  Assert-InstallFailure 7 {
    Invoke-TestInstall $moveFailurePrefix "" {} {
      [System.IO.File]::Copy($foreign, $moveFailureDestination)
    }
  }
  Assert-True ((Get-FileSha256 $moveFailureDestination) -ceq $foreignSha256) (
    "failed fresh Move deleted an unowned destination"
  )

  $global:SemaFixtureMode = "header-only"
  $invalidPePrefix = Join-Path $script:TestRoot "valid-header-nonrunning"
  Assert-InstallFailure 5 { Invoke-TestInstall $invalidPePrefix }
  Assert-True (-not [System.IO.File]::Exists((Join-Path $invalidPePrefix "sema.exe"))) (
    "valid-header non-running fixture reached the live destination"
  )
  $global:SemaFixtureMode = "healthy"

  $global:SemaFixtureVersion = "sema 9.9.9"
  $wrongVersionPrefix = Join-Path $script:TestRoot "wrong-version"
  Assert-InstallFailure 5 { Invoke-TestInstall $wrongVersionPrefix }
  Assert-True (-not [System.IO.File]::Exists((Join-Path $wrongVersionPrefix "sema.exe"))) (
    "wrong-version fixture reached the live destination"
  )
  $global:SemaFixtureVersion = ""

  $global:SemaFixtureExtraBlank = $true
  $extraBlankPrefix = Join-Path $script:TestRoot "extra-version-blank"
  Assert-InstallFailure 5 { Invoke-TestInstall $extraBlankPrefix }
  Assert-True (-not [System.IO.File]::Exists((Join-Path $extraBlankPrefix "sema.exe"))) (
    "extra-blank-line version fixture reached the live destination"
  )
  $global:SemaFixtureExtraBlank = $false

  $crossTarget = "x86_64-pc-windows-msvc"
  if ($hostMachine -eq 0x8664) { $crossTarget = "aarch64-pc-windows-msvc" }
  Assert-InstallFailure 2 {
    Invoke-TestInstall (Join-Path $script:TestRoot "cross-target") $crossTarget
  }
  $sameMachineTargets = @{
    "x86_64-pc-windows-msvc" = "x86_64-pc-windows-gnu"
    "x86_64-pc-windows-gnu" = "x86_64-pc-windows-msvc"
    "x86_64-pc-windows-gnullvm" = "x86_64-pc-windows-msvc"
    "i686-pc-windows-msvc" = "i686-pc-windows-gnu"
    "i686-pc-windows-gnu" = "i686-pc-windows-msvc"
    "aarch64-pc-windows-msvc" = "aarch64-pc-windows-gnullvm"
    "aarch64-pc-windows-gnullvm" = "aarch64-pc-windows-msvc"
  }
  $sameMachineForeignTarget = $sameMachineTargets[$nativeTarget]
  Assert-True ($null -ne $sameMachineForeignTarget) "native target lacks a foreign-ABI test peer"
  Assert-InstallFailure 2 {
    Invoke-TestInstall (Join-Path $script:TestRoot "foreign-abi-target") `
      $sameMachineForeignTarget
  }

  Assert-InstallFailure 2 { Invoke-SemaInstall -SelectedFeatures "bad feature" -InstallPrefix $prefix }
  Assert-InstallFailure 2 { Invoke-TestInstall $prefix "not-a-windows-target" }
  Assert-InstallFailure 2 { Invoke-SemaInstall -InstallPrefix "" }
  $engineName = "powershell.exe"
  if ([System.IO.File]::Exists((Join-Path $PSHOME "pwsh.exe"))) { $engineName = "pwsh.exe" }
  # Windows PowerShell 5.1 turns a native command's redirected stderr into error records, which "Stop"
  # makes terminating; the diagnostic under test is that stderr, so it is captured under "Continue" and
  # each record kept as its message text (as pwsh 7 already delivers it).
  $previousErrorAction = $ErrorActionPreference
  $ErrorActionPreference = "Continue"
  try {
    $cliOutput = & (Join-Path $PSHOME $engineName) -NoProfile -ExecutionPolicy Bypass `
      -File $Installer -Features "bad feature" 2>&1 | ForEach-Object { "$_" } | Out-String
    $cliExitCode = $LASTEXITCODE
  } finally {
    $ErrorActionPreference = $previousErrorAction
  }
  Assert-True ($cliExitCode -eq 2) "invalid CLI argument did not return exit code 2"
  Assert-True ($cliOutput.Contains("sema install failed: invalid Cargo feature list")) (
    "invalid CLI argument did not produce the bounded installer diagnostic"
  )
  Assert-True ($cliOutput.Length -le 1024) "invalid CLI diagnostic exceeded its bound"

  $reparseTarget = Join-Path $script:TestRoot "reparse-target"
  [System.IO.Directory]::CreateDirectory($reparseTarget) | Out-Null
  $reparsePrefix = Join-Path $script:TestRoot "reparse-prefix"
  New-Item -ItemType Junction -Path $reparsePrefix -Target $reparseTarget | Out-Null
  Assert-InstallFailure 6 { Invoke-TestInstall $reparsePrefix }

  $destinationReparsePrefix = Join-Path $script:TestRoot "destination-reparse"
  [System.IO.Directory]::CreateDirectory($destinationReparsePrefix) | Out-Null
  New-Item -ItemType Junction -Path (Join-Path $destinationReparsePrefix "sema.exe") `
    -Target $reparseTarget | Out-Null
  Assert-InstallFailure 6 { Invoke-TestInstall $destinationReparsePrefix }

  $backupReparsePrefix = Join-Path $script:TestRoot "backup-reparse"
  Invoke-TestInstall $backupReparsePrefix
  New-Item -ItemType Junction -Path (Join-Path $backupReparsePrefix ".sema.exe.backup") `
    -Target $reparseTarget | Out-Null
  Assert-InstallFailure 6 { Invoke-TestInstall $backupReparsePrefix }

  $recoveryPrefix = Join-Path $script:TestRoot "state-bound-recovery"
  $global:SemaFixtureMarker = 10
  Invoke-TestInstall $recoveryPrefix
  $recoveryDestination = Join-Path $recoveryPrefix "sema.exe"
  $boundOldSha256 = Get-FileSha256 $recoveryDestination
  $boundCandidate = Join-Path $script:TestRoot "bound-candidate.exe"
  Write-TestSemaExecutable $boundCandidate $expectedVersion 11 $nativeTarget
  $boundCandidateSha256 = Get-FileSha256 $boundCandidate
  $boundBackup = Join-Path $recoveryPrefix ".sema.exe.backup"
  $boundState = Join-Path $recoveryPrefix ".sema.install.state"
  Write-TransactionState $boundState $boundOldSha256 $expectedVersion `
    $boundCandidateSha256 $expectedVersion
  [System.IO.File]::Replace($boundCandidate, $recoveryDestination, $boundBackup, $true)
  $global:SemaFakeBuildExitCode = 23
  Assert-InstallFailure 4 { Invoke-TestInstall $recoveryPrefix }
  Assert-True ((Get-FileSha256 $recoveryDestination) -ceq $boundOldSha256) (
    "state-bound recovery accepted a healthy candidate instead of restoring old"
  )
  Assert-True (-not [System.IO.File]::Exists($boundBackup) -and
    -not [System.IO.File]::Exists($boundState)) "state-bound recovery left artifacts"
  $global:SemaFakeBuildExitCode = 0

  $unboundPrefix = Join-Path $script:TestRoot "unbound-backup"
  Invoke-TestInstall $unboundPrefix
  $unboundDestination = Join-Path $unboundPrefix "sema.exe"
  $unboundBackup = Join-Path $unboundPrefix ".sema.exe.backup"
  [System.IO.File]::Move($unboundDestination, $unboundBackup)
  Assert-InstallFailure 7 { Invoke-TestInstall $unboundPrefix }
  Assert-True ([System.IO.File]::Exists($unboundBackup)) (
    "unbound backup was modified instead of failing closed"
  )

  $global:SemaFakeBuildExitCode = 23
  $freshHealthyPrefix = Join-Path $script:TestRoot "fresh-state-healthy"
  [System.IO.Directory]::CreateDirectory($freshHealthyPrefix) | Out-Null
  $freshHealthyDestination = Join-Path $freshHealthyPrefix "sema.exe"
  Write-TestSemaExecutable $freshHealthyDestination $expectedVersion 20 $nativeTarget
  $freshHealthySha256 = Get-FileSha256 $freshHealthyDestination
  $freshHealthyState = Join-Path $freshHealthyPrefix ".sema.install.state"
  Write-FreshTransactionState $freshHealthyState $freshHealthySha256 $expectedVersion
  Assert-InstallFailure 4 { Invoke-TestInstall $freshHealthyPrefix }
  Assert-True ((Get-FileSha256 $freshHealthyDestination) -ceq $freshHealthySha256) (
    "fresh recovery did not accept the exact healthy bound candidate"
  )
  Assert-True (-not [System.IO.File]::Exists($freshHealthyState)) (
    "healthy fresh recovery did not clear transaction state"
  )

  $freshAbsentPrefix = Join-Path $script:TestRoot "fresh-state-absent"
  [System.IO.Directory]::CreateDirectory($freshAbsentPrefix) | Out-Null
  $freshAbsentCandidate = Join-Path $script:TestRoot "fresh-absent-candidate.exe"
  Write-TestSemaExecutable $freshAbsentCandidate $expectedVersion 21 $nativeTarget
  $freshAbsentState = Join-Path $freshAbsentPrefix ".sema.install.state"
  Write-FreshTransactionState $freshAbsentState `
    (Get-FileSha256 $freshAbsentCandidate) $expectedVersion
  Assert-InstallFailure 4 { Invoke-TestInstall $freshAbsentPrefix }
  Assert-True (-not [System.IO.File]::Exists($freshAbsentState) -and
    -not [System.IO.File]::Exists((Join-Path $freshAbsentPrefix "sema.exe"))) (
    "absent-destination fresh recovery did not clear state and proceed"
  )

  $freshBadPrefix = Join-Path $script:TestRoot "fresh-state-final-name-bad"
  [System.IO.Directory]::CreateDirectory($freshBadPrefix) | Out-Null
  $freshBadDestination = Join-Path $freshBadPrefix "sema.exe"
  Write-TestSemaExecutable $freshBadDestination $expectedVersion 22 $nativeTarget
  $freshBadSha256 = Get-FileSha256 $freshBadDestination
  $freshBadState = Join-Path $freshBadPrefix ".sema.install.state"
  Write-FreshTransactionState $freshBadState $freshBadSha256 $expectedVersion
  $env:SEMA_TEST_FAIL_LIVE = "1"
  Assert-InstallFailure 4 { Invoke-TestInstall $freshBadPrefix }
  $env:SEMA_TEST_FAIL_LIVE = ""
  Assert-True (-not [System.IO.File]::Exists($freshBadDestination) -and
    -not [System.IO.File]::Exists($freshBadState)) (
    "final-name unhealthy bound candidate was not removed during fresh recovery"
  )

  $freshNonrunningPrefix = Join-Path $script:TestRoot "fresh-state-nonrunning"
  $freshNonrunningDestination = Join-Path $freshNonrunningPrefix "sema.exe"
  Write-FakePeHeader $freshNonrunningDestination $hostMachine
  $freshNonrunningState = Join-Path $freshNonrunningPrefix ".sema.install.state"
  Write-FreshTransactionState $freshNonrunningState `
    (Get-FileSha256 $freshNonrunningDestination) $expectedVersion
  Assert-InstallFailure 4 { Invoke-TestInstall $freshNonrunningPrefix }
  Assert-True (-not [System.IO.File]::Exists($freshNonrunningDestination) -and
    -not [System.IO.File]::Exists($freshNonrunningState)) (
    "non-running bound candidate was not removed during fresh recovery"
  )

  $freshForeignPrefix = Join-Path $script:TestRoot "fresh-state-foreign"
  [System.IO.Directory]::CreateDirectory($freshForeignPrefix) | Out-Null
  $freshForeignBound = Join-Path $script:TestRoot "fresh-foreign-bound.exe"
  Write-TestSemaExecutable $freshForeignBound $expectedVersion 23 $nativeTarget
  $freshForeignDestination = Join-Path $freshForeignPrefix "sema.exe"
  [System.IO.File]::Copy($foreign, $freshForeignDestination)
  $freshForeignSha256 = Get-FileSha256 $freshForeignDestination
  $freshForeignState = Join-Path $freshForeignPrefix ".sema.install.state"
  Write-FreshTransactionState $freshForeignState `
    (Get-FileSha256 $freshForeignBound) $expectedVersion
  Assert-InstallFailure 7 { Invoke-TestInstall $freshForeignPrefix }
  Assert-True ((Get-FileSha256 $freshForeignDestination) -ceq $freshForeignSha256) (
    "foreign fresh destination was modified during fail-closed recovery"
  )
  Assert-True ([System.IO.File]::Exists($freshForeignState)) (
    "foreign fresh destination unexpectedly cleared binding state"
  )
  $global:SemaFakeBuildExitCode = 0

  $fakeCargoDirectory = Join-Path $script:TestRoot "fake-cargo"
  $fakeCargo = Join-Path $fakeCargoDirectory "cargo.exe"
  $fakeCargoSource = @"
use std::{env, process};
fn main() {
    if env::args().nth(1).as_deref() == Some("-Vv") {
        println!("cargo 1.0.0");
        println!("host: $nativeTarget");
    } else {
        process::exit(23);
    }
}
"@
  Compile-TestRustProgram $fakeCargoSource $fakeCargo $nativeTarget
  $env:PATH = "$fakeCargoDirectory;$oldPath"
  $global:PSNativeCommandUseErrorActionPreference = $true
  Assert-InstallFailure 4 {
    Invoke-SemaInstall -InstallPrefix (Join-Path $script:TestRoot "native-build-failure") `
      -SelectedTarget $nativeTarget
  }
  $env:PATH = $oldPath

  Write-Host "Windows installer lifecycle: PASS"
} finally {
  $env:CARGO_TARGET_DIR = $oldCargoTargetDir
  $env:CARGO_BUILD_TARGET = $oldCargoBuildTarget
  $env:SEMA_TEST_FAIL_LIVE = $oldFailLive
  $env:PATH = $oldPath
  if ($hadNativePreference) {
    $global:PSNativeCommandUseErrorActionPreference = $oldNativePreference
  } else {
    Remove-Variable PSNativeCommandUseErrorActionPreference -Scope Global `
      -ErrorAction SilentlyContinue
  }
  Remove-Item Function:\cargo -ErrorAction SilentlyContinue
  if ([System.IO.Directory]::Exists($script:TestRoot)) {
    Remove-Item -LiteralPath $script:TestRoot -Recurse -Force
  }
}
