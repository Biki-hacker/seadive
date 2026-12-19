param(
    [int]$Iterations = 25,
    [int]$StartupRuns = 10,
    [switch]$IncludeCapture = $true,
    [switch]$Json = $false
)

$ErrorActionPreference = 'Stop'

Write-Host "==> Building release binaries"
cargo build --release --workspace
if ($LASTEXITCODE -ne 0) {
    throw "Release build failed ($LASTEXITCODE)"
}

$exe = Join-Path $PSScriptRoot "..\target\release\seadive.exe"

# Warm up binary/filesystem cache once before timing startup runs.
& $exe doctor --json | Out-Null
if ($LASTEXITCODE -ne 0) {
    throw "Warmup invocation failed ($LASTEXITCODE)"
}

$startupMs = New-Object System.Collections.Generic.List[double]
for ($i = 0; $i -lt $StartupRuns; $i++) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    & $exe doctor --json | Out-Null
    $sw.Stop()
    if ($LASTEXITCODE -ne 0) {
        throw "Startup run $i failed ($LASTEXITCODE)"
    }
    $startupMs.Add($sw.Elapsed.TotalMilliseconds)
}
$sortedStartup = $startupMs | Sort-Object
$p50Idx = [Math]::Min([int][Math]::Ceiling(0.50 * $sortedStartup.Count) - 1, $sortedStartup.Count - 1)
$p95Idx = [Math]::Min([int][Math]::Ceiling(0.95 * $sortedStartup.Count) - 1, $sortedStartup.Count - 1)
$startupP50 = [Math]::Round($sortedStartup[$p50Idx], 2)
$startupP95 = [Math]::Round($sortedStartup[$p95Idx], 2)
$startupMax = [Math]::Round($sortedStartup[$sortedStartup.Count - 1], 2)

Write-Host ("warm_startup         n={0,-3} min={1:F2}ms p50={2:F2}ms p95={3:F2}ms max={4:F2}ms" -f $sortedStartup.Count, $sortedStartup[0], $startupP50, $startupP95, $startupMax)

$argsList = @("benchmark", "--iterations", "$Iterations")
if ($IncludeCapture) {
    $argsList += "--capture"
}
if ($Json) {
    $argsList += "--json"
}

Write-Host "==> Running native Windows benchmarks ($Iterations iterations)"
& $exe @argsList
if ($LASTEXITCODE -ne 0) {
    throw "Benchmark failed ($LASTEXITCODE)"
}
