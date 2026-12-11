@echo off
cd /d "%~dp0..\.."
start "" http://127.0.0.1:18765
if exist ".venv\Scripts\python.exe" (
  ".venv\Scripts\python.exe" -m uvicorn legacy.web.server:app --host 127.0.0.1 --port 18765
) else (
  python -m uvicorn legacy.web.server:app --host 127.0.0.1 --port 18765
)
