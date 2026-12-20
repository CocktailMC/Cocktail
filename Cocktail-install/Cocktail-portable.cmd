@echo off
setlocal DisableDelayedExpansion
set "installer=Cocktail-install.exe"
if /i "%PROCESSOR_ARCHITECTURE%"=="ARM64" set "installer=Cocktail-install-aarch64.exe"
if /i "%PROCESSOR_ARCHITEW6432%"=="ARM64" set "installer=Cocktail-install-aarch64.exe"
"%~dp0%installer%" --tui --install-dir "%~dp0Cocktail-portable"
if errorlevel 1 pause
