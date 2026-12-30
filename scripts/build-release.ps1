$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$manifestPath = Join-Path $repoRoot "pyrust-ide\Cargo.toml"
$releaseExe = Join-Path $repoRoot "pyrust-ide\target\release\pyrust.exe"
$distRoot = Join-Path $repoRoot "dist"
$stageDir = Join-Path $distRoot "PyRust-IDE-win64"
$zipPath = Join-Path $distRoot "PyRust-IDE-win64.zip"

function Invoke-WithMsvc {
    param([string]$Command)

    if (Get-Command link.exe -ErrorAction SilentlyContinue) {
        cmd /c $Command
        return
    }

    $vcvars = $null
    $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
    if (Test-Path $vswhere) {
        $installPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath 2>$null
        if ($installPath) {
            $candidate = Join-Path $installPath "VC\Auxiliary\Build\vcvars64.bat"
            if (Test-Path $candidate) {
                $vcvars = $candidate
            }
        }
    }

    if (-not $vcvars) {
        $fallback = @(
            "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat",
            "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat",
            "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat"
        )
        foreach ($candidate in $fallback) {
            if (Test-Path $candidate) {
                $vcvars = $candidate
                break
            }
        }
    }

    if ($vcvars) {
        cmd /c "`"$vcvars`" && $Command"
    } else {
        cmd /c $Command
    }
}

Write-Host "==> Running workspace tests..."
Invoke-WithMsvc "cargo test --workspace --manifest-path `"$manifestPath`""
if ($LASTEXITCODE -ne 0) {
    throw "cargo test failed with exit code $LASTEXITCODE"
}

Write-Host "==> Building release binary (pyrust.exe)..."
Invoke-WithMsvc "cargo build --release -p ide-ui --manifest-path `"$manifestPath`""
if ($LASTEXITCODE -ne 0) {
    throw "cargo build --release failed with exit code $LASTEXITCODE"
}

if (-not (Test-Path $releaseExe)) {
    throw "Expected release binary not found at $releaseExe"
}

Write-Host "==> Staging portable package at $stageDir..."
if (Test-Path $stageDir) {
    Remove-Item -Recurse -Force $stageDir
}
New-Item -ItemType Directory -Force -Path $stageDir | Out-Null

Copy-Item -Path $releaseExe -Destination (Join-Path $stageDir "pyrust.exe") -Force
foreach ($doc in @("README.md", "THIRD_PARTY_LICENSES.md", "LICENSE")) {
    $src = Join-Path $repoRoot $doc
    if (Test-Path $src) {
        Copy-Item -Path $src -Destination (Join-Path $stageDir $doc) -Force
    }
}

Write-Host "==> Creating portable archive $zipPath..."
if (Test-Path $zipPath) {
    Remove-Item -Force $zipPath
}
Compress-Archive -Path (Join-Path $stageDir "*") -DestinationPath $zipPath -Force

$exeSizeMb = [math]::Round((Get-Item $releaseExe).Length / 1MB, 2)
$zipSizeMb = [math]::Round((Get-Item $zipPath).Length / 1MB, 2)

Write-Host ""
Write-Host "Release build complete:"
Write-Host ("  Binary : {0} ({1:N2} MB)" -f $releaseExe, $exeSizeMb)
Write-Host ("  Folder : {0}" -f $stageDir)
Write-Host ("  Archive: {0} ({1:N2} MB)" -f $zipPath, $zipSizeMb)
