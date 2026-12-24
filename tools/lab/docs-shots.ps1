param([string]$Exe, [string]$Server, [string]$OutDir, [string]$Lang = "en", [int]$Port = 80,
  [string]$UrlHost = "127.0.0.1", [string]$Torrent = "", [string[]]$Only = @(), [switch]$Dark, [string]$At = "", [string]$Work = "")
if ($Dark -or $Lang -ne "en") { "not in this run"; return }
& "$PSScriptRoot\ml-core.ps1" -Exe $Exe -Server $Server -OutDir $OutDir -Port $Port -UrlHost $UrlHost -At $At -Work $Work
