@echo off
rem RUSTCRAFT launcher entry. Double-click this file.
rem Clear env vars that would make Electron start as plain Node.
set "ELECTRON_RUN_AS_NODE="
set "ELECTRON_NO_ATTACH_CONSOLE="
start "" "%~dp0node_modules\electron\dist\electron.exe" "%~dp0."
