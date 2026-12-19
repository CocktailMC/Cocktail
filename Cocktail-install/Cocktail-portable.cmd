@echo off
setlocal DisableDelayedExpansion
"%~dp0Cocktail-install.exe" --tui --install-dir "%~dp0Cocktail-portable"
if errorlevel 1 pause
