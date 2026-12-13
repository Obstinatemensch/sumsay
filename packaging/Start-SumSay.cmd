@echo off
setlocal
title SumSay Calculator
if not exist "%~dp0sumsay-runtime.exe" (
  echo Extract the entire ZIP before starting SumSay.
  pause
  exit /b 1
)
if not defined LOCALAPPDATA exit /b 1
echo Open http://127.0.0.1:4317/ui in your browser.
echo Keep this window open while using SumSay. Press Ctrl+C to stop.
"%~dp0sumsay-runtime.exe" --data-dir "%LOCALAPPDATA%\SumSay\Portable" serve-dev --port 4317
if errorlevel 1 pause
