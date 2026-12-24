# Shared console output for the launchers and fetchers (dot-source it):
#   . (Join-Path $PSScriptRoot 'say.ps1')           # from dist/scripts itself
#   . (Join-Path $PSScriptRoot '..\scripts\say.ps1') # from dist/bin
# Status lines ([ ok ] / [ fix ] / [ skipped ] / [ not added ]) and
# questions. Ask returns true only on an explicit yes, so unattended runs
# keep going with the safe answer. Informational lines print plainly with
# Write-Host, no tag.
function Say([string]$tag, [string]$text, [string]$colour) { Write-Host ("  [{0}] " -f $tag) -NoNewline -ForegroundColor $colour; Write-Host $text }
function Ok([string]$text) { Say ' ok ' $text Green }
function Bad([string]$text) { $script:problems++; Say ' fix ' $text Yellow }
function Skip([string]$text) { Say ' skipped ' $text DarkGray }
function NotAdded([string]$text) { Say ' not added ' $text Yellow }
function Ask([string]$q) { (Read-Host "  $q [y/N]") -match '^(y|yes)$' }
function AskYes([string]$q) { (Read-Host "  $q [Y/n]") -notmatch '^(n|no)$' }
function Head([string]$text) { Write-Output ''; Write-Host "  $text" -ForegroundColor Cyan; Write-Host ("  " + ('-' * $text.Length)) -ForegroundColor DarkGray }
