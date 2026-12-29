param([string]$Report)
$ErrorActionPreference = "Stop"
$files = (Get-Content $Report -Raw | ConvertFrom-Json).data[0].files
foreach ($name in "policy.rs", "session.rs") {
    $lines = ($files | Where-Object { $_.filename -like "*$name" }).summary.lines.percent
    if ($lines -lt 90) { throw "$name line coverage is $lines%, below 90%" }
    "$name $([math]::Round($lines, 1))%"
}
