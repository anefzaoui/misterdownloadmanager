param([string]$Exe, [string]$Server, [string]$OutDir, [string]$Lang = "en", [int]$Port = 80,
  [string]$UrlHost = "127.0.0.1", [string]$Torrent = "", [string[]]$Only = @(), [switch]$Dark, [string]$At = "", [string]$Work = "")
$net = @{ Exe = $Exe; Server = $Server; OutDir = $OutDir; Port = $Port; UrlHost = $UrlHost; At = "40,160"; Work = $Work; Only = @("-") }
$langs = if ($Dark -or $Lang -eq "ar") { @($Lang) } else { @("en", "de") }
foreach ($l in $langs) {
  try { & "$PSScriptRoot\qd-core.ps1" @net -Lang $l -Dark:$Dark } catch { Write-Warning "$l : $_ $($_.ScriptStackTrace)" }
}
