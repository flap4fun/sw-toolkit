Set-Location (Join-Path $PSScriptRoot "..")
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
& ".\.venv\Scripts\python.exe" -m exporter.cli check
Write-Host ""
& ".\.venv\Scripts\python.exe" -m exporter.cli start
