$ErrorActionPreference = 'Stop'

function Invoke-Step {
    param(
        [Parameter(Mandatory = $true)][string]$Label,
        [Parameter(Mandatory = $true)][scriptblock]$Command
    )
    Write-Host "==> $Label"
    & $Command
    if ($LASTEXITCODE -ne 0) {
        throw "Step failed ($LASTEXITCODE): $Label"
    }
}

Invoke-Step 'cargo test --workspace' { cargo test --workspace }

$nextest = Get-Command cargo-nextest -ErrorAction SilentlyContinue
if ($nextest) {
    Invoke-Step 'cargo nextest run --workspace' { cargo nextest run --workspace }
} else {
    Write-Host "cargo-nextest not found on PATH; skipping nextest run."
}

Write-Host "All test runs passed."
