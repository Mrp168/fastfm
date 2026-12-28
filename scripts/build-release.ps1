param(
    [ValidateSet("x64", "arm64", "all")]
    [string]$Arch = "x64",
    [string]$Version = "",
    [switch]$SkipTests,
    [switch]$SkipDiag,
    [switch]$SkipInstaller
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $RepoRoot

if ([string]::IsNullOrWhiteSpace($Version)) {
    $cargo = Get-Content -Raw Cargo.toml
    if ($cargo -match '(?m)^version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        throw "Could not read version from Cargo.toml"
    }
}
$Version = $Version.TrimStart('v')

function Find-Wix {
    $cmd = Get-Command wix -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $p = Join-Path $env:USERPROFILE ".dotnet\tools\wix.exe"
    if (Test-Path $p) { return $p }
    return $null
}

function Find-Arm64Msvc {
    $vsRoots = @()
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (Test-Path $vswhere) {
        $vsRoots += & $vswhere -all -products * -property installationPath
    }
    foreach ($pf in @($env:ProgramFiles, ${env:ProgramFiles(x86)})) {
        if ($pf -and (Test-Path "$pf\Microsoft Visual Studio")) {
            $vsRoots += Get-ChildItem "$pf\Microsoft Visual Studio\*\*" -Directory -ErrorAction SilentlyContinue |
                ForEach-Object { $_.FullName }
        }
    }
    $vsRoots = $vsRoots | Where-Object { $_ -and (Test-Path $_) } | Select-Object -Unique

    $vcDir = $null
    foreach ($root in $vsRoots) {
        $dirs = Get-ChildItem (Join-Path $root "VC\Tools\MSVC\*") -Directory -ErrorAction SilentlyContinue |
            Sort-Object Name -Descending
        foreach ($d in $dirs) {
            $cl   = Join-Path $d.FullName "bin\Hostx64\arm64\cl.exe"
            $link = Join-Path $d.FullName "bin\Hostx64\arm64\link.exe"
            $libe = Join-Path $d.FullName "bin\Hostx64\arm64\lib.exe"
            $vcl  = Join-Path $d.FullName "lib\arm64\vcruntime.lib"
            if ((Test-Path $cl) -and (Test-Path $link) -and (Test-Path $libe) -and (Test-Path $vcl)) {
                $vcDir = $d.FullName
                break
            }
        }
        if ($vcDir) { break }
    }
    if (-not $vcDir) { return $null }

    $sdkRoot = "${env:ProgramFiles(x86)}\Windows Kits\10"
    $sdkVer = Get-ChildItem (Join-Path $sdkRoot "Lib\*") -Directory -ErrorAction SilentlyContinue |
        Sort-Object Name -Descending |
        Where-Object {
            (Test-Path (Join-Path $_.FullName "um\arm64\kernel32.lib")) -and
            (Test-Path (Join-Path $_.FullName "ucrt\arm64\ucrt.lib"))
        } |
        Select-Object -First 1
    if (-not $sdkVer) { return $null }

    $verName = $sdkVer.Name
    $incDirs = @(
        (Join-Path $vcDir "include"),
        (Join-Path $sdkRoot "Include\$verName\ucrt"),
        (Join-Path $sdkRoot "Include\$verName\shared"),
        (Join-Path $sdkRoot "Include\$verName\um"),
        (Join-Path $sdkRoot "Include\$verName\winrt")
    ) | Where-Object { Test-Path $_ }

    $libDirs = @(
        (Join-Path $vcDir "lib\arm64"),
        (Join-Path $sdkRoot "Lib\$verName\ucrt\arm64"),
        (Join-Path $sdkRoot "Lib\$verName\um\arm64")
    ) | Where-Object { Test-Path $_ }

    $atlmfc = Join-Path $vcDir "atlmfc\lib\arm64"
    if (Test-Path $atlmfc) { $libDirs += $atlmfc }

    return @{
        Cl         = Join-Path $vcDir "bin\Hostx64\arm64\cl.exe"
        LibExe     = Join-Path $vcDir "bin\Hostx64\arm64\lib.exe"
        Link       = Join-Path $vcDir "bin\Hostx64\arm64\link.exe"
        HostX64Bin = Join-Path $vcDir "bin\Hostx64\x64"
        Include    = $incDirs
        Lib        = $libDirs
    }
}

function Assert-PeMachine([string]$ExePath, [uint16]$Expected, [string]$Label) {
    $bytes = [System.IO.File]::ReadAllBytes($ExePath)
    $peOff = [BitConverter]::ToInt32($bytes, 0x3C)
    $machine = [BitConverter]::ToUInt16($bytes, $peOff + 4)
    if ($machine -ne $Expected) {
        throw "$Label PE machine mismatch: got 0x$($machine.ToString('X4')), expected 0x$($Expected.ToString('X4'))"
    }
    Write-Host "[ok] $Label PE header: 0x$($machine.ToString('X4')) ($([math]::Round($bytes.Length / 1KB, 1)) KB)"
}

Stop-Process -Name fastfm -Force -ErrorAction SilentlyContinue

$Targets = switch ($Arch) {
    "x64"   { @(@{ Name = "x64";   Triple = "x86_64-pc-windows-msvc";  Pe = [uint16]0x8664 }) }
    "arm64" { @(@{ Name = "arm64"; Triple = "aarch64-pc-windows-msvc"; Pe = [uint16]0xAA64 }) }
    "all"   { @(
                @{ Name = "x64";   Triple = "x86_64-pc-windows-msvc";  Pe = [uint16]0x8664 },
                @{ Name = "arm64"; Triple = "aarch64-pc-windows-msvc"; Pe = [uint16]0xAA64 }
              ) }
}

$DistDir = Join-Path $RepoRoot "dist"
New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
$Wix = if (-not $SkipInstaller) { Find-Wix } else { $null }
$HostArch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x64" }

foreach ($t in $Targets) {
    Write-Host "=== Building fastfm v$Version ($($t.Name) / $($t.Triple)) ==="
    $installed = (rustup target list --installed) -split "`r?`n"
    if ($installed -notcontains $t.Triple) {
        Write-Host "Installing Rust target $($t.Triple)..."
        rustup target add $t.Triple
        if ($LASTEXITCODE -ne 0) { throw "rustup target add $($t.Triple) failed" }
    }

    if (-not $SkipTests -and $t.Name -eq $HostArch) {
        cargo test --target $t.Triple
        if ($LASTEXITCODE -ne 0) { throw "cargo test failed for $($t.Triple)" }
    }

    $savedEnv = @{}
    $tempCfg = $null
    try {
        $cargoArgs = @("build", "--release", "--target", $t.Triple)

        if ($t.Name -eq "arm64" -and $HostArch -eq "x64") {
            $msvc = Find-Arm64Msvc
            if (-not $msvc) {
                throw "MSVC Hostx64\arm64\cl.exe or Windows SDK ARM64 libs not found. Install 'MSVC C++ ARM64/ARM64EC build tools' in Visual Studio Installer."
            }
            Write-Host "[ok] Using ARM64 cl.exe: $($msvc.Cl)"

            foreach ($k in @("CC_aarch64_pc_windows_msvc", "CXX_aarch64_pc_windows_msvc", "AR_aarch64_pc_windows_msvc", "INCLUDE", "PATH")) {
                $savedEnv[$k] = [Environment]::GetEnvironmentVariable($k, "Process")
            }

            $env:CC_aarch64_pc_windows_msvc  = $msvc.Cl
            $env:CXX_aarch64_pc_windows_msvc = $msvc.Cl
            $env:AR_aarch64_pc_windows_msvc  = $msvc.LibExe

            $incJoined = ($msvc.Include -join ";")
            $env:INCLUDE = if ($env:INCLUDE) { "$incJoined;$env:INCLUDE" } else { $incJoined }
            if (Test-Path $msvc.HostX64Bin) {
                $env:PATH = "$env:PATH;$($msvc.HostX64Bin)"
            }

            $flagLines = foreach ($ld in $msvc.Lib) {
                "    '-C', 'link-arg=/LIBPATH:$ld',"
            }
            $tempCfg = Join-Path $env:TEMP "fastfm-arm64-$PID.toml"
            @(
                "[target.aarch64-pc-windows-msvc]"
                "linker = '$($msvc.Link)'"
                "rustflags = ["
                $flagLines
                "]"
            ) | Set-Content -Path $tempCfg -Encoding Ascii
            $cargoArgs += @("--config", $tempCfg)
        }

        & cargo @cargoArgs
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed for $($t.Triple)" }
    } finally {
        foreach ($k in $savedEnv.Keys) {
            [Environment]::SetEnvironmentVariable($k, $savedEnv[$k], "Process")
        }
        if ($tempCfg -and (Test-Path $tempCfg)) {
            Remove-Item -Force $tempCfg
        }
    }

    $BinPath = Join-Path $RepoRoot "target\$($t.Triple)\release\fastfm.exe"
    Assert-PeMachine -ExePath $BinPath -Expected $t.Pe -Label "fastfm ($($t.Name))"

    if (-not $SkipTests -and -not $SkipDiag -and $t.Name -eq $HostArch) {
        $diagProc = Start-Process -FilePath $BinPath -ArgumentList "--diag" -NoNewWindow -Wait -PassThru
        if ($diagProc.ExitCode -ne 0) { throw "fastfm --diag failed for $($t.Name) (exit $($diagProc.ExitCode))" }
    }

    # 1. Portable ZIP
    $StageDir = Join-Path $DistDir "stage-$($t.Name)"
    if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
    New-Item -ItemType Directory -Force -Path $StageDir | Out-Null
    Copy-Item $BinPath (Join-Path $StageDir "fastfm.exe")

    @"
Portable mode marker for fastfm.
While this file exists next to fastfm.exe, config.toml and session.ini are stored
in this folder instead of %APPDATA%\fastfm. Delete this file to use AppData.
"@ | Set-Content -Path (Join-Path $StageDir "portable.txt") -Encoding Ascii

    @"
fastfm v$Version (Windows $($t.Name) Portable)
Native Win32/GDI File Manager

Portable Mode:
  portable.txt is included in this folder, so config.toml and session.ini are
  saved right next to fastfm.exe (nothing is written to %APPDATA%\fastfm).
  Delete portable.txt if you want fastfm to use %APPDATA%\fastfm instead.

Quick Shortcuts:
  Ctrl+,         Settings window (Themes, Behavior, Performance, Windows)
  Ctrl+F         Global instant PC search
  F3             Toggle dual-pane split view
  Alt+P          Toggle Quick Look preview pane
  Alt+Enter      Native Windows Properties
  Ctrl+B         Toggle sidebar

Optional CLI Flags:
  fastfm.exe --install-shell       Add 'Open in fastfm' to Explorer context menu (HKCU)
  fastfm.exe --uninstall-shell     Remove Explorer context menu entry
  fastfm.exe --set-default-fm     Set fastfm as default Windows file manager (HKCU)
  fastfm.exe --unset-default-fm   Restore Windows File Explorer as default
  fastfm.exe --diag               Run built-in diagnostics & speed benchmarks
"@ | Set-Content -Path (Join-Path $StageDir "README.txt") -Encoding Ascii

    $ZipPath = Join-Path $DistDir "fastfm-v$Version-windows-$($t.Name)-portable.zip"
    if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
    Compress-Archive -Path "$StageDir\*" -DestinationPath $ZipPath -CompressionLevel Optimal
    Remove-Item -Recurse -Force $StageDir
    Write-Host "[ok] Portable ZIP: $ZipPath"

    # 2. Windows Installer (.msi via WiX)
    if (-not $SkipInstaller) {
        if ($Wix) {
            $MsiVersion = ($Version -split '-')[0]
            $MsiPath = Join-Path $DistDir "fastfm-v$Version-windows-$($t.Name).msi"
            if (Test-Path $MsiPath) { Remove-Item -Force $MsiPath }
            & $Wix build (Join-Path $RepoRoot "installer\fastfm.wxs") `
                -arch $t.Name `
                -pdbtype none `
                -d "AppVersion=$MsiVersion" `
                -d "BinPath=$BinPath" `
                -d "IconPath=$(Join-Path $RepoRoot 'assets\fastfm.ico')" `
                -o $MsiPath
            if ($LASTEXITCODE -ne 0) { throw "wix build failed for $($t.Name)" }
            Write-Host "[ok] MSI Installer: $MsiPath"
        } else {
            Write-Warning "WiX CLI (wix.exe) not found locally - skipped .msi installer. Install with: dotnet tool install --global wix --version 5.0.2"
        }
    }
}

# 3. SHA256SUMS.txt
$Artifacts = Get-ChildItem -Path $DistDir -File |
    Where-Object { $_.Name -like "fastfm-v$Version-*" -and ($_.Extension -in ".msi", ".zip") } |
    Sort-Object Name

$Sums = foreach ($f in $Artifacts) {
    $h = (Get-FileHash -Path $f.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    "$h  $($f.Name)"
}
$SumFile = Join-Path $DistDir "SHA256SUMS.txt"
$Sums | Set-Content -Path $SumFile -Encoding Ascii
Write-Host "=== Release artifacts in $DistDir ==="
Get-Content $SumFile




