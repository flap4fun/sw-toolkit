Set-Location (Join-Path $PSScriptRoot "..\..")
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
& ".\.venv\Scripts\python.exe" -m legacy.exporter.cli install-cert
