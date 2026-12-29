$ErrorActionPreference = "Stop"
$allowed = "serde", "thiserror"
$found = cargo tree -p ishara-domain --edges normal --depth 1 --prefix none |
    Select-Object -Skip 1 |
    ForEach-Object { ($_ -split " ")[0] }
$extra = $found | Where-Object { $_ -notin $allowed }
if ($extra) { throw "ishara-domain must not depend on: $($extra -join ', ')" }
