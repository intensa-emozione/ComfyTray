@echo off
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0Set-Autostart.ps1" -Disable
if errorlevel 1 pause
