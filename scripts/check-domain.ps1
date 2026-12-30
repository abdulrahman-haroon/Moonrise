$ErrorActionPreference = "Stop"
$allowed = "serde", "thiserror"
$found = cargo tree -p moonrise-domain --edges normal --depth 1 --prefix none |
    Select-Object -Skip 1 |
    ForEach-Object { ($_ -split " ")[0] }
$extra = $found | Where-Object { $_ -notin $allowed }
if ($extra) { throw "moonrise-domain must not depend on: $($extra -join ', ')" }
