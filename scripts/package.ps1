param(
    [string]$Version = "0.1.9",
    [switch]$SkipBuild = $false,
    [switch]$SkipInstaller = $false
)

$ErrorActionPreference = 'Stop'
$root = Resolve-Path (Join-Path $PSScriptRoot "..")

if (-not $SkipBuild) {
    Write-Host "==> Building release binaries (seadive + seadive-gui) with path remapping"
    $prevRustFlags = $env:RUSTFLAGS
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
    $rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE ".rustup" }
    $remapFlags = @(
        "--remap-path-prefix=$root=seadive",
        "--remap-path-prefix=$cargoHome=cargo",
        "--remap-path-prefix=$rustupHome=rustup"
    )
    if ($env:USERPROFILE) {
        $remapFlags += "--remap-path-prefix=$env:USERPROFILE=~"
    }
    $env:RUSTFLAGS = ((@($prevRustFlags) + $remapFlags) | Where-Object { $_ -and $_.Trim() -ne "" }) -join " "
    Push-Location $root
    try {
        cargo build --release --workspace
        if ($LASTEXITCODE -ne 0) {
            throw "Release build failed ($LASTEXITCODE)"
        }
    } finally {
        $env:RUSTFLAGS = $prevRustFlags
        Pop-Location
    }
}

$cliExe = Join-Path $root "target\release\seadive.exe"
$guiExe = Join-Path $root "target\release\seadive-gui.exe"
if (-not (Test-Path $cliExe)) {
    throw "Release CLI binary not found at $cliExe"
}
if (-not (Test-Path $guiExe)) {
    throw "Release GUI binary not found at $guiExe"
}

$distRoot = Join-Path $root "dist"
$stageName = "seadive-v$Version-windows-x86_64"
$stageDir = Join-Path $distRoot $stageName
$zipPath = Join-Path $distRoot "$stageName.zip"
$installerPath = Join-Path $distRoot "SeadiveSetup-$Version-x64.exe"

if (Test-Path $stageDir) {
    Remove-Item -Recurse -Force $stageDir
}
if (Test-Path $zipPath) {
    Remove-Item -Force $zipPath
}

New-Item -ItemType Directory -Force -Path (Join-Path $stageDir "docs\benchmarks") | Out-Null

Copy-Item $cliExe (Join-Path $stageDir "seadive.exe")
Copy-Item $guiExe (Join-Path $stageDir "seadive-gui.exe")
Copy-Item (Join-Path $root "assets\seadive.ico") (Join-Path $stageDir "seadive.ico")
Copy-Item (Join-Path $root "README.md") (Join-Path $stageDir "README.md")
Copy-Item (Join-Path $root "LICENSE") (Join-Path $stageDir "LICENSE")
Copy-Item (Join-Path $root "SPEC.md") (Join-Path $stageDir "SPEC.md")
Copy-Item (Join-Path $root "config.example.toml") (Join-Path $stageDir "config.example.toml")
Copy-Item (Join-Path $root "docs\RELEASE_NOTES.md") (Join-Path $stageDir "docs\RELEASE_NOTES.md")
Copy-Item (Join-Path $root "docs\benchmarks\M6-baseline.md") (Join-Path $stageDir "docs\benchmarks\M6-baseline.md")

Write-Host "==> Verifying staged CLI & GUI binaries"
$stagedExe = Join-Path $stageDir "seadive.exe"
$stagedGuiExe = Join-Path $stageDir "seadive-gui.exe"
& $stagedExe --version
if ($LASTEXITCODE -ne 0) {
    throw "Staged CLI binary --version failed ($LASTEXITCODE)"
}
& $stagedExe doctor --json | Out-Null
if ($LASTEXITCODE -ne 0) {
    throw "Staged CLI binary doctor --json failed ($LASTEXITCODE)"
}
$guiProc = Start-Process -FilePath $stagedGuiExe -ArgumentList "--version" -Wait -PassThru -NoNewWindow
if ($guiProc.ExitCode -ne 0) {
    throw "Staged GUI binary --version failed ($($guiProc.ExitCode))"
}
foreach ($bin in @($stagedExe, $stagedGuiExe)) {
    $ascii = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($bin))
    if ($ascii.IndexOf([string]$root, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
        throw "Build path leak detected in $([IO.Path]::GetFileName($bin)): contains '$root'"
    }
    if ($env:USERNAME -and $env:USERNAME.Length -ge 4) {
        $needle = "Users\$($env:USERNAME)"
        $idx = 0
        while (($idx = $ascii.IndexOf($needle, $idx, [StringComparison]::OrdinalIgnoreCase)) -ge 0) {
            $snippet = $ascii.Substring($idx, [Math]::Min(140, $ascii.Length - $idx))
            # aws-lc-sys compiles C sources via MSVC __FILE__, outside rustc --remap-path-prefix.
            if ($snippet -notmatch 'aws-lc|AWS-LC') {
                throw "User profile path leak detected in $([IO.Path]::GetFileName($bin)): $snippet"
            }
            $idx += $needle.Length
        }
    }
}

$filesToHash = Get-ChildItem -Path $stageDir -Recurse -File | Sort-Object FullName
$hashLines = foreach ($f in $filesToHash) {
    $hash = (Get-FileHash -Path $f.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    $rel = $f.FullName.Substring($stageDir.Length + 1).Replace('\', '/')
    "$hash  $rel"
}
Set-Content -Path (Join-Path $stageDir "SHA256SUMS.txt") -Value $hashLines -Encoding UTF8

Compress-Archive -Path $stageDir -DestinationPath $zipPath -Force
$zipHash = (Get-FileHash -Path $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
Write-Host "==> Portable ZIP created: $zipPath"
Write-Host "    SHA256: $zipHash"

if (-not $SkipInstaller) {
    $isccCandidates = @(
        (Get-Command iscc.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue),
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
        (Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"),
        (Join-Path $env:ProgramFiles "Inno Setup 6\ISCC.exe")
    ) | Where-Object { $_ -and (Test-Path $_) }

    $iscc = $isccCandidates | Select-Object -First 1
    if (-not $iscc) {
        throw "Inno Setup compiler (ISCC.exe) not found. Install JRSoftware.InnoSetup or pass -SkipInstaller."
    }

    if (Test-Path $installerPath) {
        Remove-Item -Force $installerPath
    }
    $issScript = Join-Path $root "scripts\installer\seadive.iss"
    Write-Host "==> Building single-file installer with $iscc"
    & $iscc "/DMyAppVersion=$Version" "/DStageDir=$stageDir" $issScript
    if ($LASTEXITCODE -ne 0) {
        throw "Inno Setup build failed ($LASTEXITCODE)"
    }
    if (-not (Test-Path $installerPath)) {
        throw "Expected installer not found at $installerPath"
    }
    $instHash = (Get-FileHash -Path $installerPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $instSizeMb = [Math]::Round((Get-Item $installerPath).Length / 1MB, 2)
    Write-Host "==> Single-file installer created: $installerPath ($instSizeMb MiB)"
    Write-Host "    SHA256: $instHash"
}
