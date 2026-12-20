@echo off
rem Build (if needed) and start Open Power Designer. Double-click, or run "run.bat --tab 3" to open on a tab.
cd /d "%~dp0"
cargo run --offline -p opd-app -- %*
if errorlevel 1 pause
